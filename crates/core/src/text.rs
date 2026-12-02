//! Teksti normaliseerimine.
//!
//! Pangaväljavõtete kaupmehenimed on saastunud: suurtähed, topeltühikud,
//! poekoodid, diakriitika kõikumine. Normaliseerime enne igasugust
//! sobitamist ja **sõnade** kaupa, mitte alamstringina — muidu leiab "rimi"
//! sõnast "KONVERTEERIMISTASU".

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

/// Väiketähed, ilma diakriitikata, kirjavahemärgid tühikuteks.
pub fn fold(value: &str) -> String {
    if value.is_empty() {
        return String::new();
    }

    let mut out = String::with_capacity(value.len());
    let mut pending_space = false;

    for ch in value.nfkd().filter(|c| !is_combining_mark(*c)) {
        for lower in ch.to_lowercase() {
            if lower.is_ascii_alphanumeric() {
                if pending_space && !out.is_empty() {
                    out.push(' ');
                }
                pending_space = false;
                out.push(lower);
            } else {
                pending_space = true;
            }
        }
    }

    out
}

pub fn tokens(value: &str) -> Vec<String> {
    fold(value)
        .split_whitespace()
        .map(ToOwned::to_owned)
        .collect()
}

/// Loetav vastaspool: `\` eraldajad ja topeltühikud korrastatud.
pub fn clean_counterparty(value: &str) -> String {
    if value.is_empty() {
        return String::new();
    }
    value
        .replace('\\', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_removes_diacritics_and_punctuation() {
        assert_eq!(fold("JAAMAMÕISA JÄÄTMEJAAM"), "jaamamoisa jaatmejaam");
        assert_eq!(fold("K-Rauta Raadi 60532"), "k rauta raadi 60532");
        assert_eq!(fold("  mitu   tühikut  "), "mitu tuhikut");
        assert_eq!(fold(""), "");
    }

    #[test]
    fn tokens_are_words() {
        assert_eq!(
            tokens("KONVERTEERIMISTASU 0.09 EUR"),
            vec!["konverteerimistasu", "0", "09", "eur"]
        );
    }

    #[test]
    fn clean_counterparty_collapses_spaces() {
        assert_eq!(clean_counterparty("A\\B   C"), "A B C");
        assert_eq!(clean_counterparty(""), "");
    }
}
