//! Author names and dates. The CTS catalogues give author names but no dates, so dates come from
//! a small curated table (`data/authors.csv`, compiled into the program). A file called
//! `authors.csv` in the data folder is read first and overrides the built-in table.

use crate::norm::normalize_pattern;

const BUILTIN: &str = include_str!("../data/authors.csv");

#[derive(Clone, Debug)]
pub struct AuthorInfo {
    pub label: String,
    pub from: i32,
    pub to: i32,
}

struct Entry {
    aliases: Vec<String>, // each padded with spaces, e.g. " vergilius maro "
    info: AuthorInfo,
}

pub struct AuthorDb {
    entries: Vec<Entry>,
}

/// lower-case, strip diacritics, keep only letters/digits as words separated by single spaces, pad with spaces
pub fn word_key(s: &str) -> String {
    let n = normalize_pattern(s);
    let mut out = String::from(" ");
    let mut last_space = true;
    for c in n.chars() {
        if c.is_alphanumeric() {
            out.push(c);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    if !out.ends_with(' ') {
        out.push(' ');
    }
    out
}

impl AuthorDb {
    pub fn load(user_csv: Option<&str>) -> AuthorDb {
        let mut entries = Vec::new();
        for src in user_csv.into_iter().chain(std::iter::once(BUILTIN)) {
            for line in src.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let cols: Vec<&str> = line.split(';').collect();
                if cols.len() < 4 {
                    continue;
                }
                let (Ok(from), Ok(to)) = (cols[2].trim().parse::<i32>(), cols[3].trim().parse::<i32>()) else { continue };
                let aliases = cols[0]
                    .split('|')
                    .map(|a| word_key(a))
                    .filter(|a| a.trim().len() > 1)
                    .collect::<Vec<_>>();
                entries.push(Entry { aliases, info: AuthorInfo { label: cols[1].trim().to_string(), from, to } });
            }
        }
        AuthorDb { entries }
    }

    /// Look an author up by name and/or CTS group id. Pseudepigrapha get no date.
    pub fn lookup(&self, name: &str, group_id: &str) -> Option<AuthorInfo> {
        let key = word_key(&format!("{} {}", name, group_id));
        let pseudo = key.contains(" pseudo ") || key.contains(" ps ") || key.contains(" pseudepigrapha ");
        if pseudo {
            return None;
        }
        for e in &self.entries {
            if e.aliases.iter().any(|a| key.contains(a.as_str())) {
                return Some(e.info.clone());
            }
        }
        None
    }
}

pub fn fmt_year(y: i32) -> String {
    if y <= 0 {
        format!("{} BC", -y)
    } else {
        format!("AD {}", y)
    }
}

pub fn date_label(from: i32, to: i32) -> String {
    if from <= 0 && to <= 0 {
        format!("{}–{} BC", -from, -to)
    } else if from > 0 && to > 0 {
        format!("AD {}–{}", from, to)
    } else {
        format!("{} – {}", fmt_year(from), fmt_year(to))
    }
}

pub fn period_for(from: i32, to: i32) -> &'static str {
    let mid = (from + to) / 2;
    match mid {
        i32::MIN..=-481 => "Archaic (to 480 BC)",
        -480..=-324 => "Classical (480–323 BC)",
        -323..=-28 => "Hellenistic / Republic (323–28 BC)",
        -27..=149 => "Early Empire (27 BC–AD 150)",
        150..=299 => "Later Empire (AD 150–300)",
        300..=599 => "Late Antiquity (AD 300–600)",
        _ => "Medieval / Byzantine (after AD 600)",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lookups() {
        let db = AuthorDb::load(None);
        assert_eq!(db.lookup("P. Vergilius Maro (Virgil)", "phi0690").unwrap().label, "Virgil");
        assert_eq!(db.lookup("Seneca the Elder", "").unwrap().label, "Seneca the Elder");
        assert_eq!(db.lookup("L. Annaeus Seneca (Seneca the Younger)", "").unwrap().label, "Seneca the Younger");
        assert_eq!(db.lookup("Dio Chrysostom", "").unwrap().label, "Dio Chrysostom");
        assert!(db.lookup("pseudo-Plutarch", "").is_none());
        assert!(db.lookup("Anonymous", "ggm0001").is_none());
        assert_eq!(db.lookup("Homer", "tlg0012").unwrap().from, -800);
        assert_eq!(period_for(-70, -19), "Hellenistic / Republic (323–28 BC)");
    }
}
