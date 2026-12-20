//! Lexiconis: an offline search tool for Greek and Latin primary sources.

// On Windows the desktop window should not open a console window behind it.
#![cfg_attr(all(windows, feature = "gui", not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod authors;
mod biblio;
mod corpus;
mod cts;
mod dss;
mod editions;
mod export;
#[cfg(feature = "gui")]
mod gui;
mod lemmas;
mod morph;
mod library;
mod norm;
mod search;
mod server;
mod sources;
mod tei;
mod textimport;

use app::{default_data_dir, App};
use std::path::PathBuf;

const HELP: &str = "Lexiconis

USAGE
  glsearch                       open the program window
  glsearch --web                 use your web browser instead of the window
  glsearch --port 8765           (with --web) use a different port
  glsearch --no-browser          (with --web) do not open the browser automatically
  glsearch --data-dir FOLDER     keep downloaded texts and indexes in FOLDER

COMMAND LINE TOOLS (optional)
  glsearch download <first1k|perseus-greek|perseus-latin|dss|owner/repo>
  glsearch lemmas                          download lemma data (all forms of a word)
  glsearch docs                            list every installed text (tab-separated)
  glsearch import-dir FOLDER [--name NAME] [--lang grc|lat|heb|arc|auto] [--author NAME]
  glsearch search WORDS [--mode exact|prefix|suffix|contains|regex|lemma]
                        [--multi phrase|near|all|any] [--lang both|grc|lat|heb|arc] [--limit N]
                        [--prefixes] [--recon all|skip_full|skip_any]
  glsearch --version
";

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn has(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn run_job(app: &std::sync::Arc<App>, started: Result<(), String>) -> i32 {
    if let Err(e) = started {
        eprintln!("error: {}", e);
        return 1;
    }
    let mut last = String::new();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let s = app.progress.snapshot();
        if s.message != last {
            println!("{}", s.message);
            last = s.message.clone();
        }
        if s.finished {
            for w in &s.warnings {
                println!("warning: {}", w);
            }
            if let Some(e) = s.error {
                eprintln!("error: {}", e);
                return 1;
            }
            println!("Done.");
            return 0;
        }
    }
}

#[cfg(windows)]
fn attach_parent_console() {
    // A "windows" subsystem program has no console; reuse the one of the terminal it was started from.
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
    }
    unsafe {
        AttachConsole(0xFFFF_FFFF);
    }
}
#[cfg(not(windows))]
fn attach_parent_console() {}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        attach_parent_console();
    }
    if has(&args, "--help") || has(&args, "-h") {
        print!("{}", HELP);
        return;
    }
    if has(&args, "--version") {
        println!("glsearch {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let data_dir = flag(&args, "--data-dir").map(PathBuf::from).unwrap_or_else(default_data_dir);
    let app = App::new(data_dir);
    // positional arguments (everything that is not a --flag or a flag's value)
    let mut pos: Vec<String> = Vec::new();
    let mut skip = false;
    for a in &args {
        if skip {
            skip = false;
        } else if a.starts_with("--") {
            skip = !matches!(a.as_str(), "--no-browser" | "--web" | "--diacritics" | "--enclitics" | "--elision" | "--prefixes");
        } else {
            pos.push(a.clone());
        }
    }
    let cmd = pos.first().map(|s| s.as_str()).unwrap_or("serve");
    let code = match cmd {
        "download" => {
            let Some(what) = pos.get(1) else {
                eprintln!("usage: glsearch download <first1k|perseus-greek|perseus-latin|dss|owner/repo>");
                std::process::exit(2);
            };
            if sources::SOURCES.iter().any(|s| s.id == what) {
                run_job(&app, app.job_install_source(what))
            } else {
                run_job(&app, app.job_install_github(what.clone(), flag(&args, "--branch").unwrap_or_default()))
            }
        }
        "lemmas" => run_job(&app, app.job_install_lemmas()),
        "import-dir" => {
            let Some(dir) = pos.get(1) else {
                eprintln!("usage: glsearch import-dir FOLDER");
                std::process::exit(2);
            };
            let d = textimport::LocalDefaults {
                lang: flag(&args, "--lang").unwrap_or_else(|| "auto".into()),
                author: flag(&args, "--author").unwrap_or_default(),
                title: flag(&args, "--title").unwrap_or_default(),
                split: "auto".into(),
                date_from: None,
                date_to: None,
            };
            run_job(&app, app.job_import_local(PathBuf::from(dir), flag(&args, "--name").unwrap_or_default(), d))
        }
        "import-zip" => {
            let Some(file) = pos.get(1) else {
                eprintln!("usage: glsearch import-zip FILE.zip [--id ID] [--name NAME]");
                std::process::exit(2);
            };
            let name = flag(&args, "--name").unwrap_or_else(|| "Imported zip".into());
            let id = flag(&args, "--id").unwrap_or_else(|| format!("local-{}", textimport::slug(&name)));
            let file = PathBuf::from(file);
            let started = app.spawn_job(&format!("Importing {}", name), move |app| {
                let docs = sources::import_zip(&file, &app.authors, &id, textimport::LocalDefaults::default(), &app.progress, false)?;
                let c = sources::finish_corpus(&id, &name, "Imported archive", "see source", "Texts imported from an archive.", docs, &app.progress)?;
                app.add_corpus(c)
            });
            run_job(&app, started)
        }
        "docs" => {
            // list every installed text as tab-separated values
            app.load_all();
            let lib = app.lib.read().unwrap();
            println!("collection\turn\tauthor\ttitle\tlang\ttranslation\tdate\twords\tfirst_ref\tlast_ref\tsource_edition\tsource_link\tfile_lists_editions");
            for c in &lib.corpora {
                for d in &c.docs {
                    let (a, b) = (d.p_start, d.p_end);
                    let (fr, lr) = if b > a { (c.pass_ref(a), c.pass_ref(b - 1)) } else { ("", "") };
                    println!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", c.id, d.urn, d.author, d.title, d.lang, d.is_translation, if d.has_date { d.date_label.as_str() } else { "" }, d.words, fr, lr, d.source_desc.replace('\n', " | "), d.source_link.replace('\n', " | "), d.editions_doc.replace('\n', " | "));
                }
            }
            0
        }
        "search" => {
            app.load_all();
            let words: Vec<String> = pos[1..].to_vec();
            let mut q = search::Query { q: words.join(" "), ..Default::default() };
            if let Some(m) = flag(&args, "--mode") {
                q.mode = m;
            }
            if let Some(m) = flag(&args, "--multi") {
                q.multi = m;
            }
            if let Some(m) = flag(&args, "--lang") {
                q.lang = m;
            }
            if let Some(m) = flag(&args, "--near") {
                q.near = m.parse().unwrap_or(10);
            }
            q.diacritics = has(&args, "--diacritics");
            q.enclitics = has(&args, "--enclitics");
            q.elision = has(&args, "--elision");
            q.prefixes = has(&args, "--prefixes");
            if let Some(m) = flag(&args, "--recon") {
                q.recon = m;
            }
            let limit: usize = flag(&args, "--limit").and_then(|s| s.parse().ok()).unwrap_or(20);
            let lib = app.lib.read().unwrap();
            match search::run_search(&lib, &q, 50_000) {
                Ok(p) => {
                    println!("{} matches ({} ms, {} passages checked)", p.raw.len(), p.ms, p.scanned);
                    for n in &p.notes {
                        println!("note: {}", n);
                    }
                    for e in &p.expansions {
                        println!("lemma {}: {}", e.lemma, e.forms.join(", "));
                    }
                    for r in p.raw.iter().take(limit) {
                        let h = search::build_hit(&lib, r, 6, true);
                        println!("\n{}  [{}; {}]", h.citation, h.lang, if h.date.is_empty() { "undated".to_string() } else { h.date.clone() });
                        println!("  {} «{}» {}", h.left, h.hit, h.right);
                        if let Some(t) = &h.translation {
                            let short: String = t.text.chars().take(160).collect();
                            println!("  translation ({}): {}", t.reference, short);
                        }
                    }
                    0
                }
                Err(e) => {
                    eprintln!("error: {}", e);
                    1
                }
            }
        }
        _ => {
            let want_web = has(&args, "--web") || !cfg!(feature = "gui");
            #[cfg(feature = "gui")]
            if !want_web {
                match gui::run(app.clone()) {
                    Ok(()) => std::process::exit(0),
                    Err(e) => {
                        attach_parent_console();
                        eprintln!("The program window could not be opened ({}). Starting the browser version instead.", e);
                    }
                }
            }
            let _ = want_web;
            let port: u16 = flag(&args, "--port").and_then(|s| s.parse().ok()).unwrap_or(8765);
            match server::serve(app, port, !has(&args, "--no-browser")) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("error: {}", e);
                    1
                }
            }
        }
    };
    std::process::exit(code);
}
