//! The set of loaded corpora plus shared lookups (lemmas, authors, translation index cache).

use crate::authors::AuthorDb;
use crate::corpus::{Corpus, Doc, TransIndex};
use crate::editions::EditionDb;
use crate::lemmas::LemmaDb;
use crate::morph::MorphDb;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub struct TransOut {
    pub reference: String,
    pub text: String,
    pub label: String,
    pub lang: String,
}

pub struct Library {
    pub corpora: Vec<Arc<Corpus>>,
    pub lemmas: Option<Arc<LemmaDb>>,
    /// lexemes of the Dead Sea Scrolls (Hebrew and Aramaic), built when that collection is installed
    pub lemmas_dss: Option<Arc<LemmaDb>>,
    pub morph: Option<Arc<MorphDb>>,
    #[allow(dead_code)]
    pub authors: Arc<AuthorDb>,
    pub editions: Arc<EditionDb>,
    trans_cache: Mutex<HashMap<(usize, u32), Arc<TransIndex>>>,
    work_trans: HashMap<String, Vec<(usize, u32)>>,
}

impl Library {
    pub fn new(authors: Arc<AuthorDb>, editions: Arc<EditionDb>) -> Library {
        Library { corpora: Vec::new(), lemmas: None, lemmas_dss: None, morph: None, authors, editions, trans_cache: Mutex::new(HashMap::new()), work_trans: HashMap::new() }
    }

    /// Call after corpora were added or removed.
    pub fn refresh(&mut self) {
        self.trans_cache.lock().unwrap().clear();
        self.work_trans.clear();
        for (ci, c) in self.corpora.iter().enumerate() {
            for (di, d) in c.docs.iter().enumerate() {
                if d.is_translation && !d.work_urn.is_empty() {
                    self.work_trans.entry(d.work_urn.clone()).or_default().push((ci, di as u32));
                }
            }
        }
    }

    /// Editions to consult for a text: those its own file lists, then the built-in lists for the work.
    /// One entry per line.
    pub fn editions_to_consult(&self, d: &Doc) -> String {
        let mut v: Vec<String> = d.editions_doc.split('\n').filter(|l| !l.trim().is_empty()).map(str::to_string).collect();
        v.extend(self.editions.for_work(&d.work_urn));
        v.join("\n")
    }

    pub fn corpus_index(&self, id: &str) -> Option<usize> {
        self.corpora.iter().position(|c| c.id == id)
    }

    /// Translation passage aligned with `reference` of the given document, if any translation is installed.
    pub fn translation_for(&self, work_urn: &str, reference: &str) -> Option<TransOut> {
        if work_urn.is_empty() || reference.is_empty() {
            return None;
        }
        let cands = self.work_trans.get(work_urn)?;
        // prefer English, then whatever is there
        let pick = cands
            .iter()
            .find(|(ci, di)| self.corpora[*ci].docs[*di as usize].lang.starts_with("eng"))
            .or_else(|| cands.first())?;
        let (ci, di) = *pick;
        let c = &self.corpora[ci];
        let doc = &c.docs[di as usize];
        let idx = {
            let mut cache = self.trans_cache.lock().unwrap();
            cache.entry((ci, di)).or_insert_with(|| Arc::new(TransIndex::build(c, doc))).clone()
        };
        let pid = idx.find(reference)?;
        let label = if doc.edition.is_empty() { doc.title.clone() } else { doc.edition.clone() };
        Some(TransOut {
            reference: c.pass_ref(pid).to_string(),
            text: c.pass_text(pid).to_string(),
            label,
            lang: doc.lang.clone(),
        })
    }
}
