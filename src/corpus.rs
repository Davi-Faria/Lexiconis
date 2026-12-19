//! The on-disk / in-memory corpus: documents, citable passages and an inverted index.
//!
//! One `Corpus` is built per source (First1KGreek, Perseus Latin, "my texts" ...). Passage text is kept
//! in one big string arena; the index maps every folded word form to the passages that contain it.

use crate::norm::{normalize, tokenize};
use crate::tei::{RawPass, L_GRC, L_LAT};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom};
use std::path::Path;

pub const FORMAT_VERSION: u32 = 4;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Doc {
    pub urn: String,
    pub work_urn: String,
    pub group_urn: String,
    pub author: String,
    pub author_orig: String,
    pub title: String,
    pub edition: String,
    pub lang: String,
    pub is_translation: bool,
    pub has_date: bool,
    pub date_from: i32,
    pub date_to: i32,
    pub date_label: String,
    pub period: String,
    pub license: String,
    pub source: String,
    pub p_start: u32,
    pub p_end: u32,
    pub words: u32,
    /// the printed edition (or manuscript, or object) this digital text was made from, from the file's
    /// header (`<sourceDesc>`); one entry per line. Added in format 4.
    pub source_desc: String,
    /// links to scans of that edition, one per line
    pub source_link: String,
    /// further editions or publications of this very text that the file itself lists (I.Sicily bibliography,
    /// papyri.info citations), one per line
    pub editions_doc: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub struct Pass {
    pub doc: u32,
    pub ref_off: u32,
    pub ref_len: u16,
    pub text_off: u32,
    pub text_len: u32,
    pub lang: u8,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Corpus {
    pub version: u32,
    pub id: String,
    pub name: String,
    pub description: String,
    pub license: String,
    pub attribution: String,
    pub built: String,
    pub docs: Vec<Doc>,
    pub passages: Vec<Pass>,
    pub refs: String,
    pub text: String,
    pub vocab: Vec<String>,
    pub post_start: Vec<u32>,
    pub post_ids: Vec<u32>,
}

/// Passages longer than this many words are cut into chunks that keep the same reference.
/// (Some texts have no fine citation structure, so one "passage" could be a whole book,
/// which would make every hit slow to verify and to show in context.)
pub const MAX_PASSAGE_WORDS: usize = 160;

pub fn split_long(text: &str) -> Vec<&str> {
    let toks = tokenize(text);
    let max = MAX_PASSAGE_WORDS;
    if toks.len() <= max * 3 / 2 {
        return vec![text];
    }
    let mut out = Vec::new();
    let mut start_byte = 0usize;
    let mut i = 0usize;
    while toks.len() - i > max * 3 / 2 {
        let target = i + max;
        let limit = (i + max * 3 / 2).min(toks.len() - 2);
        let mut best: Option<usize> = None;
        let mut k = i + max / 2;
        while k <= limit {
            let gap = &text[toks[k].e as usize..toks[k + 1].s as usize];
            if gap.contains(['.', ';', '?', '!', '\u{00B7}', '\u{0387}', '\u{037E}']) {
                best = Some(k);
                if k >= target {
                    break;
                }
            }
            k += 1;
        }
        let cut = best.unwrap_or(target.min(toks.len() - 2));
        let end_byte = toks[cut + 1].s as usize;
        out.push(text[start_byte..end_byte].trim());
        start_byte = end_byte;
        i = cut + 1;
    }
    out.push(text[start_byte..].trim());
    out
}

/// A document ready to be added to a corpus.
pub struct DocInput {
    pub meta: Doc,
    pub passages: Vec<RawPass>,
}

impl Corpus {
    pub fn pass_text(&self, pid: u32) -> &str {
        let p = &self.passages[pid as usize];
        &self.text[p.text_off as usize..(p.text_off + p.text_len) as usize]
    }

    pub fn pass_ref(&self, pid: u32) -> &str {
        let p = &self.passages[pid as usize];
        &self.refs[p.ref_off as usize..p.ref_off as usize + p.ref_len as usize]
    }

    pub fn postings(&self, vid: usize) -> &[u32] {
        &self.post_ids[self.post_start[vid] as usize..self.post_start[vid + 1] as usize]
    }

    pub fn vocab_find(&self, w: &str) -> Option<usize> {
        self.vocab.binary_search_by(|v| v.as_str().cmp(w)).ok()
    }

    /// Range of vocabulary entries that start with `prefix`.
    pub fn vocab_prefix(&self, prefix: &str) -> std::ops::Range<usize> {
        let lo = self.vocab.partition_point(|v| v.as_str() < prefix);
        let mut hi = lo;
        while hi < self.vocab.len() && self.vocab[hi].starts_with(prefix) {
            hi += 1;
        }
        lo..hi
    }

    pub fn total_words(&self) -> u64 {
        self.docs.iter().filter(|d| !d.is_translation).map(|d| d.words as u64).sum()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("tmp");
        {
            let f = std::fs::File::create(&tmp).map_err(|e| format!("cannot write {}: {}", tmp.display(), e))?;
            bincode::serialize_into(BufWriter::with_capacity(1 << 20, f), self).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }

    pub fn load(path: &Path) -> Result<Corpus, String> {
        let mut f = std::fs::File::open(path).map_err(|e| format!("cannot open {}: {}", path.display(), e))?;
        // `version` is the first field (4 bytes, little endian): check it before reading hundreds of MB that an
        // older format would not parse anyway
        let mut v = [0u8; 4];
        if f.read_exact(&mut v).is_ok() && u32::from_le_bytes(v) != FORMAT_VERSION {
            return Err(format!("{} was built by a different version; re-index it", path.display()));
        }
        f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let c: Corpus = bincode::deserialize_from(BufReader::with_capacity(1 << 20, f)).map_err(|e| e.to_string())?;
        if c.version != FORMAT_VERSION {
            return Err(format!("{} was built by a different version; re-index it", path.display()));
        }
        Ok(c)
    }
}

pub fn now_string() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, m, d) = civil_from_days(secs.div_euclid(86400));
    format!("{:04}-{:02}-{:02}", y, m, d)
}

/// Days since 1970-01-01 -> (year, month, day), proleptic Gregorian (Howard Hinnant's algorithm).
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn build_corpus(
    id: &str,
    name: &str,
    description: &str,
    license: &str,
    attribution: &str,
    mut inputs: Vec<DocInput>,
    progress: &dyn Fn(&str, u64, u64),
) -> Corpus {
    inputs.sort_by(|a, b| a.meta.urn.cmp(&b.meta.urn));
    let mut c = Corpus {
        version: FORMAT_VERSION,
        id: id.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        license: license.to_string(),
        attribution: attribution.to_string(),
        built: now_string(),
        ..Default::default()
    };

    // 1. lay out docs and passages
    for inp in inputs.iter_mut() {
        let mut d = inp.meta.clone();
        d.p_start = c.passages.len() as u32;
        let mut words = 0u32;
        for rp in &inp.passages {
            let r: &str = if rp.r.len() > 60000 { &rp.r[..60000] } else { &rp.r };
            let chunks: Vec<&str> = if d.is_translation { vec![rp.text.as_str()] } else { split_long(&rp.text) };
            for chunk in chunks {
                let ref_off = c.refs.len() as u32;
                c.refs.push_str(r);
                let text_off = c.text.len() as u32;
                c.text.push_str(chunk);
                c.passages.push(Pass {
                    doc: c.docs.len() as u32,
                    ref_off,
                    ref_len: r.len() as u16,
                    text_off,
                    text_len: chunk.len() as u32,
                    lang: rp.lang,
                });
            }
            if rp.lang == L_GRC || rp.lang == L_LAT {
                words += tokenize(&rp.text).len() as u32;
            }
        }
        d.p_end = c.passages.len() as u32;
        d.words = words;
        c.docs.push(d);
    }

    // 2. inverted index, built in chunks of documents to bound memory
    let total = inputs.len() as u64;
    let mut global: HashMap<String, Vec<u32>> = HashMap::new();
    let chunk = 64usize;
    let mut done = 0u64;
    for (ci, group) in inputs.chunks(chunk).enumerate() {
        let base = ci * chunk;
        let maps: Vec<HashMap<String, Vec<u32>>> = group
            .par_iter()
            .enumerate()
            .map(|(gi, inp)| {
                let mut m: HashMap<String, Vec<u32>> = HashMap::new();
                if inp.meta.is_translation {
                    return m;
                }
                let doc = &c.docs[base + gi];
                for pid in doc.p_start..doc.p_end {
                    let ps = &c.passages[pid as usize];
                    if ps.lang != L_GRC && ps.lang != L_LAT {
                        continue;
                    }
                    let i = pid - doc.p_start;
                    let text = &c.text[ps.text_off as usize..(ps.text_off + ps.text_len) as usize];
                    for t in tokenize(text) {
                        let w = normalize(&text[t.s as usize..t.e as usize]);
                        if w.is_empty() {
                            continue;
                        }
                        let v = m.entry(w).or_default();
                        if v.last() != Some(&i) {
                            v.push(i);
                        }
                    }
                }
                m
            })
            .collect();
        for (k, m) in maps.into_iter().enumerate() {
            let off = c.docs[base + k].p_start;
            for (w, v) in m {
                let e = global.entry(w).or_default();
                e.extend(v.into_iter().map(|x| x + off));
            }
        }
        done += group.len() as u64;
        progress("indexing", done, total);
    }
    drop(inputs);

    let mut keys: Vec<String> = global.keys().cloned().collect();
    keys.sort_unstable();
    let mut post_start = Vec::with_capacity(keys.len() + 1);
    let mut post_ids: Vec<u32> = Vec::new();
    for k in &keys {
        post_start.push(post_ids.len() as u32);
        post_ids.extend_from_slice(&global[k]);
    }
    post_start.push(post_ids.len() as u32);
    c.vocab = keys;
    c.post_start = post_start;
    c.post_ids = post_ids;
    c
}

// ---------------------------------------------------------------------------------------------
// reference ordering and translation alignment
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RefPart {
    pub num: u64,
    pub suffix: String,
}

pub fn parse_ref(r: &str) -> Vec<RefPart> {
    r.split('.')
        .map(|p| {
            let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
            let rest = &p[digits.len()..];
            match digits.parse::<u64>() {
                Ok(n) => RefPart { num: n, suffix: rest.to_string() },
                Err(_) => RefPart { num: u64::MAX, suffix: p.to_string() },
            }
        })
        .collect()
}

/// Compare two references over their common length.
fn cmp_prefix(a: &[RefPart], b: &[RefPart]) -> std::cmp::Ordering {
    let n = a.len().min(b.len());
    a[..n].cmp(&b[..n])
}

pub struct TransIndex {
    pub keys: Vec<(Vec<RefPart>, u32)>,
}

impl TransIndex {
    pub fn build(c: &Corpus, doc: &Doc) -> TransIndex {
        let mut keys: Vec<(Vec<RefPart>, u32)> = (doc.p_start..doc.p_end)
            .filter(|&p| !c.pass_ref(p).is_empty())
            .map(|p| (parse_ref(c.pass_ref(p)), p))
            .collect();
        keys.sort();
        TransIndex { keys }
    }

    /// Find the translation passage whose reference is the closest at or before `r`.
    pub fn find(&self, r: &str) -> Option<u32> {
        if self.keys.is_empty() {
            return None;
        }
        let h = parse_ref(r);
        let idx = self.keys.partition_point(|(k, _)| cmp_prefix(k, &h) != std::cmp::Ordering::Greater);
        if idx == 0 {
            return None;
        }
        let (k, pid) = &self.keys[idx - 1];
        let m = k.len().min(h.len());
        // everything above the leaf level must agree (same book, same chapter ...)
        if m > 1 && k[..m - 1] != h[..m - 1] {
            return None;
        }
        Some(*pid)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn index_of_an_older_format_is_refused_with_a_clear_message() {
        let dir = std::env::temp_dir().join(format!("glsearch-old-index-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.idx");
        let mut bytes = (FORMAT_VERSION - 1).to_le_bytes().to_vec();
        bytes.extend_from_slice(&[0xFF; 64]); // whatever the old layout held
        std::fs::write(&path, bytes).unwrap();
        let err = Corpus::load(&path).err().expect("must be refused");
        assert!(err.contains("different version") && err.contains("re-index"), "{}", err);
        std::fs::remove_dir_all(&dir).ok();
    }

    use super::*;

    #[test]
    fn translation_alignment() {
        let mk = |r: &str| (parse_ref(r), 0u32);
        let mut keys = vec![mk("1.1"), mk("1.8"), mk("1.12"), mk("2.1")];
        for (i, k) in keys.iter_mut().enumerate() {
            k.1 = i as u32;
        }
        let t = TransIndex { keys };
        assert_eq!(t.find("1.5"), Some(0));
        assert_eq!(t.find("1.8"), Some(1));
        assert_eq!(t.find("1.100"), Some(2));
        assert_eq!(t.find("2.4"), Some(3));
        assert_eq!(t.find("3.1"), None);
    }

    #[test]
    fn splits_long_passages() {
        let sentence = "alpha beta gamma delta epsilon zeta eta theta iota kappa. ";
        let text = sentence.repeat(60); // 600 words
        let parts = split_long(&text);
        assert!(parts.len() >= 3 && parts.len() <= 6, "{}", parts.len());
        assert!(parts.iter().all(|p| tokenize(p).len() <= MAX_PASSAGE_WORDS * 3 / 2 + 10));
        let rejoined: usize = parts.iter().map(|p| tokenize(p).len()).sum();
        assert_eq!(rejoined, 600);
        assert_eq!(split_long("short text here").len(), 1);
    }

    #[test]
    fn dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20000), (2024, 10, 4));
    }
}
