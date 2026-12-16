//! Reader for CTS inventory files (`__cts__.xml`) that sit beside the TEI texts in Perseus,
//! First1KGreek and Open Greek & Latin repositories. They hold author names, work titles,
//! edition descriptions (editor, publisher, year) and which files are translations.

use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::HashMap;

#[derive(Clone, Default, Debug)]
#[allow(dead_code)] // work_urn / group_urn are kept for completeness of the catalogue record
pub struct Edition {
    pub urn: String,
    pub work_urn: String,
    pub group_urn: String,
    pub label: String,
    pub description: String,
    pub is_translation: bool,
    pub lang: String,
}

#[derive(Default)]
pub struct CtsMeta {
    pub groups: HashMap<String, String>,
    pub works: HashMap<String, String>,
    pub editions: HashMap<String, Edition>,
}

#[derive(PartialEq, Clone, Copy)]
enum Want {
    None,
    GroupName,
    WorkTitle,
    Label,
    Desc,
}

fn attr(e: &quick_xml::events::BytesStart, key: &str) -> Option<String> {
    for a in e.attributes().with_checks(false).flatten() {
        if a.key.as_ref() == key.as_bytes() {
            return a.unescape_value().ok().map(|c| c.into_owned());
        }
    }
    None
}

fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl CtsMeta {
    pub fn ingest(&mut self, xml: &[u8]) {
        let mut reader = Reader::from_reader(xml);
        reader.trim_text(true);
        reader.check_end_names(false);
        let mut buf = Vec::new();
        let mut group_urn = String::new();
        let mut work_urn = String::new();
        let mut work_lang = String::new();
        let mut cur: Option<Edition> = None;
        let mut want = Want::None;
        let mut text = String::new();
        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                    let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                    match name.as_str() {
                        "textgroup" => group_urn = attr(&e, "urn").unwrap_or_default(),
                        "groupname" => {
                            want = Want::GroupName;
                            text.clear();
                        }
                        "work" => {
                            work_urn = attr(&e, "urn").unwrap_or_default();
                            if let Some(g) = attr(&e, "groupUrn") {
                                group_urn = g;
                            }
                            work_lang = attr(&e, "xml:lang").unwrap_or_default();
                        }
                        "title" if cur.is_none() => {
                            want = Want::WorkTitle;
                            text.clear();
                        }
                        "edition" | "translation" => {
                            cur = Some(Edition {
                                urn: attr(&e, "urn").unwrap_or_default(),
                                work_urn: attr(&e, "workUrn").unwrap_or_else(|| work_urn.clone()),
                                group_urn: group_urn.clone(),
                                is_translation: name == "translation",
                                lang: attr(&e, "xml:lang").unwrap_or_else(|| work_lang.clone()),
                                ..Default::default()
                            });
                        }
                        "label" if cur.is_some() => {
                            want = Want::Label;
                            text.clear();
                        }
                        "description" if cur.is_some() => {
                            want = Want::Desc;
                            text.clear();
                        }
                        _ => {}
                    }
                }
                Ok(Event::Text(t)) => {
                    if want != Want::None {
                        match t.unescape() {
                            Ok(c) => text.push_str(&c),
                            Err(_) => text.push_str(&String::from_utf8_lossy(&t)),
                        }
                    }
                }
                Ok(Event::End(e)) => {
                    let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                    match name.as_str() {
                        "groupname" if want == Want::GroupName => {
                            let v = clean(&text);
                            if !v.is_empty() {
                                self.groups.entry(group_urn.clone()).or_insert(v);
                            }
                            want = Want::None;
                        }
                        "title" if want == Want::WorkTitle => {
                            let v = clean(&text);
                            if !v.is_empty() {
                                self.works.entry(work_urn.clone()).or_insert(v);
                            }
                            want = Want::None;
                        }
                        "label" if want == Want::Label => {
                            if let Some(c) = cur.as_mut() {
                                if c.label.is_empty() {
                                    c.label = clean(&text);
                                }
                            }
                            want = Want::None;
                        }
                        "description" if want == Want::Desc => {
                            if let Some(c) = cur.as_mut() {
                                if c.description.is_empty() {
                                    c.description = clean(&text);
                                }
                            }
                            want = Want::None;
                        }
                        "edition" | "translation" => {
                            if let Some(c) = cur.take() {
                                if !c.urn.is_empty() {
                                    self.editions.insert(c.urn.clone(), c);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
            buf.clear();
        }
    }
}

/// Split `urn:cts:greekLit:tlg0012.tlg001.perseus-grc2` into (namespace, group, work, version).
pub fn split_urn(urn: &str) -> (String, String, String, String) {
    let parts: Vec<&str> = urn.split(':').collect();
    let ns = parts.get(2).copied().unwrap_or("").to_string();
    let rest = parts.get(3).copied().unwrap_or("");
    let ids: Vec<&str> = rest.split('.').collect();
    (
        ns,
        ids.first().copied().unwrap_or("").to_string(),
        ids.get(1).copied().unwrap_or("").to_string(),
        ids.get(2).copied().unwrap_or("").to_string(),
    )
}

/// Language hint from a version label such as `perseus-grc2`, `1st1K-eng1`, `perseus-lat2`.
pub fn lang_from_version(v: &str) -> String {
    let lower = v.to_ascii_lowercase();
    for code in ["grc", "lat", "eng", "deu", "fre", "fra", "ita", "spa", "heb", "ara", "cop", "syr"] {
        if lower.contains(code) {
            return code.to_string();
        }
    }
    String::new()
}
