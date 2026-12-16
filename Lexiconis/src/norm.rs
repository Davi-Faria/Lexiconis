//! Text normalisation, tokenisation and Beta Code conversion for Greek and Latin.
//!
//! Search works on a *folded* form of every word:
//!   * all accents, breathings, iota subscripts, diaereses and vowel-length marks are removed
//!   * upper case becomes lower case, every sigma becomes σ
//!   * Latin j -> i and v -> u (so "iam"/"jam" and "uir"/"vir" are the same word), æ -> ae, œ -> oe
//!   * every apostrophe-like character becomes ' (kept only on Greek words, where it marks elision)

use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

#[derive(Clone, Copy, Debug)]
pub struct Tok {
    pub s: u32,
    pub e: u32,
}

pub fn is_apos(c: char) -> bool {
    matches!(
        c,
        '\'' | '\u{2019}' | '\u{02BC}' | '\u{1FBD}' | '\u{1FBF}' | '\u{02B9}' | '\u{2018}'
    )
}

/// Characters that appear inside words in editorial text and must not split them.
fn is_inner_ignorable(c: char) -> bool {
    matches!(c, '[' | ']' | '<' | '>' | '(' | ')' | '\u{27E6}' | '\u{27E7}' | '\u{00AD}' | '\u{200B}')
}

fn is_word_char(c: char) -> bool {
    (c.is_alphabetic() && !is_apos(c)) || is_combining_mark(c)
}

/// Split text into word tokens (byte spans). A trailing apostrophe stays on the word (Greek elision).
pub fn tokenize(text: &str) -> Vec<Tok> {
    let mut toks = Vec::with_capacity(text.len() / 6);
    let mut start: Option<usize> = None;
    let mut end = 0usize;
    let mut it = text.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if is_apos(c) {
            if let Some(s) = start.take() {
                toks.push(Tok { s: s as u32, e: (i + c.len_utf8()) as u32 });
            }
            continue;
        }
        if is_word_char(c) {
            if start.is_none() {
                if is_combining_mark(c) {
                    continue;
                }
                start = Some(i);
            }
            end = i + c.len_utf8();
        } else if is_inner_ignorable(c) {
            if start.is_some() {
                let cont = matches!(it.peek(), Some(&(_, n)) if is_word_char(n));
                if !cont {
                    let s = start.take().unwrap();
                    toks.push(Tok { s: s as u32, e: end as u32 });
                }
            }
        } else if let Some(s) = start.take() {
            toks.push(Tok { s: s as u32, e: end as u32 });
        }
    }
    if let Some(s) = start {
        toks.push(Tok { s: s as u32, e: end as u32 });
    }
    toks
}

fn is_greek_char(c: char) -> bool {
    ('\u{0370}'..='\u{03FF}').contains(&c) || ('\u{1F00}'..='\u{1FFF}').contains(&c)
}

fn fold_letter(lc: char, out: &mut String, has_greek: &mut bool) {
    let m = match lc {
        'ς' | 'ϲ' => 'σ',
        'ϐ' => 'β',
        'ϑ' => 'θ',
        'ϕ' => 'φ',
        'ϖ' => 'π',
        'ϰ' => 'κ',
        'ϱ' => 'ρ',
        'ϵ' => 'ε',
        'j' => 'i',
        'v' => 'u',
        'ſ' => 's',
        'æ' => {
            out.push_str("ae");
            return;
        }
        'œ' => {
            out.push_str("oe");
            return;
        }
        x => x,
    };
    if is_greek_char(m) {
        *has_greek = true;
    }
    out.push(m);
}

/// Fully folded form used by the index (no diacritics, case-insensitive).
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut has_greek = false;
    for c in s.nfd() {
        if is_combining_mark(c) {
            continue;
        }
        if is_apos(c) {
            out.push('\'');
            continue;
        }
        if !c.is_alphabetic() {
            continue;
        }
        for lc in c.to_lowercase() {
            fold_letter(lc, &mut out, &mut has_greek);
        }
    }
    if out.ends_with('\'') && !has_greek {
        out.pop();
    }
    out
}

/// Case/sigma/u-v folded form that KEEPS accents and breathings (for diacritic-sensitive matching).
pub fn fold_exact(s: &str) -> String {
    let mut tmp = String::with_capacity(s.len() + 4);
    let mut has_greek = false;
    for c in s.nfd() {
        if is_combining_mark(c) {
            // unify psili variants
            tmp.push(if c == '\u{0343}' { '\u{0313}' } else { c });
            continue;
        }
        if is_apos(c) {
            tmp.push('\'');
            continue;
        }
        if !c.is_alphabetic() {
            continue;
        }
        for lc in c.to_lowercase() {
            fold_letter(lc, &mut tmp, &mut has_greek);
        }
    }
    if tmp.ends_with('\'') && !has_greek {
        tmp.pop();
    }
    tmp.nfc().collect()
}

/// Like `normalize`, but keeps punctuation (so wildcards and regex syntax survive).
pub fn normalize_pattern(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut has_greek = false;
    let mut escaped = false;
    for c in s.nfd() {
        if is_combining_mark(c) {
            continue;
        }
        if escaped {
            out.push(c);
            escaped = false;
            continue;
        }
        if c == '\\' {
            out.push(c);
            escaped = true;
            continue;
        }
        if is_apos(c) {
            out.push('\'');
            continue;
        }
        if c.is_alphabetic() {
            for lc in c.to_lowercase() {
                fold_letter(lc, &mut out, &mut has_greek);
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn is_greek_text(s: &str) -> bool {
    s.chars().any(is_greek_char)
}

pub fn is_ascii_wordish(s: &str) -> bool {
    s.is_ascii() && s.chars().any(|c| c.is_ascii_alphabetic())
}

fn beta_letter(c: char) -> Option<char> {
    Some(match c {
        'a' => 'α',
        'b' => 'β',
        'g' => 'γ',
        'd' => 'δ',
        'e' => 'ε',
        'z' => 'ζ',
        'h' => 'η',
        'q' => 'θ',
        'i' => 'ι',
        'k' => 'κ',
        'l' => 'λ',
        'm' => 'μ',
        'n' => 'ν',
        'c' => 'ξ',
        'o' => 'ο',
        'p' => 'π',
        'r' => 'ρ',
        's' => 'σ',
        't' => 'τ',
        'u' => 'υ',
        'f' => 'φ',
        'x' => 'χ',
        'y' => 'ψ',
        'w' => 'ω',
        'v' => 'ϝ',
        _ => return None,
    })
}

/// Convert TLG-style Beta Code (e.g. `lo/gos`, `*)aqhnai=os`) to polytonic Unicode.
/// Characters that are not Beta Code letters or diacritics (wildcards, spaces, Greek) pass through.
pub fn beta_to_greek(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut upper = false;
    let mut pending: Vec<char> = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        let mark = match c {
            ')' => Some('\u{0313}'),
            '(' => Some('\u{0314}'),
            '/' => Some('\u{0301}'),
            '\\' => Some('\u{0300}'),
            '=' => Some('\u{0342}'),
            '+' => Some('\u{0308}'),
            '|' => Some('\u{0345}'),
            _ => None,
        };
        if c == '*' {
            upper = true;
            continue;
        }
        if let Some(m) = mark {
            if upper {
                pending.push(m);
            } else {
                out.push(m);
            }
            continue;
        }
        if let Some(mut g) = beta_letter(c.to_ascii_lowercase()) {
            if g == 'σ' && !upper {
                let next_is_letter = chars[i + 1..]
                    .iter()
                    .find(|n| !matches!(**n, ')' | '(' | '/' | '\\' | '=' | '+' | '|'))
                    .map(|n| n.is_ascii_alphabetic() || *n == '*')
                    .unwrap_or(false);
                if !next_is_letter {
                    g = 'ς';
                }
            }
            if upper {
                for u in g.to_uppercase() {
                    out.push(u);
                }
                upper = false;
            } else {
                out.push(g);
            }
            for m in pending.drain(..) {
                out.push(m);
            }
            continue;
        }
        upper = false;
        out.push(c);
    }
    out.nfc().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_greek() {
        assert_eq!(normalize("Μῆνιν"), "μηνιν");
        assert_eq!(normalize("λόγος"), "λογοσ");
        assert_eq!(normalize("λόγοϲ"), "λογοσ");
        assert_eq!(normalize("ᾠδή"), "ωδη");
        assert_eq!(normalize("δʼ"), "δ'");
    }

    #[test]
    fn folds_latin() {
        assert_eq!(normalize("Vir"), "uir");
        assert_eq!(normalize("jam"), "iam");
        assert_eq!(normalize("Aeneās"), "aeneas");
        assert_eq!(normalize("virumque'"), "uirumque");
        assert_eq!(normalize("Cæsar"), "caesar");
    }

    #[test]
    fn tokenizes() {
        let t = "ἀλλ’ ἐγώ, μῆνιν ἄειδε";
        let toks = tokenize(t);
        let w: Vec<&str> = toks.iter().map(|k| &t[k.s as usize..k.e as usize]).collect();
        assert_eq!(w, vec!["ἀλλ’", "ἐγώ", "μῆνιν", "ἄειδε"]);
        let t2 = "[ἀ]νήρ (arma) uirum-que";
        let w2: Vec<String> = tokenize(t2).iter().map(|k| normalize(&t2[k.s as usize..k.e as usize])).collect();
        assert_eq!(w2, vec!["ανηρ", "arma", "uirum", "que"]);
    }

    #[test]
    fn beta() {
        assert_eq!(beta_to_greek("lo/gos"), "λόγος");
        assert_eq!(beta_to_greek("*)aqhnai=os"), "Ἀθηναῖος");
        assert_eq!(beta_to_greek("a)nh/r"), "ἀνήρ");
        assert_eq!(beta_to_greek("lo*"), "λο*".replace('*', "")); // stray * dropped
        assert_eq!(normalize(&beta_to_greek("logos")), "λογοσ");
    }

    #[test]
    fn exact_keeps_accents() {
        assert_ne!(fold_exact("λόγος"), fold_exact("λογος"));
        assert_eq!(fold_exact("Λόγος"), fold_exact("λόγοϲ"));
    }
}
