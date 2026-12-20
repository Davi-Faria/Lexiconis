//! Native desktop window (egui / eframe). It uses the same search engine and text collections as the
//! browser interface, in the same process.

use crate::app::{App, Status};
use crate::export;
use crate::norm::is_hebrew_text;
use crate::search::{build_hit, run_search, Hit, Prepared, Query};
use crate::textimport::LocalDefaults;
use eframe::egui::{
    self,
    text::{LayoutJob, TextFormat},
    Color32, FontFamily, FontId, RichText,
};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use unicode_normalization::UnicodeNormalization;

/// Cardo (SIL Open Font License): designed for classicists; covers polytonic Greek and Latin with macrons.
const CARDO: &[u8] = include_bytes!("../assets/fonts/Cardo-Regular.ttf");
const MAX_DISPLAY_HITS: usize = 50_000;
const MAX_EXPORT_HITS: usize = 100_000;

const MODES: &[(&str, &str)] = &[
    ("exact", "Whole word (accents ignored)"),
    ("lemma", "All forms of the word (lemma)"),
    ("prefix", "Begins with"),
    ("suffix", "Ends with"),
    ("contains", "Contains"),
    ("regex", "Regular expression"),
];
const MULTIS: &[(&str, &str)] = &[
    ("phrase", "Exact phrase"),
    ("near", "Near each other"),
    ("all", "All in the same passage"),
    ("any", "Any of the words"),
];
const LANGS: &[(&str, &str)] = &[("both", "Any language"), ("grc", "Greek only"), ("lat", "Latin only"), ("heb", "Hebrew only"), ("arc", "Aramaic only")];
const RECONS: &[(&str, &str)] = &[("all", "Show everything"), ("skip_full", "Leave out words supplied in full"), ("skip_any", "Leave out any word with supplied letters")];
const HEBREW: &str = "א ב ג ד ה ו ז ח ט י כ ך ל מ ם נ ן ס ע פ ף צ ץ ק ר ש ת";
const SORTS: &[(&str, &str)] = &[("corpus", "Collection / author / work"), ("date", "Date"), ("author", "Author name")];
const SPLITS: &[(&str, &str)] = &[("auto", "Automatic"), ("paragraph", "By paragraph"), ("line", "By line")];
const LLANGS: &[(&str, &str)] = &[("auto", "Detect automatically"), ("grc", "Greek"), ("lat", "Latin"), ("heb", "Hebrew"), ("arc", "Aramaic")];
const GREEK: &str = "α β γ δ ε ζ η θ ι κ λ μ ν ξ ο π ρ σ τ υ φ χ ψ ω";
const MARKS: &[(&str, &str)] = &[
    ("\u{0301}", "acute"),
    ("\u{0300}", "grave"),
    ("\u{0342}", "circumflex"),
    ("\u{0313}", "smooth breathing"),
    ("\u{0314}", "rough breathing"),
    ("\u{0308}", "diaeresis"),
    ("\u{0345}", "iota subscript"),
];

fn classical() -> FontFamily {
    FontFamily::Name("classical".into())
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("cardo".to_owned(), Arc::new(egui::FontData::from_static(CARDO)));
    // the "classical" family: Cardo first, then the default fonts for anything Cardo lacks
    let mut classical_list = vec!["cardo".to_owned()];
    classical_list.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(classical(), classical_list);
    // ordinary interface text can show Greek too
    for fam in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts.families.entry(fam).or_default().push("cardo".to_owned());
    }
    ctx.set_fonts(fonts);
}

pub fn parse_year(s: &str) -> Result<Option<i32>, String> {
    let t = s.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let up = t.to_uppercase().replace('−', "-").replace('.', "");
    let (mut body, mut bc) = (up.as_str(), false);
    for suf in ["BCE", "BC"] {
        if let Some(b) = body.strip_suffix(suf) {
            body = b.trim();
            bc = true;
        }
    }
    for pre in ["AD", "CE"] {
        if let Some(b) = body.strip_prefix(pre) {
            body = b.trim();
        }
    }
    for suf in ["AD", "CE"] {
        if let Some(b) = body.strip_suffix(suf) {
            body = b.trim();
        }
    }
    let n: i32 = body.replace(' ', "").parse().map_err(|_| "Dates must be years such as -500, 500 BC or AD 200.".to_string())?;
    Ok(Some(if bc { -n.abs() } else { n }))
}

fn slug(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if c.is_alphanumeric() {
            o.push(c);
        } else if !o.ends_with('_') {
            o.push('_');
        }
    }
    o.trim_matches('_').chars().take(40).collect()
}

fn default_export_dir(data_dir: &std::path::Path) -> PathBuf {
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).ok().map(PathBuf::from);
    if let Some(h) = home {
        let d = h.join("Downloads");
        if d.is_dir() {
            return d;
        }
        return h;
    }
    data_dir.join("exports")
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Search,
    Sources,
    Help,
}

struct SearchData {
    prepared: Arc<Prepared>,
    hits: Vec<Hit>,
    q: Query,
}

enum Msg {
    Search(Result<SearchData, String>),
    Page(Vec<Hit>),
    Export(Result<String, String>),
}

struct View {
    prepared: Arc<Prepared>,
    hits: Vec<Hit>,
    q: Query,
    page: usize,
}

struct ReaderData {
    corpus: String,
    title: String,
    meta: String,
    scaife: String,
    link_label: String,
    lines: Vec<(String, String, bool)>,
    translations: Vec<(String, String, String)>,
    first: bool,
    last: bool,
    prev_pid: u32,
    next_pid: u32,
}

enum Action {
    Page(usize),
    Author(String),
    Work(String, String),
    Read(String, u32),
    Export(bool),
    OpenDir,
}

pub struct GuiApp {
    reader_full: bool,
    reader_size: f32,
    store_filter: u8,
    app: Arc<App>,
    tab: Tab,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    // form
    q: String,
    mode: String,
    multi: String,
    near: usize,
    lang: String,
    diacritics: bool,
    enclitics: bool,
    elision: bool,
    prefixes: bool,
    recon: String,
    authors: String,
    works: String,
    date_from: String,
    date_to: String,
    undated: bool,
    off_collections: HashSet<String>,
    context: usize,
    sort: String,
    per_page: usize,
    translations: bool,
    show_keyboard: bool,
    show_hebrew_kb: bool,
    // results
    searching: bool,
    error: Option<String>,
    view: Option<View>,
    export_dir: String,
    export_msg: Option<String>,
    exporting: bool,
    reader: Option<ReaderData>,
    reader_open: bool,
    // sources
    status: Option<(Instant, Status)>,
    source_msg: Option<String>,
    gh_repo: String,
    gh_branch: String,
    l_name: String,
    l_lang: String,
    l_author: String,
    l_title: String,
    l_split: String,
    l_from: String,
    l_to: String,
    l_path: String,
    // startup hooks used for automated screenshots (environment variables GLS_AUTOSEARCH, GLS_AUTOREAD)
    auto_search: Option<String>,
    auto_read: bool,
}

impl GuiApp {
    pub fn new(app: Arc<App>) -> GuiApp {
        let (tx, rx) = channel();
        let export_dir = default_export_dir(&app.data_dir).display().to_string();
        app.loading.store(true, std::sync::atomic::Ordering::SeqCst);
        {
            let a = app.clone();
            std::thread::spawn(move || a.load_all());
        }
        let tab = match std::env::var("GLS_TAB").as_deref() {
            Ok("sources") => Tab::Sources,
            Ok("help") => Tab::Help,
            _ => Tab::Search,
        };
        GuiApp {
            app,
            tab,
            tx,
            rx,
            q: String::new(),
            mode: "exact".into(),
            multi: "phrase".into(),
            near: 10,
            lang: "both".into(),
            diacritics: false,
            enclitics: false,
            elision: false,
            prefixes: false,
            recon: "all".into(),
            authors: String::new(),
            works: String::new(),
            date_from: String::new(),
            date_to: String::new(),
            undated: true,
            off_collections: HashSet::new(),
            context: 8,
            sort: "corpus".into(),
            per_page: 100,
            translations: true,
            show_keyboard: false,
            show_hebrew_kb: false,
            searching: false,
            error: None,
            view: None,
            export_dir,
            export_msg: None,
            exporting: false,
            reader: None,
            reader_open: false,
            reader_full: false,
            reader_size: 19.0,
            store_filter: 0,
            status: None,
            source_msg: None,
            gh_repo: String::new(),
            gh_branch: String::new(),
            l_name: String::new(),
            l_lang: "auto".into(),
            l_author: String::new(),
            l_title: String::new(),
            l_split: "auto".into(),
            l_from: String::new(),
            l_to: String::new(),
            l_path: String::new(),
            auto_search: std::env::var("GLS_AUTOSEARCH").ok(),
            auto_read: std::env::var("GLS_AUTOREAD").is_ok(),
        }
    }

    // ---------------------------------------------------------------- plumbing
    fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Search(r) => {
                    self.searching = false;
                    match r {
                        Ok(d) => {
                            self.error = None;
                            let page = d.q.offset / d.q.limit.max(1);
                            let first = d.hits.first().map(|h| (h.corpus_id.clone(), h.pid));
                            self.view = Some(View { prepared: d.prepared, hits: d.hits, q: d.q, page });
                            if self.auto_read {
                                self.auto_read = false;
                                if let Some((c, p)) = first {
                                    self.open_reader(&c, p);
                                }
                            }
                        }
                        Err(e) => {
                            self.error = Some(e);
                            self.view = None;
                        }
                    }
                }
                Msg::Page(h) => {
                    self.searching = false;
                    if let Some(v) = self.view.as_mut() {
                        v.hits = h;
                    }
                }
                Msg::Export(r) => {
                    self.exporting = false;
                    self.export_msg = Some(match r {
                        Ok(p) => format!("Saved: {}", p),
                        Err(e) => format!("Export failed: {}", e),
                    });
                }
            }
        }
    }

    fn status(&mut self) -> &Status {
        let stale = self.status.as_ref().map_or(true, |(t, _)| t.elapsed() > Duration::from_millis(800));
        if stale {
            self.status = Some((Instant::now(), self.app.status()));
        }
        &self.status.as_ref().unwrap().1
    }

    fn build_query(&self) -> Result<Query, String> {
        let split = |s: &str| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>();
        let st = self.app.status();
        let installed: Vec<String> = st.sources.iter().filter(|s| s.installed.is_some()).map(|s| s.id.clone()).collect();
        let chosen: Vec<String> = installed.iter().filter(|id| !self.off_collections.contains(*id)).cloned().collect();
        Ok(Query {
            q: self.q.trim().to_string(),
            mode: self.mode.clone(),
            multi: self.multi.clone(),
            near: self.near,
            lang: self.lang.clone(),
            diacritics: self.diacritics,
            enclitics: self.enclitics,
            elision: self.elision,
            prefixes: self.prefixes,
            recon: self.recon.clone(),
            authors: split(&self.authors),
            works: split(&self.works),
            corpora: if chosen.len() == installed.len() { vec![] } else { chosen },
            date_from: parse_year(&self.date_from)?,
            date_to: parse_year(&self.date_to)?,
            include_undated: self.undated,
            context: self.context.clamp(1, 60),
            translations: self.translations,
            offset: 0,
            limit: self.per_page.clamp(10, 500),
            sort: self.sort.clone(),
        })
    }

    fn start_search(&mut self, ctx: &egui::Context) {
        let q = match self.build_query() {
            Ok(q) => q,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        if q.q.is_empty() {
            self.error = Some("Type a word or phrase to search for.".into());
            return;
        }
        self.error = None;
        self.searching = true;
        self.export_msg = None;
        let (app, tx, ctx) = (self.app.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = {
                let lib = app.lib.read().unwrap();
                run_search(&lib, &q, MAX_DISPLAY_HITS).map(|p| {
                    let end = q.limit.min(p.raw.len());
                    let hits: Vec<Hit> = p.raw[..end].iter().map(|r| build_hit(&lib, r, q.context, q.translations)).collect();
                    SearchData { prepared: Arc::new(p), hits, q: q.clone() }
                })
            };
            let _ = tx.send(Msg::Search(r));
            ctx.request_repaint();
        });
    }

    fn goto_page(&mut self, ctx: &egui::Context, page: usize) {
        let Some(v) = self.view.as_mut() else { return };
        let limit = v.q.limit.max(1);
        v.page = page;
        let start = (page * limit).min(v.prepared.raw.len());
        let end = (start + limit).min(v.prepared.raw.len());
        self.searching = true;
        let (app, tx, ctx) = (self.app.clone(), self.tx.clone(), ctx.clone());
        let prepared = v.prepared.clone();
        let (context, trans) = (v.q.context, v.q.translations);
        std::thread::spawn(move || {
            let lib = app.lib.read().unwrap();
            let hits: Vec<Hit> = prepared.raw[start..end].iter().map(|r| build_hit(&lib, r, context, trans)).collect();
            let _ = tx.send(Msg::Page(hits));
            ctx.request_repaint();
        });
    }

    fn start_export(&mut self, ctx: &egui::Context, xlsx: bool) {
        let Some(v) = self.view.as_ref() else { return };
        let q = Query { offset: 0, ..v.q.clone() };
        let dir = PathBuf::from(self.export_dir.trim());
        self.exporting = true;
        self.export_msg = None;
        let (app, tx, ctx) = (self.app.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r: Result<String, String> = (|| {
                std::fs::create_dir_all(&dir).map_err(|e| format!("cannot use folder {}: {}", dir.display(), e))?;
                let lib = app.lib.read().unwrap();
                let p = run_search(&lib, &q, MAX_EXPORT_HITS)?;
                let hits: Vec<Hit> = p.raw.iter().map(|r| build_hit(&lib, r, q.context, q.translations)).collect();
                let bytes = if xlsx {
                    let sources: Vec<(String, String, String)> = lib
                        .corpora
                        .iter()
                        .filter(|c| hits.iter().any(|h| h.corpus_id == c.id))
                        .map(|c| (c.name.clone(), c.license.clone(), c.attribution.clone()))
                        .collect();
                    export::to_xlsx(&hits, &q, &sources)?
                } else {
                    export::to_csv(&hits)
                };
                let ext = if xlsx { "xlsx" } else { "csv" };
                let base = format!("glsearch_{}_{}", slug(&q.q), crate::corpus::now_string());
                let mut path = dir.join(format!("{}.{}", base, ext));
                let mut n = 2;
                while path.exists() {
                    path = dir.join(format!("{}_{}.{}", base, n, ext));
                    n += 1;
                }
                std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
                Ok(path.display().to_string())
            })();
            let _ = tx.send(Msg::Export(r));
            ctx.request_repaint();
        });
    }

    fn open_reader(&mut self, corpus: &str, pid: u32) {
        let lib = self.app.lib.read().unwrap();
        let Some(ci) = lib.corpus_index(corpus) else { return };
        let c = &lib.corpora[ci];
        if pid as usize >= c.passages.len() {
            return;
        }
        let d = &c.docs[c.passages[pid as usize].doc as usize];
        let radius = 6u32;
        let lo = pid.saturating_sub(radius).max(d.p_start);
        let hi = (pid + radius + 1).min(d.p_end);
        let lines = (lo..hi).map(|p| (c.pass_ref(p).to_string(), c.pass_text(p).nfc().collect::<String>(), p == pid)).collect();
        let mut seen = HashSet::new();
        let mut translations = Vec::new();
        for p in lo..hi {
            if let Some(t) = lib.translation_for(&d.work_urn, c.pass_ref(p)) {
                if seen.insert(t.reference.clone()) {
                    translations.push((t.reference, t.text, t.label));
                }
            }
        }
        let meta = [if d.has_date { d.date_label.clone() } else { String::new() }, d.edition.clone(), d.urn.clone()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("  ·  ");
        let center_ref = c.pass_ref(pid);
        self.reader = Some(ReaderData {
            corpus: corpus.to_string(),
            title: format!("{}, {}", d.author, d.title),
            meta,
            scaife: crate::search::external_link(&d.urn, center_ref).0,
            link_label: crate::search::external_link(&d.urn, center_ref).1,
            lines,
            translations,
            first: lo > d.p_start,
            last: hi < d.p_end,
            prev_pid: lo.saturating_sub(radius * 2 + 1).max(d.p_start),
            next_pid: (hi + radius).min(d.p_end.saturating_sub(1)),
        });
        self.reader_open = true;
    }

    // ---------------------------------------------------------------- drawing
    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Lexiconis").font(FontId::new(30.0, classical())).color(ui.visuals().hyperlink_color));
            ui.add_space(24.0);
            for (t, n) in [(Tab::Search, "Search"), (Tab::Sources, "Store"), (Tab::Help, "Help")] {
                ui.selectable_value(&mut self.tab, t, RichText::new(n).size(15.0));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                use egui::ThemePreference as T;
                let mut pref = ui.ctx().options(|o| o.theme_preference);
                for (t, n) in [(T::System, "Auto"), (T::Dark, "Dark"), (T::Light, "Light")] {
                    if ui.selectable_value(&mut pref, t, n).clicked() { ui.ctx().set_theme(pref); }
                }
            });
        });
    }

    fn hebrew_keyboard(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for h in HEBREW.split(' ') {
                if ui.add(egui::Button::new(RichText::new(h).font(FontId::new(20.0, classical())))).clicked() {
                    self.q.push_str(h);
                }
            }
            ui.label(RichText::new("(added at the end of the search box; points and final forms do not matter)").weak().small());
        });
    }

    fn keyboard(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for g in GREEK.split(' ') {
                if ui.add(egui::Button::new(RichText::new(g).font(FontId::new(18.0, classical())))).clicked() {
                    self.q.push_str(g);
                }
            }
            ui.separator();
            for (m, name) in MARKS {
                let label = format!("◌{}", m);
                if ui.add(egui::Button::new(RichText::new(label).font(FontId::new(18.0, classical())))).on_hover_text(*name).clicked() {
                    self.q.push_str(m);
                    self.q = self.q.nfc().collect();
                }
            }
            ui.label(RichText::new("(added at the end of the search box)").weak().small());
        });
    }

    fn search_tab(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // search row
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 260.0).max(200.0);
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.q)
                    .font(FontId::new(22.0, classical()))
                    .desired_width(w)
                    .hint_text("λόγος · logos · lo/gos · arma virumque · ἀρετ*"),
            );
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.add_sized([80.0, 30.0], egui::Button::new(RichText::new("Search").strong())).clicked() || enter {
                self.start_search(&ctx);
            }
            if ui.add_sized([50.0, 30.0], egui::Button::new("α β γ")).on_hover_text("Greek letters and accents").clicked() {
                self.show_keyboard = !self.show_keyboard;
            }
            if ui.add_sized([50.0, 30.0], egui::Button::new(RichText::new("א ב ג").font(FontId::new(16.0, classical())))).on_hover_text("Hebrew and Aramaic letters").clicked() {
                self.show_hebrew_kb = !self.show_hebrew_kb;
            }
        });
        if self.show_keyboard {
            self.keyboard(ui);
        }
        if self.show_hebrew_kb {
            self.hebrew_keyboard(ui);
        }

        egui::CollapsingHeader::new("Search options and filters").default_open(true).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Match:");
                combo(ui, "mode", &mut self.mode, MODES, 220.0);
                ui.label("Several words:");
                combo(ui, "multi", &mut self.multi, MULTIS, 170.0);
                if self.multi == "near" {
                    ui.label("within");
                    ui.add(egui::DragValue::new(&mut self.near).range(1..=200).suffix(" words"));
                }
                ui.label("Language:");
                combo(ui, "lang", &mut self.lang, LANGS, 140.0);
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.diacritics, "Accents and breathings must match");
                ui.checkbox(&mut self.enclitics, "Latin: also -que / -ne / -ve");
                ui.checkbox(&mut self.elision, "Greek: also elided forms (ἀλλ’, δ’)");
                ui.checkbox(&mut self.prefixes, "Hebrew/Aramaic: also with prefixes (ו ה ב כ ל מ ש)");
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Supplied (bracketed) text:");
                combo(ui, "recon", &mut self.recon, RECONS, 270.0);
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Author(s):");
                ui.add(egui::TextEdit::singleline(&mut self.authors).desired_width(170.0).hint_text("Homer, Virgil"));
                ui.label("Work(s):");
                ui.add(egui::TextEdit::singleline(&mut self.works).desired_width(150.0).hint_text("Iliad, tlg001"));
                ui.label("Dates:");
                ui.add(egui::TextEdit::singleline(&mut self.date_from).desired_width(70.0).hint_text("-500"));
                ui.label("to");
                ui.add(egui::TextEdit::singleline(&mut self.date_to).desired_width(70.0).hint_text("AD 200"));
                ui.checkbox(&mut self.undated, "include undated");
            });
            let cols: Vec<(String, String)> = self.status().sources.iter().filter(|s| s.installed.is_some()).map(|s| (s.id.clone(), s.name.clone())).collect();
            if cols.len() > 1 {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Collections:");
                    for (id, name) in &cols {
                        let mut on = !self.off_collections.contains(id);
                        if ui.checkbox(&mut on, name).changed() {
                            if on {
                                self.off_collections.remove(id);
                            } else {
                                self.off_collections.insert(id.clone());
                            }
                        }
                    }
                });
            }
            ui.horizontal_wrapped(|ui| {
                ui.label("Context words:");
                ui.add(egui::DragValue::new(&mut self.context).range(1..=60));
                ui.label("Sort:");
                combo(ui, "sort", &mut self.sort, SORTS, 190.0);
                ui.label("Per page:");
                ui.add(egui::DragValue::new(&mut self.per_page).range(10..=500).speed(5));
                ui.checkbox(&mut self.translations, "Show translations");
            });
        });
        ui.separator();
        self.results_ui(ui);
    }

    fn results_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut action: Option<Action> = None;
        if self.app.loading.load(std::sync::atomic::Ordering::SeqCst) {
            ui.label("Loading your texts …");
        }
        if let Some(e) = &self.error {
            ui.colored_label(Color32::from_rgb(200, 60, 60), e);
        }
        if self.searching {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Searching …");
            });
        }
        let installed_any = self.app.status().sources.iter().any(|s| s.installed.is_some());
        if !installed_any && !self.app.loading.load(std::sync::atomic::Ordering::SeqCst) {
            ui.add_space(20.0);
            ui.label(RichText::new("No texts are installed yet.").heading());
            ui.label("Open the Store tab to download Perseus or First1KGreek, or add your own files.");
            if ui.button("Go to Sources").clicked() {
                self.tab = Tab::Sources;
            }
            return;
        }
        let export_dir = &mut self.export_dir;
        let exporting = self.exporting;
        let export_msg = self.export_msg.clone();
        let Some(v) = self.view.as_ref() else { return };
        let p = &v.prepared;
        let dark = ui.visuals().dark_mode;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{}{} match{}", p.raw.len(), if p.truncated { "+" } else { "" }, if p.raw.len() == 1 && !p.truncated { "" } else { "es" })).strong());
            ui.label(RichText::new(format!("{} ms", p.ms)).weak());
            ui.separator();
            if ui.add_enabled(!exporting, egui::Button::new("Export to Excel")).clicked() {
                action = Some(Action::Export(true));
            }
            if ui.add_enabled(!exporting, egui::Button::new("Export CSV")).clicked() {
                action = Some(Action::Export(false));
            }
            ui.label("to folder:");
            ui.add(egui::TextEdit::singleline(export_dir).desired_width(260.0));
            if exporting {
                ui.spinner();
            }
        });
        if let Some(m) = export_msg {
            ui.horizontal(|ui| {
                ui.label(m);
                if ui.small_button("Show folder").clicked() {
                    action = Some(Action::OpenDir);
                }
            });
        }
        for n in &p.notes {
            ui.label(RichText::new(n).weak());
        }
        if !p.expansions.is_empty() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.label(RichText::new("Forms searched (lemma data):").strong());
                for e in &p.expansions {
                    let forms: Vec<String> = e.forms.iter().take(60).map(|f| f.nfc().collect()).collect();
                    ui.label(RichText::new(format!("{}: {}{}", e.lemma, forms.join(", "), if e.forms.len() > 60 { " …" } else { "" })).font(FontId::new(16.0, classical())));
                }
            });
        }
        if v.hits.is_empty() && p.raw.is_empty() {
            ui.label("No matches. Try fewer words, ‘Begins with’, wildcards, or all forms of the word.");
        }
        if p.facets.authors.len() > 1 || p.facets.works.len() > 1 {
            egui::CollapsingHeader::new(RichText::new("Narrow by author or work").weak()).default_open(false).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Author:").weak());
                    for a in p.facets.authors.iter().take(12) {
                        if ui.small_button(format!("{} ({})", a.name, a.count)).clicked() {
                            action = Some(Action::Author(a.name.clone()));
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Work:").weak());
                    for a in p.facets.works.iter().take(12) {
                        if ui.small_button(format!("{} ({})", a.name, a.count)).clicked() {
                            let mut parts = a.name.splitn(2, " — ");
                            action = Some(Action::Work(parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string()));
                        }
                    }
                });
            });
        }
        let limit = v.q.limit.max(1);
        let pages = (p.raw.len() + limit - 1) / limit;
        let page = v.page;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (hi, h) in v.hits.iter().enumerate() {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&h.citation).strong());
                        ui.label(RichText::new(h.lang.to_uppercase()).small().weak());
                        let meta = [h.date.as_str(), h.source.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
                        ui.label(RichText::new(meta).small().weak());
                    });
                    if is_rtl(&h.lang) {
                        hit_rtl(ui, h, dark);
                    } else {
                        ui.add(egui::Label::new(hit_job(h, dark, ui.available_width())));
                    }
                    if let Some(t) = &h.translation {
                        ui.label(RichText::new(format!("Translation {}", t.reference)).small().weak());
                        ui.label(RichText::new(&t.text).font(FontId::new(15.0, classical())));
                    }
                    if !h.source_edition.is_empty() || !h.consult.is_empty() {
                        egui::CollapsingHeader::new(RichText::new("Source and editions").small().weak()).id_salt(("src", hi, h.pid)).default_open(false).show(ui, |ui| {
                            if !h.source_edition.is_empty() {
                                ui.label(RichText::new("Digital text made from:").small().strong());
                                bib_lines(ui, &h.source_edition);
                                ui.horizontal_wrapped(|ui| {
                                    for (i, u) in h.source_scan.lines().filter(|u| !u.trim().is_empty()).enumerate() {
                                        ui.hyperlink_to(format!("Source link {}", i + 1), u);
                                    }
                                });
                            }
                            if !h.consult.is_empty() {
                                ui.label(RichText::new("Editions to consult:").small().strong());
                                bib_lines(ui, &h.consult);
                            }
                        });
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("Read passage").clicked() {
                            action = Some(Action::Read(h.corpus_id.clone(), h.pid));
                        }
                        if ui.small_button("Copy citation").clicked() {
                            let cite = if h.urn.is_empty() { h.citation.clone() } else { format!("{}  ({})", h.citation, h.urn) };
                            ctx.copy_text(cite);
                        }
                        if !h.scaife.is_empty() {
                            ui.hyperlink_to(if h.link_label.is_empty() { "Link" } else { h.link_label.as_str() }, &h.scaife);
                        }
                        if !h.logeion.is_empty() {
                            ui.hyperlink_to("Logeion", &h.logeion);
                        }
                    });
                });
            }
            if pages > 1 {
                ui.horizontal_wrapped(|ui| {
                    if page > 0 && ui.button("‹ Previous").clicked() {
                        action = Some(Action::Page(page - 1));
                    }
                    ui.label(format!("Page {} of {}", page + 1, pages));
                    if page + 1 < pages && ui.button("Next ›").clicked() {
                        action = Some(Action::Page(page + 1));
                    }
                });
            }
        });

        match action {
            Some(Action::Page(n)) => self.goto_page(&ctx, n),
            Some(Action::Author(a)) => {
                self.authors = a;
                self.works.clear();
                self.start_search(&ctx);
            }
            Some(Action::Work(a, w)) => {
                self.authors = a;
                self.works = w;
                self.start_search(&ctx);
            }
            Some(Action::Read(c, pid)) => self.open_reader(&c, pid),
            Some(Action::Export(x)) => self.start_export(&ctx, x),
            Some(Action::OpenDir) => crate::server::open_url(self.export_dir.trim()),
            None => {}
        }
    }

    #[allow(deprecated)]
    fn reader_view(&mut self, ui: &mut egui::Ui) {
        let mut goto: Option<(String, u32)> = None;
        let morph = self.app.lib.read().unwrap().morph.clone();
        let (mut close, mut full, mut size) = (false, self.reader_full, self.reader_size);
        if let Some(r) = self.reader.as_ref() {
            ui.horizontal_wrapped(|ui| {
                close = ui.button("Close").clicked();
                if ui.button(if full { "Side by side" } else { "Full width" }).clicked() { full = !full; }
                if ui.button("A−").clicked() { size = (size - 1.0).max(13.0); }
                if ui.button("A+").clicked() { size = (size + 1.0).min(32.0); }
                if ui.add_enabled(r.first, egui::Button::new("‹ Earlier")).clicked() { goto = Some((r.corpus.clone(), r.prev_pid)); }
                if ui.add_enabled(r.last, egui::Button::new("Later ›")).clicked() { goto = Some((r.corpus.clone(), r.next_pid)); }
                if !r.scaife.is_empty() { ui.hyperlink_to(format!("Open in {}", r.link_label), &r.scaife); }
            });
            ui.add(egui::Label::new(RichText::new(&r.title).font(FontId::new(size + 4.0, classical())).strong()).wrap());
            ui.add(egui::Label::new(RichText::new(&r.meta).small().weak()).wrap());
            ui.separator();
            egui::ScrollArea::vertical().id_salt("reader").auto_shrink([false, false]).show(ui, |ui| {
                // a comfortable measure, centred when the pane is wide
                let w = ui.available_width().min(size * 40.0);
                let pad = (ui.available_width() - w) / 2.0;
                ui.horizontal(|ui| {
                    ui.add_space(pad);
                    ui.vertical(|ui| {
                        ui.set_width(w);
                        for (reference, text, center) in &r.lines {
                            let fill = if *center { ui.visuals().selection.bg_fill.gamma_multiply(0.5) } else { Color32::TRANSPARENT };
                            egui::Frame::new().fill(fill).corner_radius(6).inner_margin(4).show(ui, |ui| {
                                ui.label(RichText::new(reference).small().weak());
                                if is_hebrew_text(text) {
                                    // right to left, one line of words at a time (no hover pop-up for Hebrew)
                                    let color = ui.visuals().strong_text_color();
                                    let words: Vec<(String, bool)> = text.split_whitespace().map(|w| (w.to_string(), false)).collect();
                                    let max_chars = (((w - 16.0) / (size * 0.6)) as usize).max(8);
                                    for line in rtl_lines(&words, max_chars) {
                                        let s = line.iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>().join(" ");
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                            ui.label(RichText::new(s).color(color).font(FontId::new(size, classical())));
                                        });
                                    }
                                    return;
                                }
                                // one label per space-separated chunk, so that each word can be hovered
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = size * 0.28;
                                    let color = ui.visuals().strong_text_color();
                                    for chunk in text.split_whitespace() {
                                        let word = RichText::new(chunk).color(color).font(FontId::new(size, classical()));
                                        ui.add(egui::Label::new(word)).on_hover_ui(|ui| morph_tip(ui, morph.as_deref(), chunk));
                                    }
                                });
                            });
                        }
                        for (rf, t, label) in &r.translations {
                            ui.separator();
                            ui.add(egui::Label::new(RichText::new(format!("Translation {} · {}", rf, label)).small().weak()).wrap());
                            ui.add(egui::Label::new(RichText::new(t).font(FontId::new(size - 2.0, classical()))).wrap());
                        }
                    });
                });
            });
        }
        self.reader_full = full;
        self.reader_size = size;
        if close { self.reader_open = false; }
        if let Some((c, pid)) = goto { self.open_reader(&c, pid); }
    }

    fn sources_tab(&mut self, ui: &mut egui::Ui) {
        let busy = self.app.busy.load(std::sync::atomic::Ordering::SeqCst);
        let st_snapshot = {
            let s = self.status();
            (s.sources.iter().map(|x| (x.id.clone(), x.name.clone(), x.description.clone(), x.license.clone(), x.size_hint.clone(), x.kind.clone(), x.installed.as_ref().map(|i| format!("Installed · {} texts, {} words{} · indexed {}", i.docs, i.words, if i.translations > 0 { format!(", {} translations", i.translations) } else { String::new() }, i.built)))).collect::<Vec<_>>(), s.lemmas.clone(), s.data_dir.clone(), s.pdf_support)
        };
        let (sources, lemmas, data_dir, pdf) = st_snapshot;
        let mut job: Option<Result<(), String>> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.label(RichText::new("The Lexiconis Store").font(FontId::new(28.0, classical())));
            ui.label("Open collections for your library. Every item is free and works offline once installed; the licence of each is under Product details.");
            ui.horizontal(|ui| {
                for (n, l) in ["All", "In your library", "Not installed"].iter().enumerate() {
                    ui.selectable_value(&mut self.store_filter, n as u8, *l);
                }
            });
            let p = self.app.progress.snapshot();
            if p.running || p.finished {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(format!("{}{}", p.task, if p.running { " …" } else if p.error.is_some() { " — failed" } else { " — finished" })).strong());
                    if p.total > 0 {
                        ui.add(egui::ProgressBar::new((p.done as f32 / p.total as f32).clamp(0.0, 1.0)).text(&p.message));
                    } else if p.running {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(&p.message);
                        });
                    } else {
                        ui.label(&p.message);
                    }
                    if let Some(e) = &p.error {
                        ui.colored_label(Color32::from_rgb(200, 60, 60), e);
                    }
                    for w in p.warnings.iter().take(8) {
                        ui.label(RichText::new(w).small().weak());
                    }
                });
            }
            if let Some(m) = &self.source_msg {
                ui.colored_label(Color32::from_rgb(200, 60, 60), m);
            }
            let mut items: Vec<_> = sources.clone();
            items.push(("lemmas".into(), "Lemma data".into(), "Find every form of a word, and see grammar and meanings in the reader. Built from the Universal Dependencies treebanks, MorphGNT, LSJ and Lewis & Short.".into(), "Open licences (see DATA-LICENCES.md)".into(), String::new(), "lemmas".into(), lemmas.clone().map(|l| format!("Installed · {}", l))));
            items.retain(|x| self.store_filter == 0 || (self.store_filter == 1) == x.6.is_some());
            let n = ((ui.available_width() / 360.0) as usize).clamp(1, 4);
            for row in items.chunks(n) {
                ui.columns(n, |cols| {
                    for (ui, (id, name, desc, license, size, kind, installed)) in cols.iter_mut().zip(row) {
                        let def = crate::sources::SOURCES.iter().find(|d| d.id == id.as_str());
                        let (mark, tint) = if kind == "lemmas" { ("λ", Color32::from_rgb(116, 74, 150)) }
                            else if id == "dss" { ("א", Color32::from_rgb(30, 100, 150)) }
                            else if id.contains("latin") || id.contains("patro") { ("L", Color32::from_rgb(150, 62, 70)) }
                            else if id.contains("papyri") { ("Π", Color32::from_rgb(150, 112, 40)) }
                            else if id.contains("sicily") { ("Ι", Color32::from_rgb(40, 120, 110)) }
                            else { ("Α", Color32::from_rgb(47, 75, 165)) };
                        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
egui::Frame::group(ui.style()).fill(ui.visuals().faint_bg_color).corner_radius(12).inner_margin(14).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            egui::Frame::new().fill(tint).corner_radius(8).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.vertical_centered(|ui| ui.label(RichText::new(mark).font(FontId::new(54.0, classical())).color(Color32::WHITE)));
                            });
                            ui.add(egui::Label::new(RichText::new(name).font(FontId::new(19.0, classical())).strong()).wrap());
                            if let Some(d) = def { ui.label(RichText::new(format!("by {}", d.repo.split('/').next().unwrap_or(""))).small().weak()); }
                            ui.label(RichText::new(if license.contains("non-commercial") { "Free · non-commercial use" } else { "Free · open data" }).color(tint).strong());
                            ui.add(egui::Label::new(desc).wrap());
                            egui::CollapsingHeader::new("Product details").id_salt(id).show(ui, |ui| {
                                ui.label(format!("Licence: {}", license));
                                if !size.is_empty() { ui.label(format!("Download: {}", size)); }
                                if let Some(d) = def {
                                    ui.label(d.attribution);
                                    ui.hyperlink_to("Source repository", format!("https://github.com/{}", d.repo));
                                }
                            });
                            if let Some(i) = installed { ui.label(RichText::new(i).small()); }
                            ui.horizontal(|ui| {
                                let get = if installed.is_some() { "Update" } else { "Get · Free" };
                                if (kind == "builtin" || kind == "lemmas") && ui.add_enabled(!busy, egui::Button::new(get)).clicked() {
                                    job = Some(if kind == "lemmas" { self.app.job_install_lemmas() } else { self.app.job_install_source(id) });
                                }
                                if installed.is_some() && ui.add_enabled(!busy, egui::Button::new("Remove")).clicked() {
                                    if kind == "lemmas" { self.app.remove_lemmas(); } else { let _ = self.app.remove_corpus(id); }
                                    self.status = None;
                                }
                            });
                        });
});
                    }
                });
                ui.add_space(8.0);
            }
            ui.heading("Add a GitHub repository");
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label("Any public repository that uses the CTS layout (a data/ folder with TEI/EpiDoc XML), e.g. OpenGreekAndLatin/csel-dev.");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.gh_repo).hint_text("owner/repository").desired_width(260.0));
                    ui.add(egui::TextEdit::singleline(&mut self.gh_branch).hint_text("branch (master)").desired_width(120.0));
                    if ui.add_enabled(!busy, egui::Button::new("Download & index")).clicked() {
                        job = Some(self.app.job_install_github(self.gh_repo.clone(), self.gh_branch.clone()));
                    }
                });
            });
            ui.add_space(8.0);
            ui.heading("Add your own texts");
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(format!("Plain text (.txt), TEI/EpiDoc XML, PDF with selectable text{}, or a .zip of these. Drag a file or folder onto this window, or type its path.", if pdf { "" } else { " (not in this build)" }));
                ui.horizontal_wrapped(|ui| {
                    ui.label("Collection name:");
                    ui.add(egui::TextEdit::singleline(&mut self.l_name).desired_width(150.0).hint_text("My texts"));
                    ui.label("Language:");
                    combo(ui, "llang", &mut self.l_lang, LLANGS, 160.0);
                    ui.label("Author:");
                    ui.add(egui::TextEdit::singleline(&mut self.l_author).desired_width(140.0));
                    ui.label("Title:");
                    ui.add(egui::TextEdit::singleline(&mut self.l_title).desired_width(140.0).hint_text("(single file)"));
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Split into passages:");
                    combo(ui, "lsplit", &mut self.l_split, SPLITS, 120.0);
                    ui.label("Date from/to (optional):");
                    ui.add(egui::TextEdit::singleline(&mut self.l_from).desired_width(70.0).hint_text("-50"));
                    ui.add(egui::TextEdit::singleline(&mut self.l_to).desired_width(70.0).hint_text("AD 14"));
                });
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.l_path).hint_text("path of a folder, file or .zip").desired_width((ui.available_width() - 150.0).max(150.0)));
                    if ui.add_enabled(!busy, egui::Button::new("Index this")).clicked() {
                        match (parse_year(&self.l_from), parse_year(&self.l_to)) {
                            (Ok(f), Ok(t)) => {
                                let d = LocalDefaults { lang: self.l_lang.clone(), author: self.l_author.clone(), title: self.l_title.clone(), split: self.l_split.clone(), date_from: f, date_to: t };
                                job = Some(self.app.job_import_local(PathBuf::from(self.l_path.trim().trim_matches('"')), self.l_name.clone(), d));
                            }
                            (Err(e), _) | (_, Err(e)) => job = Some(Err(e)),
                        }
                    }
                });
            });
            ui.add_space(8.0);
            ui.label(RichText::new(format!("Data folder: {}", data_dir)).small().weak());
        });
        if let Some(r) = job {
            self.source_msg = r.err();
            self.status = None;
        }
    }

    fn help_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.heading("How to search");
            for line in [
                "Typing Greek: use the α β γ button, paste polytonic text, type plain Latin letters (logos finds λόγος) or TLG Beta Code (lo/gos).",
                "Accents are ignored unless you tick the box. Capitals, final sigma and iota subscripts never matter. In Latin u/v and i/j are the same letter, so vir also finds uir.",
                "Typing Hebrew and Aramaic (Dead Sea Scrolls, installed in the Store tab): use the א ב ג button or paste Hebrew. Points and final letters are ignored. Tick ‘also with prefixes’ to find a word with ו ה ב כ ל מ ש in front; square brackets in the text mark letters an editor supplied, and you can leave those words out.",
                "Wildcards: * stands for any letters, ? for one letter: ἀρετ*, *ουσ, am?r.",
                "All forms of a word: choose ‘All forms of the word (lemma)’. Install lemma data first (Store tab). Type the dictionary form or any inflected form.",
                "Several words: an exact phrase (also across verse lines), words near each other, all words in the same passage, or any of them.",
                "Regular expressions are tested against single words, lower case, without accents: ^ἀ.*ειδ",
                "Results show the reference (Iliad 1.1), CTS URN, author, conventional date, context, and links to the passage in Scaife Viewer and the word in Logeion. When an English translation is installed, the translation unit starting at or before the passage is shown.",
                "Dates are the conventional date of the author, not of the manuscript or edition, and are approximate.",
                "Export writes an Excel (.xlsx) or CSV file to the folder shown next to the export buttons, with a ‘Sources & licences’ sheet.",
            ] {
                ui.label(line);
                ui.add_space(4.0);
            }
            ui.add_space(8.0);
            ui.heading("Licences");
            ui.label("Texts keep the licences of their sources (mostly CC BY-SA); see DATA-LICENCES.md. TLG and the Loeb Classical Library are licensed products and cannot be included, but you can index your own legally obtained files on the Store tab.");
        });
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if let Some(p) = dropped.iter().map(|f| f.path().to_path_buf()).find(|p| !p.as_os_str().is_empty()) {
            self.l_path = p.display().to_string();
            if self.l_name.is_empty() {
                self.l_name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            }
            self.tab = Tab::Sources;
        }
    }
}

/// The pop-up shown when the pointer rests on a word in the reader.
fn morph_tip(ui: &mut egui::Ui, db: Option<&crate::morph::MorphDb>, chunk: &str) {
    ui.set_max_width(380.0);
    let Some(db) = db else {
        ui.label("For grammar and meanings, install or update the lemma data (Store tab).");
        return;
    };
    for t in crate::norm::tokenize(chunk) {
        let word = &chunk[t.s as usize..t.e as usize];
        let entries = db.lookup(word);
        if entries.is_empty() {
            ui.label(RichText::new(format!("{}: no information", word)).font(FontId::new(16.0, classical())).weak());
        }
        for e in entries {
            let head: String = format!("{} {}", e.lemma, e.note).nfc().collect();
            ui.label(RichText::new(head).font(FontId::new(19.0, classical())).strong());
            if !e.gloss.is_empty() {
                ui.label(RichText::new(e.gloss.nfc().collect::<String>()).font(FontId::new(15.0, classical())));
            }
            for a in &e.analyses {
                ui.label(RichText::new(a).small());
            }
        }
    }
}

fn combo(ui: &mut egui::Ui, id: &str, value: &mut String, opts: &[(&str, &str)], width: f32) {
    let current = opts.iter().find(|(v, _)| *v == value.as_str()).map(|(_, l)| *l).unwrap_or("");
    egui::ComboBox::from_id_salt(id).width(width).selected_text(current).show_ui(ui, |ui| {
        for (v, l) in opts {
            ui.selectable_value(value, v.to_string(), *l);
        }
    });
}

fn is_rtl(lang: &str) -> bool {
    matches!(lang, "heb" | "arc")
}

/// Cut Hebrew and Aramaic words into lines of about `max_chars` letters. The window's text engine lays a line that
/// begins with a Hebrew letter out from right to left by itself, but a passage longer than the window is wide
/// would wrap in the wrong order; so each line is a label of its own, in the order of the text (the first line
/// of the passage first). The flag says the word belongs to the hit.
fn rtl_lines(words: &[(String, bool)], max_chars: usize) -> Vec<Vec<(String, bool)>> {
    let mut lines: Vec<Vec<(String, bool)>> = Vec::new();
    let mut cur: Vec<(String, bool)> = Vec::new();
    let mut n = 0usize;
    for (w, hit) in words {
        let len = w.chars().count() + 1;
        if !cur.is_empty() && n + len > max_chars {
            lines.push(std::mem::take(&mut cur));
            n = 0;
        }
        cur.push((w.clone(), *hit));
        n += len;
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

fn hit_formats(dark: bool, size: f32) -> (TextFormat, TextFormat) {
    let (bg, fg) = if dark { (Color32::from_rgb(107, 90, 22), Color32::from_rgb(255, 246, 214)) } else { (Color32::from_rgb(255, 229, 138), Color32::BLACK) };
    let font = FontId::new(size, classical());
    let plain = TextFormat { font_id: font.clone(), color: if dark { Color32::from_gray(225) } else { Color32::from_gray(30) }, ..Default::default() };
    let mark = TextFormat { font_id: font, color: fg, background: bg, ..Default::default() };
    (plain, mark)
}

/// A Hebrew or Aramaic hit: the words before it, the hit and the words after it, right to left.
fn hit_rtl(ui: &mut egui::Ui, h: &Hit, dark: bool) {
    let width = ui.available_width();
    let size = 20.0;
    let (plain, mark) = hit_formats(dark, size);
    let mut words: Vec<(String, bool)> = Vec::new();
    words.extend(h.left.split_whitespace().map(|w| (w.to_string(), false)));
    words.extend(h.hit.split_whitespace().map(|w| (w.to_string(), true)));
    words.extend(h.right.split_whitespace().map(|w| (w.to_string(), false)));
    let max_chars = ((width / (size * 0.6)) as usize).max(8);
    for line in rtl_lines(&words, max_chars) {
        let mut job = LayoutJob::default();
        job.wrap.max_width = width;
        for (i, (w, hit)) in line.iter().enumerate() {
            if i > 0 {
                let both = *hit && line[i - 1].1;
                job.append(" ", 0.0, if both { mark.clone() } else { plain.clone() });
            }
            job.append(w, 0.0, if *hit { mark.clone() } else { plain.clone() });
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            ui.add(egui::Label::new(job));
        });
    }
}

fn hit_job(h: &Hit, dark: bool, width: f32) -> LayoutJob {
    let (plain, mark) = hit_formats(dark, 19.0);
    let nfc = |s: &str| -> String { s.nfc().collect() };
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    if !h.left.is_empty() {
        job.append(&nfc(&h.left), 0.0, plain.clone());
        job.append(" ", 0.0, plain.clone());
    }
    job.append(&nfc(&h.hit), 0.0, mark);
    if !h.right.is_empty() {
        let starts_punct = h.right.chars().next().map_or(false, |c| !c.is_alphanumeric() && c != '/');
        if !starts_punct {
            job.append(" ", 0.0, plain.clone());
        }
        job.append(&nfc(&h.right), 0.0, plain);
    }
    job
}

fn install_theme(ctx: &egui::Context) {
    let rgb = |c: u32| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    for (theme, mut v, bg, card, field, accent, select) in [
        (egui::Theme::Light, egui::Visuals::light(), 0xF6F7FB, 0xFFFFFF, 0xFFFFFF, 0x2F4BA5, 0xD5DDF7),
        (egui::Theme::Dark, egui::Visuals::dark(), 0x121622, 0x1B2131, 0x0C0F18, 0x9BAEFF, 0x303E70),
    ] {
        v.panel_fill = rgb(bg);
        v.window_fill = rgb(card);
        v.faint_bg_color = rgb(card);
        v.extreme_bg_color = rgb(field);
        v.hyperlink_color = rgb(accent);
        v.selection.bg_fill = rgb(select);
        v.selection.stroke.color = rgb(accent);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.noninteractive] {
            w.corner_radius = 8.into();
        }
        ctx.set_visuals_of(theme, v);
    }
    ctx.all_styles_mut(|s| {
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.item_spacing = egui::vec2(10.0, 8.0);
    });
}

pub fn run(app: Arc<App>) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1150.0, 820.0]).with_min_inner_size([720.0, 480.0]).with_title("Lexiconis"),
        ..Default::default()
    };
    eframe::run_native(
        "Lexiconis",
        options,
        Box::new(move |cc| {
            install_fonts(&cc.egui_ctx);
            install_theme(&cc.egui_ctx);
            Ok(Box::new(GuiApp::new(app)))
        }),
    )
    .map_err(|e| e.to_string())
}

impl eframe::App for GuiApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll();
        if self.auto_search.is_some() && !self.app.loading.load(std::sync::atomic::Ordering::SeqCst) {
            self.q = self.auto_search.take().unwrap_or_default();
            self.start_search(&ctx);
        }
        self.handle_drops(&ctx);
        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(4.0);
            self.header(ui);
            ui.add_space(4.0);
        });
        let reading = self.reader_open && self.tab == Tab::Search;
        if reading && !self.reader_full {
            let w = ui.available_width();
            egui::Panel::right("reader_side").resizable(true).default_size(w * 0.45).size_range(280.0..=(w * 0.7).max(280.0)).show(ui, |ui| self.reader_view(ui));
        }
        egui::CentralPanel::default_margins().show(ui, |ui| match self.tab {
            Tab::Search if reading && self.reader_full => self.reader_view(ui),
            Tab::Search => self.search_tab(ui),
            Tab::Sources => self.sources_tab(ui),
            Tab::Help => self.help_tab(ui),
        });
        // a slow background refresh keeps the collection list current even without input events
        ctx.request_repaint_after(Duration::from_millis(1000));
        if self.searching || self.exporting || self.app.busy.load(std::sync::atomic::Ordering::SeqCst) || self.app.loading.load(std::sync::atomic::Ordering::SeqCst) {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn years() {
        assert_eq!(parse_year("").unwrap(), None);
        assert_eq!(parse_year("-500").unwrap(), Some(-500));
        assert_eq!(parse_year("500 BC").unwrap(), Some(-500));
        assert_eq!(parse_year("AD 200").unwrap(), Some(200));
        assert_eq!(parse_year("200 CE").unwrap(), Some(200));
        assert_eq!(parse_year("−44").unwrap(), Some(-44));
        assert!(parse_year("abc").is_err());
    }
}


/// One bullet per line; web addresses in a line become short links after the text.
fn bib_lines(ui: &mut egui::Ui, text: &str) {
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let urls: Vec<&str> = line.split_whitespace().filter(|w| w.starts_with("http")).collect();
        let shown: String = line.split_whitespace().filter(|w| !w.starts_with("http")).collect::<Vec<_>>().join(" ");
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("• {}", shown)).small());
            for (i, u) in urls.iter().enumerate() {
                ui.hyperlink_to(if urls.len() > 1 { format!("link {}", i + 1) } else { "link".to_string() }, *u);
            }
        });
    }
}
