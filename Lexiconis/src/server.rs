//! Local web server. It listens on 127.0.0.1 only; the page and the program talk through a small JSON API.

use crate::app::App;
use crate::export;
use crate::search::{build_hit, run_search, Query};
use crate::textimport::LocalDefaults;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::Read;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tiny_http::{Header, Method, Request, Response, Server};

const INDEX_HTML: &str = include_str!("../web/index.html");
const APP_JS: &str = include_str!("../web/app.js");
const STYLE_CSS: &str = include_str!("../web/style.css");

const MAX_DISPLAY_HITS: usize = 50_000;
const MAX_EXPORT_HITS: usize = 100_000;
const MAX_UPLOAD: u64 = 400 * 1024 * 1024;

type Resp = Response<std::io::Cursor<Vec<u8>>>;

fn header(k: &str, v: &str) -> Header {
    Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap()
}

fn respond(status: u16, ctype: &str, body: Vec<u8>) -> Resp {
    Response::from_data(body)
        .with_status_code(status)
        .with_header(header("Content-Type", ctype))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Content-Type-Options", "nosniff"))
}

fn json_resp<T: Serialize>(status: u16, v: &T) -> Resp {
    respond(status, "application/json; charset=utf-8", serde_json::to_vec(v).unwrap_or_default())
}

fn err(status: u16, msg: &str) -> Resp {
    json_resp(status, &json!({ "error": msg }))
}

fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(v) => {
                        out.push(v);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_param(url: &str, key: &str) -> Option<String> {
    let q = url.split_once('?')?.1;
    for kv in q.split('&') {
        if let Some((k, v)) = kv.split_once('=') {
            if k == key {
                return Some(url_decode(v));
            }
        }
    }
    None
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct LocalReq {
    path: String,
    batch: String,
    name: String,
    lang: String,
    author: String,
    title: String,
    split: String,
    date_from: Option<i32>,
    date_to: Option<i32>,
}

impl LocalReq {
    fn defaults(&self) -> LocalDefaults {
        LocalDefaults {
            lang: if self.lang.is_empty() { "auto".into() } else { self.lang.clone() },
            author: self.author.clone(),
            title: self.title.clone(),
            split: if self.split.is_empty() { "auto".into() } else { self.split.clone() },
            date_from: self.date_from,
            date_to: self.date_to,
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct IdReq {
    id: String,
    repo: String,
    branch: String,
}

#[derive(Serialize)]
struct SearchResp<'a> {
    total: usize,
    truncated: bool,
    scanned: usize,
    ms: u128,
    offset: usize,
    hits: Vec<crate::search::Hit>,
    facets: &'a crate::search::Facets,
    expansions: &'a [crate::search::ExpansionOut],
    notes: &'a [String],
}

fn safe_name(s: &str) -> String {
    let base = s.rsplit(['/', '\\']).next().unwrap_or(s);
    let cleaned: String = base.chars().filter(|c| !c.is_control() && !matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|')).collect();
    let cleaned = cleaned.trim_matches('.').to_string();
    if cleaned.is_empty() {
        "file".into()
    } else {
        cleaned
    }
}

fn handle(app: &Arc<App>, req: &mut Request, port: u16) -> Resp {
    let method = req.method().clone();
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("/").to_string();

    // protect against DNS rebinding and cross-site requests
    let host_ok = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Host"))
        .map(|h| {
            let v = h.value.as_str();
            v == format!("127.0.0.1:{}", port) || v == format!("localhost:{}", port)
        })
        .unwrap_or(false);
    if !host_ok {
        return err(403, "forbidden host");
    }
    if method == Method::Post && !req.headers().iter().any(|h| h.field.equiv("X-GLS")) {
        return err(403, "missing header");
    }

    match (&method, path.as_str()) {
        (Method::Get, "/") | (Method::Get, "/index.html") => respond(200, "text/html; charset=utf-8", INDEX_HTML.as_bytes().to_vec()),
        (Method::Get, "/app.js") => respond(200, "application/javascript; charset=utf-8", APP_JS.as_bytes().to_vec()),
        (Method::Get, "/style.css") => respond(200, "text/css; charset=utf-8", STYLE_CSS.as_bytes().to_vec()),
        (Method::Get, "/api/status") => json_resp(200, &app.status()),
        (Method::Get, "/api/progress") => json_resp(200, &app.progress.snapshot()),
        (Method::Get, "/api/authors") => {
            let lib = app.lib.read().unwrap();
            let mut m: std::collections::BTreeMap<String, usize> = Default::default();
            for c in &lib.corpora {
                for d in c.docs.iter().filter(|d| !d.is_translation) {
                    *m.entry(d.author.clone()).or_default() += 1;
                }
            }
            let v: Vec<String> = m.into_keys().collect();
            json_resp(200, &v)
        }
        (Method::Get, "/api/morph") => {
            let word = query_param(&url, "word").unwrap_or_default();
            let lib = app.lib.read().unwrap();
            match &lib.morph {
                Some(m) => json_resp(200, &json!({ "installed": true, "entries": m.lookup(&word) })),
                None => json_resp(200, &json!({ "installed": false, "entries": [] })),
            }
        }
        (Method::Get, "/api/passage") => {
            let id = query_param(&url, "corpus").unwrap_or_default();
            let pid: u32 = query_param(&url, "pid").and_then(|s| s.parse().ok()).unwrap_or(0);
            let radius: u32 = query_param(&url, "radius").and_then(|s| s.parse().ok()).unwrap_or(5).min(60);
            let lib = app.lib.read().unwrap();
            let Some(ci) = lib.corpus_index(&id) else { return err(404, "unknown collection") };
            let c = &lib.corpora[ci];
            if pid as usize >= c.passages.len() {
                return err(404, "unknown passage");
            }
            let d = &c.docs[c.passages[pid as usize].doc as usize];
            let lo = pid.saturating_sub(radius).max(d.p_start);
            let hi = (pid + radius + 1).min(d.p_end);
            let passages: Vec<_> = (lo..hi)
                .map(|p| json!({"pid": p, "ref": c.pass_ref(p), "text": c.pass_text(p), "center": p == pid, "lang": crate::search::lang_name(c.passages[p as usize].lang)}))
                .collect();
            let mut seen = std::collections::HashSet::new();
            let mut trans = Vec::new();
            for p in lo..hi {
                if let Some(t) = lib.translation_for(&d.work_urn, c.pass_ref(p)) {
                    if seen.insert(t.reference.clone()) {
                        trans.push(json!({"ref": t.reference, "text": t.text, "label": t.label, "for_pid": p}));
                    }
                }
            }
            let center_ref = c.pass_ref(pid).to_string();
            json_resp(
                200,
                &json!({
                    "corpus": id,
                    "author": d.author, "title": d.title, "date": if d.has_date { d.date_label.clone() } else { String::new() },
                    "edition": d.edition, "license": d.license, "urn": d.urn, "lang": d.lang,
                    "scaife": crate::search::external_link(&d.urn, &center_ref).0, "link_label": crate::search::external_link(&d.urn, &center_ref).1,
                    "first": lo > d.p_start, "last": hi < d.p_end,
                    "prev_pid": lo.saturating_sub(radius * 2 + 1).max(d.p_start), "next_pid": (hi + radius).min(d.p_end - 1),
                    "passages": passages, "translations": trans,
                }),
            )
        }
        (Method::Post, "/api/search") => {
            let mut body = Vec::new();
            let _ = req.as_reader().take(1 << 20).read_to_end(&mut body);
            let mut q: Query = match serde_json::from_slice(&body) {
                Ok(q) => q,
                Err(e) => return err(400, &format!("bad request: {}", e)),
            };
            q.limit = q.limit.clamp(1, 500);
            q.context = q.context.clamp(1, 60);
            let lib = app.lib.read().unwrap();
            match run_search(&lib, &q, MAX_DISPLAY_HITS) {
                Ok(p) => {
                    let end = (q.offset + q.limit).min(p.raw.len());
                    let start = q.offset.min(end);
                    let hits: Vec<_> = p.raw[start..end].iter().map(|r| build_hit(&lib, r, q.context, q.translations)).collect();
                    json_resp(
                        200,
                        &SearchResp { total: p.raw.len(), truncated: p.truncated, scanned: p.scanned, ms: p.ms, offset: start, hits, facets: &p.facets, expansions: &p.expansions, notes: &p.notes },
                    )
                }
                Err(e) => err(400, &e),
            }
        }
        (Method::Post, "/api/export") => {
            let mut body = Vec::new();
            let _ = req.as_reader().take(1 << 20).read_to_end(&mut body);
            let mut q: Query = match serde_json::from_slice(&body) {
                Ok(q) => q,
                Err(e) => return err(400, &format!("bad request: {}", e)),
            };
            q.context = q.context.clamp(1, 60);
            let format = query_param(&url, "format").unwrap_or_else(|| "xlsx".into());
            let lib = app.lib.read().unwrap();
            match run_search(&lib, &q, MAX_EXPORT_HITS) {
                Ok(p) => {
                    let hits: Vec<_> = p.raw.iter().map(|r| build_hit(&lib, r, q.context, q.translations)).collect();
                    if format == "csv" {
                        respond(200, "text/csv; charset=utf-8", export::to_csv(&hits))
                    } else {
                        let sources: Vec<(String, String, String)> = lib
                            .corpora
                            .iter()
                            .filter(|c| hits.iter().any(|h| h.corpus_id == c.id))
                            .map(|c| (c.name.clone(), c.license.clone(), c.attribution.clone()))
                            .collect();
                        match export::to_xlsx(&hits, &q, &sources) {
                            Ok(b) => respond(200, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", b),
                            Err(e) => err(500, &e),
                        }
                    }
                }
                Err(e) => err(400, &e),
            }
        }
        (Method::Post, "/api/install") => {
            let r: IdReq = read_json(req);
            match app.job_install_source(&r.id) {
                Ok(()) => json_resp(200, &json!({"ok": true})),
                Err(e) => err(409, &e),
            }
        }
        (Method::Post, "/api/install-github") => {
            let r: IdReq = read_json(req);
            match app.job_install_github(r.repo, r.branch) {
                Ok(()) => json_resp(200, &json!({"ok": true})),
                Err(e) => err(409, &e),
            }
        }
        (Method::Post, "/api/install-lemmas") => match app.job_install_lemmas() {
            Ok(()) => json_resp(200, &json!({"ok": true})),
            Err(e) => err(409, &e),
        },
        (Method::Post, "/api/remove") => {
            let r: IdReq = read_json(req);
            if app.busy.load(Ordering::SeqCst) {
                return err(409, "Wait for the running job to finish.");
            }
            match app.remove_corpus(&r.id) {
                Ok(()) => json_resp(200, &json!({"ok": true})),
                Err(e) => err(500, &e),
            }
        }
        (Method::Post, "/api/remove-lemmas") => {
            app.remove_lemmas();
            json_resp(200, &json!({"ok": true}))
        }
        (Method::Post, "/api/import-local") => {
            let r: LocalReq = read_json(req);
            let defaults = r.defaults();
            match app.job_import_local(std::path::PathBuf::from(r.path.trim()), r.name, defaults) {
                Ok(()) => json_resp(200, &json!({"ok": true})),
                Err(e) => err(409, &e),
            }
        }
        (Method::Post, "/api/stage") => {
            let batch = safe_name(&query_param(&url, "batch").unwrap_or_default());
            let name = safe_name(&query_param(&url, "name").unwrap_or_default());
            let dir = app.data_dir.join("staging").join(&batch);
            if std::fs::create_dir_all(&dir).is_err() {
                return err(500, "cannot create staging folder");
            }
            let mut body = Vec::new();
            if req.as_reader().take(MAX_UPLOAD).read_to_end(&mut body).is_err() {
                return err(400, "upload failed");
            }
            match std::fs::write(dir.join(&name), body) {
                Ok(()) => json_resp(200, &json!({"ok": true})),
                Err(e) => err(500, &e.to_string()),
            }
        }
        (Method::Post, "/api/import-staged") => {
            let r: LocalReq = read_json(req);
            let dir = app.data_dir.join("staging").join(safe_name(&r.batch));
            let defaults = r.defaults();
            match app.job_import_local(dir.clone(), r.name, defaults) {
                Ok(()) => json_resp(200, &json!({"ok": true})),
                Err(e) => err(409, &e),
            }
        }
        (Method::Post, "/api/quit") => {
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(300));
                std::process::exit(0);
            });
            json_resp(200, &json!({"ok": true}))
        }
        _ => err(404, "not found"),
    }
}

fn read_json<T: for<'de> Deserialize<'de> + Default>(req: &mut Request) -> T {
    let mut body = Vec::new();
    let _ = req.as_reader().take(1 << 20).read_to_end(&mut body);
    serde_json::from_slice(&body).unwrap_or_default()
}

pub fn serve(app: Arc<App>, preferred_port: u16, open_browser: bool) -> Result<(), String> {
    let mut port = preferred_port;
    let server = loop {
        match Server::http(format!("127.0.0.1:{}", port)) {
            Ok(s) => break s,
            Err(e) => {
                if port < preferred_port + 20 {
                    port += 1;
                } else {
                    return Err(format!("cannot start the local server: {}", e));
                }
            }
        }
    };
    let url = format!("http://127.0.0.1:{}/", port);
    println!("Lexiconis is running at {}", url);
    println!("Data folder: {}", app.data_dir.display());
    println!("Keep this window open while you use the program. Close it (or press Ctrl+C) to quit.");
    {
        let a = app.clone();
        std::thread::spawn(move || a.load_all());
    }
    if open_browser {
        open_url(&url);
    }
    let server = Arc::new(server);
    for mut request in server.incoming_requests() {
        let app = app.clone();
        std::thread::spawn(move || {
            let resp = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(&app, &mut request, port)))
                .unwrap_or_else(|_| err(500, "internal error"));
            let _ = request.respond(resp);
        });
    }
    Ok(())
}

pub fn open_url(url: &str) {
    use std::process::Command;
    #[cfg(target_os = "windows")]
    let r = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    #[cfg(target_os = "macos")]
    let r = Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = Command::new("xdg-open").arg(url).spawn();
    if r.is_err() {
        println!("Open this address in your browser: {}", url);
    }
}
