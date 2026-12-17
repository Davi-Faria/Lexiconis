//! Morphology and short dictionary meanings for the reader's hover pop-up.
//!
//! Grammar comes from the same treebanks as the lemma data (and MorphGNT); meanings come from the
//! Perseus LSJ and Lewis & Short XML. Lookup is by word form only, not by context, so an ambiguous
//! form lists every analysis found, most frequent first.

use crate::norm::{beta_to_greek, fold_exact, normalize};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufReader, BufWriter};
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

const VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone)]
struct Analysis {
    /// accent-sensitive key of the written form
    exact: String,
    lemma: String,
    label: String,
    count: u32,
}

#[derive(Serialize, Deserialize, Default)]
pub struct MorphDb {
    version: u32,
    /// folded form -> analyses, most frequent first
    forms: HashMap<String, Vec<Analysis>>,
    /// accent-sensitive headword -> short meaning
    glosses: HashMap<String, String>,
    /// folded headword -> accent-sensitive headwords
    headwords: HashMap<String, Vec<String>>,
}

#[derive(Serialize)]
pub struct Entry {
    pub lemma: String,
    /// empty if no dictionary meaning was found
    pub gloss: String,
    /// empty if the form is not in the treebanks and only the dictionary knows it
    pub analyses: Vec<String>,
    pub note: String,
}

/// Comparison key that keeps accents but ignores where the word stands in the sentence:
/// a grave counts as an acute, and the second accent thrown back by an enclitic is dropped.
fn accent_key(s: &str) -> String {
    let mut acutes = 0;
    let t: String = s
        .nfd()
        .map(|c| if c == '\u{0300}' { '\u{0301}' } else { c })
        .filter(|&c| {
            if c == '\u{0301}' || c == '\u{0342}' {
                acutes += 1;
                acutes == 1
            } else {
                true
            }
        })
        .collect();
    fold_exact(&t)
}

fn clean_lemma(s: &str) -> String {
    s.chars().filter(|c| !c.is_ascii_digit() && *c != '#').collect()
}

/// Join the parts of a description: "verb · aorist active indicative · 3rd singular".
fn label(pos: &str, verbal: &[&str], nominal: &[&str]) -> String {
    let join = |v: &[&str]| v.iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
    [pos.to_string(), join(verbal), join(nominal)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn pos_name(upos: &str) -> &'static str {
    match upos {
        "NOUN" => "noun",
        "PROPN" => "proper noun",
        "VERB" | "AUX" => "verb",
        "ADJ" => "adjective",
        "ADV" => "adverb",
        "ADP" => "preposition",
        "CCONJ" | "SCONJ" => "conjunction",
        "DET" => "determiner",
        "PRON" => "pronoun",
        "PART" => "particle",
        "INTJ" => "interjection",
        _ => "",
    }
}

fn case_name(c: char) -> &'static str {
    match c {
        'n' => "nominative",
        'g' => "genitive",
        'd' => "dative",
        'a' => "accusative",
        'v' => "vocative",
        'b' => "ablative",
        'l' => "locative",
        _ => "",
    }
}

fn gender_name(c: char) -> &'static str {
    match c {
        'm' => "masculine",
        'f' => "feminine",
        'n' => "neuter",
        'c' => "common",
        _ => "",
    }
}

fn person_name(c: char) -> &'static str {
    match c {
        '1' => "1st person",
        '2' => "2nd person",
        '3' => "3rd person",
        _ => "",
    }
}

/// The nine-character tag of the Perseus treebanks (part of speech, person, number, tense, mood,
/// voice, gender, case, degree), kept in the XPOS column.
fn from_postag(upos: &str, tag: &str) -> Option<String> {
    let t: Vec<char> = tag.chars().collect();
    if t.len() != 9 || !t.iter().all(|c| *c == '-' || c.is_ascii_alphanumeric()) {
        return None;
    }
    let number = match t[2] {
        's' => "singular",
        'p' => "plural",
        'd' => "dual",
        _ => "",
    };
    let tense = match t[3] {
        'p' => "present",
        'i' => "imperfect",
        'r' => "perfect",
        'l' => "pluperfect",
        't' => "future perfect",
        'f' => "future",
        'a' => "aorist",
        _ => "",
    };
    let mood = match t[4] {
        'i' => "indicative",
        's' => "subjunctive",
        'o' => "optative",
        'n' => "infinitive",
        'm' => "imperative",
        'p' => "participle",
        'd' => "gerund",
        'g' => "gerundive",
        'u' => "supine",
        _ => "",
    };
    let voice = match t[5] {
        'a' => "active",
        'm' => "middle",
        'p' => "passive",
        'e' => "middle/passive",
        'd' => "deponent",
        _ => "",
    };
    let degree = match t[8] {
        'c' => "comparative",
        's' => "superlative",
        _ => "",
    };
    Some(label(pos_name(upos), &[tense, voice, mood], &[person_name(t[1]), case_name(t[7]), number, gender_name(t[6]), degree]))
}

/// Universal Dependencies FEATS column, used when there is no Perseus tag.
fn from_feats(upos: &str, feats: &str, greek: bool) -> String {
    let get = |k: &str| feats.split('|').filter_map(|kv| kv.split_once('=')).find(|(key, _)| *key == k).map(|(_, v)| v).unwrap_or("");
    let case = match get("Case") {
        "Nom" => "nominative",
        "Gen" => "genitive",
        "Dat" => "dative",
        "Acc" => "accusative",
        "Voc" => "vocative",
        "Abl" => "ablative",
        "Loc" => "locative",
        _ => "",
    };
    let number = match get("Number") {
        "Sing" => "singular",
        "Plur" => "plural",
        "Dual" => "dual",
        _ => "",
    };
    let gender = match get("Gender") {
        "Masc" => "masculine",
        "Fem" => "feminine",
        "Neut" => "neuter",
        "Fem,Masc" => "masculine/feminine",
        "Masc,Neut" => "masculine/neuter",
        _ => "",
    };
    let tense = match (get("Tense"), get("Aspect")) {
        ("Pres", "Perf") => "perfect",
        ("Pres", _) => "present",
        ("Past", "Imp") => "imperfect",
        ("Past", _) if greek => "aorist",
        ("Past", _) => "perfect",
        ("Pqp", _) => "pluperfect",
        ("Fut", "Perf") => "future perfect",
        ("Fut", _) => "future",
        _ => "",
    };
    let voice = match get("Voice") {
        "Act" => "active",
        "Mid" => "middle",
        "Pass" => "passive",
        "Mid,Pass" => "middle/passive",
        _ => "",
    };
    let mood = match get("VerbForm") {
        "Inf" => "infinitive",
        "Part" => "participle",
        "Ger" => "gerund",
        "Gdv" => "gerundive",
        "Sup" => "supine",
        _ => match get("Mood") {
            "Ind" => "indicative",
            "Sub" => "subjunctive",
            "Opt" => "optative",
            "Imp" => "imperative",
            _ => "",
        },
    };
    let degree = match get("Degree") {
        "Cmp" => "comparative",
        "Sup" => "superlative",
        _ => "",
    };
    let person = get("Person").chars().next().map(person_name).unwrap_or("");
    label(pos_name(upos), &[tense, voice, mood], &[person, case, number, gender, degree])
}

/// MorphGNT part of speech and parsing code (person, tense, voice, mood, case, number, gender, degree).
fn from_morphgnt(pos: &str, code: &str) -> String {
    let p = match pos {
        "A-" => "adjective",
        "C-" => "conjunction",
        "D-" => "adverb",
        "I-" => "interjection",
        "N-" => "noun",
        "P-" => "preposition",
        "RA" => "article",
        "V-" => "verb",
        "X-" => "particle",
        x if x.starts_with('R') => "pronoun",
        _ => "",
    };
    let c: Vec<char> = code.chars().collect();
    if c.len() != 8 {
        return p.to_string();
    }
    let tense = match c[1] {
        'P' => "present",
        'I' => "imperfect",
        'F' => "future",
        'A' => "aorist",
        'X' => "perfect",
        'Y' => "pluperfect",
        _ => "",
    };
    let voice = match c[2] {
        'A' => "active",
        'M' => "middle",
        'P' => "passive",
        _ => "",
    };
    let mood = match c[3] {
        'I' => "indicative",
        'D' => "imperative",
        'S' => "subjunctive",
        'O' => "optative",
        'N' => "infinitive",
        'P' => "participle",
        _ => "",
    };
    let number = match c[5] {
        'S' => "singular",
        'P' => "plural",
        _ => "",
    };
    let degree = match c[7] {
        'C' => "comparative",
        'S' => "superlative",
        _ => "",
    };
    let case = case_name(c[4].to_ascii_lowercase());
    let gender = gender_name(c[6].to_ascii_lowercase());
    label(p, &[tense, voice, mood], &[person_name(c[0]), case, number, gender, degree])
}

/// Value of `name="..."` inside an XML start tag.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let pat = format!(" {}=\"", name);
    let flat = tag.find(&pat).or_else(|| tag.find(&format!("\n{}=\"", name)))?;
    let rest = &tag[flat + pat.len()..];
    rest.split('"').next()
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in s.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            c if !inside => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first few translations in an entry: `<tr>` in LSJ, italics in Lewis & Short.
fn short_gloss(entry: &str, open: &str, close: &str) -> String {
    let start = entry.find("<sense").unwrap_or(0);
    let mut rest = &entry[start..];
    let mut found: Vec<String> = Vec::new();
    while found.len() < 3 {
        let Some(i) = rest.find(open) else { break };
        rest = &rest[i + open.len()..];
        // `<tr` must not match `<trailer`
        if !rest.starts_with(|c: char| c == '>' || c.is_whitespace()) {
            continue;
        }
        let Some(gt) = rest.find('>') else { break };
        rest = &rest[gt + 1..];
        let Some(end) = rest.find(close) else { break };
        let text = strip_tags(&rest[..end]);
        let text = text.trim_matches(|c: char| c == ',' || c == ';' || c == ':' || c.is_whitespace());
        rest = &rest[end + close.len()..];
        // one or two letters, or a trailing full stop, is an abbreviation such as "Lit."
        if text.chars().count() < 3 || text.ends_with('.') || text.chars().count() > 80 {
            continue;
        }
        if !found.iter().any(|f| f == text) {
            found.push(text.to_string());
        }
    }
    found.join(", ")
}

#[derive(Default)]
pub struct MorphBuilder {
    /// (folded form, accent key, lemma, label) -> occurrences
    counts: HashMap<(String, String, String, String), u32>,
    db: MorphDb,
}

impl MorphBuilder {
    fn add(&mut self, form: &str, lemma: &str, label: String) {
        let folded = normalize(form);
        let lemma = clean_lemma(lemma);
        if folded.is_empty() || normalize(&lemma).is_empty() {
            return;
        }
        *self.counts.entry((folded, accent_key(form), lemma, label)).or_insert(0) += 1;
    }

    pub fn add_conllu(&mut self, text: &str) {
        for line in text.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 6 || f[0].contains('-') || f[0].contains('.') {
                continue;
            }
            let (form, lemma, upos) = (f[1], f[2], f[3]);
            if form == "_" || lemma == "_" || matches!(upos, "PUNCT" | "NUM" | "X" | "SYM") {
                continue;
            }
            let greek = crate::norm::is_greek_text(form);
            let l = from_postag(upos, f[4]).unwrap_or_else(|| from_feats(upos, f[5], greek));
            self.add(form, lemma, l);
        }
    }

    pub fn add_morphgnt(&mut self, text: &str) {
        for line in text.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 7 {
                continue;
            }
            self.add(f[4], f[6], from_morphgnt(f[1], f[2]));
        }
    }

    /// One Perseus lexicon file. `greek` selects LSJ (Beta Code headwords) or Lewis & Short.
    pub fn add_lexicon(&mut self, xml: &str, greek: bool) {
        let (open, close) = if greek { ("<tr", "</tr>") } else { ("<hi rend=\"ital\"", "</hi>") };
        for chunk in xml.split("<entryFree").skip(1) {
            let entry = chunk.split("</entryFree>").next().unwrap_or("");
            let tag = entry.split('>').next().unwrap_or("");
            let Some(key) = attr(tag, "key") else { continue };
            let word = if greek { beta_to_greek(key) } else { key.to_string() };
            let gloss = short_gloss(entry, open, close);
            let exact = accent_key(&word);
            let folded = normalize(&word);
            if gloss.is_empty() || folded.is_empty() {
                continue;
            }
            let list = self.db.headwords.entry(folded).or_default();
            if !list.contains(&exact) {
                list.push(exact.clone());
            }
            let g = self.db.glosses.entry(exact).or_default();
            if g.is_empty() {
                *g = gloss;
            } else if !g.contains(" | ") && *g != gloss {
                g.push_str(" | ");
                g.push_str(&gloss);
            }
        }
    }

    pub fn finish(self) -> MorphDb {
        let mut db = self.db;
        db.version = VERSION;
        let mut form_total: HashMap<&str, u32> = HashMap::new();
        let mut lemma_total: HashMap<(&str, &str), u32> = HashMap::new();
        for ((f, _, l, _), c) in &self.counts {
            *form_total.entry(f).or_insert(0) += *c;
            *lemma_total.entry((f.as_str(), l.as_str())).or_insert(0) += *c;
        }
        for ((f, exact, lemma, label), c) in &self.counts {
            // drop rare annotation errors, as the lemma data does
            let share = lemma_total[&(f.as_str(), lemma.as_str())] as f64 / form_total[f.as_str()] as f64;
            if share < 0.05 {
                continue;
            }
            db.forms.entry(f.clone()).or_default().push(Analysis { exact: exact.clone(), lemma: lemma.clone(), label: label.clone(), count: *c });
        }
        for v in db.forms.values_mut() {
            v.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)).then_with(|| a.lemma.cmp(&b.lemma)));
            v.truncate(24);
        }
        db
    }
}

impl MorphDb {
    fn gloss(&self, lemma: &str) -> String {
        if let Some(g) = self.glosses.get(&accent_key(lemma)) {
            return g.clone();
        }
        self.headwords
            .get(&normalize(lemma))
            .and_then(|l| l.first())
            .and_then(|k| self.glosses.get(k))
            .cloned()
            .unwrap_or_default()
    }

    fn from_treebanks(&self, folded: &str, exact: &str) -> Vec<Entry> {
        let Some(all) = self.forms.get(folded) else { return Vec::new() };
        let accented = all.iter().any(|a| a.exact == exact);
        let mut out: Vec<Entry> = Vec::new();
        for a in all.iter().filter(|a| !accented || a.exact == exact) {
            let i = match out.iter().position(|e| e.lemma == a.lemma) {
                Some(i) => i,
                None => {
                    if out.len() == 4 {
                        continue;
                    }
                    out.push(Entry { lemma: a.lemma.clone(), gloss: self.gloss(&a.lemma), analyses: Vec::new(), note: String::new() });
                    out.len() - 1
                }
            };
            let list = &mut out[i].analyses;
            if !a.label.is_empty() && list.len() < 6 && !list.contains(&a.label) {
                list.push(a.label.clone());
            }
        }
        out
    }

    /// Everything known about one word as written in a text.
    pub fn lookup(&self, word: &str) -> Vec<Entry> {
        let folded = normalize(word);
        if folded.is_empty() {
            return Vec::new();
        }
        let exact = accent_key(word);
        let found = self.from_treebanks(&folded, &exact);
        if !found.is_empty() {
            return found;
        }
        // not in the treebanks, but it may be a dictionary headword
        let gloss = self.gloss(word);
        if !gloss.is_empty() {
            return vec![Entry { lemma: word.to_string(), gloss, analyses: Vec::new(), note: String::new() }];
        }
        // Latin enclitics written as part of the word: uirumque = uirum + -que
        for (suffix, meaning) in [("que", "and"), ("ue", "or"), ("ne", "question marker")] {
            if let Some(stem) = folded.strip_suffix(suffix) {
                let mut found = self.from_treebanks(stem, stem);
                if !found.is_empty() {
                    for e in &mut found {
                        e.note = format!("+ -{} ({})", suffix, meaning);
                    }
                    return found;
                }
            }
        }
        Vec::new()
    }

    pub fn save(&self, p: &Path) -> Result<(), String> {
        let f = std::fs::File::create(p).map_err(|e| e.to_string())?;
        bincode::serialize_into(BufWriter::new(f), self).map_err(|e| e.to_string())
    }

    pub fn load(p: &Path) -> Result<MorphDb, String> {
        let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
        let db: MorphDb = bincode::deserialize_from(BufReader::new(f)).map_err(|e| e.to_string())?;
        if db.version != VERSION {
            return Err("old morphology data; update the lemma data".into());
        }
        Ok(db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greek_form_with_meaning() {
        let mut b = MorphBuilder::default();
        b.add_conllu("1\tλόγου\tλόγος\tNOUN\tn-s---mg-\tCase=Gen\n");
        b.add_lexicon("<entryFree id=\"n1\" key=\"lo/gos\" type=\"main\"><sense n=\"A\"><tr opt=\"n\">computation,</tr> <tr>reckoning</tr></sense></entryFree>", true);
        let e = b.finish().lookup("λόγου");
        assert_eq!(e[0].lemma, "λόγος");
        assert_eq!(e[0].gloss, "computation, reckoning");
        assert_eq!(e[0].analyses, vec!["noun · genitive singular masculine"]);
    }

    #[test]
    fn accents_separate_words_but_grave_does_not() {
        let mut b = MorphBuilder::default();
        b.add_conllu("1\tτίς\tτίς\tPRON\t_\t_\n2\tτις\tτις\tPRON\t_\t_\n3\tκαί\tκαί\tCCONJ\t_\t_\n");
        let db = b.finish();
        assert_eq!(db.lookup("τίς").len(), 1);
        assert_eq!(db.lookup("τίς")[0].lemma, "τίς");
        assert_eq!(db.lookup("καὶ")[0].lemma, "καί");
    }

    #[test]
    fn latin_enclitic_and_gloss() {
        let mut b = MorphBuilder::default();
        b.add_conllu("1\tvirum\tvir\tNOUN\t_\tCase=Acc|Gender=Masc|Number=Sing\n");
        b.add_lexicon("<entryFree key=\"vir\"><sense><hi rend=\"ital\">a man</hi>, <hi rend=\"ital\">Lit.</hi></sense></entryFree>", false);
        let e = b.finish().lookup("uirumque");
        assert_eq!(e[0].gloss, "a man");
        assert!(e[0].note.contains("-que"));
    }

    #[test]
    fn parses_tags() {
        assert_eq!(from_morphgnt("V-", "3AAI-S--"), "verb · aorist active indicative · 3rd person singular");
        assert_eq!(from_feats("VERB", "Aspect=Imp|Tense=Past|Mood=Ind", true), "verb · imperfect indicative");
    }
}
