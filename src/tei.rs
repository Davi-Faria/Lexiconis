//! Streaming parser for TEI / EpiDoc / CTS texts (Perseus, First1KGreek, Open Greek & Latin ...).
//!
//! The text is cut into *passages*: the smallest citable unit (a verse line, a section, a chapter).
//! Each passage gets a reference such as `1.1` (book 1, line 1) or `327a` built from the
//! nested `div type="textpart"` levels, `<l n>` lines and `<milestone unit="section" n>` markers.

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

pub const L_GRC: u8 = 0;
pub const L_LAT: u8 = 1;
pub const L_OTH: u8 = 2;
/// No xml:lang was given anywhere above the text (resolved to the document language on import).
pub const L_UNSET: u8 = 3;
/// Hebrew and Aramaic text (Dead Sea Scrolls, own imports). Added in 0.6.0; the saved format is unchanged
/// because `Pass.lang` is a plain byte.
pub const L_HEB: u8 = 4;
pub const L_ARC: u8 = 5;

/// Is this passage language one that is tokenised and indexed (Greek, Latin, Hebrew, Aramaic)?
#[inline]
pub fn is_text_lang(l: u8) -> bool {
    matches!(l, L_GRC | L_LAT | L_HEB | L_ARC)
}

pub struct RawPass {
    pub r: String,
    pub text: String,
    pub lang: u8,
}

#[derive(Default)]
pub struct ParsedTei {
    pub title: String,
    pub author: String,
    pub editor: String,
    pub license: String,
    pub edition_urn: String,
    pub body_lang: String,
    pub passages: Vec<RawPass>,
    /// header identifiers: (type, value), e.g. ("ddb-hybrid", "p.adl;;G2")
    pub idnos: Vec<(String, String)>,
    /// earliest "not before" and latest "not after" year found in `origDate` elements (negative = BC)
    pub date_from: Option<i32>,
    pub date_to: Option<i32>,
    /// English (or other) translation carried inside the same file, after the edition
    pub translation: String,
    pub translation_lang: String,
    /// title found in a `<head>` (only filled when `skip_head` is set)
    pub body_title: String,
}

#[derive(Default, Clone, Copy)]
pub struct ParseOpts {
    /// treat every `<lb n="..."/>` as the start of a numbered line (inscriptions, papyri)
    pub lb_lines: bool,
    /// ignore `<head>` text (papyri.info keeps the edition's citation there) and remember its title
    pub skip_head: bool,
}

/// "-0124-08-22" -> -124, "0051" -> 51
fn year_of(s: &str) -> Option<i32> {
    let s = s.trim();
    let (neg, rest) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || digits.len() > 5 {
        return None;
    }
    let v: i32 = digits.parse().ok()?;
    Some(if neg { -v } else { v })
}

pub fn lang_code(s: &str) -> u8 {
    let l = s.to_ascii_lowercase();
    if l.starts_with("grc") || l == "el" || l.starts_with("ell") || l == "gr" || l.starts_with("el-") {
        L_GRC
    } else if l.starts_with("lat") || l == "la" || l.starts_with("la-") {
        L_LAT
    } else {
        L_OTH
    }
}

fn attr(e: &BytesStart, key: &str) -> Option<String> {
    for a in e.attributes().with_checks(false).flatten() {
        if a.key.as_ref() == key.as_bytes() {
            return a.unescape_value().ok().map(|c| c.into_owned());
        }
    }
    None
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn count(hay: &[u8], needle: &[u8]) -> usize {
    hay.windows(needle.len()).filter(|w| *w == needle).count()
}

const CITE_MILESTONES: &[&str] = &[
    "line", "section", "chapter", "verse", "fragment", "stephpage", "book", "poem", "epigram", "paragraph",
];

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "l" | "lg" | "div" | "head" | "sp" | "speaker" | "ab" | "item" | "list" | "row" | "cell"
            | "label" | "argument" | "stage" | "trailer" | "byline" | "closer" | "opener" | "pb" | "cb"
            | "milestone" | "body" | "text" | "front" | "back" | "cit" | "bibl" | "lb" | "gap" | "table"
    )
}

#[derive(Clone)]
struct Frame {
    name: String,
    skip: bool,
    pushed_path: bool,
    is_l: bool,
    is_choice: bool,
    is_trans: bool,
    lang: u8,
}

#[derive(PartialEq, Clone, Copy)]
enum Cap {
    None,
    Title,
    Author,
    Editor,
    Licence,
    Idno,
}

struct P {
    ignore_l: bool,
    ignore_card: bool,
    lb_lines: bool,
    skip_head: bool,
    is_translation_file: bool,
    seen_edition: bool,
    in_trans: usize,
    trans_space: bool,
    body_cap: bool,
    idno_type: String,
    in_header: bool,
    in_body: bool,
    in_title_stmt: bool,
    cap: Cap,
    cap_buf: String,
    stack: Vec<Frame>,
    skip_depth: usize,
    choice_depth: usize,
    path: Vec<String>,
    line: Option<String>,
    line_counter: u64,
    ms: Vec<(String, String)>,
    buf: String,
    buf_lang: u8,
    pending_space: bool,
    join_next: bool,
    out: ParsedTei,
}

impl P {
    fn cur_lang(&self) -> u8 {
        self.stack.last().map(|f| f.lang).unwrap_or(L_UNSET)
    }

    fn cur_ref(&self) -> String {
        let mut v: Vec<&str> = self.path.iter().map(String::as_str).collect();
        // Stephanus pages: milestone "2a" inside textpart "2" is cited as "2a", not "2.2a"
        if let (Some(last), Some((_, first_ms))) = (v.last().copied(), self.ms.first()) {
            let extra = first_ms.strip_prefix(last).unwrap_or("");
            if extra.len() == 1 && extra.chars().all(|c| c.is_ascii_lowercase()) && last.chars().all(|c| c.is_ascii_digit()) {
                v.pop();
            }
        }
        for (_, n) in &self.ms {
            v.push(n);
        }
        if let Some(l) = &self.line {
            v.push(l);
        }
        v.join(".")
    }

    fn flush(&mut self) {
        let t = self.buf.trim();
        if !t.is_empty() {
            let r = self.cur_ref();
            self.out.passages.push(RawPass { r, text: t.to_string(), lang: self.buf_lang });
        }
        self.buf.clear();
        self.pending_space = false;
    }

    fn push_text(&mut self, s: &str) {
        for c in s.chars() {
            if c.is_whitespace() {
                if !self.join_next {
                    self.pending_space = true;
                }
            } else {
                if self.buf.is_empty() {
                    self.buf_lang = self.cur_lang();
                } else if self.pending_space && !self.join_next {
                    if self.buf.ends_with('\u{00AD}') {
                        // a word hyphenated at the end of a line (OCR editions): join the halves
                        self.buf.pop();
                    } else {
                        self.buf.push(' ');
                    }
                }
                self.pending_space = false;
                self.join_next = false;
                self.buf.push(c);
            }
        }
    }

    fn record_date(&mut self, e: &BytesStart) {
        let get = |k: &str| attr(e, k).and_then(|v| year_of(&v));
        let from = get("notBefore-custom").or_else(|| get("notBefore")).or_else(|| get("when-custom")).or_else(|| get("when"));
        let to = get("notAfter-custom").or_else(|| get("notAfter")).or_else(|| get("when-custom")).or_else(|| get("when"));
        let (f, t) = match (from, to) {
            (Some(f), Some(t)) => (f, t),
            (Some(f), None) => (f, f),
            (None, Some(t)) => (t, t),
            _ => return,
        };
        let (f, t) = (f.min(t), f.max(t));
        self.out.date_from = Some(self.out.date_from.map_or(f, |x| x.min(f)));
        self.out.date_to = Some(self.out.date_to.map_or(t, |x| x.max(t)));
    }

    fn push_trans(&mut self, s: &str) {
        for c in s.chars() {
            if c.is_whitespace() {
                self.trans_space = true;
            } else {
                if self.trans_space && !self.out.translation.is_empty() {
                    self.out.translation.push(' ');
                }
                self.trans_space = false;
                self.out.translation.push(c);
            }
        }
    }

    fn start(&mut self, e: &BytesStart, empty: bool) {
        let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
        let parent_lang = self.cur_lang();
        let lang = attr(e, "xml:lang").map(|l| lang_code(&l)).unwrap_or(parent_lang);
        let mut fr = Frame { name: name.clone(), skip: false, pushed_path: false, is_l: false, is_choice: false, is_trans: false, lang };

        // ---------------- header ----------------
        if !self.in_body {
            match name.as_str() {
                "teiHeader" => self.in_header = true,
                "body" => {
                    self.in_header = false;
                    self.in_body = true;
                }
                "titleStmt" if self.in_header => self.in_title_stmt = true,
                "title" if self.in_title_stmt && self.out.title.is_empty() => {
                    self.cap = Cap::Title;
                    self.cap_buf.clear();
                }
                "author" if self.in_title_stmt && self.out.author.is_empty() => {
                    self.cap = Cap::Author;
                    self.cap_buf.clear();
                }
                "editor" if self.in_title_stmt => {
                    self.cap = Cap::Editor;
                    self.cap_buf.clear();
                }
                "idno" if self.in_header => {
                    self.cap = Cap::Idno;
                    self.cap_buf.clear();
                    self.idno_type = attr(e, "type").unwrap_or_default();
                }
                "origDate" if self.in_header => self.record_date(e),
                "licence" | "license" if self.in_header && self.out.license.is_empty() => {
                    self.cap = Cap::Licence;
                    self.cap_buf.clear();
                    if let Some(t) = attr(e, "target") {
                        self.out.license = t;
                    }
                }
                _ => {}
            }
            if !empty {
                self.stack.push(fr);
            }
            return;
        }

        // ---------------- body ----------------
        let ty = attr(e, "type").unwrap_or_default();
        let subtype = attr(e, "subtype");
        let n = attr(e, "n");

        // a translation carried inside the same file as the edition goes to its own buffer
        if self.in_trans > 0 {
            if !empty {
                self.stack.push(fr);
            }
            return;
        }
        if name == "div" && ty == "translation" && self.seen_edition && !self.is_translation_file {
            self.flush();
            fr.is_trans = true;
            if let Some(l) = attr(e, "xml:lang") {
                self.out.translation_lang = l;
            }
            if !empty {
                self.in_trans += 1;
                self.stack.push(fr);
            }
            return;
        }
        if name == "div" && ty == "edition" {
            self.seen_edition = true;
        }
        if self.skip_head && name == "title" && self.out.body_title.is_empty() && self.stack.iter().any(|f| f.name == "head") {
            self.body_cap = true; // only the first title: later ones are alternative citations
        }

        let mut skip = matches!(
            name.as_str(),
            "note" | "rdg" | "del" | "surplus" | "fw" | "witDetail" | "figDesc" | "teiHeader"
        ) || (self.skip_head && name == "head");
        if self.choice_depth > 0 && matches!(name.as_str(), "sic" | "abbr" | "orig") {
            skip = true;
        }
        if name == "div" && matches!(ty.as_str(), "commentary" | "apparatus" | "notes" | "bibliography") {
            skip = true;
        }
        if name == "choice" {
            fr.is_choice = true;
        }
        fr.skip = skip;

        if !skip {
            match name.as_str() {
                "div" => {
                    if (ty == "edition" || ty == "translation") && self.out.body_lang.is_empty() {
                        if let Some(l) = attr(e, "xml:lang") {
                            self.out.body_lang = l;
                        }
                    }
                    if (ty == "edition" || ty == "translation") && n.as_deref().map_or(false, |x| x.starts_with("urn:")) {
                        self.out.edition_urn = n.clone().unwrap_or_default();
                        if let Some(l) = attr(e, "xml:lang") {
                            self.out.body_lang = l;
                        }
                    } else if ty == "textpart" || (subtype.is_some() && !matches!(ty.as_str(), "edition" | "translation" | "commentary")) {
                        self.flush();
                        let is_card = subtype.as_deref().map_or(false, |s| s.eq_ignore_ascii_case("card"));
                        if let Some(n) = n.clone() {
                            if !(self.ignore_card && is_card) {
                                self.path.push(n);
                                fr.pushed_path = true;
                            }
                        }
                        self.ms.clear();
                        self.line_counter = 0;
                        if self.lb_lines {
                            self.line = None;
                        }
                    }
                }
                "l" if !self.ignore_l => {
                    self.flush();
                    let label = match n.clone() {
                        Some(x) => {
                            if let Ok(v) = x.trim().parse::<u64>() {
                                self.line_counter = v;
                            }
                            x
                        }
                        None => {
                            self.line_counter += 1;
                            self.line_counter.to_string()
                        }
                    };
                    self.line = Some(label);
                    fr.is_l = true;
                }
                "p" | "ab" | "lg" | "seg" if n.is_some() && !self.ignore_l => {
                    // only treat numbered paragraphs as a citation level when not a plain "1" repeat
                    self.flush();
                    self.path.push(n.clone().unwrap());
                    fr.pushed_path = true;
                }
                "milestone" => {
                    let unit = attr(e, "unit").unwrap_or_default().to_lowercase();
                    if CITE_MILESTONES.contains(&unit.as_str()) {
                        if let Some(n) = n.clone() {
                            self.flush();
                            if let Some(pos) = self.ms.iter().position(|(u, _)| *u == unit) {
                                self.ms.truncate(pos);
                            }
                            self.ms.push((unit, n));
                        }
                    }
                }
                "lb" => {
                    if attr(e, "break").as_deref() == Some("no") {
                        // the word continues on the next line: keep it whole, in the line where it began
                        self.pending_space = false;
                        self.join_next = true;
                    } else {
                        if self.lb_lines {
                            if let Some(n) = n.clone() {
                                self.flush();
                                self.line = Some(n);
                            }
                        }
                        if !self.join_next {
                            self.pending_space = true;
                        }
                    }
                }
                _ => {}
            }
        }

        if matches!(name.as_str(), "p" | "ab") && !skip && n.is_none() && self.cur_ref().is_empty() {
            self.flush(); // unnumbered paragraphs of an unstructured text: one passage each
        }
        if is_block(&name) && name != "lb" && !self.join_next {
            self.pending_space = true;
        }

        if fr.skip {
            self.skip_depth += 1;
        }
        if fr.is_choice {
            self.choice_depth += 1;
        }
        if !empty {
            self.stack.push(fr);
        } else {
            // empty element: undo what start() set up
            if fr.skip {
                self.skip_depth -= 1;
            }
            if fr.is_choice {
                self.choice_depth -= 1;
            }
            if fr.pushed_path {
                self.path.pop();
            }
            if fr.is_l {
                self.line = None;
            }
        }
    }

    fn end(&mut self, name: &str) {
        // pop to the matching frame (tolerates mismatched names)
        let Some(pos) = self.stack.iter().rposition(|f| f.name == name) else { return };
        while self.stack.len() > pos {
            let fr = self.stack.pop().unwrap();
            if fr.is_trans {
                self.in_trans = self.in_trans.saturating_sub(1);
            }
            if fr.name == "title" {
                self.body_cap = false;
            }
            if fr.skip {
                self.skip_depth = self.skip_depth.saturating_sub(1);
            }
            if fr.is_choice {
                self.choice_depth = self.choice_depth.saturating_sub(1);
            }
            if self.in_body {
                if fr.is_l {
                    self.flush();
                    self.line = None;
                }
                if fr.pushed_path {
                    self.flush();
                    self.path.pop();
                    self.ms.clear();
                }
                if fr.name == "div" && !fr.pushed_path {
                    // closing a text part without n; keep boundaries clean
                    self.flush();
                }
                if matches!(fr.name.as_str(), "p" | "ab") && !fr.pushed_path && self.cur_ref().is_empty() {
                    self.flush();
                }
                if is_block(&fr.name) && !self.join_next {
                    self.pending_space = true;
                }
                if fr.name == "body" {
                    self.flush();
                    self.in_body = false;
                }
            } else {
                match fr.name.as_str() {
                    "titleStmt" => self.in_title_stmt = false,
                    "teiHeader" => self.in_header = false,
                    "title" | "author" | "editor" | "licence" | "license" | "idno" => self.finish_cap(&fr.name),
                    _ => {}
                }
            }
        }
    }

    fn finish_cap(&mut self, name: &str) {
        let want = match name {
            "title" => Cap::Title,
            "author" => Cap::Author,
            "editor" => Cap::Editor,
            "idno" => Cap::Idno,
            _ => Cap::Licence,
        };
        if self.cap != want {
            return;
        }
        let v = self.cap_buf.split_whitespace().collect::<Vec<_>>().join(" ");
        match self.cap {
            Cap::Title => self.out.title = v,
            Cap::Author => self.out.author = v,
            Cap::Editor => {
                if !v.is_empty() {
                    if !self.out.editor.is_empty() {
                        self.out.editor.push_str("; ");
                    }
                    self.out.editor.push_str(&v);
                }
            }
            Cap::Licence => {
                if !v.is_empty() {
                    if self.out.license.is_empty() {
                        self.out.license = v;
                    } else {
                        self.out.license = format!("{} ({})", v, self.out.license);
                    }
                }
            }
            Cap::Idno => {
                if !v.is_empty() {
                    self.out.idnos.push((self.idno_type.clone(), v));
                }
            }
            Cap::None => {}
        }
        self.cap = Cap::None;
    }

    fn text(&mut self, s: &str) {
        if self.in_body {
            if self.body_cap {
                self.out.body_title.push_str(s);
            }
            if self.in_trans > 0 {
                self.push_trans(s);
            } else if self.skip_depth == 0 {
                self.push_text(s);
            }
        } else if self.cap != Cap::None {
            self.cap_buf.push_str(s);
        }
    }
}

pub fn parse_tei(xml: &[u8], is_translation: bool) -> Result<ParsedTei, String> {
    parse_tei_opts(xml, is_translation, ParseOpts::default())
}

pub fn parse_tei_opts(xml: &[u8], is_translation: bool, opts: ParseOpts) -> Result<ParsedTei, String> {
    let has_card = contains(xml, b"subtype=\"card\"");
    // EpiDoc inscriptions and papyri: lines are marked by <lb n="..."/> and nothing else numbers the text
    let lb_lines = opts.lb_lines
        || (contains(xml, b"<lb n=") && !contains(xml, b"type=\"textpart\"") && !contains(xml, b"<l ") && !contains(xml, b"<l>"));
    // translations that are aligned by "card" (start line of the original) or by line milestones
    let has_line_ms = count(xml, b"unit=\"line\"") >= 20;
    let mut p = P {
        ignore_l: is_translation && has_card,
        ignore_card: is_translation && has_line_ms,
        lb_lines,
        skip_head: opts.skip_head,
        is_translation_file: is_translation,
        seen_edition: false,
        in_trans: 0,
        trans_space: false,
        body_cap: false,
        idno_type: String::new(),
        in_header: false,
        in_body: false,
        in_title_stmt: false,
        cap: Cap::None,
        cap_buf: String::new(),
        stack: Vec::new(),
        skip_depth: 0,
        choice_depth: 0,
        path: Vec::new(),
        line: None,
        line_counter: 0,
        ms: Vec::new(),
        buf: String::new(),
        buf_lang: L_UNSET,
        pending_space: false,
        join_next: false,
        out: ParsedTei::default(),
    };
    let mut reader = Reader::from_reader(xml);
    reader.trim_text(false);
    reader.check_end_names(false);
    let mut buf = Vec::new();
    let mut errors = 0;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => p.start(&e, false),
            Ok(Event::Empty(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                p.start(&e, true);
                if !p.in_body {
                    // nothing to close for empty header elements except captures
                    if matches!(name.as_str(), "title" | "author" | "editor" | "licence" | "license" | "idno") {
                        p.finish_cap(&name);
                    }
                } else if name == "body" {
                    p.flush();
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                p.end(&name);
            }
            Ok(Event::Text(t)) => {
                let s = match t.unescape() {
                    Ok(c) => c.into_owned(),
                    Err(_) => String::from_utf8_lossy(&t).into_owned(),
                };
                p.text(&s);
            }
            Ok(Event::CData(c)) => {
                let s = String::from_utf8_lossy(&c).into_owned();
                p.text(&s);
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                errors += 1;
                if errors > 20 || p.out.passages.is_empty() && errors > 3 {
                    if p.out.passages.is_empty() {
                        return Err(format!("XML error at byte {}: {}", reader.buffer_position(), e));
                    }
                    break;
                }
            }
            _ => {}
        }
        buf.clear();
    }
    p.flush();
    // Speaker names and short headings that precede a numbered line belong to that line.
    let mut next = String::new();
    for ps in p.out.passages.iter_mut().rev() {
        if ps.r.is_empty() {
            if !next.is_empty() && ps.text.split_whitespace().count() < 12 {
                ps.r = next.clone();
            }
        } else {
            next = ps.r.clone();
        }
    }
    p.out.translation = p.out.translation.trim().to_string();
    p.out.body_title = p.out.body_title.split_whitespace().collect::<Vec<_>>().join(" ");
    // A text with no citation structure at all is located by paragraph number (¶1, ¶2 ...).
    if p.out.passages.len() > 1 && p.out.passages.iter().all(|x| x.r.is_empty()) {
        for (i, ps) in p.out.passages.iter_mut().enumerate() {
            ps.r = format!("¶{}", i + 1);
        }
    }
    Ok(p.out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_and_books() {
        let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc><titleStmt><title>Aeneid</title><author>Vergil</author></titleStmt></fileDesc></teiHeader>
        <text><body><div type="edition" n="urn:cts:latinLit:phi0690.phi003.perseus-lat2" xml:lang="lat">
        <div type="textpart" subtype="book" n="1"><l n="1">Arma virumque cano,</l><l n="2">Troiae qui <hi>primus</hi> ab oris</l></div>
        <div type="textpart" subtype="book" n="2"><l n="1">Conticuere omnes</l></div></div></body></text></TEI>"#;
        let t = parse_tei(xml.as_bytes(), false).unwrap();
        assert_eq!(t.title, "Aeneid");
        assert_eq!(t.edition_urn, "urn:cts:latinLit:phi0690.phi003.perseus-lat2");
        let got: Vec<(String, String)> = t.passages.iter().map(|p| (p.r.clone(), p.text.clone())).collect();
        assert_eq!(got[0], ("1.1".into(), "Arma virumque cano,".into()));
        assert_eq!(got[1], ("1.2".into(), "Troiae qui primus ab oris".into()));
        assert_eq!(got[2], ("2.1".into(), "Conticuere omnes".into()));
        assert_eq!(t.passages[0].lang, L_LAT);
    }

    #[test]
    fn prose_with_linebreaks_and_notes() {
        let xml = r#"<TEI><text><body><div type="edition" n="urn:cts:greekLit:x.y.z-grc1" xml:lang="grc">
        <div type="textpart" subtype="chapter" n="1"><p>ΠΟΛΛΑΚΙΣ μὲν <lb/>ἔμοιγε θεῖ<lb break="no"/>όν <note>skip me</note>τι.</p></div></div></body></text></TEI>"#;
        let t = parse_tei(xml.as_bytes(), false).unwrap();
        assert_eq!(t.passages.len(), 1);
        assert_eq!(t.passages[0].r, "1");
        assert_eq!(t.passages[0].text, "ΠΟΛΛΑΚΙΣ μὲν ἔμοιγε θεῖόν τι.");
    }

    #[test]
    fn stephanus_and_speakers() {
        let xml = r#"<TEI><text><body><div type="edition" n="urn:cts:greekLit:a.b.c-grc1"><div type="textpart" subtype="section" n="2">
        <p><milestone n="2a" unit="section"/>τί νεώτερον</p><p><milestone n="2b" unit="section"/>τί φῄς</p></div></div></body></text></TEI>"#;
        let t = parse_tei(xml.as_bytes(), false).unwrap();
        let refs: Vec<&str> = t.passages.iter().map(|p| p.r.as_str()).collect();
        assert_eq!(refs, vec!["2a", "2b"]);
        let xml = r#"<TEI><text><body><div type="edition" n="urn:cts:greekLit:a.b.c-grc1"><div type="textpart" subtype="episode">
        <sp><speaker>Σιληνός</speaker><l n="1">Ὦ Βρόμιε</l><l n="2">νῦν χὥτ</l></sp></div></div></body></text></TEI>"#;
        let t = parse_tei(xml.as_bytes(), false).unwrap();
        assert_eq!(t.passages[0].text, "Σιληνός");
        assert_eq!(t.passages[0].r, "1");
    }

    #[test]
    fn unstructured_text_gets_paragraph_numbers() {
        let xml = "<TEI><text><body><div type=\"edition\" n=\"urn:cts:latinLit:a.b.c-lat1\"><head>Title</head><p>Prima mys\u{ad} <lb/> ticam <hi>pars</hi>.</p><p>Secunda pars est.</p></div></body></text></TEI>";
        let t = parse_tei(xml.as_bytes(), false).unwrap();
        let got: Vec<(&str, &str)> = t.passages.iter().map(|p| (p.r.as_str(), p.text.as_str())).collect();
        assert_eq!(got, vec![("¶1", "Title"), ("¶2", "Prima mysticam pars."), ("¶3", "Secunda pars est.")]);
    }

    #[test]
    fn epidoc_lines_translation_and_header() {
        let xml = r#"<TEI><teiHeader><fileDesc><titleStmt><title>Funerary inscription</title></titleStmt><publicationStmt><idno type="filename">ISic1</idno><idno type="TM">49</idno></publicationStmt><sourceDesc><history><origin><origDate notBefore-custom="-0100" notAfter-custom="0050">x</origDate></origin></history></sourceDesc></fileDesc></teiHeader>
        <text><body><head><ref><title>P.Test. 1</title></ref></head><div type="edition" xml:lang="grc"><ab><lb n="1"/>αβγ δεζ<lb n="2" break="no"/>ηθ ικλ<lb n="3"/>μνξ</ab></div>
        <div type="translation" xml:lang="en"><p>Dis  manibus <hi>Zethus</hi>.</p></div><div type="bibliography"><p>NOT TEXT</p></div></body></text></TEI>"#;
        let opts = ParseOpts { lb_lines: true, skip_head: true };
        let t = parse_tei_opts(xml.as_bytes(), false, opts).unwrap();
        let got: Vec<(&str, &str)> = t.passages.iter().map(|p| (p.r.as_str(), p.text.as_str())).collect();
        assert_eq!(got, vec![("1", "αβγ δεζηθ ικλ"), ("3", "μνξ")]);
        assert_eq!(t.translation, "Dis manibus Zethus.");
        assert_eq!(t.translation_lang, "en");
        assert_eq!(t.body_title, "P.Test. 1");
        assert_eq!(t.idnos, vec![("filename".to_string(), "ISic1".to_string()), ("TM".to_string(), "49".to_string())]);
        assert_eq!((t.date_from, t.date_to), (Some(-100), Some(50)));
        assert_eq!(year_of("-0124-08-22"), Some(-124));
    }

    #[test]
    fn milestones_make_refs() {
        let xml = r#"<TEI><text><body><div type="edition" n="urn:cts:greekLit:a.b.c-grc1"><div type="textpart" subtype="book" n="1">
        <p><milestone unit="section" n="327a"/>Κατέβην χθὲς <milestone unit="section" n="327b"/>εἰς Πειραιᾶ</p></div></div></body></text></TEI>"#;
        let t = parse_tei(xml.as_bytes(), false).unwrap();
        let refs: Vec<&str> = t.passages.iter().map(|p| p.r.as_str()).collect();
        assert_eq!(refs, vec!["1.327a", "1.327b"]);
    }
}
