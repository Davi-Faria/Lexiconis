//! Shared application state used by both the web server and the command line.

use crate::authors::AuthorDb;
use crate::editions::EditionDb;
use crate::corpus::Corpus;
use crate::lemmas::LemmaDb;
use crate::morph::MorphDb;
use crate::library::Library;
use crate::sources::{self, Progress, SOURCES};
use crate::textimport::{slug, LocalDefaults};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

pub struct App {
    pub data_dir: PathBuf,
    pub lib: RwLock<Library>,
    pub progress: Progress,
    pub authors: Arc<AuthorDb>,
    pub busy: AtomicBool,
    pub loading: AtomicBool,
}

#[derive(Serialize)]
pub struct Installed {
    pub docs: usize,
    pub translations: usize,
    pub words: u64,
    pub built: String,
}

#[derive(Serialize)]
pub struct SourceStatus {
    pub id: String,
    pub name: String,
    pub description: String,
    pub license: String,
    pub size_hint: String,
    pub kind: String,
    pub installed: Option<Installed>,
}

#[derive(Serialize)]
pub struct Status {
    pub sources: Vec<SourceStatus>,
    pub lemmas: Option<String>,
    pub busy: bool,
    pub loading: bool,
    pub data_dir: String,
    pub pdf_support: bool,
    pub version: String,
}

pub fn default_data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("GLS_DATA_DIR") {
        return PathBuf::from(d);
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(a) = std::env::var("APPDATA") {
            return PathBuf::from(a).join("GreekLatinSearch");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(h) = std::env::var("HOME") {
            return PathBuf::from(h).join("Library/Application Support/GreekLatinSearch");
        }
    }
    if let Ok(x) = std::env::var("XDG_DATA_HOME") {
        return PathBuf::from(x).join("greek-latin-search");
    }
    if let Ok(h) = std::env::var("HOME") {
        return PathBuf::from(h).join(".local/share/greek-latin-search");
    }
    PathBuf::from("glsearch-data")
}

impl App {
    pub fn new(data_dir: PathBuf) -> Arc<App> {
        let _ = std::fs::create_dir_all(data_dir.join("corpora"));
        let user_csv = std::fs::read_to_string(data_dir.join("authors.csv")).ok();
        let authors = Arc::new(AuthorDb::load(user_csv.as_deref()));
        let user_editions = std::fs::read_to_string(data_dir.join("editions.csv")).ok();
        let editions = Arc::new(EditionDb::load(user_editions.as_deref()));
        Arc::new(App {
            data_dir,
            lib: RwLock::new(Library::new(authors.clone(), editions)),
            progress: Progress::default(),
            authors,
            busy: AtomicBool::new(false),
            loading: AtomicBool::new(false),
        })
    }

    pub fn corpus_path(&self, id: &str) -> PathBuf {
        self.data_dir.join("corpora").join(format!("{}.idx", id))
    }

    pub fn load_all(&self) {
        self.loading.store(true, Ordering::SeqCst);
        let mut loaded: Vec<Arc<Corpus>> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(self.data_dir.join("corpora")) {
            let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().map_or(false, |x| x == "idx")).collect();
            paths.sort();
            for p in paths {
                match Corpus::load(&p) {
                    Ok(c) => loaded.push(Arc::new(c)),
                    Err(e) => eprintln!("warning: {}", e),
                }
            }
        }
        let lemmas = LemmaDb::load(&self.data_dir.join("lemmas.bin")).ok().map(Arc::new);
        let lemmas_dss = LemmaDb::load(&self.data_dir.join("lemmas-dss.bin")).ok().map(Arc::new);
        let morph = MorphDb::load(&self.data_dir.join("morph.bin")).ok().map(Arc::new);
        {
            let mut lib = self.lib.write().unwrap();
            lib.morph = morph;
            lib.corpora = loaded;
            lib.lemmas = lemmas;
            lib.lemmas_dss = lemmas_dss;
            lib.refresh();
        }
        self.loading.store(false, Ordering::SeqCst);
    }

    pub fn add_corpus(&self, c: Corpus) -> Result<(), String> {
        c.save(&self.corpus_path(&c.id))?;
        let c = Arc::new(c);
        let mut lib = self.lib.write().unwrap();
        if let Some(i) = lib.corpus_index(&c.id) {
            lib.corpora[i] = c;
        } else {
            lib.corpora.push(c);
        }
        lib.corpora.sort_by(|a, b| a.id.cmp(&b.id));
        lib.refresh();
        Ok(())
    }

    pub fn remove_corpus(&self, id: &str) -> Result<(), String> {
        let _ = std::fs::remove_file(self.corpus_path(id));
        let mut lib = self.lib.write().unwrap();
        lib.corpora.retain(|c| c.id != id);
        if id == sources::DSS_ID {
            // the lexemes belong to the collection
            let _ = std::fs::remove_file(self.data_dir.join("lemmas-dss.bin"));
            lib.lemmas_dss = None;
        }
        lib.refresh();
        Ok(())
    }

    pub fn set_lemmas(&self, db: LemmaDb) {
        self.lib.write().unwrap().lemmas = Some(Arc::new(db));
    }

    pub fn load_morph(&self) {
        let db = MorphDb::load(&self.data_dir.join("morph.bin")).ok().map(Arc::new);
        self.lib.write().unwrap().morph = db;
    }

    pub fn remove_lemmas(&self) {
        let _ = std::fs::remove_file(self.data_dir.join("morph.bin"));
        self.lib.write().unwrap().morph = None;
        let _ = std::fs::remove_file(self.data_dir.join("lemmas.bin"));
        self.lib.write().unwrap().lemmas = None;
    }

    pub fn status(&self) -> Status {
        let lib = self.lib.read().unwrap();
        let installed = |id: &str| {
            lib.corpora.iter().find(|c| c.id == id).map(|c| Installed {
                docs: c.docs.iter().filter(|d| !d.is_translation).count(),
                translations: c.docs.iter().filter(|d| d.is_translation).count(),
                words: c.total_words(),
                built: c.built.clone(),
            })
        };
        let mut sources: Vec<SourceStatus> = SOURCES
            .iter()
            .map(|s| SourceStatus {
                id: s.id.into(),
                name: s.name.into(),
                description: s.description.into(),
                license: s.license.into(),
                size_hint: s.size_hint.into(),
                kind: "builtin".into(),
                installed: installed(s.id),
            })
            .collect();
        for c in lib.corpora.iter() {
            if !SOURCES.iter().any(|s| s.id == c.id) {
                sources.push(SourceStatus {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    description: c.description.clone(),
                    license: c.license.clone(),
                    size_hint: String::new(),
                    kind: if c.id.starts_with("gh-") { "github".into() } else { "local".into() },
                    installed: installed(&c.id),
                });
            }
        }
        Status {
            sources,
            lemmas: lib.lemmas.as_ref().map(|l| format!("{} words from {} treebanks, built {}", l.tokens, l.sources.len(), l.built)),
            busy: self.busy.load(Ordering::SeqCst),
            loading: self.loading.load(Ordering::SeqCst),
            data_dir: self.data_dir.display().to_string(),
            pdf_support: cfg!(feature = "pdf"),
            version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }

    /// Run a long job on a background thread. Only one job at a time.
    pub fn spawn_job<F>(self: &Arc<Self>, task: &str, f: F) -> Result<(), String>
    where
        F: FnOnce(&Arc<App>) -> Result<(), String> + Send + 'static,
    {
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err("Another download or import is still running.".into());
        }
        self.progress.start(task);
        let app = self.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&app)));
            let err = match r {
                Ok(Ok(())) => None,
                Ok(Err(e)) => Some(e),
                Err(_) => Some("Internal error while importing (a text could not be processed).".to_string()),
            };
            app.progress.finish(err);
            app.busy.store(false, Ordering::SeqCst);
        });
        Ok(())
    }

    pub fn job_install_source(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let def = SOURCES.iter().find(|s| s.id == id).ok_or_else(|| format!("Unknown source {}", id))?;
        self.spawn_job(&format!("Installing {}", def.name), move |app| {
            if def.kind == sources::SourceKind::Dss {
                // Hebrew and Aramaic: the text and, with it, the lexemes for "all forms of the word"
                let (c, lex) = crate::dss::install(def, &app.data_dir, &app.progress)?;
                lex.save(&app.data_dir.join("lemmas-dss.bin"))?;
                app.add_corpus(c)?;
                app.lib.write().unwrap().lemmas_dss = Some(Arc::new(lex));
                return Ok(());
            }
            let c = sources::install_source(def, &app.authors, &app.data_dir, &app.progress)?;
            app.add_corpus(c)
        })
    }

    pub fn job_install_github(self: &Arc<Self>, repo: String, branch: String) -> Result<(), String> {
        self.spawn_job(&format!("Installing {}", repo), move |app| {
            let c = sources::install_github_repo(&repo, &branch, &app.authors, &app.data_dir, &app.progress)?;
            app.add_corpus(c)
        })
    }

    pub fn job_install_lemmas(self: &Arc<Self>) -> Result<(), String> {
        self.spawn_job("Installing lemma data", move |app| {
            let db = sources::install_lemmas(&app.data_dir, &app.progress)?;
            app.set_lemmas(db);
            app.load_morph();
            Ok(())
        })
    }

    pub fn job_import_local(self: &Arc<Self>, path: PathBuf, name: String, defaults: LocalDefaults) -> Result<(), String> {
        if !path.exists() {
            return Err(format!("{} does not exist", path.display()));
        }
        let name = if name.trim().is_empty() {
            path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "My texts".into())
        } else {
            name.trim().to_string()
        };
        self.spawn_job(&format!("Importing {}", name), move |app| {
            let id = format!("local-{}", slug(&name));
            let docs = if path.is_dir() {
                sources::import_dir(&path, &app.authors, &id, defaults, &app.progress)?
            } else if path.extension().map_or(false, |e| e.eq_ignore_ascii_case("zip")) {
                sources::import_zip(&path, &app.authors, &id, defaults, &app.progress, false)?
            } else {
                sources::import_files(&[path.clone()], &app.authors, &id, defaults, &app.progress)?
            };
            let c = sources::finish_corpus(&id, &name, "Your own texts", "user-supplied", "Texts supplied by the user.", docs, &app.progress)?;
            app.add_corpus(c)?;
            // uploaded files were only staged for this import
            if path.starts_with(app.data_dir.join("staging")) {
                let _ = std::fs::remove_dir_all(&path);
            }
            Ok(())
        })
    }
}
