//! Hebrew and Aramaic: the Dead Sea Scrolls, from the CACCHT / ETCBC dataset (Text-Fabric files).
//!
//! The dataset (<https://github.com/ETCBC/dss>) is Martin G. Abegg's transcription of the biblical and
//! non-biblical scrolls, converted by Jarod Jacobs, Martijn Naaijer and Dirk Roorda. It is licensed
//! CC BY-NC 4.0, so nothing of it is bundled with the program: the 20 small Text-Fabric files are downloaded
//! (about 53 MB) when the person installs the collection in the Store, read here, turned into passages
//! (one per manuscript line) and indexed like any other collection. The reader below is a port of the one in the
//! earlier "Dead Sea Scrolls Hebrew search" program.
//!
//! * One document per scroll, one passage per line, cited as `fragment-or-column:line`, with the biblical
//!   verse added in brackets for biblical manuscripts (`3:7 (Is 61:1)`).
//! * Words the dataset writes as prefix + stem (ו ה ב כ ל מ ש) are joined, as the dataset's own spacing says.
//! * Letters that a modern editor supplied are written in square brackets, `ו[יאמר]`, the whole word as
//!   `[יאמר]`; the search can leave such words out (see `search.rs`, `recon_state`).
//! * The dataset's lexeme for each word goes into a small lexeme database for the "all forms of the word" search.

use crate::corpus::{Corpus, Doc, DocInput};
use crate::lemmas::{LemmaBuilder, LemmaDb};
use crate::norm::is_hebrew_char;
use crate::sources::{download, finish_corpus, Progress, SourceDef};
use crate::tei::{RawPass, L_ARC, L_GRC, L_HEB};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

/// The dataset commit and version the program reads (the same the earlier DSS program was built from).
pub const DSS_REF: &str = "ac91a978d630f426e327f88eb0eeb85d6e67210a";
pub const DSS_VERSION: &str = "2.0.1";
const RAW_URL: &str = "https://raw.githubusercontent.com/ETCBC/dss/{ref}/tf/{version}/{name}.tf";
const CORE_FILES: [&str; 2] = ["otype", "oslots"];
const FEATURES: [&str; 18] = [
    "scroll", "fragment", "line", "biblical", "book", "chapter", "verse", "glyph", "full", "glex", "sp", "lang", "after", "type", "rec", "unc",
    "cor", "rem",
];

/// The book codes the dataset uses for biblical passages it could place. Other values of its `book` feature
/// (for example "11Q1") are manuscripts it could not place in a book.
const BOOKS: [&str; 39] = [
    "Gen", "Ex", "Lev", "Num", "Deut", "Josh", "Judg", "1Sam", "2Sam", "1Kgs", "2Kgs", "Is", "Jer", "Ezek", "Hos", "Joel", "Amos", "Obad", "Jonah",
    "Mic", "Nah", "Hab", "Zeph", "Hag", "Zech", "Mal", "Ps", "Job", "Prov", "Ruth", "Song", "Eccl", "Lam", "Esth", "Dan", "Ezra", "Neh", "1Chr",
    "2Chr",
];

/// `Is 61:1` for a placed biblical passage, else None.
fn bible_reference(book: Option<&str>, chapter: Option<&str>, verse: Option<&str>) -> Option<String> {
    let book = book.filter(|b| BOOKS.contains(b))?;
    let digits = |s: Option<&str>| s.filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())).map(str::to_string);
    Some(format!("{} {}:{}", book, digits(chapter)?, digits(verse)?))
}

const SCROLL_NAMES: &str = include_str!("../data/dss-scroll-names.json");

// ---------------------------------------------------------------------------------------------
// Text-Fabric reader (the part of the format this needs)
// ---------------------------------------------------------------------------------------------

fn open(path: &Path) -> Result<BufReader<File>, String> {
    File::open(path).map(BufReader::new).map_err(|e| format!("Could not open {}: {e}", path.display()))
}

/// `\\`, `\t` and `\n` in a value stand for a backslash, a tab and a newline.
fn unescape(value: &str) -> String {
    if !value.contains('\\') {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// `1-5,7,9-12` as ranges.
fn parse_ranges(spec: &str, path: &Path) -> Result<Vec<(u32, u32)>, String> {
    let bad = || format!("{}: cannot read the node or slot list '{spec}'", path.display());
    let mut out = Vec::new();
    for part in spec.split(',').filter(|p| !p.is_empty()) {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (a.parse::<u32>().map_err(|_| bad())?, b.parse::<u32>().map_err(|_| bad())?),
            None => {
                let n = part.parse::<u32>().map_err(|_| bad())?;
                (n, n)
            }
        };
        out.push((a, b));
    }
    Ok(out)
}

/// Sort ranges and join those that touch.
fn merge(mut ranges: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    ranges.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
    for (a, b) in ranges {
        match out.last_mut() {
            Some(last) if a <= last.1.saturating_add(1) => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// Go through the rows of a `.tf` file: a header (lines starting with `@`), a blank line, then one row per node,
/// `node<TAB>value`, where the node may be a range or a list, or just `value` for the node after the previous one.
fn for_each_row(path: &Path, mut f: impl FnMut(&[(u32, u32)], &str) -> Result<(), String>) -> Result<(), String> {
    let mut reader = open(path)?;
    let mut line = String::new();
    let mut in_header = true;
    let mut previous: u32 = 0;
    loop {
        line.clear();
        let read = reader.read_line(&mut line).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        if read == 0 {
            break;
        }
        let text = line.strip_suffix('\n').unwrap_or(&line);
        let text = text.strip_suffix('\r').unwrap_or(text);
        if in_header {
            if text.is_empty() {
                in_header = false;
            }
            continue;
        }
        let (ranges, value) = match text.split_once('\t') {
            Some((spec, value)) => (parse_ranges(spec, path)?, value),
            None => (vec![(previous + 1, previous + 1)], text),
        };
        if let Some(last) = ranges.last() {
            previous = last.1;
        }
        f(&ranges, value)?;
    }
    Ok(())
}

/// The nodes of each type, as `(first node, last node, type)`.
fn read_otype(path: &Path) -> Result<Vec<(u32, u32, String)>, String> {
    let mut out = Vec::new();
    for_each_row(path, |ranges, value| {
        for &(a, b) in ranges {
            out.push((a, b, unescape(value)));
        }
        Ok(())
    })?;
    Ok(out)
}

/// The values of one feature for the nodes in a range, kept compactly (each distinct value once).
struct Feature {
    first: u32,
    /// 0 for no value, else index into `values` plus one
    ids: Vec<u32>,
    values: Vec<String>,
}

impl Feature {
    /// The value of a node, or None if it has none (an empty value counts as none).
    fn get(&self, node: u32) -> Option<&str> {
        let i = node.checked_sub(self.first)? as usize;
        match self.ids.get(i).copied().unwrap_or(0) {
            0 => None,
            id => Some(self.values[id as usize - 1].as_str()).filter(|v| !v.is_empty()),
        }
    }

    /// Does the node have a value at all (an empty one counts)?
    fn has(&self, node: u32) -> bool {
        node.checked_sub(self.first).and_then(|i| self.ids.get(i as usize)).is_some_and(|&id| id != 0)
    }
}

/// Read one feature, keeping only the nodes from `first` to `last`.
fn read_feature(path: &Path, first: u32, last: u32) -> Result<Feature, String> {
    let mut ids = vec![0u32; (last - first + 1) as usize];
    let mut values: Vec<String> = Vec::new();
    let mut known: HashMap<String, u32> = HashMap::new();
    for_each_row(path, |ranges, raw| {
        if ranges.iter().all(|&(a, b)| b < first || a > last) {
            return Ok(());
        }
        let value = unescape(raw);
        let id = *known.entry(value.clone()).or_insert_with(|| {
            values.push(value);
            values.len() as u32
        });
        for &(a, b) in ranges {
            for node in a.max(first)..=b.min(last) {
                ids[(node - first) as usize] = id;
            }
        }
        Ok(())
    })?;
    Ok(Feature { first, ids, values })
}

/// The slots of some nodes, as sorted, joined ranges.
struct Slots {
    first: u32,
    /// (offset into `ranges`, number of ranges) per node
    spans: Vec<(u32, u32)>,
    ranges: Vec<(u32, u32)>,
}

impl Slots {
    fn get(&self, node: u32) -> &[(u32, u32)] {
        match node.checked_sub(self.first).and_then(|i| self.spans.get(i as usize)) {
            Some(&(offset, len)) => &self.ranges[offset as usize..(offset + len) as usize],
            None => &[],
        }
    }
}

/// Read the `oslots` edges for the nodes from `first` to `last` for which `wanted` is true.
fn read_oslots(path: &Path, first: u32, last: u32, wanted: impl Fn(u32) -> bool) -> Result<Slots, String> {
    let mut spans = vec![(0u32, 0u32); (last - first + 1) as usize];
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for_each_row(path, |nodes, value| {
        if nodes.iter().all(|&(a, b)| b < first || a > last) {
            return Ok(());
        }
        let slots = merge(parse_ranges(value, path)?);
        for &(a, b) in nodes {
            for node in a.max(first)..=b.min(last) {
                if wanted(node) {
                    spans[(node - first) as usize] = (ranges.len() as u32, slots.len() as u32);
                    ranges.extend_from_slice(&slots);
                }
            }
        }
        Ok(())
    })?;
    Ok(Slots { first, spans, ranges })
}

// ---------------------------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------------------------

/// The Hebrew consonants of a text (points and marks dropped; presentation forms decomposed first).
fn hebrew_letters(text: &str) -> String {
    text.nfd().filter(|&c| is_hebrew_char(c)).collect()
}

/// The text of one token as shown: its Hebrew letters; a gap for a missing sign; anything else (the verse-end
/// sign, a few Greek words) as written.
fn display_text(glyph: Option<&str>, full: Option<&str>, lang: Option<&str>) -> String {
    let raw = glyph.filter(|s| !s.is_empty()).or(full.filter(|s| !s.is_empty())).unwrap_or("");
    if lang == Some("g") {
        return raw.trim().to_string();
    }
    let letters = hebrew_letters(raw);
    if !letters.is_empty() {
        return letters;
    }
    if raw.contains('\u{03b5}') || raw.trim().is_empty() {
        // ε marks a missing sign
        return "\u{2026}".to_string();
    }
    raw.trim().to_string()
}

#[derive(Clone, Debug, Default)]
struct Token {
    text: String,
    /// per character of `text`: supplied by a modern editor
    rec: Vec<bool>,
    lemma: Option<String>,
    sp: Option<String>,
    lang: Option<String>,
    /// a space follows this token (it ends its word)
    after: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    /// the text as written into the passage: letters, with `[` `]` around supplied letters
    pub marked: String,
    /// the letters only
    pub plain: String,
    pub lemma: Option<String>,
    /// 'h', 'a' or 'g'
    pub lang: char,
    /// a word proper (it has letters), not a gap or the verse-end sign
    pub is_word: bool,
}

/// Write letters with square brackets round each run of supplied ones.
fn bracket(chars: &[(char, bool)]) -> String {
    let mut out = String::new();
    let mut open = false;
    for &(c, rec) in chars {
        if rec && !open {
            out.push('[');
            open = true;
        } else if !rec && open {
            out.push(']');
            open = false;
        }
        out.push(c);
    }
    if open {
        out.push(']');
    }
    out
}

/// Combine tokens written together (a prefix and its stem) into one orthographic word.
fn merge_tokens(parts: &[Token]) -> Word {
    let mut chars: Vec<(char, bool)> = Vec::new();
    for p in parts {
        for (i, c) in p.text.chars().enumerate() {
            chars.push((c, p.rec.get(i).copied().unwrap_or(false)));
        }
    }
    let plain: String = parts.iter().map(|p| p.text.as_str()).collect::<String>().replace('\u{2026}', "");
    let stem = parts.iter().find(|p| p.sp.as_deref() != Some("ptcl") && p.lemma.as_ref().is_some_and(|l| !l.is_empty()));
    let lang_source = stem.unwrap_or(&parts[0]);
    let lang = match lang_source.lang.as_deref() {
        Some("a") => 'a',
        Some("g") => 'g',
        _ => 'h',
    };
    let is_word = plain.chars().any(|c| c.is_alphabetic());
    Word { marked: bracket(&chars), plain, lemma: stem.and_then(|s| s.lemma.clone()), lang, is_word }
}

/// Group the tokens of one line into words. The dataset writes prefixes as separate tokens with no space after
/// them; a token with a space after it ends the word.
fn group_tokens(tokens: &[Token]) -> Vec<Word> {
    let mut words = Vec::new();
    let mut start = 0;
    for (i, token) in tokens.iter().enumerate() {
        if token.after {
            words.push(merge_tokens(&tokens[start..=i]));
            start = i + 1;
        }
    }
    if start < tokens.len() {
        words.push(merge_tokens(&tokens[start..]));
    }
    words
}

// ---------------------------------------------------------------------------------------------
// Structure: scroll > fragment > line > word
// ---------------------------------------------------------------------------------------------

struct Level {
    nodes: Vec<u32>,
    first: Vec<u32>,
}

impl Level {
    fn new(range: (u32, u32), slots: &Slots) -> Level {
        let mut nodes: Vec<u32> = (range.0..=range.1).filter(|&n| !slots.get(n).is_empty()).collect();
        // canonical order: by first slot, and a larger node before a smaller one that starts together
        nodes.sort_by_key(|&n| {
            let r = slots.get(n);
            (r[0].0, std::cmp::Reverse(r[r.len() - 1].1), n)
        });
        let first = nodes.iter().map(|&n| slots.get(n)[0].0).collect();
        Level { nodes, first }
    }
}

fn within(child: &[(u32, u32)], parent: &[(u32, u32)]) -> bool {
    child.iter().all(|&(a, b)| parent.iter().any(|&(c, d)| c <= a && b <= d))
}

/// For each node of `parents`, the nodes of `children` that lie inside it, in order.
fn nest(parents: &Level, children: &Level, slots: &Slots) -> HashMap<u32, Vec<u32>> {
    let mut out: HashMap<u32, Vec<u32>> = HashMap::new();
    for &child in &children.nodes {
        let cs = slots.get(child);
        let at = parents.first.partition_point(|&f| f <= cs[0].0);
        if at == 0 {
            continue;
        }
        let parent = parents.nodes[at - 1];
        if within(cs, slots.get(parent)) {
            out.entry(parent).or_default().push(child);
        }
    }
    out
}

fn type_range(types: &[(u32, u32, String)], name: &str) -> Result<(u32, u32), String> {
    types.iter().find(|(_, _, t)| t == name).map(|&(a, b, _)| (a, b)).ok_or_else(|| format!("The dataset has no nodes of type '{name}'."))
}

/// The place a manuscript comes from, by the prefix of its label (1QS and 4Q161 are Qumran caves, Mas is Masada ...).
/// Only used in the description of a text; the labels themselves are the dataset's.
pub fn site_of(label: &str) -> String {
    let l = label.to_ascii_lowercase();
    let digits: String = l.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() && l[digits.len()..].starts_with('q') {
        return format!("Qumran Cave {}", digits);
    }
    let site = if l == "cd" {
        "Cairo Genizah (Damascus Document)"
    } else if l.starts_with("pam") {
        "Qumran fragments known by photograph number (PAM)"
    } else if l.starts_with("khq") {
        "Khirbet Qumran"
    } else if l.starts_with("xq") {
        "Qumran (XQ)"
    } else if l.starts_with("mur") {
        "Wadi Murabba'at"
    } else if l.starts_with("mas") {
        "Masada"
    } else if l.starts_with("sdeir") {
        "Wadi Sdeir"
    } else if l.contains("hev") || l.contains("se") && l.starts_with(|c: char| c.is_ascii_digit()) {
        "Nahal Hever and Nahal Se'elim"
    } else {
        "Judean Desert (other)"
    };
    site.to_string()
}

pub struct Built {
    pub docs: Vec<DocInput>,
    pub lex: LemmaDb,
    pub words: usize,
    pub lines: usize,
    pub warnings: Vec<String>,
}

/// Build the documents and lexemes from a folder with the `.tf` files.
pub fn build(tf_dir: &Path, prog: &Progress) -> Result<Built, String> {
    prog.set("reading", 0, 0, "Reading the Dead Sea Scrolls data ...");
    let types = read_otype(&tf_dir.join("otype.tf"))?;
    let sign_r = type_range(&types, "sign")?;
    let (word_r, line_r, frag_r, scroll_r) =
        (type_range(&types, "word")?, type_range(&types, "line")?, type_range(&types, "fragment")?, type_range(&types, "scroll")?);
    let (low, high) = (frag_r.0.min(line_r.0).min(scroll_r.0).min(word_r.0), frag_r.1.max(line_r.1).max(scroll_r.1).max(word_r.1));
    let is_structure = |n: u32| {
        (word_r.0..=word_r.1).contains(&n) || (line_r.0..=line_r.1).contains(&n) || (frag_r.0..=frag_r.1).contains(&n) || (scroll_r.0..=scroll_r.1).contains(&n)
    };
    let node = |name: &str| read_feature(&tf_dir.join(format!("{name}.tf")), low, high);
    let sign = |name: &str| read_feature(&tf_dir.join(format!("{name}.tf")), sign_r.0, sign_r.1);
    let (f_scroll, f_fragment, f_line) = (node("scroll")?, node("fragment")?, node("line")?);
    let (f_biblical, f_book, f_chapter, f_verse) = (node("biblical")?, node("book")?, node("chapter")?, node("verse")?);
    let (f_full, f_glex, f_sp, f_lang, f_after) = (node("full")?, node("glex")?, node("sp")?, node("lang")?, node("after")?);
    // the text of a word and of a sign share one file: read both ranges at once
    let f_glyph = read_feature(&tf_dir.join("glyph.tf"), sign_r.0.min(low), high)?;
    let (f_type, rec) = (sign("type")?, sign("rec")?);
    let slots = read_oslots(&tf_dir.join("oslots.tf"), low, high, is_structure)?;
    // the signs of a word are numbered as slots; their own slots are themselves
    prog.set("reading", 0, 0, "Putting the words in order ...");

    let scrolls_level = Level::new(scroll_r, &slots);
    let fragments_level = Level::new(frag_r, &slots);
    let lines_level = Level::new(line_r, &slots);
    let words_level = Level::new(word_r, &slots);
    let fragments_of = nest(&scrolls_level, &fragments_level, &slots);
    let lines_of = nest(&fragments_level, &lines_level, &slots);
    let words_of = nest(&lines_level, &words_level, &slots);

    let mut mismatched = 0usize;
    let mut token = |w: u32| -> Token {
        let word_slots = slots.get(w);
        let all: Vec<u32> = word_slots.iter().flat_map(|&(a, b)| a..=b).collect();
        let letters: Vec<u32> = all.iter().copied().filter(|&s| f_type.get(s) == Some("cons")).collect();
        let text = display_text(f_glyph.get(w), f_full.get(w), f_lang.get(w));
        let n_rec = letters.iter().filter(|&&s| rec.has(s)).count();
        let chars: Vec<char> = text.chars().collect();
        let mut flags = vec![false; chars.len()];
        if text == "\u{2026}" {
            // a gap is always something an editor could not read
            flags = vec![true];
        } else if n_rec > 0 && chars.iter().all(|&c| is_hebrew_char(c)) {
            // letter by letter, when the signs spell exactly the word
            let spelled: Vec<(char, bool)> =
                letters.iter().flat_map(|&s| hebrew_letters(f_glyph.get(s).unwrap_or("")).chars().map(|c| (c, rec.has(s))).collect::<Vec<_>>()).collect();
            if spelled.len() == chars.len() && spelled.iter().zip(&chars).all(|((a, _), b)| a == b) {
                flags = spelled.iter().map(|&(_, r)| r).collect();
            } else {
                mismatched += 1;
                flags = vec![n_rec * 2 >= letters.len(); chars.len()];
            }
        }
        Token {
            text,
            rec: flags,
            lemma: f_glex.get(w).map(hebrew_letters),
            sp: f_sp.get(w).map(str::to_string),
            lang: f_lang.get(w).map(str::to_string),
            after: f_after.get(w).is_some(),
        }
    };

    let names: HashMap<String, String> = serde_json::from_str::<HashMap<String, String>>(SCROLL_NAMES)
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v))
        .collect();

    let mut docs: Vec<DocInput> = Vec::new();
    let mut lb = LemmaBuilder::default();
    let (mut n_words, mut n_lines) = (0usize, 0usize);
    let no_nodes: Vec<u32> = Vec::new();
    let total = (scroll_r.1 - scroll_r.0 + 1) as u64;
    for (si, sc) in (scroll_r.0..=scroll_r.1).enumerate() {
        if si % 50 == 0 {
            prog.set("reading", si as u64, total, &format!("Reading the scrolls: {} of {}", si, total));
        }
        let label = f_scroll.get(sc).unwrap_or("").to_string();
        let mut passages: Vec<RawPass> = Vec::new();
        let (mut bible_lines, mut heb, mut arc, mut grk) = (0usize, 0usize, 0usize, 0usize);
        for &frag in fragments_of.get(&sc).unwrap_or(&no_nodes) {
            let frag_label = f_fragment.get(frag).unwrap_or("").to_string();
            for &ln in lines_of.get(&frag).unwrap_or(&no_nodes) {
                let word_nodes = words_of.get(&ln).unwrap_or(&no_nodes);
                let tokens: Vec<Token> = word_nodes.iter().map(|&w| token(w)).collect();
                if tokens.is_empty() {
                    continue;
                }
                let words = group_tokens(&tokens);
                let (mut h, mut a, mut g) = (0usize, 0usize, 0usize);
                for w in &words {
                    if !w.is_word {
                        continue;
                    }
                    match w.lang {
                        'a' => a += 1,
                        'g' => g += 1,
                        _ => h += 1,
                    }
                    if let Some(l) = w.lemma.as_ref().filter(|l| !l.is_empty()) {
                        lb.add_pair(&w.plain, l);
                    }
                }
                n_words += h + a + g;
                let lang = if a > h && a >= g {
                    arc += 1;
                    L_ARC
                } else if g > h && g > a {
                    grk += 1;
                    L_GRC
                } else {
                    heb += 1;
                    L_HEB
                };
                let biblical = f_biblical.get(ln).is_some_and(|v| v.trim().parse::<i64>().map(|n| n != 0).unwrap_or(!v.is_empty()));
                let line_label = f_line.get(ln).unwrap_or("");
                let mut reference = if frag_label.is_empty() { line_label.to_string() } else { format!("{}:{}", frag_label, line_label) };
                if biblical {
                    bible_lines += 1;
                    let placed = word_nodes.iter().find_map(|&w| bible_reference(f_book.get(w), f_chapter.get(w), f_verse.get(w)));
                    if let Some(v) = placed {
                        reference = format!("{} ({})", reference, v);
                    }
                }
                let text = words.iter().map(|w| w.marked.as_str()).collect::<Vec<_>>().join(" ");
                passages.push(RawPass { r: reference, text, lang });
                n_lines += 1;
            }
        }
        if passages.is_empty() {
            continue;
        }
        let bible = bible_lines * 2 >= passages.len();
        let title = match names.get(&label.to_ascii_lowercase()) {
            Some(n) => format!("{} — {}", label, n),
            None => label.clone(),
        };
        let urn = format!("ext:dss:{}", label.replace(' ', "_"));
        let meta = Doc {
            urn: urn.clone(),
            work_urn: urn.clone(),
            group_urn: urn,
            author: if bible { "Dead Sea Scrolls (Bible manuscripts)".into() } else { "Dead Sea Scrolls (non-biblical)".into() },
            author_orig: site_of(&label),
            title,
            edition: format!("Transcription by Martin G. Abegg, Jr., in the CACCHT / ETCBC dataset {}", DSS_VERSION),
            lang: if arc > heb && arc >= grk { "arc".into() } else { "heb".into() },
            license: "CC BY-NC 4.0".into(),
            source: crate::sources::DSS_ID.into(),
            source_desc: format!(
                "Martin G. Abegg, Jr., data files, as converted by Jarod Jacobs, Martijn Naaijer and Dirk Roorda (CACCHT project), ETCBC/dss {}; {}",
                DSS_VERSION,
                site_of(&label)
            ),
            source_link: "https://github.com/ETCBC/dss".into(),
            ..Default::default()
        };
        docs.push(DocInput { meta, passages });
    }
    let mut warnings = Vec::new();
    if mismatched > 0 {
        warnings.push(format!("{} words had supplied letters whose positions could not be worked out; they are marked as a whole.", mismatched));
    }
    let lex = lb.finish(vec![format!("ETCBC/dss {} (lexemes of the Dead Sea Scrolls)", DSS_VERSION)]);
    Ok(Built { docs, lex, words: n_words, lines: n_lines, warnings })
}

// ---------------------------------------------------------------------------------------------
// Download and install
// ---------------------------------------------------------------------------------------------

fn download_all(dir: &Path, prog: &Progress) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let names: Vec<&str> = CORE_FILES.iter().chain(FEATURES.iter()).copied().collect();
    for (i, name) in names.iter().enumerate() {
        let path = dir.join(format!("{name}.tf"));
        if path.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            continue;
        }
        let url = RAW_URL.replace("{ref}", DSS_REF).replace("{version}", DSS_VERSION).replace("{name}", name);
        let label = format!("Dead Sea Scrolls, file {} of {} ({}.tf)", i + 1, names.len(), name);
        let mut last = String::new();
        let mut ok = false;
        for attempt in 0..3 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
            match download(&url, &path, prog, &label) {
                Ok(()) => {
                    ok = true;
                    break;
                }
                Err(e) => last = e,
            }
        }
        if !ok {
            return Err(last);
        }
    }
    Ok(())
}

/// Download (unless the folder in the environment variable `GLS_DSS_TF_DIR` already has the files), read and
/// index the collection. Returns it with its lexemes.
pub fn install(def: &SourceDef, data_dir: &Path, prog: &Progress) -> Result<(Corpus, LemmaDb), String> {
    let local = std::env::var("GLS_DSS_TF_DIR").ok().map(PathBuf::from).filter(|p| p.is_dir());
    let (dir, temporary) = match local {
        Some(p) => (p, false),
        None => {
            let d = data_dir.join("downloads").join("dss-tf");
            download_all(&d, prog)?;
            (d, true)
        }
    };
    let built = build(&dir, prog)?;
    for w in &built.warnings {
        prog.warn(w.clone());
    }
    prog.set("indexing", 0, 0, &format!("{} words in {} manuscript lines read; building the search index ...", built.words, built.lines));
    let corpus = finish_corpus(def.id, def.name, def.description, def.license, def.attribution, built.docs, prog)?;
    if temporary {
        let _ = std::fs::remove_dir_all(&dir);
    }
    Ok((corpus, built.lex))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp(name: &str, text: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("glsearch-dss-test-{}-{name}", std::process::id()));
        File::create(&path).unwrap().write_all(text.as_bytes()).unwrap();
        path
    }

    fn token(text: &str, rec: &[bool], lemma: Option<&str>, sp: &str, after: bool) -> Token {
        Token { text: text.into(), rec: rec.to_vec(), lemma: lemma.map(str::to_string), sp: Some(sp.into()), lang: Some("h".into()), after }
    }

    #[test]
    fn reads_explicit_and_implicit_nodes() {
        let path = temp("feature.tf", "@node\n@valueType=str\n\n5\ta\nb\n\n9\t \n12-13\tz\n");
        let f = read_feature(&path, 1, 20).unwrap();
        assert_eq!(f.get(5), Some("a"));
        assert_eq!(f.get(6), Some("b"));
        assert_eq!(f.get(7), None); // a blank line is an empty value
        assert!(f.has(7));
        assert_eq!(f.get(9), Some(" "));
        assert_eq!(f.get(8), None);
        assert_eq!(f.get(12), Some("z"));
        assert_eq!(f.get(13), Some("z"));
        assert_eq!(f.get(14), None);
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn reads_types_and_slots() {
        let t = temp("otype.tf", "@node\n\n1-4\tsign\n5-6\tword\n");
        assert_eq!(read_otype(&t).unwrap(), vec![(1, 4, "sign".to_string()), (5, 6, "word".to_string())]);
        let o = temp("oslots.tf", "@edge\n\n5\t1-2,4\n3\n");
        let s = read_oslots(&o, 5, 6, |_| true).unwrap();
        assert_eq!(s.get(5), &[(1, 2), (4, 4)]);
        assert_eq!(s.get(6), &[(3, 3)]);
        assert_eq!(s.get(7), &[] as &[(u32, u32)]);
        std::fs::remove_file(t).ok();
        std::fs::remove_file(o).ok();
    }

    #[test]
    fn display_text_covers_the_odd_tokens() {
        assert_eq!(display_text(Some("עֵין"), None, Some("h")), "עין");
        assert_eq!(display_text(None, Some("\u{03b5}"), Some("h")), "\u{2026}");
        assert_eq!(display_text(Some("  "), None, None), "\u{2026}");
        assert_eq!(display_text(Some("׃"), None, None), "׃");
        assert_eq!(display_text(Some(" abc "), None, Some("g")), "abc");
    }

    #[test]
    fn prefixes_are_joined_and_the_stem_gives_the_lexeme() {
        let tokens = vec![
            token("ו", &[false], Some("ו"), "ptcl", false),
            token("עתה", &[false; 3], Some("עתה"), "advb", true),
            token("כל", &[false; 2], Some("כל"), "subs", true),
        ];
        let words = group_tokens(&tokens);
        assert_eq!(words.iter().map(|w| w.marked.as_str()).collect::<Vec<_>>(), vec!["ועתה", "כל"]);
        assert_eq!(words[0].lemma.as_deref(), Some("עתה"));
    }

    #[test]
    fn supplied_letters_are_bracketed_by_runs() {
        // a whole word supplied, with an ordinary prefix in front
        let w = merge_tokens(&[token("ו", &[false], Some("ו"), "ptcl", false), token("יאמר", &[true; 4], Some("אמר"), "verb", true)]);
        assert_eq!(w.marked, "ו[יאמר]");
        assert_eq!(w.plain, "ויאמר");
        // prefix and stem both supplied: one pair of brackets, so the word stays one word
        let w = merge_tokens(&[token("ו", &[true], Some("ו"), "ptcl", false), token("יאמר", &[true; 4], Some("אמר"), "verb", true)]);
        assert_eq!(w.marked, "[ויאמר]");
        // some letters in the middle
        let w = merge_tokens(&[token("ישראל", &[false, false, true, true, false], Some("ישראל"), "nmpr", true)]);
        assert_eq!(w.marked, "יש[רא]ל");
        // a gap is bracketed and is not a word
        let g = merge_tokens(&[token("\u{2026}", &[true], None, "", true)]);
        assert_eq!(g.marked, "[\u{2026}]");
        assert!(!g.is_word);
    }

    #[test]
    fn bracketed_words_survive_the_tokenizer_and_the_search_folding() {
        use crate::norm::{normalize, tokenize};
        let text = "ו[יאמר] [אל] יש[רא]ל [\u{2026}] ׃";
        let words: Vec<String> = tokenize(text).iter().map(|t| normalize(&text[t.s as usize..t.e as usize])).collect();
        assert_eq!(words, vec!["ויאמר", "אל", "ישראל"]);
    }

    #[test]
    fn biblical_references_only_for_placed_passages() {
        assert_eq!(bible_reference(Some("Is"), Some("61"), Some("1")).as_deref(), Some("Is 61:1"));
        assert_eq!(bible_reference(Some("11Q1"), Some("fai"), Some("1")), None);
        assert_eq!(bible_reference(Some("Is"), Some("x"), Some("1")), None);
        assert_eq!(bible_reference(None, Some("1"), Some("1")), None);
    }

    #[test]
    fn places_of_origin() {
        assert_eq!(site_of("1QS"), "Qumran Cave 1");
        assert_eq!(site_of("11Q19"), "Qumran Cave 11");
        assert_eq!(site_of("4Q161"), "Qumran Cave 4");
        assert_eq!(site_of("Mas1a"), "Masada");
        assert_eq!(site_of("Mur88"), "Wadi Murabba'at");
        assert_eq!(site_of("CD"), "Cairo Genizah (Damascus Document)");
        assert_eq!(site_of("5/6hev1a"), "Nahal Hever and Nahal Se'elim");
        assert_eq!(site_of("34Se1"), "Nahal Hever and Nahal Se'elim");
    }
}
