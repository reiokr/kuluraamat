//! Kategooriad ja reeglid.
//!
//! Reegel on muster, mis sobitub **tervete sõnade** kaupa (mitte
//! alamstringina) vastaspoole nime või selgituse peale. `*` mustri lõpus
//! tähendab algustähte: `hooldaja*` tabab "hooldajatoetus", aga mitte
//! "hooldus".
//!
//! Prioriteet: väiksem number = varem. Säästmine (0) ja pereliikme
//! ülekanne (5) käivad enne kõiki kaupmehe-reegleid.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::model::{Category, Kind};
use crate::text::{fold, tokens};

/// Tõsta seda, kui seemnereegleid muudad. Siis arvutatakse juba imporditud
/// reeglipõhised read järgmisel käivitamisel uuesti üle.
pub const SEED_RULES_VERSION: i64 = 3;

pub fn categories() -> Vec<Category> {
    vec![
        // --- kulud ---
        Category::new("Toidukaubad", Kind::Expense, "#5b9d4a", 10),
        Category::new("Rõivad & jalatsid", Kind::Expense, "#8a5a7a", 15),
        Category::new("Kodu & remont", Kind::Expense, "#b87333", 20),
        Category::new("Korteriühistu", Kind::Expense, "#8c6d4f", 30),
        Category::new("Kütus", Kind::Expense, "#c0392b", 40),
        Category::new("Elekter", Kind::Expense, "#d4a017", 50),
        Category::new("Side & internet", Kind::Expense, "#2e7bb5", 60),
        Category::new("Kindlustus", Kind::Expense, "#6b5b95", 70),
        Category::new("Prügi & jäätmed", Kind::Expense, "#7f8c3a", 80),
        Category::new("Ravimid ja ravikulud", Kind::Expense, "#a05a5a", 85),
        Category::new("Parkimine", Kind::Expense, "#4a6d7c", 90),
        Category::new("Pangatasu", Kind::Expense, "#7d7d7d", 100),
        Category::new("Tarkvara", Kind::Expense, "#3f8f8f", 110),
        Category::new("Tehnika & seadmed", Kind::Expense, "#5a6b8c", 120),
        // --- tulud ---
        Category::new("Üüritulu", Kind::Income, "#2e8b57", 210),
        Category::new("Kommunaalide hüvitis", Kind::Income, "#3aa76d", 220),
        Category::new("Toetused", Kind::Income, "#4caf7d", 230),
        Category::new("Muu tulu", Kind::Income, "#7fbf9f", 240),
        // --- liikumised ---
        Category::new("Ülekanne pereliikmega", Kind::Transfer, "#8e7cc3", 310),
        Category::new("Säästmine (ümardus)", Kind::Savings, "#9b8bb4", 320),
    ]
}

pub fn category_map() -> HashMap<String, Category> {
    categories()
        .into_iter()
        .map(|category| (category.name.clone(), category))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuleField {
    #[serde(rename = "counterparty")]
    Counterparty,
    #[serde(rename = "description")]
    Description,
    #[serde(rename = "both")]
    Both,
}

impl RuleField {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "counterparty" => Some(Self::Counterparty),
            "description" => Some(Self::Description),
            "both" => Some(Self::Both),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Counterparty => "counterparty",
            Self::Description => "description",
            Self::Both => "both",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub pattern: String,
    pub category: String,
    #[serde(default = "default_field")]
    pub field: RuleField,
    #[serde(default = "default_priority")]
    pub priority: i32,
}

fn default_field() -> RuleField {
    RuleField::Both
}

fn default_priority() -> i32 {
    50
}

impl Rule {
    pub fn new(pattern: &str, category: &str, field: RuleField, priority: i32) -> Self {
        Self {
            pattern: pattern.to_string(),
            category: category.to_string(),
            field,
            priority,
        }
    }

    pub fn label(&self) -> String {
        format!("{} → {}", self.pattern, self.category)
    }
}

// (prioriteet, väli, muster, kategooria)
const RULE_TABLE: &[(i32, RuleField, &str, &str)] = &[
    (
        1,
        RuleField::Description,
        "rahakogujasse",
        "Säästmine (ümardus)",
    ),
    (2, RuleField::Description, "pohipaketi tasu", "Pangatasu"),
    // tulud
    (
        10,
        RuleField::Description,
        "kommunaal*",
        "Kommunaalide hüvitis",
    ),
    (11, RuleField::Description, "uur", "Üüritulu"),
    (12, RuleField::Description, "hooldaja*", "Toetused"),
    (13, RuleField::Description, "toetus", "Toetused"),
    // toidukaubad
    (20, RuleField::Counterparty, "selver", "Toidukaubad"),
    (20, RuleField::Counterparty, "prisma", "Toidukaubad"),
    (20, RuleField::Counterparty, "maxima", "Toidukaubad"),
    (20, RuleField::Counterparty, "coop", "Toidukaubad"),
    (20, RuleField::Counterparty, "rimi", "Toidukaubad"),
    (20, RuleField::Counterparty, "lidl", "Toidukaubad"),
    (20, RuleField::Counterparty, "comarket", "Toidukaubad"),
    // rõivad ja jalatsid
    (
        25,
        RuleField::Counterparty,
        "weekend eeden",
        "Rõivad & jalatsid",
    ),
    (25, RuleField::Counterparty, "reserved", "Rõivad & jalatsid"),
    (
        25,
        RuleField::Counterparty,
        "sportland",
        "Rõivad & jalatsid",
    ),
    (
        25,
        RuleField::Counterparty,
        "decathlon",
        "Rõivad & jalatsid",
    ),
    (25, RuleField::Counterparty, "klick", "Rõivad & jalatsid"),
    (
        25,
        RuleField::Counterparty,
        "denim dream",
        "Rõivad & jalatsid",
    ),
    (25, RuleField::Counterparty, "mohito", "Rõivad & jalatsid"),
    (25, RuleField::Counterparty, "cropp", "Rõivad & jalatsid"),
    (25, RuleField::Counterparty, "sinsay", "Rõivad & jalatsid"),
    (
        25,
        RuleField::Counterparty,
        "new yorker",
        "Rõivad & jalatsid",
    ),
    (25, RuleField::Counterparty, "zara", "Rõivad & jalatsid"),
    // kodu ja remont
    (30, RuleField::Counterparty, "k rauta", "Kodu & remont"),
    (30, RuleField::Counterparty, "ehituse abc", "Kodu & remont"),
    (30, RuleField::Counterparty, "puumarket", "Kodu & remont"),
    (30, RuleField::Counterparty, "senukai", "Kodu & remont"),
    (30, RuleField::Counterparty, "jysk", "Kodu & remont"),
    (30, RuleField::Counterparty, "depo", "Kodu & remont"),
    (30, RuleField::Counterparty, "espak", "Kodu & remont"),
    (30, RuleField::Counterparty, "bauhof", "Kodu & remont"),
    // Magaziin on sega- ja kodukaupade pood, mitte toidupood
    (30, RuleField::Counterparty, "magaziin", "Kodu & remont"),
    // korteriühistu (üldine muster, mitte konkreetne aadress)
    (
        35,
        RuleField::Counterparty,
        "korteriuhistu",
        "Korteriühistu",
    ),
    (35, RuleField::Counterparty, "ku", "Korteriühistu"),
    // kütus
    (40, RuleField::Counterparty, "tankla", "Kütus"),
    (40, RuleField::Counterparty, "olerex", "Kütus"),
    (40, RuleField::Counterparty, "circle k", "Kütus"),
    (40, RuleField::Counterparty, "alexela", "Kütus"),
    (40, RuleField::Counterparty, "neste", "Kütus"),
    // elekter
    (50, RuleField::Counterparty, "elektrum", "Elekter"),
    (50, RuleField::Counterparty, "elektrilevi", "Elekter"),
    // side
    (60, RuleField::Counterparty, "telia", "Side & internet"),
    (60, RuleField::Counterparty, "tele2", "Side & internet"),
    (60, RuleField::Counterparty, "elisa", "Side & internet"),
    // kindlustus
    (70, RuleField::Counterparty, "rendin", "Kindlustus"),
    (70, RuleField::Counterparty, "kindlustus", "Kindlustus"),
    // prügi
    (80, RuleField::Counterparty, "ragn sells", "Prügi & jäätmed"),
    (80, RuleField::Counterparty, "jaatmejaam", "Prügi & jäätmed"),
    // tervis
    (
        85,
        RuleField::Counterparty,
        "apteek",
        "Ravimid ja ravikulud",
    ),
    (
        85,
        RuleField::Counterparty,
        "sudameapteek",
        "Ravimid ja ravikulud",
    ),
    (
        85,
        RuleField::Counterparty,
        "tervis*",
        "Ravimid ja ravikulud",
    ),
    (85, RuleField::Counterparty, "arst*", "Ravimid ja ravikulud"),
    (
        85,
        RuleField::Counterparty,
        "kliinik",
        "Ravimid ja ravikulud",
    ),
    (
        85,
        RuleField::Counterparty,
        "haigla",
        "Ravimid ja ravikulud",
    ),
    (
        85,
        RuleField::Counterparty,
        "hambaarst",
        "Ravimid ja ravikulud",
    ),
    (
        85,
        RuleField::Counterparty,
        "meditsiin",
        "Ravimid ja ravikulud",
    ),
    (
        85,
        RuleField::Counterparty,
        "registratuur",
        "Ravimid ja ravikulud",
    ),
    (
        85,
        RuleField::Counterparty,
        "meliva",
        "Ravimid ja ravikulud",
    ),
    (85, RuleField::Counterparty, "vthk", "Ravimid ja ravikulud"),
    // parkimine
    (90, RuleField::Counterparty, "europark", "Parkimine"),
    // tarkvara
    (110, RuleField::Counterparty, "opencode", "Tarkvara"),
    // tehnika
    (120, RuleField::Counterparty, "airobot", "Tehnika & seadmed"),
];

fn family_rules<S: AsRef<str>>(family_names: &[S]) -> Vec<Rule> {
    // Ainult vastaspoole nimi — muidu tabaks pereliikme nime ka selgitustes
    // (nt "Hooldajatoetus 120 - Mari Maasikas") ja varastaks tulurea.
    let mut names: Vec<String> = Vec::new();
    for name in family_names {
        let folded = fold(name.as_ref()).trim().to_string();
        if !folded.is_empty() && !names.contains(&folded) {
            names.push(folded);
        }
    }
    names
        .into_iter()
        .map(|name| Rule::new(&name, "Ülekanne pereliikmega", RuleField::Counterparty, 5))
        .collect()
}

pub fn default_rules<S: AsRef<str>>(family_names: &[S]) -> Vec<Rule> {
    let mut rules = family_rules(family_names);
    rules.extend(
        RULE_TABLE
            .iter()
            .map(|(priority, field, pattern, category)| {
                Rule::new(pattern, category, *field, *priority)
            }),
    );
    rules.sort_by(|a, b| (a.priority, &a.pattern).cmp(&(b.priority, &b.pattern)));
    rules
}

/// Normaliseeri muster, säilitades `*` metamärgi.
pub fn normalize_pattern(pattern: &str) -> String {
    let placeholder = "zzstar";
    let text = pattern.replace('*', placeholder);
    fold(&text)
        .replace(placeholder, "*")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn match_tokens(pattern: &str, haystack: &[String]) -> bool {
    let wanted: Vec<String> = normalize_pattern(pattern)
        .split_whitespace()
        .map(ToOwned::to_owned)
        .collect();
    if wanted.is_empty() || haystack.is_empty() || wanted.len() > haystack.len() {
        return false;
    }
    (0..=haystack.len() - wanted.len()).any(|start| {
        wanted
            .iter()
            .zip(&haystack[start..start + wanted.len()])
            .all(|(wanted, actual)| token_ok(wanted, actual))
    })
}

fn token_ok(wanted: &str, actual: &str) -> bool {
    match wanted.strip_suffix('*') {
        Some(prefix) => actual.starts_with(prefix),
        None => wanted == actual,
    }
}

pub fn rule_matches(rule: &Rule, counterparty: &str, description: &str) -> bool {
    let haystack = match rule.field {
        RuleField::Counterparty => tokens(counterparty),
        RuleField::Description => tokens(description),
        RuleField::Both => {
            let mut all = tokens(counterparty);
            all.extend(tokens(description));
            all
        }
    };
    match_tokens(&rule.pattern, &haystack)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_keeps_star() {
        assert_eq!(normalize_pattern("K-Rauta"), "k rauta");
        assert_eq!(normalize_pattern("hooldaja*"), "hooldaja*");
    }

    #[test]
    fn matching_is_by_whole_words() {
        let rule = Rule::new("rimi", "Toidukaubad", RuleField::Description, 50);
        assert!(!rule_matches(&rule, "", "KONVERTEERIMISTASU 0.09 EUR"));
        assert!(rule_matches(&rule, "", "RIMI TARTU"));
    }

    #[test]
    fn family_rules_exist() {
        let rules = default_rules(&["Maasikas"]);
        let family = rules
            .iter()
            .find(|rule| rule.category == "Ülekanne pereliikmega")
            .expect("pereliikme reegel");
        assert_eq!(family.pattern, "maasikas");
        assert_eq!(family.priority, 5);
    }
}
