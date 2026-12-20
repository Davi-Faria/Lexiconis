//! Export of search results to Excel (.xlsx) and CSV.

use crate::corpus::now_string;
use crate::search::{Hit, Query};
use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Workbook};
use std::collections::BTreeMap;

const HEADERS: &[&str] = &[
    "#", "Citation", "Reference", "Author", "Work", "Language", "Date", "Period", "Context before", "Match", "Context after",
    "Passage text", "Translation ref.", "Translation", "Translation source", "CTS URN", "Edition", "Source edition (file header)",
    "Link to source edition", "Editions to consult", "Collection", "Licence", "Scaife link", "Logeion link",
];

fn cut(s: &str) -> String {
    if s.chars().count() > 32000 {
        s.chars().take(32000).collect()
    } else {
        s.to_string()
    }
}

/// `lines`: how entries of the multi-line cells (source edition, scans, editions to consult) are joined:
/// a newline in Excel, " | " in CSV.
fn row(i: usize, h: &Hit, lines: &str) -> Vec<String> {
    let (tr, tt, tl) = match &h.translation {
        Some(t) => (t.reference.clone(), t.text.clone(), t.label.clone()),
        None => (String::new(), String::new(), String::new()),
    };
    let ml = |s: &str| s.split('\n').filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join(lines);
    vec![
        (i + 1).to_string(),
        h.citation.clone(),
        h.reference.clone(),
        h.author.clone(),
        h.title.clone(),
        h.lang.clone(),
        h.date.clone(),
        h.period.clone(),
        h.left.clone(),
        h.hit.clone(),
        h.right.clone(),
        h.passage.clone(),
        tr,
        tt,
        tl,
        h.urn.clone(),
        h.edition.clone(),
        ml(&h.source_edition),
        ml(&h.source_scan),
        ml(&h.consult),
        h.source.clone(),
        h.license.clone(),
        h.scaife.clone(),
        h.logeion.clone(),
    ]
}

pub fn to_csv(hits: &[Hit]) -> Vec<u8> {
    let mut out = String::from("\u{feff}");
    let esc = |s: &str| format!("\"{}\"", s.replace('"', "\"\"").replace(['\r', '\n'], " "));
    out.push_str(&HEADERS.iter().map(|h| esc(h)).collect::<Vec<_>>().join(","));
    out.push_str("\r\n");
    for (i, h) in hits.iter().enumerate() {
        out.push_str(&row(i, h, " | ").iter().map(|c| esc(c)).collect::<Vec<_>>().join(","));
        out.push_str("\r\n");
    }
    out.into_bytes()
}

/// `sources`: (collection name, licence, attribution) for every collection that appears in the results.
pub fn to_xlsx(hits: &[Hit], q: &Query, sources: &[(String, String, String)]) -> Result<Vec<u8>, String> {
    let e = |x: rust_xlsxwriter::XlsxError| x.to_string();
    let mut wb = Workbook::new();
    let head = Format::new().set_bold().set_background_color(0xDCE6F1).set_border(FormatBorder::Thin).set_text_wrap();
    let wrap = Format::new().set_text_wrap().set_align(FormatAlign::Top);
    let right = Format::new().set_align(FormatAlign::Right).set_align(FormatAlign::Top);
    let bold = Format::new().set_bold();

    let ws = wb.add_worksheet();
    ws.set_name("Results").map_err(e)?;
    for (c, h) in HEADERS.iter().enumerate() {
        ws.write_string_with_format(0, c as u16, *h, &head).map_err(e)?;
    }
    let widths = [5.0, 34.0, 11.0, 20.0, 26.0, 8.0, 14.0, 22.0, 42.0, 22.0, 42.0, 60.0, 11.0, 60.0, 30.0, 40.0, 30.0, 48.0, 36.0, 64.0, 26.0, 18.0, 30.0, 30.0];
    for (c, w) in widths.iter().enumerate() {
        ws.set_column_width(c as u16, *w).map_err(e)?;
    }
    for (i, h) in hits.iter().enumerate() {
        let r = (i + 1) as u32;
        for (c, v) in row(i, h, "\n").iter().enumerate() {
            let v = cut(v);
            match c {
                8 => ws.write_string_with_format(r, c as u16, &v, &right),
                _ => ws.write_string_with_format(r, c as u16, &v, &wrap),
            }
            .map_err(e)?;
        }
    }
    ws.set_freeze_panes(1, 0).map_err(e)?;
    if !hits.is_empty() {
        ws.autofilter(0, 0, hits.len() as u32, (HEADERS.len() - 1) as u16).map_err(e)?;
    }

    let ws2 = wb.add_worksheet();
    ws2.set_name("Search").map_err(e)?;
    let mut info: Vec<(&str, String)> = vec![
        ("Search for", q.q.clone()),
        ("Match type", q.mode.clone()),
        ("Several words", if q.q.split_whitespace().count() > 1 { format!("{} (within {} words for 'near')", q.multi, q.near) } else { "n/a".into() }),
        ("Language", q.lang.clone()),
        ("Accents significant", q.diacritics.to_string()),
        ("Hebrew/Aramaic prefixes", q.prefixes.to_string()),
        ("Supplied (bracketed) text", match q.recon.as_str() { "skip_full" => "words supplied in full left out".to_string(), "skip_any" => "words with any supplied letter left out".to_string(), _ => "included".to_string() }),
        ("Authors filter", q.authors.join(", ")),
        ("Works filter", q.works.join(", ")),
        ("Date filter", format!("{} to {}", q.date_from.map(|y| y.to_string()).unwrap_or("-".into()), q.date_to.map(|y| y.to_string()).unwrap_or("-".into()))),
        ("Results exported", hits.len().to_string()),
        ("Generated", now_string()),
        ("Tool", "Lexiconis (glsearch)".into()),
    ];
    info.push(("Note", "Dates are conventional approximations for the author; check them before citing. Translation passages are the nearest aligned unit of the installed translation.".into()));
    info.push((
        "Source edition",
        "'Source edition (file header)' is what the XML file itself says about the printed edition (or manuscript, or object) the digital text was made from, with a link where the file gives one (a scan of the book for Perseus, First1KGreek and Patrologia Latina texts; the papyri.info or I.Sicily record for papyri and inscriptions). It is the edition behind the words you searched, not necessarily the best one to cite: check it against a modern critical edition.".into(),
    ));
    info.push((
        "Editions to consult",
        "Other editions for further research: those the file itself lists (I.Sicily, papyri.info), a short hand-checked list of standard modern critical editions for major works, and editions recorded in the Perseus Catalog (tagged [Perseus Catalog]; newest first, links may be out of date). The lists are incomplete: an empty cell means nothing is recorded, not that no edition exists.".into(),
    ));
    ws2.set_column_width(0, 24).map_err(e)?;
    ws2.set_column_width(1, 90).map_err(e)?;
    for (i, (k, v)) in info.iter().enumerate() {
        ws2.write_string_with_format(i as u32, 0, *k, &bold).map_err(e)?;
        ws2.write_string_with_format(i as u32, 1, &cut(v), &wrap).map_err(e)?;
    }

    let ws3 = wb.add_worksheet();
    ws3.set_name("Sources & licences").map_err(e)?;
    for (c, h) in ["Collection", "Licence", "Attribution"].iter().enumerate() {
        ws3.write_string_with_format(0, c as u16, *h, &head).map_err(e)?;
    }
    ws3.set_column_width(0, 46).map_err(e)?;
    ws3.set_column_width(1, 40).map_err(e)?;
    ws3.set_column_width(2, 110).map_err(e)?;
    let mut sources: Vec<(String, String, String)> = sources.to_vec();
    if hits.iter().any(|h| h.consult.contains(crate::editions::CATALOG_TAG)) {
        sources.push((
            "Perseus Catalog (editions to consult)".into(),
            "CC BY-SA 3.0 US".into(),
            "Perseus Catalog, Perseus Digital Library, Tufts University. https://github.com/PerseusDL/catalog_data . Entries in the 'Editions to consult' column tagged [Perseus Catalog] come from this catalogue (reformatted).".into(),
        ));
    }
    let uniq: BTreeMap<&String, (&String, &String)> = sources.iter().map(|(n, l, a)| (n, (l, a))).collect();
    for (i, (n, (l, a))) in uniq.iter().enumerate() {
        let r = (i + 1) as u32;
        ws3.write_string_with_format(r, 0, n.as_str(), &wrap).map_err(e)?;
        ws3.write_string_with_format(r, 1, l.as_str(), &wrap).map_err(e)?;
        ws3.write_string_with_format(r, 2, a.as_str(), &wrap).map_err(e)?;
    }
    wb.save_to_buffer().map_err(e)
}
