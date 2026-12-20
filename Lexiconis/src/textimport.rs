//! Import of plain-text and PDF files (your own texts, The Latin Library style files, etc.).

use crate::authors::{date_label, period_for, AuthorDb};
use crate::corpus::{Doc, DocInput};
use crate::norm::{is_greek_text, is_hebrew_char};
use crate::tei::{RawPass, L_ARC, L_GRC, L_HEB, L_LAT};

#[derive(Clone, Default, Debug)]
pub struct LocalDefaults {
    /// auto | grc | lat | heb | arc
    pub lang: String,
    pub author: String,
    pub title: String,
    /// auto | paragraph | line
    pub split: String,
    pub date_from: Option<i32>,
    pub date_to: Option<i32>,
}

pub fn slug(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            o.push(c.to_ascii_lowercase());
        } else if !o.ends_with('-') {
            o.push('-');
        }
    }
    o.trim_matches('-').to_string()
}

fn detect_lang(s: &str) -> u8 {
    let (mut g, mut l, mut h) = (0usize, 0usize, 0usize);
    for c in s.chars().filter(|c| c.is_alphabetic()) {
        if is_hebrew_char(c) {
            h += 1;
        } else if is_greek_text(&c.to_string()) {
            g += 1;
        } else {
            l += 1;
        }
    }
    // Hebrew script is taken as Hebrew; Aramaic in square script has to be chosen by hand
    if h > g && h > l {
        L_HEB
    } else if g > l {
        L_GRC
    } else {
        L_LAT
    }
}

fn pass_lang(d: &LocalDefaults, text: &str) -> u8 {
    match d.lang.as_str() {
        "grc" => L_GRC,
        "lat" => L_LAT,
        "heb" => L_HEB,
        "arc" => L_ARC,
        _ => detect_lang(text),
    }
}

/// Fraction of non-space characters that are ordinary Greek/Latin letters or punctuation.
pub fn looks_garbled(text: &str) -> bool {
    let mut total = 0usize;
    let mut good = 0usize;
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        total += 1;
        if c.is_ascii() || ('\u{0370}'..='\u{03FF}').contains(&c) || ('\u{1F00}'..='\u{1FFF}').contains(&c) || ('\u{00C0}'..='\u{024F}').contains(&c) || ('\u{0300}'..='\u{036F}').contains(&c) || ('\u{0590}'..='\u{05FF}').contains(&c) || matches!(c, '·' | '’' | '“' | '”' | '—' | '–' | '«' | '»') {
            good += 1;
        }
    }
    total > 200 && (good as f64) / (total as f64) < 0.85
}

pub fn split_passages(text: &str, d: &LocalDefaults, ref_prefix: &str) -> Vec<RawPass> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let has_blank = text.contains("\n\n");
    let by_line = match d.split.as_str() {
        "line" => true,
        "paragraph" => false,
        _ => !has_blank,
    };
    let mut out = Vec::new();
    let mut n = 0usize;
    if by_line {
        for line in text.lines() {
            let t = line.trim();
            if t.chars().any(|c| c.is_alphabetic()) {
                n += 1;
                out.push(RawPass { r: format!("{}{}", ref_prefix, n), text: t.to_string(), lang: pass_lang(d, t) });
            }
        }
    } else {
        for para in text.split("\n\n") {
            let t = para.split_whitespace().collect::<Vec<_>>().join(" ");
            if t.chars().any(|c| c.is_alphabetic()) {
                n += 1;
                out.push(RawPass { r: format!("{}{}", ref_prefix, n), text: t.clone(), lang: pass_lang(d, &t) });
            }
        }
    }
    out
}

pub fn make_doc(
    stem: &str,
    source: &str,
    d: &LocalDefaults,
    authors: &AuthorDb,
    passages: Vec<RawPass>,
    edition: &str,
) -> Option<DocInput> {
    if passages.is_empty() {
        return None;
    }
    let author = if d.author.trim().is_empty() { "Unknown author".to_string() } else { d.author.trim().to_string() };
    let title = if d.title.trim().is_empty() { stem.to_string() } else { d.title.trim().to_string() };
    let lang_code = match d.lang.as_str() {
        "grc" => "grc",
        "lat" => "lat",
        "heb" => "heb",
        "arc" => "arc",
        _ => {
            let n = passages.len();
            let count = |code: u8| passages.iter().filter(|p| p.lang == code).count();
            if count(L_GRC) * 2 > n {
                "grc"
            } else if count(L_HEB) * 2 > n {
                "heb"
            } else {
                "lat"
            }
        }
    };
    let id = format!("local:{}:{}", source, slug(stem));
    let mut doc = Doc {
        urn: id.clone(),
        work_urn: id.clone(),
        group_urn: format!("local:{}:{}", source, slug(&author)),
        author: author.clone(),
        author_orig: author.clone(),
        title,
        edition: edition.to_string(),
        lang: lang_code.to_string(),
        license: "user-supplied text".to_string(),
        source: source.to_string(),
        ..Default::default()
    };
    if let (Some(f), Some(t)) = (d.date_from, d.date_to.or(d.date_from)) {
        doc.has_date = true;
        doc.date_from = f;
        doc.date_to = t;
    } else if let Some(a) = authors.lookup(&author, "") {
        doc.has_date = true;
        doc.date_from = a.from;
        doc.date_to = a.to;
        doc.author = a.label;
    }
    if doc.has_date {
        doc.date_label = date_label(doc.date_from, doc.date_to);
        doc.period = period_for(doc.date_from, doc.date_to).to_string();
    }
    Some(DocInput { meta: doc, passages })
}

pub fn from_text(stem: &str, bytes: &[u8], source: &str, d: &LocalDefaults, authors: &AuthorDb) -> Vec<DocInput> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    let ps = split_passages(text, d, "");
    make_doc(stem, source, d, authors, ps, "plain text file").into_iter().collect()
}

#[cfg(feature = "pdf")]
pub fn from_pdf(stem: &str, bytes: &[u8], source: &str, d: &LocalDefaults, authors: &AuthorDb) -> Result<(Vec<DocInput>, Option<String>), String> {
    let text = pdf_extract::extract_text_from_mem(bytes).map_err(|e| format!("{}: cannot read PDF ({})", stem, e))?;
    let mut warn = None;
    if text.chars().filter(|c| c.is_alphabetic()).count() < 50 {
        return Err(format!("{}: no text found. It is probably a scanned image; it needs OCR first.", stem));
    }
    if looks_garbled(&text) {
        warn = Some(format!("{}: the extracted text looks garbled (old Greek fonts are often not Unicode). Check the results.", stem));
    }
    let mut ps = Vec::new();
    let pages: Vec<&str> = if text.contains('\u{c}') { text.split('\u{c}').collect() } else { vec![text.as_str()] };
    for (i, page) in pages.iter().enumerate() {
        let prefix = if pages.len() > 1 { format!("{}.", i + 1) } else { String::new() };
        ps.extend(split_passages(page, d, &prefix));
    }
    Ok((make_doc(stem, source, d, authors, ps, "PDF").into_iter().collect(), warn))
}

#[cfg(not(feature = "pdf"))]
pub fn from_pdf(stem: &str, _bytes: &[u8], _source: &str, _d: &LocalDefaults, _authors: &AuthorDb) -> Result<(Vec<DocInput>, Option<String>), String> {
    Err(format!("{}: this build of the program was compiled without PDF support", stem))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splits() {
        let d = LocalDefaults::default();
        let ps = split_passages("Arma virumque cano.\nTroiae qui primus.\n\nSecond para\nhere.", &d, "");
        assert_eq!(ps.len(), 2);
        assert_eq!(ps[1].text, "Second para here.");
        let ps = split_passages("μῆνιν ἄειδε\nθεά", &d, "");
        assert_eq!(ps.len(), 2);
        assert_eq!(ps[0].lang, L_GRC);
    }
}
