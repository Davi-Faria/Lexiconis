//! Lemma ("all forms of this word") support built from Universal Dependencies treebanks.
//!
//! The treebanks give a lemma for every word form that occurs in them. From that we build
//! lemma -> every attested inflected form, and inflected form -> lemma(s). A lemma search is then
//! expanded into exact searches for all those forms. Forms that never occur in the treebanks
//! (a limitation of this approach) can be found with the prefix/wildcard modes instead.

use crate::norm::normalize;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufReader, BufWriter};
use std::path::Path;

#[derive(Serialize, Deserialize, Default)]
pub struct LemmaDb {
    pub built: String,
    pub sources: Vec<String>,
    pub tokens: u64,
    /// folded lemma -> folded forms
    pub lemma_forms: HashMap<String, Vec<String>>,
    /// folded lemma -> lemma as written in the treebank
    pub lemma_display: HashMap<String, String>,
    /// folded form -> folded lemmas
    pub form_lemmas: HashMap<String, Vec<String>>,
    /// folded form -> a representative written form (with accents)
    pub form_display: HashMap<String, String>,
}

pub struct Expansion {
    pub lemma: String,
    pub forms: Vec<String>,
    pub folded_forms: Vec<String>,
}

#[derive(Default)]
pub struct LemmaBuilder {
    counts: HashMap<(String, String), u32>,
    lemma_display: HashMap<String, String>,
    form_display: HashMap<String, String>,
    pub tokens: u64,
}

impl LemmaBuilder {
    pub fn add_conllu(&mut self, text: &str) {
        for line in text.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 4 || f[0].contains('-') || f[0].contains('.') {
                continue;
            }
            let (form, lemma, upos) = (f[1], f[2], f[3]);
            if form == "_" || lemma == "_" || matches!(upos, "PUNCT" | "NUM" | "X" | "SYM") {
                continue;
            }
            let nf = normalize(form);
            let nl = normalize(lemma);
            if nf.is_empty() || nl.is_empty() {
                continue;
            }
            self.tokens += 1;
            *self.counts.entry((nl.clone(), nf.clone())).or_insert(0) += 1;
            self.lemma_display.entry(nl).or_insert_with(|| lemma.to_string());
            self.form_display.entry(nf).or_insert_with(|| form.to_lowercase());
        }
    }

    /// One tagged word from any other source (the Dead Sea Scrolls lexemes): the written form and its lemma.
    pub fn add_pair(&mut self, form: &str, lemma: &str) {
        let nf = normalize(form);
        let nl = normalize(lemma);
        if nf.is_empty() || nl.is_empty() {
            return;
        }
        self.tokens += 1;
        *self.counts.entry((nl.clone(), nf.clone())).or_insert(0) += 1;
        self.lemma_display.entry(nl).or_insert_with(|| lemma.to_string());
        self.form_display.entry(nf).or_insert_with(|| form.to_lowercase());
    }

    /// MorphGNT files: `ref pos parse text word normalized lemma`, one Greek New Testament word per line.
    pub fn add_morphgnt(&mut self, text: &str) {
        for line in text.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 7 {
                continue;
            }
            let (form, lemma) = (f[4], f[6]);
            let nf = normalize(form);
            let nl = normalize(lemma);
            if nf.is_empty() || nl.is_empty() {
                continue;
            }
            self.tokens += 1;
            *self.counts.entry((nl.clone(), nf.clone())).or_insert(0) += 1;
            self.lemma_display.entry(nl).or_insert_with(|| lemma.to_string());
            self.form_display.entry(nf).or_insert_with(|| form.to_lowercase());
        }
    }

    pub fn finish(self, sources: Vec<String>) -> LemmaDb {
        let mut lemma_forms: HashMap<String, Vec<String>> = HashMap::new();
        let mut form_lemmas: HashMap<String, Vec<String>> = HashMap::new();
        // Treebanks contain annotation noise (e.g. Latin "et" tagged as a form of "sum"). Keep a
        // form -> lemma link only when that lemma accounts for a real share of the form's occurrences.
        let mut form_total: HashMap<&str, u32> = HashMap::new();
        for ((_, f), c) in &self.counts {
            *form_total.entry(f.as_str()).or_insert(0) += *c;
        }
        let mut kept: Vec<(String, String)> = Vec::new();
        for ((l, f), c) in &self.counts {
            let total = form_total.get(f.as_str()).copied().unwrap_or(1).max(1);
            if (*c as f64) / (total as f64) >= 0.10 {
                kept.push((l.clone(), f.clone()));
            }
        }
        for (l, f) in kept {
            lemma_forms.entry(l.clone()).or_default().push(f.clone());
            form_lemmas.entry(f).or_default().push(l);
        }
        for v in lemma_forms.values_mut() {
            v.sort();
            v.dedup();
        }
        for v in form_lemmas.values_mut() {
            v.sort();
            v.dedup();
        }
        LemmaDb {
            built: crate::corpus::now_string(),
            sources,
            tokens: self.tokens,
            lemma_forms,
            lemma_display: self.lemma_display,
            form_lemmas,
            form_display: self.form_display,
        }
    }
}

impl LemmaDb {
    /// All lemmas a folded word may belong to (as a lemma itself, or as an inflected form).
    pub fn expand(&self, folded: &str) -> Vec<Expansion> {
        let mut lemmas: Vec<String> = Vec::new();
        if self.lemma_forms.contains_key(folded) {
            lemmas.push(folded.to_string());
        }
        if let Some(ls) = self.form_lemmas.get(folded) {
            for l in ls {
                if !lemmas.contains(l) {
                    lemmas.push(l.clone());
                }
            }
        }
        lemmas
            .into_iter()
            .take(6)
            .map(|l| {
                let folded_forms = self.lemma_forms.get(&l).cloned().unwrap_or_default();
                let forms = folded_forms
                    .iter()
                    .map(|f| self.form_display.get(f).cloned().unwrap_or_else(|| f.clone()))
                    .collect();
                Expansion { lemma: self.lemma_display.get(&l).cloned().unwrap_or_else(|| l.clone()), forms, folded_forms }
            })
            .collect()
    }

    pub fn save(&self, p: &Path) -> Result<(), String> {
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let f = std::fs::File::create(p).map_err(|e| e.to_string())?;
        bincode::serialize_into(BufWriter::new(f), self).map_err(|e| e.to_string())
    }

    pub fn load(p: &Path) -> Result<LemmaDb, String> {
        let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
        bincode::deserialize_from(BufReader::new(f)).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_morphgnt() {
        let mut b = LemmaBuilder::default();
        b.add_morphgnt("010101 N- ----NSF- Βίβλος Βίβλος βίβλος βίβλος\n010101 N- ----GSF- γενέσεως γενέσεως γενέσεως γένεσις\n010102 N- ----GSF- γενέσεων γενέσεων γενέσεων γένεσις\n");
        let db = b.finish(vec!["t".into()]);
        let e = db.expand("γενεσεωσ");
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].folded_forms.len(), 2);
    }

    #[test]
    fn builds_and_expands() {
        let mut b = LemmaBuilder::default();
        b.add_conllu("# x\n1\tλόγος\tλόγος\tNOUN\t_\t_\n2\tλόγου\tλόγος\tNOUN\t_\t_\n3\t,\t,\tPUNCT\t_\n4\tλόγους\tλόγος\tNOUN\t_\t_\n");
        let db = b.finish(vec!["t".into()]);
        let e = db.expand("λογου");
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].folded_forms, vec!["λογοσ", "λογου", "λογουσ"]);
    }
}
