//! Pangaprofiilid: veerukaardid ja automaatne tuvastus.
//!
//! Iga pank annab väljavõtte eri veergudega. Profiil kirjeldab, kuidas faili
//! päis meie ühisteks väljadeks tõlkida, kas failis on reatüübid (10/20/82/86)
//! ja kas summa on märgiga või tuleb suund eraldi veerust.

use std::collections::HashMap;

use crate::text::fold;

/// Kõigile pankadele ühised veerunimed (eesti ja inglise keeles).
const COMMON_ALIASES: &[(&str, &str)] = &[
    ("Kliendi konto", "account"),
    ("Konto", "account"),
    ("Account", "account"),
    ("Client account", "account"),
    ("Reatüüp", "row_type"),
    ("Row type", "row_type"),
    ("Kuupäev", "date"),
    ("Date", "date"),
    ("Saaja/Maksja", "counterparty"),
    ("Saaja/maksja nimi", "counterparty"),
    ("Payee", "counterparty"),
    ("Counterparty", "counterparty"),
    ("Saaja/maksja konto", "counterparty_account"),
    ("Selgitus", "description"),
    ("Description", "description"),
    ("Summa", "amount"),
    ("Amount", "amount"),
    ("Valuuta", "currency"),
    ("Currency", "currency"),
    ("Deebet/Kreedit", "direction"),
    ("Deebet/kreedit", "direction"),
    ("Deebet/kreedit (D/C)", "direction"),
    ("Deebet/Kreedit (D/C)", "direction"),
    ("Debit/Credit", "direction"),
    ("Debit/Credit (D/C)", "direction"),
    ("Debit credit", "direction"),
    ("Deebet", "debit"),
    ("Kreedit", "credit"),
    ("Debit", "debit"),
    ("Credit", "credit"),
    ("Deebet summa", "debit"),
    ("Kreedit summa", "credit"),
    ("Arhiveerimistunnus", "archive_id"),
    ("Archival ID", "archive_id"),
    ("Archive ID", "archive_id"),
    ("Tehingu tüüp", "tx_type"),
    ("Transaction type", "tx_type"),
    ("Viitenumber", "reference"),
    ("Reference", "reference"),
    ("Reference number", "reference"),
    ("Dokumendi number", "document"),
    ("Document number", "document"),
    ("Tühi (ei kasutata)", "_ignored"),
    ("Tühi", "_ignored"),
    ("Empty", "_ignored"),
    ("Saaja/maksja panga kood", "counterparty_bank"),
    ("Beneficiary’s/remitter’s bank code", "counterparty_bank"),
];

#[derive(Debug)]
pub struct BankProfile {
    pub id: &'static str,
    pub name: &'static str,
    pub aliases: &'static [(&'static str, &'static str)],
    pub required: &'static [&'static str],
    pub row_types: bool,
    pub priority: i32,
    pub distinctive: &'static [&'static str],
}

impl BankProfile {
    pub fn map_header(&self, header: &[String]) -> (HashMap<String, usize>, Vec<String>) {
        let mut mapping = HashMap::new();
        let mut unknown = Vec::new();
        for (index, cell) in header.iter().enumerate() {
            let key = fold(cell);
            let canonical = self.canonical(&key);
            match canonical {
                Some("_ignored") => {}
                Some(field) => {
                    mapping.entry(field.to_string()).or_insert(index);
                }
                None => {
                    if !key.is_empty() {
                        unknown.push(cell.trim().to_string());
                    }
                }
            }
        }
        (mapping, unknown)
    }

    fn canonical(&self, key: &str) -> Option<&'static str> {
        for (name, field) in self.aliases {
            if fold(name) == key {
                return Some(field);
            }
        }
        for (name, field) in COMMON_ALIASES {
            if fold(name) == key {
                return Some(field);
            }
        }
        None
    }
}

pub static SWEDBANK: BankProfile = BankProfile {
    id: "swedbank",
    name: "Swedbank",
    aliases: &[],
    required: &["row_type", "date", "amount", "direction"],
    row_types: true,
    priority: 30,
    distinctive: &["row_type"],
};

const LHV_ALIASES: &[(&str, &str)] = &[
    ("Beneficiary’s/remitter’s account", "counterparty_account"),
    ("Beneficiary’s/remitter’s name", "counterparty"),
];

pub static LHV: BankProfile = BankProfile {
    id: "lhv",
    name: "LHV",
    aliases: LHV_ALIASES,
    required: &["date", "amount"],
    row_types: false,
    priority: 20,
    distinctive: &["reference", "archive_id"],
};

const SEB_ALIASES: &[(&str, &str)] = &[
    ("Saaja/maksja panga kood", "counterparty_bank"),
    ("Beneficiary’s/remitter’s account", "counterparty_account"),
    ("Beneficiary’s/remitter’s name", "counterparty"),
];

pub static SEB: BankProfile = BankProfile {
    id: "seb",
    name: "SEB",
    aliases: SEB_ALIASES,
    required: &["date", "amount"],
    row_types: false,
    priority: 20,
    distinctive: &["counterparty_bank"],
};

pub static GENERIC: BankProfile = BankProfile {
    id: "generic",
    name: "Üldine",
    aliases: &[],
    required: &["date"],
    row_types: false,
    priority: 0,
    distinctive: &[],
};

pub static PROFILES: [&BankProfile; 4] = [&SWEDBANK, &LHV, &SEB, &GENERIC];

#[derive(Debug)]
pub struct ProfileMatch {
    pub profile: &'static BankProfile,
    pub mapping: HashMap<String, usize>,
    pub unknown: Vec<String>,
}

fn required_ok(profile: &BankProfile, mapping: &HashMap<String, usize>) -> bool {
    if profile.id == GENERIC.id {
        return mapping.contains_key("date")
            && ["amount", "debit", "credit"]
                .iter()
                .any(|field| mapping.contains_key(*field));
    }
    if profile.id == LHV.id {
        return profile
            .required
            .iter()
            .all(|field| mapping.contains_key(*field))
            && (mapping.contains_key("reference") || mapping.contains_key("archive_id"));
    }
    if profile.id == SEB.id {
        return profile
            .required
            .iter()
            .all(|field| mapping.contains_key(*field))
            && mapping.contains_key("counterparty_bank");
    }
    profile
        .required
        .iter()
        .all(|field| mapping.contains_key(*field))
}

fn score(profile: &BankProfile, mapping: &HashMap<String, usize>) -> (bool, i32, usize, i32) {
    let distinctive = profile
        .distinctive
        .iter()
        .filter(|field| mapping.contains_key(**field))
        .count() as i32;
    let row_type_bonus = if profile.row_types && mapping.contains_key("row_type") {
        100
    } else {
        0
    };
    (
        required_ok(profile, mapping),
        row_type_bonus + distinctive,
        mapping.len(),
        profile.priority,
    )
}

/// Vali päise järgi parim profiil.
///
/// Kui ükski profiil ei ole täielik, tagastatakse üldine profiil — parser
/// annab siis arusaadava vea puuduvate veergude kohta.
pub fn detect_profile(header: &[String]) -> ProfileMatch {
    // Reatüübi veerg on selge struktuurne tunnus — ainult Swedbanki profiil
    // oskab neid ridu tõlgendada.
    for profile in [&SWEDBANK, &LHV, &SEB, &GENERIC] {
        if !profile.row_types {
            continue;
        }
        let (mapping, unknown) = profile.map_header(header);
        if mapping.contains_key("row_type") {
            return ProfileMatch {
                profile,
                mapping,
                unknown,
            };
        }
    }

    let mut best: Option<((bool, i32, usize, i32), ProfileMatch)> = None;
    for profile in PROFILES {
        let (mapping, unknown) = profile.map_header(header);
        let candidate = (
            score(profile, &mapping),
            ProfileMatch {
                profile,
                mapping,
                unknown,
            },
        );
        if best
            .as_ref()
            .map(|(best_score, _)| candidate.0 > *best_score)
            .unwrap_or(true)
        {
            best = Some(candidate);
        }
    }

    if let Some((best_score, best_match)) = best {
        if best_score.0 {
            return best_match;
        }
    }

    let (mapping, unknown) = GENERIC.map_header(header);
    ProfileMatch {
        profile: &GENERIC,
        mapping,
        unknown,
    }
}

pub fn missing_fields(match_: &ProfileMatch) -> Vec<&'static str> {
    if match_.profile.id == GENERIC.id {
        let mut missing = Vec::new();
        if !match_.mapping.contains_key("date") {
            missing.push("date");
        }
        if !["amount", "debit", "credit"]
            .iter()
            .any(|field| match_.mapping.contains_key(*field))
        {
            missing.push("amount");
        }
        return missing;
    }
    match_
        .profile
        .required
        .iter()
        .copied()
        .filter(|field| !match_.mapping.contains_key(*field))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swedbank_wins_when_row_type_is_present() {
        let header = [
            "Kliendi konto",
            "Reatüüp",
            "Kuupäev",
            "Saaja/Maksja",
            "Selgitus",
            "Summa",
            "Valuuta",
            "Deebet/Kreedit",
        ]
        .map(ToOwned::to_owned);
        let match_ = detect_profile(&header);
        assert_eq!(match_.profile.id, "swedbank");
        assert_eq!(match_.mapping["row_type"], 1);
    }

    #[test]
    fn generic_file_does_not_become_lhv() {
        let header = ["Kuupäev", "Selgitus", "Summa"].map(ToOwned::to_owned);
        let match_ = detect_profile(&header);
        assert_eq!(match_.profile.id, "generic");
    }
}
