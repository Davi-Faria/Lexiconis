//! Bibliographic information carried inside the XML files: which printed edition (or manuscript,
//! or object) a digital text was made from, links to scans of it, and other editions the file lists.
//!
//! Each collection records this differently, so there is one reader per family of files:
//!
//! * `source_info_tei`: TEI `<sourceDesc>` of Perseus, First1KGreek and Patrologia Latina (a
//!   `biblStruct` with author, editor, imprint, volume and a link to a scan of the book);
//! * `papyrus_info`: the `<head>` citation of papyri.info files and the bibliography of HGV records;
//! * `isicily_info`: the object description and the list of editions at the end of an I.Sicily file.
//!
//! The XML is read with a small tree builder that only captures the few elements wanted, so the main
//! passage parser (`tei.rs`) is untouched and files are not parsed twice in full (CTS files stop at the
//! end of `<sourceDesc>`).

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

/// Entries are separated by a newline inside one cell.
pub const SEP: &str = "\n";
/// A cell lists at most this many entries (Livy in Perseus has 13 volumes, each its own `biblStruct`).
const MAX_ENTRIES: usize = 5;
/// Inscriptions can have dozens of publications.
const MAX_ISICILY: usize = 10;

#[derive(Default, Debug, Clone, PartialEq)]
pub struct SourceInfo {
    /// Citation(s) of the edition the digital text was made from, one per line.
    pub citation: String,
    /// Links to scans or records of that edition, one per line.
    pub links: String,
}

// ---------------------------------------------------------------------------------------------
// a tiny element tree
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Default, Clone)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub kids: Vec<Kid>,
}

#[derive(Debug, Clone)]
pub enum Kid {
    El(Node),
    Txt(String),
}

fn clean(s: &str) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    // spaces that come from element boundaries: "Oxford ," -> "Oxford,", "( 1914 )" -> "(1914)"
    let mut out = String::with_capacity(joined.len());
    let chars: Vec<char> = joined.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c == ' ' {
            let next = chars.get(i + 1).copied();
            let prev = if out.is_empty() { None } else { out.chars().last() };
            if matches!(next, Some(',' | '.' | ';' | ':' | ')' | ']')) || matches!(prev, Some('(' | '[')) {
                continue;
            }
        }
        out.push(c);
    }
    out
}

impl Node {
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn elements(&self) -> impl Iterator<Item = &Node> {
        self.kids.iter().filter_map(|k| if let Kid::El(n) = k { Some(n) } else { None })
    }

    pub fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.elements().filter(move |n| n.name == name)
    }

    pub fn first<'a>(&'a self, name: &str) -> Option<&'a Node> {
        self.elements().find(|n| n.name == name)
    }

    fn collect_text(&self, out: &mut String) {
        for k in &self.kids {
            match k {
                Kid::Txt(t) => out.push_str(t),
                Kid::El(n) => {
                    out.push(' ');
                    n.collect_text(out);
                    out.push(' ');
                }
            }
        }
    }

    /// All text below this element, whitespace collapsed.
    pub fn text(&self) -> String {
        let mut s = String::new();
        self.collect_text(&mut s);
        clean(&s)
    }

    fn descendants<'a>(&'a self, name: &str, out: &mut Vec<&'a Node>) {
        for n in self.elements() {
            if n.name == name {
                out.push(n);
            }
            n.descendants(name, out);
        }
    }

    pub fn find_all(&self, name: &str) -> Vec<&Node> {
        let mut v = Vec::new();
        self.descendants(name, &mut v);
        v
    }
}

fn start_node(e: &BytesStart) -> Node {
    let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
    let mut attrs = Vec::new();
    for a in e.attributes().with_checks(false).flatten() {
        let key = String::from_utf8_lossy(a.key.local_name().as_ref()).into_owned();
        if let Ok(v) = a.unescape_value() {
            attrs.push((key, v.into_owned()));
        }
    }
    Node { name, attrs, kids: Vec::new() }
}

/// Capture the elements for which `want` is true (outermost match only, in document order).
/// Reading stops at the first start tag for which `stop` is true, or after `max` captures.
fn capture(xml: &[u8], want: impl Fn(&Node) -> bool, stop: impl Fn(&str) -> bool, max: usize) -> Vec<Node> {
    let mut reader = Reader::from_reader(xml);
    reader.trim_text(false);
    reader.check_end_names(false);
    let mut buf = Vec::new();
    let mut stack: Vec<Node> = Vec::new();
    let mut done: Vec<Node> = Vec::new();
    let mut errors = 0;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let n = start_node(&e);
                if stack.is_empty() {
                    if stop(&n.name) {
                        break;
                    }
                    if want(&n) {
                        stack.push(n);
                    }
                } else {
                    stack.push(n);
                }
            }
            Ok(Event::Empty(e)) => {
                let n = start_node(&e);
                if let Some(top) = stack.last_mut() {
                    top.kids.push(Kid::El(n));
                } else if !stop(&n.name) && want(&n) {
                    done.push(n);
                    if done.len() >= max {
                        break;
                    }
                }
            }
            Ok(Event::End(_)) => {
                if let Some(n) = stack.pop() {
                    if let Some(parent) = stack.last_mut() {
                        parent.kids.push(Kid::El(n));
                    } else {
                        done.push(n);
                        if done.len() >= max {
                            break;
                        }
                    }
                }
            }
            Ok(Event::Text(t)) => {
                if let Some(top) = stack.last_mut() {
                    let s = match t.unescape() {
                        Ok(c) => c.into_owned(),
                        Err(_) => String::from_utf8_lossy(&t).into_owned(),
                    };
                    top.kids.push(Kid::Txt(s));
                }
            }
            Ok(Event::CData(c)) => {
                if let Some(top) = stack.last_mut() {
                    top.kids.push(Kid::Txt(String::from_utf8_lossy(&c).into_owned()));
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => {
                errors += 1;
                if errors > 5 {
                    break;
                }
            }
            _ => {}
        }
        buf.clear();
    }
    // a file cut off in the middle of a captured element: keep what was read
    while let Some(n) = stack.pop() {
        if let Some(parent) = stack.last_mut() {
            parent.kids.push(Kid::El(n));
        } else {
            done.push(n);
        }
    }
    done
}

// ---------------------------------------------------------------------------------------------
// formatting helpers
// ---------------------------------------------------------------------------------------------

/// Text of an author or editor. Some files give the name in several languages inside one element
/// (`<name xml:lang="lat">Richardus Foerster</name><addName xml:lang="deu">Richard Foerster</addName>`): keep one.
fn person_text(n: &Node) -> String {
    let mut variants: Vec<&Node> = Vec::new();
    for tag in ["name", "persName", "addName"] {
        for v in n.find_all(tag) {
            if v.attr("lang").is_some() {
                variants.push(v);
            }
        }
    }
    let langs: std::collections::BTreeSet<&str> = variants.iter().filter_map(|v| v.attr("lang")).collect();
    if langs.len() > 1 {
        let pick = variants.iter().find(|v| matches!(v.attr("lang"), Some("eng" | "en"))).or_else(|| variants.first());
        if let Some(p) = pick {
            let t = p.text();
            if !t.is_empty() {
                return t;
            }
        }
    }
    n.text()
}

fn join_names(v: &[String]) -> String {
    match v.len() {
        0 => String::new(),
        1 => v[0].clone(),
        _ => format!("{} and {}", v[..v.len() - 1].join(", "), v[v.len() - 1]),
    }
}

fn push_unique(v: &mut Vec<String>, s: String) {
    if !s.is_empty() && !v.contains(&s) {
        v.push(s);
    }
}

fn scope_label(kind: &str, value: &str) -> String {
    let k = kind.to_lowercase();
    let v = value.trim();
    if v.is_empty() {
        return String::new();
    }
    match k.as_str() {
        "vol" | "volume" | "vols" => format!("vol. {}", v),
        "pp" | "page" | "pages" | "p" => {
            if v.to_lowercase().starts_with("p") {
                v.to_string()
            } else {
                format!("pp. {}", v)
            }
        }
        "part" => format!("part {}", v),
        "issue" | "no" | "number" => format!("no. {}", v),
        "" | "generic" => v.to_string(),
        other => format!("{} {}", other, v),
    }
}

fn bibl_scopes(node: &Node, out: &mut Vec<String>) {
    for s in node.children("biblScope") {
        // `n="volume"` names the kind of scope in some files, `n="1"` is just a counter
        let kind = s
            .attr("unit")
            .or_else(|| s.attr("type"))
            .or_else(|| s.attr("n").filter(|n| n.chars().all(|c| c.is_alphabetic())))
            .unwrap_or("");
        let mut value = s.text();
        if value.is_empty() {
            if let (Some(f), Some(t)) = (s.attr("from"), s.attr("to")) {
                value = format!("{}-{}", f, t);
            }
        }
        push_unique(out, scope_label(kind, &value));
    }
}

fn links_in(node: &Node, out: &mut Vec<String>) {
    for tag in ["ref", "ptr"] {
        for r in node.find_all(tag) {
            if let Some(t) = r.attr("target") {
                let t: String = t.split_whitespace().next().unwrap_or("").to_string();
                if t.to_lowercase().starts_with("http") {
                    push_unique(out, t);
                }
            }
        }
    }
}

/// A `biblStruct` or a flat `bibl`: "Author, Title, ed. Editors, Edition, Place: Publisher, Date, vol. 3 (Series)".
fn format_bibl(b: &Node, series_hint: &str) -> String {
    // the first monogr holds the book; a flat <bibl> keeps everything directly inside
    let mono = b.first("monogr").unwrap_or(b);
    let mut authors = Vec::new();
    for a in mono.children("author") {
        push_unique(&mut authors, person_text(a));
    }
    let mut editors = Vec::new();
    let mut translators = Vec::new();
    for e in mono.children("editor") {
        let t = person_text(e);
        if e.attr("role").map_or(false, |r| r.to_lowercase().contains("translator")) {
            push_unique(&mut translators, t);
        } else {
            push_unique(&mut editors, t);
        }
    }
    let mut titles = Vec::new();
    for t in mono.children("title") {
        push_unique(&mut titles, t.text());
    }
    // "Isocrates, Isocrates, trans. ..." : say it once
    if authors.len() == 1 && titles.len() == 1 && authors[0].to_lowercase() == titles[0].to_lowercase() {
        titles.clear();
    }
    // A record with several `monogr` is a volume that holds several works (Migne): the first one need not be the
    // work of this file, so its author and titles are left out; editor, imprint and volume still apply.
    let volume_record = b.children("monogr").count() > 1;
    let had_names = !authors.is_empty() || !titles.is_empty();
    if volume_record {
        authors.clear();
    }
    // Migne volumes list every work in the volume: that is no title
    let many_titles = titles.len() > 2 || volume_record;
    let title = if many_titles { String::new() } else { titles.join("; ") };

    let mut head: Vec<String> = Vec::new();
    if !authors.is_empty() {
        head.push(join_names(&authors));
    }
    let title_pos = head.len();
    if !title.is_empty() {
        head.push(title);
    }
    if !editors.is_empty() {
        head.push(format!("ed. {}", join_names(&editors)));
    }
    if !translators.is_empty() {
        head.push(format!("trans. {}", join_names(&translators)));
    }
    if let Some(e) = mono.first("edition") {
        let t = e.text();
        if !t.is_empty() {
            head.push(t);
        }
    }

    // Places and publishers are paired only when the file alternates them ("Cambridge / Harvard UP",
    // "London / Heinemann"). When it lists all places and then all publishers, the pairing is not
    // stated, so none is invented ("London / New York: Putnam / Heinemann").
    let imprint = mono.first("imprint").unwrap_or(mono);
    let seq: Vec<(bool, String)> = imprint
        .elements()
        .filter(|n| n.name == "pubPlace" || n.name == "publisher")
        .map(|n| (n.name == "pubPlace", n.text()))
        .filter(|(_, t)| !t.is_empty())
        .collect();
    let n_places = seq.iter().filter(|(p, _)| *p).count();
    let n_pubs = seq.len() - n_places;
    let alternating = seq.len() >= 2 && seq.len() % 2 == 0 && seq.chunks(2).all(|c| c[0].0 != c[1].0);
    let pairs: Vec<String> = if n_places <= 1 && n_pubs <= 1 || alternating {
        let mut out = Vec::new();
        let (mut place, mut publisher) = (String::new(), String::new());
        let flush = |p: &mut String, u: &mut String, out: &mut Vec<String>| {
            let item = match (p.is_empty(), u.is_empty()) {
                (false, false) => format!("{}: {}", p, u),
                (false, true) => p.clone(),
                (true, false) => u.clone(),
                _ => String::new(),
            };
            if !item.is_empty() {
                out.push(item);
            }
            p.clear();
            u.clear();
        };
        for (is_place, t) in &seq {
            // a new pair starts when the slot is already taken
            if (*is_place && !place.is_empty()) || (!*is_place && !publisher.is_empty()) {
                flush(&mut place, &mut publisher, &mut out);
            }
            if *is_place {
                place = t.clone();
            } else {
                publisher = t.clone();
            }
        }
        flush(&mut place, &mut publisher, &mut out);
        out
    } else {
        let places: Vec<&str> = seq.iter().filter(|(p, _)| *p).map(|(_, t)| t.as_str()).collect();
        let pubs: Vec<&str> = seq.iter().filter(|(p, _)| !*p).map(|(_, t)| t.as_str()).collect();
        let (p, u) = (places.join(" / "), pubs.join(" / "));
        vec![match (p.is_empty(), u.is_empty()) {
            (false, false) => format!("{}: {}", p, u),
            (false, true) => p,
            (true, false) => u,
            _ => String::new(),
        }]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect()
    };
    let mut imprint_s = pairs.join("; ");
    let dates: Vec<String> = imprint.children("date").map(|n| n.text()).filter(|s| !s.is_empty()).collect();
    if let Some(d) = dates.first() {
        imprint_s = if imprint_s.is_empty() { d.clone() } else { format!("{}, {}", imprint_s, d) };
    }

    let mut scopes = Vec::new();
    bibl_scopes(mono, &mut scopes);
    if !std::ptr::eq(imprint, mono) {
        bibl_scopes(imprint, &mut scopes);
    }
    if scopes.iter().all(|s| !s.starts_with("vol.")) {
        if let Some(x) = mono.first("extent") {
            push_unique(&mut scopes, x.text());
        }
    }

    // an empty record (blank placeholders) says nothing: do not dress it up with the series name
    let real = had_names
        || !editors.is_empty()
        || !translators.is_empty()
        || !head.is_empty()
        || !imprint_s.is_empty()
        || !scopes.is_empty();
    if !real {
        return String::new();
    }
    if many_titles && !series_hint.is_empty() {
        head.insert(title_pos, series_hint.to_string());
    }

    let mut series = String::new();
    let ser_node = b.first("series").or_else(|| mono.first("series"));
    if let Some(sn) = ser_node {
        let t = sn.first("title").map(|t| t.text()).unwrap_or_default();
        let mut sc = Vec::new();
        bibl_scopes(sn, &mut sc);
        series = if sc.is_empty() { t } else if t.is_empty() { sc.join(", ") } else { format!("{}, {}", t, sc.join(", ")) };
    }
    if series.is_empty() && !series_hint.is_empty() && !head.iter().any(|h| h == series_hint) {
        series = series_hint.to_string();
    }

    let mut parts: Vec<String> = Vec::new();
    if !head.is_empty() {
        parts.push(head.join(", "));
    }
    if !imprint_s.is_empty() {
        parts.push(imprint_s);
    }
    if !scopes.is_empty() {
        parts.push(scopes.join(", "));
    }
    let mut out = parts.join(", ");
    if !series.is_empty() {
        out = if out.is_empty() { series } else { format!("{} ({})", out, series) };
    }
    clean(&out)
}

/// A manuscript or object: "British Library, London, Add. 43725".
fn format_ms(ms: &Node) -> String {
    let ident = match ms.find_all("msIdentifier").first() {
        Some(i) => *i,
        None => return String::new(),
    };
    let mut parts: Vec<String> = Vec::new();
    let pick = |name: &str| -> String { ident.find_all(name).first().map(|n| n.text()).unwrap_or_default() };
    let junk = |s: &str| s.is_empty() || matches!(s.to_lowercase().as_str(), "unbekannt" | "unknown" | "unbekannt." | "?");
    let repo = pick("repository");
    let settlement = pick("settlement");
    let country = pick("country");
    if !junk(&repo) {
        parts.push(repo.clone());
    }
    // "Museo Civico di Catania, Catania": the place is already in the name
    if !junk(&settlement) && !repo.to_lowercase().contains(&settlement.to_lowercase()) {
        parts.push(settlement.clone());
    }
    if settlement.is_empty() && !junk(&country) {
        parts.push(country);
    }
    // inventory numbers and shelf marks (skip alternative identifiers inside altIdentifier)
    for idn in ident.children("idno") {
        let t = idn.text();
        if !junk(&t) {
            parts.push(t);
        }
    }
    clean(&parts.join(", "))
}

fn cap_n(mut v: Vec<String>, max: usize, where_: &str) -> Vec<String> {
    if v.len() > max {
        let extra = v.len() - max;
        v.truncate(max);
        v.push(format!("(+{} more {})", extra, where_));
    }
    v
}

fn cap(v: Vec<String>) -> Vec<String> {
    cap_n(v, MAX_ENTRIES, "in the file header")
}

// ---------------------------------------------------------------------------------------------
// TEI <sourceDesc> (Perseus, First1KGreek, Patrologia Latina and your own TEI files)
// ---------------------------------------------------------------------------------------------

pub fn source_info_tei(xml: &[u8], series_hint: &str) -> SourceInfo {
    // the header comes first: stop reading when the text itself begins
    let nodes = capture(xml, |n| n.name == "sourceDesc", |n| n == "text" || n == "body", 1);
    let Some(sd) = nodes.first() else { return SourceInfo::default() };
    let mut entries: Vec<String> = Vec::new();
    let mut links: Vec<String> = Vec::new();
    for k in sd.elements() {
        match k.name.as_str() {
            "biblStruct" | "bibl" => {
                push_unique(&mut entries, format_bibl(k, series_hint));
                links_in(k, &mut links);
            }
            "listBibl" => {
                for c in k.elements().filter(|c| c.name == "biblStruct" || c.name == "bibl") {
                    push_unique(&mut entries, format_bibl(c, series_hint));
                    links_in(c, &mut links);
                }
            }
            "msDesc" => {
                let m = format_ms(k);
                if !m.is_empty() {
                    push_unique(&mut entries, format!("Manuscript: {}", m));
                }
            }
            "p" | "ab" => {
                let t = k.text();
                if !t.is_empty() {
                    push_unique(&mut entries, t);
                }
            }
            _ => {}
        }
    }
    links.truncate(MAX_ENTRIES);
    SourceInfo { citation: cap(entries).join(SEP), links: links.join(SEP) }
}

// ---------------------------------------------------------------------------------------------
// papyri.info
// ---------------------------------------------------------------------------------------------

#[derive(Default, Debug, Clone, PartialEq)]
pub struct PapyrusInfo {
    /// first citation in the `<head>` of a DDbDP / DCLP file: "P.Prag. 1 109 Vo (1988)"
    pub source: SourceInfo,
    /// the other citations listed there
    pub others: Vec<String>,
}

fn ref_title(r: &Node) -> String {
    let title = r.first("title").map(|t| t.text()).unwrap_or_else(|| r.text());
    let date = r.first("date").map(|d| d.text()).unwrap_or_default();
    match (title.is_empty(), date.is_empty()) {
        (true, _) => String::new(),
        (false, true) => title,
        // "CdÉ 95 (2020), p. 298 no. 1" already carries the year
        (false, false) if title.contains(&date) => title,
        (false, false) => format!("{} ({})", title, date),
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// DDbDP and DCLP files: the citations are in the first `<head>` of the body, before the edition.
pub fn papyrus_info(xml: &[u8]) -> PapyrusInfo {
    // start at <body>: the TEI header must not be mistaken for the citation line
    let body = find(xml, b"<body").map(|i| &xml[i..]).unwrap_or(xml);
    let heads = capture(body, |n| n.name == "head", |_| false, 1);
    let mut out = PapyrusInfo::default();
    let Some(h) = heads.first() else { return out };
    let mut refs: Vec<(String, Option<String>)> = Vec::new();
    for r in h.children("ref") {
        let t = ref_title(r);
        if !t.is_empty() {
            refs.push((t, r.attr("target").filter(|u| u.starts_with("http")).map(str::to_string)));
        }
    }
    if let Some(((t, url), rest)) = refs.split_first() {
        out.source = SourceInfo { citation: t.clone(), links: url.clone().unwrap_or_default() };
        out.others = rest.iter().map(|(t, _)| t.clone()).collect();
    }
    out
}

/// One `bibl` of an HGV record: "P.Cair. Zen. 4 59601", "SB I 5486".
fn hgv_bibl(b: &Node) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(t) = b.first("title") {
        parts.push(t.text());
    }
    for s in b.children("biblScope") {
        let t = s.text();
        if !t.is_empty() {
            parts.push(t);
        }
    }
    if parts.is_empty() {
        parts.push(b.text());
    }
    clean(&parts.join(" "))
}

/// HGV metadata files: other publications of the text (`otherPublications`).
pub fn hgv_other_publications(xml: &[u8]) -> Vec<String> {
    let divs = capture(xml, |n| n.name == "div" && n.attr("type") == Some("bibliography") && n.attr("subtype") == Some("otherPublications"), |_| false, 1);
    let mut out = Vec::new();
    if let Some(d) = divs.first() {
        for b in d.find_all("bibl") {
            push_unique(&mut out, hgv_bibl(b));
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// I.Sicily
// ---------------------------------------------------------------------------------------------

/// Returns (object description, editions of the inscription listed in the file).
pub fn isicily_info(xml: &[u8]) -> (String, Vec<String>) {
    let nodes = capture(
        xml,
        |n| n.name == "sourceDesc" || (n.name == "div" && n.attr("type") == Some("bibliography")),
        |_| false,
        4,
    );
    let mut object = String::new();
    let mut editions = Vec::new();
    for n in &nodes {
        if n.name == "sourceDesc" {
            if let Some(ms) = n.find_all("msDesc").first() {
                object = format_ms(ms);
            }
        } else {
            for lb in n.find_all("listBibl") {
                if lb.attr("type") != Some("edition") {
                    continue;
                }
                for b in lb.children("bibl") {
                    push_unique(&mut editions, isicily_bibl(b));
                }
            }
        }
    }
    (object, cap_n(editions, MAX_ISICILY, "in the I.Sicily record"))
}

/// `<bibl type="corpus" n="CIL"><author>Mommsen</author><date>1883</date><citedRange>7190</citedRange>` ->
/// "CIL 7190 (Mommsen 1883)"; a plain entry becomes "Castelli 1784, cl. 14 no. 147".
fn isicily_bibl(b: &Node) -> String {
    let author = b.first("author").map(|a| a.text()).unwrap_or_default();
    let date = b.first("date").map(|a| a.text()).unwrap_or_default();
    let range = b.first("citedRange").map(|a| a.text()).unwrap_or_default();
    let who = clean(&format!("{} {}", author, date));
    match b.attr("n").map(str::trim).filter(|n| !n.is_empty()) {
        Some(corpus) => {
            let mut s = corpus.to_string();
            if !range.is_empty() {
                s = format!("{} {}", s, range);
            }
            if !who.is_empty() {
                s = format!("{} ({})", s, who);
            }
            clean(&s)
        }
        None => {
            if who.is_empty() && range.is_empty() {
                return String::new();
            }
            if range.is_empty() {
                who
            } else if who.is_empty() {
                range
            } else {
                format!("{}, {}", who, range)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perseus_biblstruct_with_two_scans() {
        let xml = r#"<TEI><teiHeader><fileDesc><sourceDesc>
        <biblStruct><monogr><author>Homer</author><title xml:lang="lat">Homeri Opera</title>
        <editor>David B. Monro</editor><editor>Thomas W. Allen</editor><edition xml:lang="lat">Editio Tertia</edition>
        <imprint><pubPlace>Oxford</pubPlace><publisher>Clarendon Press</publisher><date>1908-1920</date></imprint>
        <biblScope unit="volume">1-2</biblScope></monogr>
        <series><title>Scriptorum classicorum bibliotheca Oxoniensis</title></series>
        <ref target="https://archive.org/details/homerioperarecog01homeuoft">Internet
          Archive</ref><ref target="https://archive.org/details/homerioperarecog02homeuoft">Internet Archive</ref>
        </biblStruct></sourceDesc></fileDesc></teiHeader><text><body/></text></TEI>"#;
        let s = source_info_tei(xml.as_bytes(), "");
        assert_eq!(
            s.citation,
            "Homer, Homeri Opera, ed. David B. Monro and Thomas W. Allen, Editio Tertia, Oxford: Clarendon Press, 1908-1920, vol. 1-2 (Scriptorum classicorum bibliotheca Oxoniensis)"
        );
        assert_eq!(s.links, "https://archive.org/details/homerioperarecog01homeuoft\nhttps://archive.org/details/homerioperarecog02homeuoft");
    }

    #[test]
    fn loeb_two_places_translator_and_list() {
        let xml = r#"<TEI><teiHeader><sourceDesc><listBibl><biblStruct><monogr><author>Plutarch</author><title>Plutarch's Lives</title>
        <editor role="translator">Bernadotte Perrin</editor>
        <imprint><pubPlace>Cambridge, MA</pubPlace><publisher>Harvard University Press</publisher><pubPlace>London</pubPlace><publisher>William Heinemann Ltd.</publisher><date>1914</date></imprint>
        <biblScope unit="volume">1</biblScope></monogr><series><title>Loeb Classical Library</title></series></biblStruct></listBibl></sourceDesc></teiHeader><text/></TEI>"#;
        let s = source_info_tei(xml.as_bytes(), "");
        assert_eq!(
            s.citation,
            "Plutarch, Plutarch's Lives, trans. Bernadotte Perrin, Cambridge, MA: Harvard University Press; London: William Heinemann Ltd., 1914, vol. 1 (Loeb Classical Library)"
        );
    }

    #[test]
    fn language_variants_same_author_and_title_and_unpaired_imprint() {
        let xml = r#"<TEI><teiHeader><sourceDesc><listBibl><biblStruct><monogr>
        <editor><persName><name xml:lang="lat">Richardus Foerster</name><addName xml:lang="deu">Richard Foerster</addName></persName></editor>
        <author ref="urn:cts:greekLit:tlg2200">Libanius</author><title xml:lang="lat">Declamationes XIII-XXXX</title>
        <imprint><publisher>B.G. Teubner</publisher><pubPlace>Leipzig</pubPlace><date>1911</date></imprint><biblScope unit="volume">6</biblScope></monogr></biblStruct>
        <biblStruct><monogr><author>Isocrates</author><title>Isocrates</title><editor>Larue Van Hook</editor>
        <imprint><pubPlace>London</pubPlace><pubPlace>New York</pubPlace><publisher>G. P. Putnam's Sons</publisher><publisher>William Heinemann</publisher><date>1932</date></imprint></monogr></biblStruct>
        </listBibl></sourceDesc></teiHeader><text/></TEI>"#;
        let c = source_info_tei(xml.as_bytes(), "").citation;
        let l: Vec<&str> = c.split('\n').collect();
        assert_eq!(l[0], "Libanius, Declamationes XIII-XXXX, ed. Richardus Foerster, Leipzig: B.G. Teubner, 1911, vol. 6");
        assert_eq!(l[1], "Isocrates, ed. Larue Van Hook, London / New York: G. P. Putnam's Sons / William Heinemann, 1932");
    }

    #[test]
    fn migne_volume_record_with_several_works_and_empty_record() {
        // the first monogr is Valentinus, but the file may be any work in the volume: no author, no title
        let xml = r#"<TEI><teiHeader><sourceDesc><listBibl><biblStruct>
        <monogr><editor><persName><name>Jacques Paul Migne</name></persName></editor><author>Augustinus</author><title>De Gestis Pelagi</title><title>Contra Julianum</title>
        <imprint><publisher>Garnier</publisher><pubPlace>Paris</pubPlace><date>1865</date></imprint><biblScope unit="volume">44</biblScope></monogr>
        <monogr><author>Valentinus</author><title>Epistola</title><imprint><publisher>Garnier</publisher><pubPlace>Paris</pubPlace><date>1865</date></imprint><biblScope unit="volume">44</biblScope></monogr>
        <ref target="https://archive.org/details/patrologiaecurs04goog">IA</ref></biblStruct></listBibl></sourceDesc></teiHeader><text/></TEI>"#;
        let s = source_info_tei(xml.as_bytes(), "Patrologia Latina");
        assert_eq!(s.citation, "Patrologia Latina, ed. Jacques Paul Migne, Paris: Garnier, 1865, vol. 44");
        // blank placeholders, as in a few Patrologia files: nothing to report
        let empty = r#"<TEI><teiHeader><sourceDesc><listBibl><biblStruct><monogr><title/><imprint><publisher/><pubPlace/><date/></imprint></monogr></biblStruct></listBibl></sourceDesc></teiHeader><text/></TEI>"#;
        assert_eq!(source_info_tei(empty.as_bytes(), "Patrologia Latina").citation, "");
    }

    #[test]
    fn migne_volume_with_many_titles() {
        let xml = r#"<TEI><teiHeader><sourceDesc><listBibl><biblStruct><monogr>
        <editor><persName><name>Jacques Paul Migne</name></persName></editor><author>Hilarius</author>
        <title>Vita Operaque</title><title>Tractatus Super Psalmos</title><title>In Evangelium Matthaei Commentarius</title>
        <imprint><publisher>Garnier</publisher><pubPlace>Paris</pubPlace><date>1844</date></imprint><biblScope unit="volume">9</biblScope></monogr>
        <ref target="https://archive.org/details/patrologiaecurs15saingoog">Internet Archive</ref></biblStruct></listBibl></sourceDesc></teiHeader><text/></TEI>"#;
        let s = source_info_tei(xml.as_bytes(), "Patrologia Latina");
        assert_eq!(s.citation, "Hilarius, Patrologia Latina, ed. Jacques Paul Migne, Paris: Garnier, 1844, vol. 9");
        assert_eq!(s.links, "https://archive.org/details/patrologiaecurs15saingoog");
    }

    #[test]
    fn flat_bibl_paragraph_and_manuscript_and_empty() {
        let bibl = r#"<TEI><teiHeader><sourceDesc><bibl><title>Sulpicia: Text, translation, and commentary</title><author>Anne Mahoney</author><date>2000</date><publisher>Text created electronically</publisher></bibl></sourceDesc></teiHeader><text/></TEI>"#;
        assert_eq!(source_info_tei(bibl.as_bytes(), "").citation, "Anne Mahoney, Sulpicia: Text, translation, and commentary, Text created electronically, 2000");
        let p = r#"<TEI><teiHeader><sourceDesc><p>Edited directly from photography of the manuscript</p></sourceDesc></teiHeader><text/></TEI>"#;
        assert_eq!(source_info_tei(p.as_bytes(), "").citation, "Edited directly from photography of the manuscript");
        let ms = r#"<TEI><teiHeader><sourceDesc><msDesc><msIdentifier><country>United Kingdom</country><settlement>London</settlement><repository>British Library</repository><idno>Add. 43725</idno></msIdentifier></msDesc></sourceDesc></teiHeader><text/></TEI>"#;
        assert_eq!(source_info_tei(ms.as_bytes(), "").citation, "Manuscript: British Library, London, Add. 43725");
        let empty = r#"<TEI><teiHeader><sourceDesc><p/></sourceDesc></teiHeader><text/></TEI>"#;
        assert_eq!(source_info_tei(empty.as_bytes(), ""), SourceInfo::default());
        assert_eq!(source_info_tei(b"<TEI><text/></TEI>", ""), SourceInfo::default());
        // list of people and bibliographic respStmt next to the book are not citations
        let extra = r#"<TEI><teiHeader><sourceDesc><biblStruct><monogr><author>S</author><title>T</title></monogr></biblStruct><bibl><respStmt><orgName>Tufts</orgName><resp>Digitization</resp></respStmt></bibl><listPerson><person><persName>Hercules</persName></person></listPerson></sourceDesc></teiHeader><text/></TEI>"#;
        assert_eq!(source_info_tei(extra.as_bytes(), "").citation, "S, T");
    }

    #[test]
    fn many_volumes_are_capped() {
        let one = "<biblStruct><monogr><author>Livy</author><title>Ab urbe condita</title><biblScope unit=\"volume\">N</biblScope></monogr></biblStruct>";
        let body: String = (1..=8).map(|i| one.replace('N', &i.to_string())).collect();
        let xml = format!("<TEI><teiHeader><sourceDesc><listBibl>{}</listBibl></sourceDesc></teiHeader><text/></TEI>", body);
        let s = source_info_tei(xml.as_bytes(), "");
        let lines: Vec<&str> = s.citation.split('\n').collect();
        assert_eq!(lines.len(), MAX_ENTRIES + 1);
        assert_eq!(lines[0], "Livy, Ab urbe condita, vol. 1");
        assert_eq!(lines[MAX_ENTRIES], "(+3 more in the file header)");
    }

    #[test]
    fn papyrus_head_and_hgv_other_publications() {
        let ddb = r#"<TEI><teiHeader><sourceDesc><p/></sourceDesc></teiHeader><text><body><head><ref n="12237" target="https://papyri.info/editions/p.prag/1/109v"><title>P.Prag. 1 109 Vo</title><date>1988</date></ref>; <ref n="2"><title>Other, Studies p. 5</title><date>2001</date></ref>; <ref n="3"><title>CdÉ 95 (2020), p. 298</title><date>2020</date></ref></head><div type="edition"><ab>x</ab></div></body></text></TEI>"#;
        let p = papyrus_info(ddb.as_bytes());
        assert_eq!(p.source.citation, "P.Prag. 1 109 Vo (1988)");
        assert_eq!(p.source.links, "https://papyri.info/editions/p.prag/1/109v");
        assert_eq!(p.others, vec!["Other, Studies p. 5 (2001)".to_string(), "CdÉ 95 (2020), p. 298".to_string()]);
        assert_eq!(papyrus_info(b"<TEI><text><body><head/><div type=\"edition\"/></body></text></TEI>"), PapyrusInfo::default());
        let hgv = r#"<TEI><text><body><div type="bibliography" subtype="principalEdition"><listBibl><bibl><title>P.Eleph.</title><biblScope type="numbers">28</biblScope></bibl></listBibl></div>
        <div type="bibliography" subtype="otherPublications"><head>Andere Publikation</head><listBibl><bibl type="publication" subtype="other">SB I 5486</bibl><bibl><title>C.Étiq. Mom.</title><biblScope>1747</biblScope></bibl></listBibl></div></body></text></TEI>"#;
        assert_eq!(hgv_other_publications(hgv.as_bytes()), vec!["SB I 5486".to_string(), "C.Étiq. Mom. 1747".to_string()]);
    }

    #[test]
    fn isicily_object_and_editions() {
        let xml = r#"<TEI><teiHeader><sourceDesc><msDesc><msIdentifier><country>Italy</country><region>Sicily</region><settlement>Palermo</settlement>
        <repository role="museum">Museo Archeologico Regionale Antonino Salinas</repository><idno type="inventory">3501</idno>
        <altIdentifier><settlement/><repository/><idno type="old"/></altIdentifier></msIdentifier></msDesc></sourceDesc></teiHeader>
        <text><body><div type="edition"><ab>x</ab></div><div type="bibliography"><listBibl type="edition">
        <bibl><author>Castelli</author><date>1784</date><citedRange>cl. 14 no. 147</citedRange></bibl>
        <bibl type="corpus" n="CIL"><author>Mommsen</author><date>1883</date><citedRange><ref target="http://x">7190</ref></citedRange></bibl>
        <bibl/></listBibl><listBibl type="discussion"><bibl><author>Someone</author><date>2000</date></bibl></listBibl></div></body></text></TEI>"#;
        let (obj, eds) = isicily_info(xml.as_bytes());
        assert_eq!(obj, "Museo Archeologico Regionale Antonino Salinas, Palermo, 3501");
        let same = r#"<TEI><teiHeader><sourceDesc><msDesc><msIdentifier><settlement>Catania</settlement><repository>Museo Civico di Catania</repository><idno>345</idno></msIdentifier></msDesc></sourceDesc></teiHeader><text/></TEI>"#;
        assert_eq!(isicily_info(same.as_bytes()).0, "Museo Civico di Catania, 345");
        assert_eq!(eds, vec!["Castelli 1784, cl. 14 no. 147".to_string(), "CIL 7190 (Mommsen 1883)".to_string()]);
    }
}
