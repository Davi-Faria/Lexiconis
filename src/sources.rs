//! Downloadable text collections and the import pipeline that turns them into searchable corpora.

use crate::authors::{date_label, period_for, AuthorDb};
use crate::biblio;
use crate::corpus::{build_corpus, Corpus, Doc, DocInput};
use crate::cts::{lang_from_version, split_urn, CtsMeta, Edition};
use crate::lemmas::{LemmaBuilder, LemmaDb};
use crate::morph::MorphBuilder;
use crate::norm::is_greek_text;
use crate::tei::{parse_tei, parse_tei_opts, ParseOpts, ParsedTei, RawPass, L_GRC, L_LAT, L_OTH, L_UNSET};
use crate::textimport::{from_pdf, from_text, LocalDefaults};
use rayon::prelude::*;
use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;
use walkdir::WalkDir;

#[derive(Clone, Copy, PartialEq)]
pub enum SourceKind {
    /// CTS repository (data/<group>/<work>/...)
    Cts,
    /// one EpiDoc file per inscription (I.Sicily)
    Isicily,
    /// papyri.info: DDbDP + HGV metadata + DCLP + translations
    Papyri,
    /// the Dead Sea Scrolls (Hebrew and Aramaic), Text-Fabric files of ETCBC/dss; see `dss.rs`
    Dss,
}

/// Id of the Dead Sea Scrolls collection (its lexemes are kept in `lemmas-dss.bin` and go with it).
pub const DSS_ID: &str = "dss";

pub struct SourceDef {
    pub kind: SourceKind,
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub repo: &'static str,
    pub branch: &'static str,
    pub license: &'static str,
    pub attribution: &'static str,
    pub size_hint: &'static str,
}

pub const SOURCES: &[SourceDef] = &[
    SourceDef {
        id: "first1k",
        name: "First Thousand Years of Greek (Open Greek & Latin)",
        description: "Greek literature from Homer's successors to late antiquity and the Church Fathers, in CTS/EpiDoc XML. Includes many authors not in Perseus.",
        repo: "OpenGreekAndLatin/First1KGreek",
        branch: "master",
        license: "CC BY-SA 4.0",
        attribution: "First Thousand Years of Greek, Open Greek and Latin project, Humboldt Chair of Digital Humanities, University of Leipzig. https://github.com/OpenGreekAndLatin/First1KGreek",
        kind: SourceKind::Cts,
        size_hint: "large (several hundred MB to download)",
    },
    SourceDef {
        id: "perseus-greek",
        name: "Perseus Digital Library: Greek Literature",
        description: "Canonical Greek texts (Homer, tragedy, historians, Plato, Aristotle, orators ...) with many English translations that are aligned to the Greek.",
        repo: "PerseusDL/canonical-greekLit",
        branch: "master",
        license: "CC BY-SA 4.0 (some files CC BY-NC-SA; see each text's header)",
        attribution: "Perseus Digital Library, Tufts University (Gregory R. Crane, Editor-in-Chief). https://github.com/PerseusDL/canonical-greekLit",
        kind: SourceKind::Cts,
        size_hint: "large (a few hundred MB to download)",
    },
    SourceDef {
        id: "perseus-latin",
        name: "Perseus Digital Library: Latin Literature",
        description: "Canonical Latin texts (Virgil, Cicero, Caesar, Livy, Ovid, Tacitus, Seneca ...) with aligned English translations where available.",
        repo: "PerseusDL/canonical-latinLit",
        branch: "master",
        license: "CC BY-SA 4.0 (some files CC BY-NC-SA; see each text's header)",
        attribution: "Perseus Digital Library, Tufts University (Gregory R. Crane, Editor-in-Chief). https://github.com/PerseusDL/canonical-latinLit",
        kind: SourceKind::Cts,
        size_hint: "medium (about 100-200 MB to download)",
    },
    SourceDef {
        id: "patrologia-latina",
        name: "Patrologia Latina (Migne), Open Greek & Latin edition",
        description: "The Latin Church Fathers and medieval authors, about 21 million words. This is a machine-corrected OCR edition, so expect errors; most texts are located by paragraph number (¶) rather than traditional citations, and many authors are undated.",
        repo: "OpenGreekAndLatin/patrologia_latina-dev",
        branch: "master",
        license: "CC BY-SA 4.0",
        attribution: "Patrologia Latina, Open Greek and Latin project, University of Leipzig: machine-corrected EpiDoc edition of Migne's Patrologia Latina. https://github.com/OpenGreekAndLatin/patrologia_latina-dev",
        kind: SourceKind::Cts,
        size_hint: "very large: about 1.5 GB download and temporary disk space (about 230 MB on disk once indexed)",
    },
    SourceDef {
        id: "isicily",
        name: "I.Sicily (inscriptions of ancient Sicily)",
        description: "Over 4,000 Greek and Latin inscriptions from Sicily, with line numbers, dates and English translations. Each inscription is cited by its I.Sicily number and line.",
        repo: "ISicily/ISicily",
        branch: "master",
        license: "CC BY 4.0",
        attribution: "I.Sicily: the inscriptions of ancient Sicily, edited by Jonathan Prag and colleagues, University of Oxford (ERC Crossreads). https://sicily.classics.ox.ac.uk ; data: https://github.com/ISicily/ISicily",
        size_hint: "small (tens of MB)",
        kind: SourceKind::Isicily,
    },
    SourceDef {
        id: "papyri-info",
        name: "Papyri.info (DDbDP, HGV, DCLP)",
        description: "About 68,000 documentary papyri (Duke Databank, with dates and titles from the Heidelberg HGV), the Digital Corpus of Literary Papyri, and about 8,000 English translations. Texts are cited by line; many are fragmentary, and restored text is included.",
        repo: "papyri/idp.data",
        branch: "master",
        license: "CC BY 3.0",
        attribution: "Duke Databank of Documentary Papyri (DDbDP), Heidelberger Gesamtverzeichnis der griechischen Papyrusurkunden Ägyptens (HGV) and Digital Corpus of Literary Papyri (DCLP), via Papyri.info (Integrating Digital Papyrology). https://papyri.info ; data: https://github.com/papyri/idp.data",
        size_hint: "large (about 600 MB download)",
        kind: SourceKind::Papyri,
    },
    SourceDef {
        id: DSS_ID,
        name: "Dead Sea Scrolls (Hebrew and Aramaic)",
        description: "The Hebrew and Aramaic text of about 1,000 manuscripts from Qumran and other Judean Desert sites, biblical and non-biblical, about 390,000 words (Martin Abegg's transcriptions, in the CACCHT / ETCBC dataset). Cited by column or fragment and line; letters an editor supplied are in [square brackets]. Search whole words, words with prefixes, or all forms of a word (lexeme), and leave out reconstructed text. Free for non-commercial use only.",
        repo: "ETCBC/dss",
        branch: crate::dss::DSS_REF,
        license: "CC BY-NC 4.0 (non-commercial use only)",
        attribution: "Dead Sea Scrolls: transcriptions by Martin G. Abegg, Jr. (data files), converted by Jarod Jacobs, Martijn Naaijer and Dirk Roorda in the CACCHT project (Creating Annotated Corpora of Classical Hebrew Texts), ETCBC/dss. Licensed CC BY-NC 4.0: https://creativecommons.org/licenses/by-nc/4.0/ ; data: https://github.com/ETCBC/dss",
        size_hint: "small (about 53 MB to download)",
        kind: SourceKind::Dss,
    },
];

pub const LEMMA_REPOS: &[&str] = &[
    "morphgnt/sblgnt",
    "UniversalDependencies/UD_Ancient_Greek-Perseus",
    "UniversalDependencies/UD_Ancient_Greek-PROIEL",
    "UniversalDependencies/UD_Latin-Perseus",
    "UniversalDependencies/UD_Latin-PROIEL",
    "UniversalDependencies/UD_Latin-ITTB",
    "UniversalDependencies/UD_Latin-LLCT",
    "UniversalDependencies/UD_Latin-UDante",
];

#[derive(Default, Clone, Serialize)]
pub struct ProgressState {
    pub running: bool,
    pub finished: bool,
    pub task: String,
    pub stage: String,
    pub done: u64,
    pub total: u64,
    pub message: String,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Progress(pub Mutex<ProgressState>);

impl Progress {
    pub fn start(&self, task: &str) {
        *self.0.lock().unwrap() = ProgressState { running: true, task: task.to_string(), stage: "starting".into(), ..Default::default() };
    }
    pub fn set(&self, stage: &str, done: u64, total: u64, message: &str) {
        let mut s = self.0.lock().unwrap();
        s.stage = stage.to_string();
        s.done = done;
        s.total = total;
        s.message = message.to_string();
    }
    pub fn warn(&self, w: String) {
        let mut s = self.0.lock().unwrap();
        if s.warnings.len() < 50 {
            s.warnings.push(w);
        }
    }
    pub fn finish(&self, err: Option<String>) {
        let mut s = self.0.lock().unwrap();
        s.running = false;
        s.finished = true;
        s.error = err;
    }
    pub fn snapshot(&self) -> ProgressState {
        self.0.lock().unwrap().clone()
    }
}

pub fn github_zip_url(repo: &str, branch: &str) -> String {
    format!("https://codeload.github.com/{}/zip/refs/heads/{}", repo, branch)
}

pub fn download(url: &str, dest: &Path, prog: &Progress, label: &str) -> Result<(), String> {
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(Duration::from_secs(120))
        .user_agent("greek-latin-search/0.1 (+https://github.com)")
        .build();
    let resp = agent.get(url).call().map_err(|e| match e {
        ureq::Error::Status(404, _) => format!("Not found (404): {}. Check the repository name and branch.", url),
        ureq::Error::Status(c, _) => format!("Server answered {} for {}", c, url),
        other => format!("Network error: {}. Check your internet connection.", other),
    })?;
    let total: u64 = resp.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut reader = resp.into_reader();
    let tmp = dest.with_extension("part");
    let mut f = std::fs::File::create(&tmp).map_err(|e| format!("cannot write {}: {}", tmp.display(), e))?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut got = 0u64;
    let mut last = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("Download interrupted: {}", e))?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        got += n as u64;
        if got - last > 512 * 1024 {
            last = got;
            prog.set("downloading", got, total, &format!("{}: {:.1} MB downloaded", label, got as f64 / 1e6));
        }
    }
    drop(f);
    std::fs::rename(&tmp, dest).map_err(|e| e.to_string())?;
    prog.set("downloading", got, got, &format!("{}: {:.1} MB downloaded", label, got as f64 / 1e6));
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// import
// ---------------------------------------------------------------------------------------------

pub struct ImportCtx<'a> {
    pub cts: &'a CtsMeta,
    pub by_ident: HashMap<String, &'a Edition>,
    pub authors: &'a AuthorDb,
    pub source_id: &'a str,
    pub defaults: LocalDefaults,
}

impl<'a> ImportCtx<'a> {
    pub fn new(cts: &'a CtsMeta, authors: &'a AuthorDb, source_id: &'a str, defaults: LocalDefaults) -> Self {
        let by_ident = cts
            .editions
            .values()
            .filter_map(|e| e.urn.split(':').nth(3).map(|id| (id.to_string(), e)))
            .collect();
        ImportCtx { cts, by_ident, authors, source_id, defaults }
    }
}

fn norm_lang(l: &str) -> String {
    let l = l.trim().to_ascii_lowercase();
    match crate::tei::lang_code(&l) {
        L_GRC => "grc".into(),
        L_LAT => "lat".into(),
        _ => {
            if l.is_empty() {
                String::new()
            } else {
                l.chars().take(3).collect()
            }
        }
    }
}

fn file_stem(name: &str) -> &str {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    base.strip_suffix(".xml").unwrap_or(base)
}

fn process_tei(name: &str, bytes: &[u8], ctx: &ImportCtx) -> Result<Option<DocInput>, String> {
    let stem = file_stem(name);
    let parts: Vec<&str> = stem.split('.').collect();
    let ident = if parts.len() >= 3 { Some(stem.to_string()) } else { None };
    let ed = ident.as_ref().and_then(|i| ctx.by_ident.get(i)).copied();
    let hint_translation = ed.map_or(false, |e| e.is_translation)
        || ident.as_ref().map_or(false, |_| {
            let l = lang_from_version(parts.get(2).copied().unwrap_or(""));
            !l.is_empty() && l != "grc" && l != "lat"
        });
    let mut t = parse_tei(bytes, hint_translation).map_err(|e| format!("{}: {}", name, e))?;
    if t.passages.is_empty() {
        return Ok(None);
    }

    // identifiers
    let mut urn = if !t.edition_urn.is_empty() {
        t.edition_urn.clone()
    } else if let Some(e) = ed {
        e.urn.clone()
    } else if let Some(id) = &ident {
        let ns = if id.starts_with("phi") || id.starts_with("stoa") { "latinLit" } else { "greekLit" };
        format!("urn:cts:{}:{}", ns, id)
    } else {
        format!("local:{}:{}", ctx.source_id, stem)
    };
    if !urn.starts_with("urn:") && !urn.starts_with("local:") {
        urn = format!("local:{}:{}", ctx.source_id, stem);
    }
    let (ns, group, work, version) = split_urn(&urn);
    let (group_urn, work_urn) = if urn.starts_with("urn:cts:") {
        (format!("urn:cts:{}:{}", ns, group), format!("urn:cts:{}:{}.{}", ns, group, work))
    } else {
        (urn.clone(), urn.clone())
    };

    // language
    let mut lang = ed.map(|e| norm_lang(&e.lang)).unwrap_or_default();
    if lang.is_empty() {
        lang = norm_lang(&lang_from_version(&version));
    }
    if lang.is_empty() {
        lang = norm_lang(&t.body_lang);
    }
    if lang.is_empty() {
        let sample: String = t.passages.iter().take(20).map(|p| p.text.as_str()).collect::<Vec<_>>().join(" ");
        lang = if is_greek_text(&sample) { "grc".into() } else { "lat".into() };
    }
    let is_translation = ed.map_or(false, |e| e.is_translation) || (lang != "grc" && lang != "lat");
    let doc_code = if lang == "grc" { L_GRC } else if lang == "lat" { L_LAT } else { L_OTH };
    for p in t.passages.iter_mut() {
        if p.lang == L_UNSET {
            p.lang = if is_translation { L_OTH } else if is_greek_text(&p.text) { L_GRC } else { doc_code };
        }
    }

    // names
    let author_orig = ctx
        .cts
        .groups
        .get(&group_urn)
        .cloned()
        .filter(|s| !s.is_empty())
        .or_else(|| if t.author.is_empty() { None } else { Some(t.author.clone()) })
        .unwrap_or_else(|| if group.is_empty() { "Unknown author".to_string() } else { group.clone() });
    let title = ctx
        .cts
        .works
        .get(&work_urn)
        .cloned()
        .filter(|s| !s.is_empty())
        .or_else(|| if t.title.is_empty() { None } else { Some(t.title.clone()) })
        .unwrap_or_else(|| stem.to_string());
    let edition = ed
        .map(|e| if !e.description.is_empty() { e.description.clone() } else { e.label.clone() })
        .filter(|s| !s.is_empty())
        .or_else(|| if t.editor.is_empty() { None } else { Some(t.editor.clone()) })
        .unwrap_or_default();

    // the printed edition this digital text was made from (TEI <sourceDesc>)
    let series_hint = if ctx.source_id == "patrologia-latina" { "Patrologia Latina" } else { "" };
    let src = biblio::source_info_tei(bytes, series_hint);
    let mut doc = Doc {
        urn,
        work_urn,
        group_urn,
        author: author_orig.clone(),
        author_orig: author_orig.clone(),
        title,
        edition,
        lang,
        is_translation,
        license: t.license.clone(),
        source: ctx.source_id.to_string(),
        source_desc: src.citation,
        source_link: src.links,
        ..Default::default()
    };
    if let Some(a) = ctx.authors.lookup(&author_orig, &group) {
        doc.has_date = true;
        doc.date_from = a.from;
        doc.date_to = a.to;
        doc.date_label = date_label(a.from, a.to);
        doc.period = period_for(a.from, a.to).to_string();
        doc.author = a.label;
    }
    Ok(Some(DocInput { meta: doc, passages: std::mem::take(&mut t.passages) }))
}

fn process_entry(name: &str, bytes: Vec<u8>, ctx: &ImportCtx, prog: &Progress) -> Vec<DocInput> {
    let lower = name.to_lowercase();
    let stem = file_stem(name).to_string();
    let stem = stem.rsplit_once('.').map(|(a, ext)| if ["txt", "md", "pdf", "text"].contains(&ext.to_lowercase().as_str()) { a.to_string() } else { format!("{}.{}", a, ext) }).unwrap_or(stem);
    if lower.ends_with(".xml") || lower.ends_with(".tei") {
        match process_tei(name, &bytes, ctx) {
            Ok(Some(d)) => vec![d],
            Ok(None) => vec![],
            Err(e) => {
                prog.warn(e);
                vec![]
            }
        }
    } else if lower.ends_with(".txt") || lower.ends_with(".md") || lower.ends_with(".text") {
        from_text(&stem, &bytes, ctx.source_id, &ctx.defaults, ctx.authors)
    } else if lower.ends_with(".pdf") {
        match from_pdf(&stem, &bytes, ctx.source_id, &ctx.defaults, ctx.authors) {
            Ok((docs, w)) => {
                if let Some(w) = w {
                    prog.warn(w);
                }
                docs
            }
            Err(e) => {
                prog.warn(e);
                vec![]
            }
        }
    } else {
        vec![]
    }
}

fn is_cts_file(name: &str) -> bool {
    name.ends_with("__cts__.xml")
}

/// Import a GitHub-style zip archive of a CTS corpus (only files under /data/ are used).
pub fn import_zip(zip_path: &Path, authors: &AuthorDb, source_id: &str, defaults: LocalDefaults, prog: &Progress, only_data_dir: bool) -> Result<Vec<DocInput>, String> {
    let f = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| format!("not a valid zip file: {}", e))?;
    let n = zip.len();
    // A zip of a CTS repository (e.g. GitHub's "Download ZIP") has a data/ folder with __cts__.xml
    // files; only that folder holds texts (other folders may hold raw scans, metadata, scratch files).
    let only_data_dir = only_data_dir
        || zip.file_names().any(|f| f.contains("/data/") && f.ends_with("__cts__.xml"));
    let mut cts = CtsMeta::default();
    let mut work: Vec<usize> = Vec::new();
    prog.set("reading catalogue", 0, n as u64, "Reading the text catalogue ...");
    for i in 0..n {
        let name = match zip.by_index(i) {
            Ok(e) => {
                if e.is_dir() {
                    continue;
                }
                e.name().to_string()
            }
            Err(_) => continue,
        };
        let lower = name.to_lowercase();
        if is_cts_file(&name) {
            let mut buf = Vec::new();
            if let Ok(mut e) = zip.by_index(i) {
                let _ = e.read_to_end(&mut buf);
            }
            cts.ingest(&buf);
        } else if only_data_dir {
            if name.contains("/data/") && lower.ends_with(".xml") {
                work.push(i);
            }
        } else if [".xml", ".tei", ".txt", ".md", ".pdf"].iter().any(|x| lower.ends_with(x)) {
            work.push(i);
        }
    }
    let ctx = ImportCtx::new(&cts, authors, source_id, defaults);
    let total = work.len() as u64;
    let mut docs: Vec<DocInput> = Vec::new();
    let mut done = 0u64;
    for batch in work.chunks(96) {
        let mut files: Vec<(String, Vec<u8>)> = Vec::with_capacity(batch.len());
        for &i in batch {
            if let Ok(mut e) = zip.by_index(i) {
                let mut buf = Vec::with_capacity(e.size() as usize);
                if e.read_to_end(&mut buf).is_ok() {
                    files.push((e.name().to_string(), buf));
                }
            }
        }
        let parsed: Vec<Vec<DocInput>> = files.into_par_iter().map(|(name, bytes)| process_entry(&name, bytes, &ctx, prog)).collect();
        for v in parsed {
            docs.extend(v);
        }
        done += batch.len() as u64;
        prog.set("reading texts", done, total, &format!("Reading texts: {} of {} files", done, total));
    }
    Ok(docs)
}

/// Import a folder on disk (CTS layout, loose TEI/XML, .txt, .pdf).
pub fn import_dir(dir: &Path, authors: &AuthorDb, source_id: &str, defaults: LocalDefaults, prog: &Progress) -> Result<Vec<DocInput>, String> {
    if !dir.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    let mut cts = CtsMeta::default();
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    let mut zips: Vec<std::path::PathBuf> = Vec::new();
    prog.set("scanning", 0, 0, "Scanning the folder ...");
    for e in WalkDir::new(dir).follow_links(true).into_iter().flatten() {
        if !e.file_type().is_file() {
            continue;
        }
        let p = e.path().to_path_buf();
        let name = p.to_string_lossy().to_string();
        let lower = name.to_lowercase();
        if is_cts_file(&name) {
            if let Ok(b) = std::fs::read(&p) {
                cts.ingest(&b);
            }
        } else if lower.ends_with(".zip") {
            zips.push(p);
        } else if [".xml", ".tei", ".txt", ".md", ".pdf"].iter().any(|x| lower.ends_with(x)) {
            // skip build/ancillary folders of big repos
            if name.contains("/.git/") || name.contains("\\.git\\") {
                continue;
            }
            files.push(p);
        }
    }
    let ctx = ImportCtx::new(&cts, authors, source_id, defaults.clone());
    let total = files.len() as u64;
    let mut docs: Vec<DocInput> = Vec::new();
    let mut done = 0u64;
    for batch in files.chunks(96) {
        let parsed: Vec<Vec<DocInput>> = batch
            .par_iter()
            .map(|p| match std::fs::read(p) {
                Ok(b) => process_entry(&p.to_string_lossy(), b, &ctx, prog),
                Err(e) => {
                    prog.warn(format!("{}: {}", p.display(), e));
                    vec![]
                }
            })
            .collect();
        for v in parsed {
            docs.extend(v);
        }
        done += batch.len() as u64;
        prog.set("reading texts", done, total, &format!("Reading texts: {} of {} files", done, total));
    }
    for z in zips {
        docs.extend(import_zip(&z, authors, source_id, defaults.clone(), prog, false)?);
    }
    Ok(docs)
}

/// Import an explicit list of files (single TEI/txt/pdf files chosen by the user).
pub fn import_files(files: &[std::path::PathBuf], authors: &AuthorDb, source_id: &str, defaults: LocalDefaults, prog: &Progress) -> Result<Vec<DocInput>, String> {
    let cts = CtsMeta::default();
    let ctx = ImportCtx::new(&cts, authors, source_id, defaults);
    let mut docs = Vec::new();
    for (i, p) in files.iter().enumerate() {
        let b = std::fs::read(p).map_err(|e| format!("{}: {}", p.display(), e))?;
        docs.extend(process_entry(&p.to_string_lossy(), b, &ctx, prog));
        prog.set("reading texts", (i + 1) as u64, files.len() as u64, &format!("Reading {}", p.display()));
    }
    Ok(docs)
}

// ---------------------------------------------------------------------------------------------
// EpiDoc inscriptions and papyri
// ---------------------------------------------------------------------------------------------

fn apply_dates(doc: &mut Doc, from: Option<i32>, to: Option<i32>) {
    if let (Some(f), Some(t)) = (from, to.or(from)) {
        doc.has_date = true;
        doc.date_from = f;
        doc.date_to = t;
        doc.date_label = date_label(f, t);
        doc.period = period_for(f, t).to_string();
    }
}

/// Resolve passages whose language is unknown and decide whether the text is Greek or Latin.
fn epidoc_lang(passages: &mut [RawPass]) -> Option<&'static str> {
    for p in passages.iter_mut() {
        if p.lang == L_UNSET {
            p.lang = if is_greek_text(&p.text) { L_GRC } else { L_LAT };
        }
    }
    let g = passages.iter().filter(|p| p.lang == L_GRC).count();
    let l = passages.iter().filter(|p| p.lang == L_LAT).count();
    if g == 0 && l == 0 {
        None
    } else if g >= l {
        Some("grc")
    } else {
        Some("lat")
    }
}

fn idno<'a>(t: &'a ParsedTei, kind: &str) -> Option<&'a str> {
    t.idnos.iter().find(|(k, _)| k == kind).map(|(_, v)| v.as_str())
}

fn read_batch(zip: &mut zip::ZipArchive<std::io::BufReader<std::fs::File>>, idxs: &[usize]) -> Vec<Vec<u8>> {
    let mut out = Vec::with_capacity(idxs.len());
    for &i in idxs {
        let mut buf = Vec::new();
        if let Ok(mut e) = zip.by_index(i) {
            let _ = e.read_to_end(&mut buf);
        }
        out.push(buf);
    }
    out
}

fn inline_translation(id: &str, work_urn: &str, title: &str, author: &str, source: &str, text: &str, lang: &str, edition: &str, license: &str) -> DocInput {
    let meta = Doc {
        urn: format!("{}#tr", id),
        work_urn: work_urn.to_string(),
        group_urn: work_urn.to_string(),
        author: author.to_string(),
        author_orig: author.to_string(),
        title: title.to_string(),
        edition: edition.to_string(),
        lang: lang.to_string(),
        is_translation: true,
        license: license.to_string(),
        source: source.to_string(),
        ..Default::default()
    };
    // one unit: every line of the original is aligned with the whole translation
    DocInput { meta, passages: vec![RawPass { r: "1".into(), text: text.to_string(), lang: L_OTH }] }
}

fn cap_title(s: &str, max: usize) -> String {
    let t: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        format!("{}…", t.trim_end())
    } else {
        t
    }
}

const EPIDOC: ParseOpts = ParseOpts { lb_lines: true, skip_head: true };

fn process_isicily(bytes: &[u8], source: &str) -> Vec<DocInput> {
    let Ok(mut t) = parse_tei_opts(bytes, false, EPIDOC) else { return vec![] };
    let Some(id) = idno(&t, "filename").map(str::to_string) else { return vec![] };
    if t.passages.is_empty() {
        return vec![];
    }
    let Some(lang) = epidoc_lang(&mut t.passages) else { return vec![] };
    let title = if t.title.is_empty() { id.clone() } else { format!("{} — {}", id, t.title) };
    let author = "I.Sicily (inscriptions of ancient Sicily)";
    let urn = format!("ext:isicily:{}", id);
    let mut doc = Doc {
        urn: urn.clone(),
        work_urn: urn.clone(),
        group_urn: "ext:isicily".into(),
        author: author.into(),
        author_orig: author.into(),
        title: title.clone(),
        edition: "I.Sicily, ed. J. Prag et al., University of Oxford".into(),
        lang: lang.into(),
        license: "CC BY 4.0".into(),
        source: source.into(),
        ..Default::default()
    };
    apply_dates(&mut doc, t.date_from, t.date_to);
    // source: the I.Sicily digital edition and the object it records; the editions listed in the file
    // (CIL, IG, older publications ...) are the ones to consult
    let (object, editions) = biblio::isicily_info(bytes);
    doc.source_desc = if object.is_empty() {
        format!("{} (I.Sicily digital edition, University of Oxford)", id)
    } else {
        format!("{} (I.Sicily digital edition, University of Oxford). Object: {}", id, object)
    };
    doc.source_link = format!("https://sicily.classics.ox.ac.uk/inscription/{}", id);
    doc.editions_doc = editions.join(biblio::SEP);
    let mut out = vec![DocInput { meta: doc, passages: std::mem::take(&mut t.passages) }];
    if !t.translation.is_empty() {
        out.push(inline_translation(&urn, &urn, &title, author, source, &t.translation, "eng", "English translation (I.Sicily)", "CC BY 4.0"));
    }
    out
}

pub fn import_isicily_zip(zip_path: &Path, source_id: &str, prog: &Progress) -> Result<Vec<DocInput>, String> {
    let f = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| format!("not a valid zip file: {}", e))?;
    let mut idx = Vec::new();
    for i in 0..zip.len() {
        if let Ok(e) = zip.by_index_raw(i) {
            let n = e.name();
            if n.contains("/inscriptions/") && n.ends_with(".xml") {
                idx.push(i);
            }
        }
    }
    if idx.is_empty() {
        return Err("No inscriptions were found in the download (the repository layout may have changed).".into());
    }
    let total = idx.len() as u64;
    let mut docs = Vec::new();
    let mut done = 0u64;
    for batch in idx.chunks(128) {
        let files = read_batch(&mut zip, batch);
        let parsed: Vec<Vec<DocInput>> = files.into_par_iter().map(|b| process_isicily(&b, source_id)).collect();
        for v in parsed {
            docs.extend(v);
        }
        done += batch.len() as u64;
        prog.set("reading texts", done, total, &format!("Reading inscriptions: {} of {}", done, total));
    }
    Ok(docs)
}

struct HgvInfo {
    title: String,
    from: Option<i32>,
    to: Option<i32>,
    /// other publications of the text listed by HGV
    others: Vec<String>,
}

pub fn import_papyri_zip(zip_path: &Path, source_id: &str, prog: &Progress) -> Result<Vec<DocInput>, String> {
    let f = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| format!("not a valid zip file: {}", e))?;
    let (mut hgv_i, mut ddb_i, mut dclp_i, mut tr_i) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for i in 0..zip.len() {
        if let Ok(e) = zip.by_index_raw(i) {
            let n = e.name();
            if !n.ends_with(".xml") {
                continue;
            }
            if n.contains("/HGV_meta_EpiDoc/") {
                hgv_i.push(i);
            } else if n.contains("/DDbDP/") {
                ddb_i.push(i);
            } else if n.contains("/DCLP/") {
                dclp_i.push(i);
            } else if n.contains("/Translations/") {
                tr_i.push(i);
            }
        }
    }
    if ddb_i.is_empty() && dclp_i.is_empty() {
        return Err("No papyri were found in the download (the repository layout may have changed).".into());
    }
    let total = (hgv_i.len() + ddb_i.len() + dclp_i.len() + tr_i.len()) as u64;
    let mut done = 0u64;

    // 1. HGV metadata: title and date of each documentary papyrus
    let mut hgv: HashMap<String, HgvInfo> = HashMap::new();
    for batch in hgv_i.chunks(256) {
        let files = read_batch(&mut zip, batch);
        let parsed: Vec<Option<(String, HgvInfo)>> = files
            .into_par_iter()
            .map(|b| {
                let t = parse_tei_opts(&b, false, EPIDOC).ok()?;
                let id = idno(&t, "filename")?.to_string();
                Some((id, HgvInfo { title: t.title.clone(), from: t.date_from, to: t.date_to, others: biblio::hgv_other_publications(&b) }))
            })
            .collect();
        for (id, info) in parsed.into_iter().flatten() {
            hgv.insert(id, info);
        }
        done += batch.len() as u64;
        prog.set("reading metadata", done, total, &format!("Reading papyri metadata: {} of {}", done, total));
    }

    // 2. documentary papyri
    let mut docs: Vec<DocInput> = Vec::new();
    let mut hgv_to_hybrid: HashMap<String, String> = HashMap::new();
    for batch in ddb_i.chunks(256) {
        let files = read_batch(&mut zip, batch);
        let parsed: Vec<Option<(DocInput, Option<String>, String)>> = files
            .into_par_iter()
            .map(|b| {
                let mut t = parse_tei_opts(&b, false, EPIDOC).ok()?;
                if t.passages.is_empty() {
                    return None;
                }
                let lang = epidoc_lang(&mut t.passages)?;
                let hybrid = idno(&t, "ddb-hybrid").map(str::to_string).or_else(|| idno(&t, "filename").map(|f| format!("file-{}", f)))?;
                let hgv_id = idno(&t, "HGV").and_then(|v| v.split_whitespace().next()).map(str::to_string);
                let info = hgv_id.as_ref().and_then(|i| hgv.get(i));
                let cite = if t.body_title.is_empty() { hybrid.replace(";;", " ").replace(';', " ") } else { cap_title(&t.body_title, 60) };
                let title = match info {
                    Some(i) if !i.title.is_empty() => cap_title(&format!("{}: {}", cite, i.title), 150),
                    _ => cite,
                };
                let author = "Documentary papyri (DDbDP)";
                let urn = format!("ext:ddbdp:{}", hybrid);
                let mut doc = Doc {
                    urn: urn.clone(),
                    work_urn: urn,
                    group_urn: "ext:ddbdp".into(),
                    author: author.into(),
                    author_orig: author.into(),
                    title,
                    edition: "Duke Databank of Documentary Papyri, with HGV metadata (papyri.info)".into(),
                    lang: lang.into(),
                    license: "CC BY 3.0".into(),
                    source: source_id.into(),
                    ..Default::default()
                };
                let (f, to) = match info {
                    Some(i) if i.from.is_some() || i.to.is_some() => (i.from, i.to),
                    _ => (t.date_from, t.date_to),
                };
                apply_dates(&mut doc, f, to);
                // source: the citation in the file's <head>; further citations and HGV's other publications
                let pi = biblio::papyrus_info(&b);
                let mut others = pi.others.clone();
                if let Some(i) = info {
                    for o in &i.others {
                        if !others.contains(o) && *o != pi.source.citation {
                            others.push(o.clone());
                        }
                    }
                }
                doc.source_desc = pi.source.citation;
                doc.source_link = pi.source.links;
                doc.editions_doc = others.join(biblio::SEP);
                Some((DocInput { meta: doc, passages: std::mem::take(&mut t.passages) }, hgv_id, hybrid))
            })
            .collect();
        for (d, hgv_id, hybrid) in parsed.into_iter().flatten() {
            if let Some(h) = hgv_id {
                hgv_to_hybrid.entry(h).or_insert(hybrid);
            }
            docs.push(d);
        }
        done += batch.len() as u64;
        prog.set("reading texts", done, total, &format!("Reading papyri: {} of {}", done, total));
    }

    // 3. literary papyri (DCLP); many records have no transcription yet and are skipped
    for batch in dclp_i.chunks(256) {
        let files = read_batch(&mut zip, batch);
        let parsed: Vec<Option<DocInput>> = files
            .into_par_iter()
            .map(|b| {
                let mut t = parse_tei_opts(&b, false, EPIDOC).ok()?;
                if t.passages.is_empty() {
                    return None;
                }
                let lang = epidoc_lang(&mut t.passages)?;
                let id = idno(&t, "TM").or_else(|| idno(&t, "filename"))?.to_string();
                let title = cap_title(
                    &match (t.title.is_empty(), t.body_title.is_empty()) {
                        (false, false) => format!("{} — {}", t.title, t.body_title),
                        (false, true) => t.title.clone(),
                        (true, false) => t.body_title.clone(),
                        _ => format!("DCLP {}", id),
                    },
                    150,
                );
                let author = "Literary papyri (DCLP)";
                let urn = format!("ext:dclp:{}", id);
                let mut doc = Doc {
                    urn: urn.clone(),
                    work_urn: urn,
                    group_urn: "ext:dclp".into(),
                    author: author.into(),
                    author_orig: author.into(),
                    title,
                    edition: "Digital Corpus of Literary Papyri (papyri.info)".into(),
                    lang: lang.into(),
                    license: "CC BY 3.0".into(),
                    source: source_id.into(),
                    ..Default::default()
                };
                apply_dates(&mut doc, t.date_from, t.date_to);
                let pi = biblio::papyrus_info(&b);
                doc.source_desc = pi.source.citation;
                doc.source_link = pi.source.links;
                doc.editions_doc = pi.others.join(biblio::SEP);
                Some(DocInput { meta: doc, passages: std::mem::take(&mut t.passages) })
            })
            .collect();
        docs.extend(parsed.into_iter().flatten());
        done += batch.len() as u64;
        prog.set("reading texts", done, total, &format!("Reading literary papyri: {} of {}", done, total));
    }

    // 4. translations, matched to the documentary papyri by HGV number
    for batch in tr_i.chunks(256) {
        let files = read_batch(&mut zip, batch);
        let parsed: Vec<Option<(String, String, String, String)>> = files
            .into_par_iter()
            .map(|b| {
                let t = parse_tei_opts(&b, true, EPIDOC).ok()?;
                let hgv_id = idno(&t, "HGV").and_then(|v| v.split_whitespace().next()).map(str::to_string).or_else(|| idno(&t, "filename").map(|f| f.split('-').next().unwrap_or(f).to_string()))?;
                let mut text = t.passages.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join(" ");
                if text.trim().is_empty() {
                    text = t.translation.clone();
                }
                if text.trim().is_empty() {
                    return None;
                }
                // most papyri.info translations are English, but some are Italian, German, French ...
                let lang = norm_lang(&t.body_lang);
                Some((hgv_id, text, t.editor.clone(), if lang.is_empty() { "eng".to_string() } else if lang == "en" { "eng".to_string() } else { lang }))
            })
            .collect();
        for (n, (hgv_id, text, editor, lang)) in parsed.into_iter().flatten().enumerate() {
            if let Some(hybrid) = hgv_to_hybrid.get(&hgv_id) {
                let urn = format!("ext:ddbdp:{}", hybrid);
                let kind = if lang == "eng" { "English translation".to_string() } else { format!("Translation ({})", lang) };
                let edition = if editor.is_empty() { format!("{} (papyri.info)", kind) } else { format!("{}: {}", kind, editor) };
                let mut d = inline_translation(&format!("{}#{}-{}", urn, hgv_id, n), &urn, &format!("Translation of {}", hybrid), "Documentary papyri (DDbDP)", source_id, &text, &lang, &edition, "CC BY 3.0");
                d.meta.urn = format!("{}#tr{}-{}", urn, hgv_id, n);
                docs.push(d);
            }
        }
        done += batch.len() as u64;
        prog.set("reading translations", done, total, &format!("Reading translations: {} of {}", done, total));
    }
    Ok(docs)
}

pub fn finish_corpus(id: &str, name: &str, description: &str, license: &str, attribution: &str, docs: Vec<DocInput>, prog: &Progress) -> Result<Corpus, String> {
    if docs.is_empty() {
        return Err("No readable texts were found. Supported: TEI/EpiDoc XML, .txt and .pdf files.".into());
    }
    let n_docs = docs.len();
    prog.set("indexing", 0, n_docs as u64, &format!("Building the search index for {} texts ...", n_docs));
    let c = build_corpus(id, name, description, license, attribution, docs, &|stage, d, t| {
        prog.set(stage, d, t, &format!("Building the search index: {} of {} texts", d, t));
    });
    Ok(c)
}

pub fn install_source(def: &SourceDef, authors: &AuthorDb, data_dir: &Path, prog: &Progress) -> Result<Corpus, String> {
    if def.kind == SourceKind::Dss {
        return Err("The Dead Sea Scrolls are installed through dss::install".into());
    }
    let zip_path = data_dir.join("downloads").join(format!("{}.zip", def.id));
    prog.set("downloading", 0, 0, &format!("Downloading {} ...", def.name));
    download(&github_zip_url(def.repo, def.branch), &zip_path, prog, def.name)?;
    let docs = match def.kind {
        SourceKind::Cts => import_zip(&zip_path, authors, def.id, LocalDefaults::default(), prog, true)?,
        SourceKind::Isicily => import_isicily_zip(&zip_path, def.id, prog)?,
        SourceKind::Papyri => import_papyri_zip(&zip_path, def.id, prog)?,
        SourceKind::Dss => return Err("The Dead Sea Scrolls are installed through dss::install".into()),
    };
    let c = finish_corpus(def.id, def.name, def.description, def.license, def.attribution, docs, prog)?;
    let _ = std::fs::remove_file(&zip_path);
    Ok(c)
}

/// Download any public GitHub repository that uses the CTS layout (data/<group>/<work>/...).
pub fn install_github_repo(repo: &str, branch: &str, authors: &AuthorDb, data_dir: &Path, prog: &Progress) -> Result<Corpus, String> {
    let repo = repo.trim().trim_start_matches("https://github.com/").trim_matches('/');
    if repo.split('/').count() != 2 || repo.contains(' ') {
        return Err("Enter the repository as owner/name, for example OpenGreekAndLatin/csel-dev".into());
    }
    let id = format!("gh-{}", crate::textimport::slug(repo));
    let zip_path = data_dir.join("downloads").join(format!("{}.zip", id));
    download(&github_zip_url(repo, if branch.is_empty() { "master" } else { branch }), &zip_path, prog, repo)?;
    let docs = import_zip(&zip_path, authors, &id, LocalDefaults::default(), prog, true)?;
    let name = format!("GitHub: {}", repo);
    let attribution = format!("Texts from https://github.com/{}. Check the repository's licence before reuse.", repo);
    let c = finish_corpus(&id, &name, "Custom GitHub repository", "see repository", &attribution, docs, prog)?;
    let _ = std::fs::remove_file(&zip_path);
    Ok(c)
}

/// LSJ and Lewis & Short from the Perseus Digital Library (CC BY-SA), for the meanings in the reader.
fn add_lexica(data_dir: &Path, prog: &Progress, m: &mut MorphBuilder) -> Result<(), String> {
    let zip_path = data_dir.join("downloads").join("lexica.zip");
    prog.set("downloading", 0, 0, "Downloading the dictionaries ...");
    download(&github_zip_url("PerseusDL/lexica", "master"), &zip_path, prog, "PerseusDL/lexica")?;
    let f = std::fs::File::open(&zip_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| e.to_string())?;
    let mut files = 0;
    for k in 0..zip.len() {
        if let Ok(mut e) = zip.by_index(k) {
            let greek = e.name().contains("/grc/lsj/") && e.name().ends_with(".xml");
            let latin = e.name().ends_with("/lat.ls.perseus-eng2.xml");
            if greek || latin {
                prog.set("processing", k as u64, 0, "Reading the dictionaries ...");
                let mut s = String::new();
                if e.read_to_string(&mut s).is_ok() {
                    m.add_lexicon(&s, greek);
                    files += 1;
                } else {
                    prog.warn(format!("Could not read {}", e.name()));
                }
            }
        }
    }
    let _ = std::fs::remove_file(&zip_path);
    if files == 0 {
        return Err("no dictionary files found in the download".into());
    }
    Ok(())
}

pub fn install_lemmas(data_dir: &Path, prog: &Progress) -> Result<LemmaDb, String> {
    let mut b = LemmaBuilder::default();
    let mut m = MorphBuilder::default();
    let mut used = Vec::new();
    for (i, repo) in LEMMA_REPOS.iter().enumerate() {
        let zip_path = data_dir.join("downloads").join(format!("lemma{}.zip", i));
        prog.set("downloading", i as u64, LEMMA_REPOS.len() as u64, &format!("Downloading {} ...", repo));
        download(&github_zip_url(repo, "master"), &zip_path, prog, repo)?;
        let f = std::fs::File::open(&zip_path).map_err(|e| e.to_string())?;
        let mut zip = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| e.to_string())?;
        for k in 0..zip.len() {
            if let Ok(mut e) = zip.by_index(k) {
                let is_conllu = e.name().ends_with(".conllu");
                let is_morphgnt = e.name().ends_with("-morphgnt.txt");
                if is_conllu || is_morphgnt {
                    let mut s = String::new();
                    if e.read_to_string(&mut s).is_ok() {
                        if is_morphgnt {
                            b.add_morphgnt(&s);
                            m.add_morphgnt(&s);
                        } else {
                            b.add_conllu(&s);
                            m.add_conllu(&s);
                        }
                    }
                }
            }
        }
        used.push(format!(
            "{}{}",
            repo.rsplit('/').next().unwrap_or(repo),
            if repo.starts_with("morphgnt/") { " (MorphGNT)" } else { " (Universal Dependencies)" }
        ));
        let _ = std::fs::remove_file(&zip_path);
        prog.set("processing", (i + 1) as u64, LEMMA_REPOS.len() as u64, &format!("Processed {}", repo));
    }
    let db = b.finish(used);
    db.save(&data_dir.join("lemmas.bin"))?;
    // a missing dictionary must not cost the user the lemma data and the grammar
    if let Err(e) = add_lexica(data_dir, prog, &mut m) {
        prog.warn(format!("Dictionary meanings were not installed: {}", e));
    }
    m.finish().save(&data_dir.join("morph.bin"))?;
    Ok(db)
}
