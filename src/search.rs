//! Query parsing, matching against the index, context extraction and result facets.

use crate::corpus::{Corpus, Doc};
use crate::library::Library;
use crate::norm::*;
use crate::tei::{is_text_lang, L_ARC, L_GRC, L_HEB, L_LAT};
use rayon::prelude::*;
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

const MAX_SCAN: usize = 400_000;

#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Query {
    pub q: String,
    /// exact | prefix | suffix | contains | regex | lemma
    pub mode: String,
    /// phrase | near | all | any  (only used with more than one word)
    pub multi: String,
    pub near: usize,
    /// both (any language) | grc | lat | heb | arc
    pub lang: String,
    pub diacritics: bool,
    pub enclitics: bool,
    pub elision: bool,
    pub authors: Vec<String>,
    pub works: Vec<String>,
    pub corpora: Vec<String>,
    pub date_from: Option<i32>,
    pub date_to: Option<i32>,
    pub include_undated: bool,
    pub context: usize,
    pub translations: bool,
    pub offset: usize,
    pub limit: usize,
    /// corpus | date | author
    pub sort: String,
    /// Hebrew and Aramaic: a whole-word search also finds the word with 1 to 3 of the prefix letters
    /// ו ה ב כ ל מ ש written in front of it.
    pub prefixes: bool,
    /// Square-bracketed (reconstructed) text: all | skip_full (leave out words an editor supplied in full)
    /// | skip_any (also leave out words with any supplied letter).
    pub recon: String,
}

impl Default for Query {
    fn default() -> Self {
        Query {
            q: String::new(),
            mode: "exact".into(),
            multi: "phrase".into(),
            near: 10,
            lang: "both".into(),
            diacritics: false,
            enclitics: false,
            elision: false,
            authors: vec![],
            works: vec![],
            corpora: vec![],
            date_from: None,
            date_to: None,
            include_undated: true,
            context: 8,
            translations: true,
            offset: 0,
            limit: 100,
            sort: "corpus".into(),
            prefixes: false,
            recon: "all".into(),
        }
    }
}

#[derive(Serialize, Clone, Default, Debug)]
pub struct TransHit {
    pub reference: String,
    pub text: String,
    pub label: String,
    pub lang: String,
}

#[derive(Serialize, Clone, Default, Debug)]
pub struct Hit {
    pub corpus: String,
    pub corpus_id: String,
    pub pid: u32,
    pub reference: String,
    pub citation: String,
    pub urn: String,
    pub author: String,
    pub title: String,
    pub lang: String,
    pub date: String,
    pub period: String,
    pub left: String,
    pub hit: String,
    pub right: String,
    pub word: String,
    pub passage: String,
    pub edition: String,
    /// the printed edition (or manuscript, object) the digital text was made from, from the file header;
    /// one entry per line
    pub source_edition: String,
    /// links to scans of that edition, one per line
    pub source_scan: String,
    /// other editions to consult, one per line
    pub consult: String,
    pub license: String,
    pub source: String,
    pub scaife: String,
    /// name of the site `scaife` points to (Scaife, I.Sicily, papyri.info)
    pub link_label: String,
    pub logeion: String,
    pub translation: Option<TransHit>,
}

#[derive(Serialize, Default)]
pub struct Count {
    pub name: String,
    pub count: usize,
}

#[derive(Serialize, Default)]
pub struct Facets {
    pub authors: Vec<Count>,
    pub works: Vec<Count>,
    pub languages: Vec<Count>,
    pub corpora: Vec<Count>,
    pub periods: Vec<Count>,
}

#[derive(Serialize)]
pub struct ExpansionOut {
    pub term: String,
    pub lemma: String,
    pub forms: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct RawHit {
    pub c: u16,
    pub pid: u32,
    pub s: u32,
    pub e: u32,
}

pub struct Prepared {
    pub raw: Vec<RawHit>,
    pub facets: Facets,
    pub expansions: Vec<ExpansionOut>,
    pub notes: Vec<String>,
    pub truncated: bool,
    pub scanned: usize,
    pub ms: u128,
}

#[derive(Clone, Copy, PartialEq)]
enum Multi {
    Single,
    Phrase,
    Near,
    All,
    Any,
}

#[derive(Clone, Copy)]
enum DiaKind {
    Exact,
    Prefix,
    Suffix,
    Contains,
}

struct TermM {
    exact: HashSet<String>,
    prefix: Vec<String>,
    suffix: Vec<String>,
    contains: Vec<String>,
    res: Vec<Regex>,
    dia: Option<(DiaKind, Vec<String>)>,
}

impl TermM {
    fn new() -> TermM {
        TermM { exact: HashSet::new(), prefix: vec![], suffix: vec![], contains: vec![], res: vec![], dia: None }
    }

    fn scan_match(&self, w: &str) -> bool {
        self.suffix.iter().any(|s| w.ends_with(s.as_str()))
            || self.contains.iter().any(|s| w.contains(s.as_str()))
            || self.res.iter().any(|r| r.is_match(w))
    }

    fn matches(&self, w: &str) -> bool {
        self.exact.contains(w) || self.prefix.iter().any(|p| w.starts_with(p.as_str())) || self.scan_match(w)
    }

    fn dia_ok(&self, original: &str) -> bool {
        match &self.dia {
            None => true,
            Some((kind, forms)) => {
                let f = fold_exact(original);
                forms.iter().any(|x| match kind {
                    DiaKind::Exact => f == *x,
                    DiaKind::Prefix => f.starts_with(x.as_str()),
                    DiaKind::Suffix => f.ends_with(x.as_str()),
                    DiaKind::Contains => f.contains(x.as_str()),
                })
            }
        }
    }

    fn vocab_ids(&self, c: &Corpus) -> Vec<u32> {
        let mut ids: Vec<u32> = Vec::new();
        for e in &self.exact {
            if let Some(i) = c.vocab_find(e) {
                ids.push(i as u32);
            }
        }
        for p in &self.prefix {
            for i in c.vocab_prefix(p) {
                ids.push(i as u32);
            }
        }
        if !self.suffix.is_empty() || !self.contains.is_empty() || !self.res.is_empty() {
            let scan: Vec<u32> = c
                .vocab
                .par_iter()
                .enumerate()
                .filter(|(_, w)| self.scan_match(w))
                .map(|(i, _)| i as u32)
                .collect();
            ids.extend(scan);
        }
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

fn wildcard_regex(p: &str, anchor_start: bool, anchor_end: bool) -> String {
    let mut s = String::new();
    if anchor_start {
        s.push('^');
    }
    for ch in p.chars() {
        match ch {
            '*' => s.push_str(".*"),
            '?' => s.push('.'),
            c => s.push_str(&regex::escape(&c.to_string())),
        }
    }
    if anchor_end {
        s.push('$');
    }
    s
}

fn compile(p: &str) -> Result<Regex, String> {
    RegexBuilder::new(p).size_limit(20 << 20).build().map_err(|e| format!("Invalid pattern “{}”: {}", p, e))
}

fn build_term(
    raw: &str,
    q: &Query,
    lib: &Library,
    notes: &mut Vec<String>,
    expansions: &mut Vec<ExpansionOut>,
) -> Result<TermM, String> {
    let mut t = TermM::new();
    let has_wild = raw.contains('*') || raw.contains('?');
    let mut variants = vec![raw.to_string()];
    if !matches!(q.lang.as_str(), "lat" | "heb" | "arc") && is_ascii_wordish(raw) && !has_wild && q.mode != "regex" {
        let g = beta_to_greek(raw);
        if g != raw {
            variants.push(g);
        }
    }
    let mode = q.mode.as_str();
    let mut dia_forms: Vec<String> = vec![];
    let mut plain = false;
    for v in &variants {
        match mode {
            "regex" => {
                let p = normalize_pattern(v);
                t.res.push(compile(&p)?);
            }
            "lemma" => {
                let n = normalize(v);
                if n.is_empty() {
                    continue;
                }
                t.exact.insert(n.clone());
                let dbs: Vec<&crate::lemmas::LemmaDb> = [lib.lemmas.as_deref(), lib.lemmas_dss.as_deref()].into_iter().flatten().collect();
                if dbs.is_empty() {
                    let m = "Lemma data is not installed (Store tab), so only the exact form was searched.".to_string();
                    if !notes.contains(&m) {
                        notes.push(m);
                    }
                }
                for db in dbs {
                    for ex in db.expand(&n) {
                        for f in &ex.folded_forms {
                            t.exact.insert(f.clone());
                        }
                        expansions.push(ExpansionOut { term: v.clone(), lemma: ex.lemma, forms: ex.forms });
                    }
                }
            }
            _ => {
                if has_wild {
                    let p = normalize_pattern(v);
                    let (a, b) = match mode {
                        "prefix" => (true, false),
                        "suffix" => (false, true),
                        "contains" => (false, false),
                        _ => (true, true),
                    };
                    t.res.push(compile(&wildcard_regex(&p, a, b))?);
                    continue;
                }
                let n = normalize(v);
                if n.is_empty() {
                    continue;
                }
                plain = true;
                dia_forms.push(fold_exact(v));
                match mode {
                    "prefix" => t.prefix.push(n),
                    "suffix" => t.suffix.push(n),
                    "contains" => t.contains.push(n),
                    _ => {
                        if q.enclitics && !n.contains('\'') {
                            for enc in ["que", "ne", "ue"] {
                                t.exact.insert(format!("{}{}", n, enc));
                            }
                        }
                        if q.prefixes && is_hebrew_text(&n) {
                            for f in heb_prefix_forms(&n) {
                                t.exact.insert(f);
                            }
                        }
                        if q.elision {
                            let mut ch: Vec<char> = n.chars().collect();
                            if ch.len() > 1 && "αεηιουω".contains(*ch.last().unwrap()) {
                                ch.pop();
                                ch.push('\'');
                                t.exact.insert(ch.into_iter().collect());
                            }
                        }
                        t.exact.insert(n);
                    }
                }
            }
        }
    }
    if q.diacritics && plain && mode != "lemma" && mode != "regex" {
        let kind = match mode {
            "prefix" => DiaKind::Prefix,
            "suffix" => DiaKind::Suffix,
            "contains" => DiaKind::Contains,
            _ => DiaKind::Exact,
        };
        t.dia = Some((kind, dia_forms));
    }
    if t.exact.is_empty() && t.prefix.is_empty() && t.suffix.is_empty() && t.contains.is_empty() && t.res.is_empty() {
        return Err(format!("“{}” contains no searchable letters", raw));
    }
    Ok(t)
}

fn intersect(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                out.push(a[i]);
                i += 1;
                j += 1;
            }
        }
    }
    out
}

fn union_sorted(sets: &[Vec<u32>]) -> Vec<u32> {
    let mut v: Vec<u32> = sets.iter().flat_map(|s| s.iter().copied()).collect();
    v.sort_unstable();
    v.dedup();
    v
}

fn expand_prev(a: &[u32]) -> Vec<u32> {
    let mut v: Vec<u32> = Vec::with_capacity(a.len() * 2);
    for &x in a {
        v.push(x);
        if x > 0 {
            v.push(x - 1);
        }
    }
    v.sort_unstable();
    v.dedup();
    v
}

fn doc_mask(c: &Corpus, q: &Query, authors_f: &[String], works_f: &[String]) -> Vec<bool> {
    c.docs
        .iter()
        .map(|d| {
            if d.is_translation {
                return false;
            }
            if !authors_f.is_empty() {
                let a = normalize_pattern(&d.author);
                let b = normalize_pattern(&d.author_orig);
                let g = d.group_urn.to_lowercase();
                if !authors_f.iter().any(|f| a.contains(f) || b.contains(f) || g.contains(f)) {
                    return false;
                }
            }
            if !works_f.is_empty() {
                let t = normalize_pattern(&d.title);
                let u = d.urn.to_lowercase();
                if !works_f.iter().any(|f| t.contains(f) || u.contains(f)) {
                    return false;
                }
            }
            if q.date_from.is_some() || q.date_to.is_some() {
                if d.has_date {
                    if let Some(f) = q.date_from {
                        if d.date_to < f {
                            return false;
                        }
                    }
                    if let Some(t) = q.date_to {
                        if d.date_from > t {
                            return false;
                        }
                    }
                } else if !q.include_undated {
                    return false;
                }
            }
            true
        })
        .collect()
}

struct Plan<'a> {
    terms: &'a [TermM],
    multi: Multi,
    near: usize,
    cross: bool,
    /// 0 = keep everything, 1 = leave out hits on words supplied in full by an editor, 2 = also those with any supplied letter
    recon: u8,
}

/// Reconstruction state of one token, read from the square brackets in the text: 0 = none, 1 = some letters
/// supplied (a bracket inside the word), 2 = the whole word supplied (`[word]`).
fn recon_state(text: &str, t: &Tok) -> u8 {
    let (s, e) = (t.s as usize, t.e as usize);
    let span = &text[s..e];
    if span.contains('[') || span.contains(']') {
        return 1;
    }
    if text[..s].ends_with('[') && text[e..].starts_with(']') {
        return 2;
    }
    0
}

type MatchCache<'c> = HashMap<&'c str, u8>;

fn verify<'c>(c: &'c Corpus, ci: usize, pid: u32, plan: &Plan, cache: &mut MatchCache<'c>) -> Vec<RawHit> {
    let text = c.pass_text(pid);
    let toks = tokenize(text);
    if toks.is_empty() {
        return vec![];
    }
    let own = toks.len();
    let mut words: Vec<&'c str> = toks.iter().map(|t| &text[t.s as usize..t.e as usize]).collect();
    if plan.cross {
        let p = &c.passages[pid as usize];
        let d = &c.docs[p.doc as usize];
        if pid + 1 < d.p_end {
            let np = &c.passages[(pid + 1) as usize];
            if is_text_lang(np.lang) {
                let nt = c.pass_text(pid + 1);
                for t in tokenize(nt) {
                    words.push(&nt[t.s as usize..t.e as usize]);
                }
            }
        }
    }
    let nt = plan.terms.len();
    let mut pos: Vec<Vec<usize>> = vec![vec![]; nt];
    for (i, w) in words.iter().enumerate() {
        // words repeat constantly, so remember which search terms each written form matches
        let mask = match cache.get(w) {
            Some(&m) => m,
            None => {
                let n = normalize(w);
                let mut m = 0u8;
                for (k, t) in plan.terms.iter().enumerate() {
                    if t.matches(&n) && t.dia_ok(w) {
                        m |= 1 << k;
                    }
                }
                if cache.len() > 300_000 {
                    cache.clear();
                }
                cache.insert(w, m);
                m
            }
        };
        if mask != 0 {
            for (k, p) in pos.iter_mut().enumerate() {
                if mask & (1 << k) != 0 {
                    p.push(i);
                }
            }
        }
    }
    let mk = |s: usize, e: usize| RawHit { c: ci as u16, pid, s: s as u32, e: e as u32 };
    let mut out = Vec::new();
    match plan.multi {
        Multi::Single | Multi::Any => {
            let mut all: Vec<usize> = pos.iter().flatten().copied().filter(|&i| i < own).collect();
            all.sort_unstable();
            all.dedup();
            for i in all {
                out.push(mk(i, i));
            }
        }
        Multi::All => {
            if pos.iter().all(|p| p.iter().any(|&i| i < own)) {
                let first = pos.iter().filter_map(|p| p.iter().copied().find(|&i| i < own)).min().unwrap();
                out.push(mk(first, first));
            }
        }
        Multi::Phrase => {
            for &i in &pos[0] {
                if i >= own {
                    break;
                }
                if (1..nt).all(|k| pos[k].binary_search(&(i + k)).is_ok()) {
                    out.push(mk(i, i + nt - 1));
                }
            }
        }
        Multi::Near => {
            for &i in &pos[0] {
                if i >= own {
                    break;
                }
                let (mut lo, mut hi) = (i, i);
                let mut ok = true;
                for k in 1..nt {
                    let best = pos[k]
                        .iter()
                        .copied()
                        .filter(|&j| j != i && (j as isize - i as isize).unsigned_abs() <= plan.near)
                        .min_by_key(|&j| (j as isize - i as isize).unsigned_abs());
                    match best {
                        Some(j) => {
                            lo = lo.min(j);
                            hi = hi.max(j);
                        }
                        None => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    out.push(mk(lo, hi));
                }
            }
        }
    }
    if plan.recon > 0 {
        out.retain(|h| {
            let last = (h.e as usize).min(own - 1);
            (h.s as usize..=last).all(|i| {
                let st = recon_state(text, &toks[i]);
                if plan.recon == 1 { st != 2 } else { st == 0 }
            })
        });
    }
    out
}

fn top(map: HashMap<String, usize>, n: usize) -> Vec<Count> {
    let mut v: Vec<Count> = map.into_iter().map(|(name, count)| Count { name, count }).collect();
    v.sort_by(|a, b| b.count.cmp(&a.count).then(a.name.cmp(&b.name)));
    v.truncate(n);
    v
}

pub fn run_search(lib: &Library, q: &Query, max_hits: usize) -> Result<Prepared, String> {
    let t0 = Instant::now();
    let text = q.q.trim();
    if text.is_empty() {
        return Err("Enter a word or phrase to search for.".into());
    }
    if lib.corpora.is_empty() {
        return Err("No texts are installed yet. Open the Sources tab and download or add some texts.".into());
    }
    let raw_terms: Vec<String> = if q.mode == "regex" {
        vec![text.to_string()]
    } else {
        text.split_whitespace().take(8).map(String::from).collect()
    };
    let mut notes = Vec::new();
    let mut expansions = Vec::new();
    let mut terms = Vec::new();
    for r in &raw_terms {
        terms.push(build_term(r, q, lib, &mut notes, &mut expansions)?);
    }
    let multi = if terms.len() == 1 {
        Multi::Single
    } else {
        match q.multi.as_str() {
            "near" => Multi::Near,
            "all" => Multi::All,
            "any" => Multi::Any,
            _ => Multi::Phrase,
        }
    };
    let cross = matches!(multi, Multi::Phrase | Multi::Near);
    let recon = match q.recon.as_str() {
        "skip_full" => 1,
        "skip_any" => 2,
        _ => 0,
    };
    let plan = Plan { terms: &terms, multi, near: q.near.clamp(1, 200), cross, recon };
    let authors_f: Vec<String> =
        q.authors.iter().map(|a| normalize_pattern(a.trim())).filter(|a| !a.is_empty()).collect();
    let works_f: Vec<String> = q.works.iter().map(|a| normalize_pattern(a.trim())).filter(|a| !a.is_empty()).collect();
    let lang_ok = |l: u8| match q.lang.as_str() {
        "grc" => l == L_GRC,
        "lat" => l == L_LAT,
        "heb" => l == L_HEB,
        "arc" => l == L_ARC,
        _ => is_text_lang(l),
    };

    let mut raw: Vec<RawHit> = Vec::new();
    let mut truncated = false;
    let mut scanned = 0usize;
    for (ci, c) in lib.corpora.iter().enumerate() {
        if !q.corpora.is_empty() && !q.corpora.contains(&c.id) {
            continue;
        }
        let mask = doc_mask(c, q, &authors_f, &works_f);
        let mut sets: Vec<Vec<u32>> = Vec::new();
        for t in &terms {
            let mut v: Vec<u32> = Vec::new();
            for id in t.vocab_ids(c) {
                v.extend_from_slice(c.postings(id as usize));
            }
            v.sort_unstable();
            v.dedup();
            sets.push(v);
        }
        let mut cands: Vec<u32> = match multi {
            Multi::Single | Multi::Any => union_sorted(&sets),
            _ => {
                let sets: Vec<Vec<u32>> = if cross { sets.iter().map(|s| expand_prev(s)).collect() } else { sets };
                let mut it = sets.into_iter();
                let mut acc = it.next().unwrap_or_default();
                for s in it {
                    acc = intersect(&acc, &s);
                }
                acc
            }
        };
        cands.retain(|&p| {
            let ps = &c.passages[p as usize];
            mask[ps.doc as usize] && lang_ok(ps.lang)
        });
        if cands.len() > MAX_SCAN {
            truncated = true;
            cands.truncate(MAX_SCAN);
        }
        scanned += cands.len();
        // With the default ordering the hits come out in final order, so we can stop early.
        let early = q.sort != "date" && q.sort != "author";
        for chunk in cands.chunks(16384) {
            let part: Vec<Vec<RawHit>> =
                chunk.par_iter().map_init(HashMap::new, |cache, &pid| verify(c, ci, pid, &plan, cache)).collect();
            for v in part {
                raw.extend(v);
            }
            if early && raw.len() >= max_hits {
                break;
            }
        }
        if raw.len() >= max_hits {
            truncated = true;
            break;
        }
    }
    if raw.len() > max_hits {
        raw.truncate(max_hits);
        truncated = true;
    }

    // sorting
    let doc_of = |h: &RawHit| -> &Doc {
        let c = &lib.corpora[h.c as usize];
        &c.docs[c.passages[h.pid as usize].doc as usize]
    };
    match q.sort.as_str() {
        "date" => raw.sort_by(|a, b| {
            let (da, db) = (doc_of(a), doc_of(b));
            let ka = if da.has_date { da.date_from } else { i32::MAX };
            let kb = if db.has_date { db.date_from } else { i32::MAX };
            ka.cmp(&kb).then((a.c, a.pid, a.s).cmp(&(b.c, b.pid, b.s)))
        }),
        "author" => raw.sort_by(|a, b| {
            let (da, db) = (doc_of(a), doc_of(b));
            da.author
                .to_lowercase()
                .cmp(&db.author.to_lowercase())
                .then(da.title.cmp(&db.title))
                .then((a.c, a.pid, a.s).cmp(&(b.c, b.pid, b.s)))
        }),
        _ => raw.sort_by_key(|h| (h.c, h.pid, h.s)),
    }

    // facets
    let mut f_auth: HashMap<String, usize> = HashMap::new();
    let mut f_work: HashMap<String, usize> = HashMap::new();
    let mut f_lang: HashMap<String, usize> = HashMap::new();
    let mut f_corp: HashMap<String, usize> = HashMap::new();
    let mut f_per: HashMap<String, usize> = HashMap::new();
    for h in &raw {
        let c = &lib.corpora[h.c as usize];
        let p = &c.passages[h.pid as usize];
        let d = &c.docs[p.doc as usize];
        *f_auth.entry(d.author.clone()).or_default() += 1;
        *f_work.entry(format!("{} — {}", d.author, d.title)).or_default() += 1;
        *f_lang.entry(lang_name(p.lang).to_string()).or_default() += 1;
        *f_corp.entry(c.name.clone()).or_default() += 1;
        *f_per.entry(if d.has_date { d.period.clone() } else { "Undated".to_string() }).or_default() += 1;
    }
    let facets = Facets {
        authors: top(f_auth, 60),
        works: top(f_work, 80),
        languages: top(f_lang, 5),
        corpora: top(f_corp, 20),
        periods: top(f_per, 10),
    };
    expansions.truncate(12);
    if truncated {
        notes.push(format!(
            "Too many matches: only the first {} are listed. Narrow the search (author, work, dates) to see everything.",
            raw.len()
        ));
    }
    Ok(Prepared { raw, facets, expansions, notes, truncated, scanned, ms: t0.elapsed().as_millis() })
}

pub fn lang_name(l: u8) -> &'static str {
    match l {
        L_GRC => "grc",
        L_LAT => "lat",
        L_HEB => "heb",
        L_ARC => "arc",
        _ => "other",
    }
}

// ---------------------------------------------------------------------------------------------
// building displayable hits
// ---------------------------------------------------------------------------------------------

fn pct_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{:02X}", b));
        }
    }
    o
}

/// Editorial brackets belong to the word they touch: a `[` just before a token and a `]` just after it are taken
/// along, so that a hit on a word an editor supplied (`[עין]`) is shown with its brackets.
fn open_before(text: &str, s: usize) -> usize {
    if text[..s].ends_with('[') {
        s - 1
    } else {
        s
    }
}

fn close_after(text: &str, e: usize) -> usize {
    if text[e..].starts_with(']') {
        e + 1
    } else {
        e
    }
}

fn left_context(c: &Corpus, doc: &Doc, pid: u32, text: &str, toks: &[Tok], s: usize, n: usize) -> String {
    let from = s.saturating_sub(n);
    let mut left = if s > 0 { text[open_before(text, toks[from].s as usize)..open_before(text, toks[s].s as usize)].trim().to_string() } else { String::new() };
    let mut need = n - (s - from);
    let mut parts: Vec<String> = Vec::new();
    let mut p = pid;
    while need > 0 && p > doc.p_start {
        p -= 1;
        if !is_text_lang(c.passages[p as usize].lang) {
            continue;
        }
        let t = c.pass_text(p);
        let tk = tokenize(t);
        if tk.is_empty() {
            continue;
        }
        let take = need.min(tk.len());
        parts.push(t[open_before(t, tk[tk.len() - take].s as usize)..].trim().to_string());
        need -= take;
    }
    if !parts.is_empty() {
        parts.reverse();
        let mut joined = parts.join(" / ");
        if !left.is_empty() {
            joined.push_str(" / ");
            joined.push_str(&left);
        }
        left = joined;
    }
    left
}

fn right_context(c: &Corpus, doc: &Doc, pid: u32, text: &str, toks: &[Tok], e: usize, n: usize) -> String {
    let last = toks.len() - 1;
    let to = (e + n).min(last);
    let mut right = if e < last { text[close_after(text, toks[e].e as usize)..close_after(text, toks[to].e as usize)].trim_start().to_string() } else { String::new() };
    let tail_punct = if e <= last { &text[close_after(text, toks[if e < last { to } else { e }].e as usize)..] } else { "" };
    let mut need = n - (to - e.min(to));
    let mut parts: Vec<String> = Vec::new();
    let mut p = pid;
    while need > 0 && p + 1 < doc.p_end {
        p += 1;
        if !is_text_lang(c.passages[p as usize].lang) {
            continue;
        }
        let t = c.pass_text(p);
        let tk = tokenize(t);
        if tk.is_empty() {
            continue;
        }
        let take = need.min(tk.len());
        parts.push(t[..close_after(t, tk[take - 1].e as usize)].trim().to_string());
        need -= take;
    }
    if e == last && !tail_punct.trim().is_empty() && parts.is_empty() {
        right = tail_punct.trim_start().to_string();
    } else if e == last {
        // keep trailing punctuation of the hit line (e.g. a comma) in front of the next line
        let tp = tail_punct.trim();
        if !tp.is_empty() {
            right = tp.to_string();
        }
    }
    if !parts.is_empty() {
        let joined = parts.join(" / ");
        if right.is_empty() {
            right = format!("/ {}", joined);
        } else {
            right = format!("{} / {}", right, joined);
        }
    }
    right
}

/// Link to the passage or document on the site that publishes it: (url, site name).
pub fn external_link(urn: &str, reference: &str) -> (String, String) {
    if urn.starts_with("urn:cts:") {
        let u = if reference.is_empty() { format!("https://scaife.perseus.org/reader/{}/", urn) } else { format!("https://scaife.perseus.org/reader/{}:{}/", urn, reference) };
        return (u, "Scaife".into());
    }
    if let Some(id) = urn.strip_prefix("ext:isicily:") {
        return (format!("https://sicily.classics.ox.ac.uk/inscription/{}", id.split('#').next().unwrap_or(id)), "I.Sicily".into());
    }
    if let Some(h) = urn.strip_prefix("ext:ddbdp:") {
        return (format!("https://papyri.info/ddbdp/{}", h.split('#').next().unwrap_or(h)), "papyri.info".into());
    }
    if let Some(t) = urn.strip_prefix("ext:dclp:") {
        return (format!("https://papyri.info/dclp/{}", t.split('#').next().unwrap_or(t)), "papyri.info".into());
    }
    (String::new(), String::new())
}

pub fn build_hit(lib: &Library, rh: &RawHit, ctx: usize, with_trans: bool) -> Hit {
    let c = &lib.corpora[rh.c as usize];
    let p = &c.passages[rh.pid as usize];
    let d = &c.docs[p.doc as usize];
    let text = c.pass_text(rh.pid);
    let toks = tokenize(text);
    let own = toks.len();
    let (s, e) = (rh.s as usize, rh.e as usize);
    let (hit, right);
    let left = left_context(c, d, rh.pid, text, &toks, s, ctx);
    let first_word;
    if e < own {
        hit = text[open_before(text, toks[s].s as usize)..close_after(text, toks[e].e as usize)].to_string();
        first_word = text[toks[s].s as usize..toks[s].e as usize].to_string();
        right = right_context(c, d, rh.pid, text, &toks, e, ctx);
    } else {
        // phrase running over into the next passage
        let nt = c.pass_text(rh.pid + 1);
        let ntoks = tokenize(nt);
        let ne = (e - own).min(ntoks.len().saturating_sub(1));
        hit = format!("{} / {}", &text[open_before(text, toks[s].s as usize)..], &nt[..close_after(nt, ntoks[ne].e as usize)]);
        first_word = text[toks[s].s as usize..toks[s].e as usize].to_string();
        right = right_context(c, d, rh.pid + 1, nt, &ntoks, ne, ctx);
    }
    let reference = c.pass_ref(rh.pid).to_string();
    let urn = if d.urn.starts_with("urn:") && !reference.is_empty() { format!("{}:{}", d.urn, reference) } else { String::new() };
    let (scaife, link_label) = external_link(&d.urn, &reference);
    let citation = if reference.is_empty() { format!("{}, {}", d.author, d.title) } else { format!("{}, {} {}", d.author, d.title, reference) };
    let translation = if with_trans {
        lib.translation_for(&d.work_urn, &reference).map(|t| TransHit { reference: t.reference, text: t.text, label: t.label, lang: t.lang })
    } else {
        None
    };
    // dictionary link: lower case, grave accent -> acute (as in dictionary headwords), no elision mark
    let word_clean: String = {
        use unicode_normalization::UnicodeNormalization;
        let w: String = first_word.chars().filter(|ch| ch.is_alphabetic() && !is_apos(*ch)).collect::<String>().to_lowercase();
        w.nfd().map(|c| if c == '\u{0300}' { '\u{0301}' } else { c }).nfc().collect()
    };
    Hit {
        corpus: c.name.clone(),
        corpus_id: c.id.clone(),
        pid: rh.pid,
        reference,
        citation,
        urn,
        author: d.author.clone(),
        title: d.title.clone(),
        lang: lang_name(p.lang).to_string(),
        date: if d.has_date { d.date_label.clone() } else { String::new() },
        period: if d.has_date { d.period.clone() } else { String::new() },
        left,
        hit,
        right,
        passage: text.to_string(),
        edition: d.edition.clone(),
        source_edition: d.source_desc.clone(),
        source_scan: d.source_link.clone(),
        consult: lib.editions_to_consult(d),
        license: if d.license.is_empty() { c.license.clone() } else { d.license.clone() },
        source: c.name.clone(),
        scaife,
        link_label,
        logeion: if word_clean.is_empty() || matches!(p.lang, L_HEB | L_ARC) { String::new() } else { format!("https://logeion.uchicago.edu/{}", pct_encode(&word_clean)) },
        word: word_clean,
        translation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_ops() {
        assert_eq!(intersect(&[1, 3, 5, 7], &[3, 4, 7, 9]), vec![3, 7]);
        assert_eq!(expand_prev(&[0, 5]), vec![0, 4, 5]);
    }

    #[test]
    fn brackets_stay_with_their_word() {
        let t = "ו[יאמר] [עין] יש[רא]ל";
        let toks = tokenize(t);
        assert_eq!(toks.len(), 3);
        // the word supplied in full: its brackets are outside the token and are taken along
        let (s, e) = (toks[1].s as usize, toks[1].e as usize);
        assert_eq!(&t[open_before(t, s)..close_after(t, e)], "[עין]");
        // a partly supplied word already has its brackets inside the token
        let (s, e) = (toks[2].s as usize, toks[2].e as usize);
        assert_eq!(&t[open_before(t, s)..close_after(t, e)], "יש[רא]ל");
        // recon_state reads the same brackets
        assert_eq!(recon_state(t, &toks[0]), 1);
        assert_eq!(recon_state(t, &toks[1]), 2);
        assert_eq!(recon_state(t, &toks[2]), 1);
        assert_eq!(recon_state("אל משה", &tokenize("אל משה")[0]), 0);
    }

    #[test]
    fn wildcard() {
        assert_eq!(wildcard_regex("λογ*", true, true), "^λογ.*$");
        assert_eq!(wildcard_regex("a?c.", true, false), "^a.c\\.");
    }
}
