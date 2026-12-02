//! Õpitud reeglid ja pereliikmete nimed.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::categories::{aliases, category_map};
use super::{meta_get, meta_set, now_iso, DbError, Result};
use crate::rules::{
    default_rules, normalize_pattern, rule_matches, Rule, RuleField, SEED_RULES_VERSION,
};
use crate::text::tokens;

const NOISE_WORDS: [&str; 8] = ["eur", "eek", "as", "ou", "uab", "mt", "eesti", "firma"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleRecord {
    pub id: i64,
    pub pattern: String,
    pub category: String,
    pub field: String,
    pub source: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRuleResult {
    pub id: i64,
    pub pattern: String,
    pub category: String,
    pub field: String,
    pub applied: usize,
}

pub fn suggest_pattern(counterparty: &str) -> String {
    let words: Vec<String> = tokens(counterparty)
        .into_iter()
        .filter(|word| {
            !word.chars().all(|c| c.is_ascii_digit()) && !NOISE_WORDS.contains(&word.as_str())
        })
        .collect();
    let Some(first) = words.first() else {
        return String::new();
    };
    if first.chars().count() > 5 {
        return first.clone();
    }
    words.into_iter().take(2).collect::<Vec<_>>().join(" ")
}

pub fn list_rules(conn: &Connection) -> Result<Vec<RuleRecord>> {
    let mut statement = conn.prepare(
        "SELECT id, pattern, category, field, source, created_at FROM rules ORDER BY id DESC",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(RuleRecord {
            id: row.get(0)?,
            pattern: row.get(1)?,
            category: row.get(2)?,
            field: row.get(3)?,
            source: row.get(4)?,
            created_at: row.get(5)?,
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

pub fn load_rules(conn: &Connection) -> Result<Vec<Rule>> {
    let alias_map = aliases(conn)?;

    let mut learned_statement =
        conn.prepare("SELECT pattern, category, field FROM rules ORDER BY id DESC")?;
    let learned_rows = learned_statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;

    let mut rules = Vec::new();
    for row in learned_rows {
        let (pattern, category, field) = row?;
        rules.push(Rule {
            pattern,
            category: alias_map.get(&category).cloned().unwrap_or(category),
            field: RuleField::parse(&field).unwrap_or(RuleField::Both),
            priority: -1,
        });
    }

    for rule in default_rules(&get_family_names(conn)?) {
        rules.push(Rule {
            category: alias_map
                .get(&rule.category)
                .cloned()
                .unwrap_or(rule.category),
            ..rule
        });
    }

    Ok(rules)
}

pub fn get_family_names(conn: &Connection) -> Result<Vec<String>> {
    let Some(raw) = meta_get(conn, "family_names")? else {
        return Ok(Vec::new());
    };
    let Ok(payload) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Ok(Vec::new());
    };
    let Some(items) = payload.as_array() else {
        return Ok(Vec::new());
    };
    Ok(items
        .iter()
        .filter_map(|item| item.as_str())
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(ToOwned::to_owned)
        .collect())
}

pub fn set_family_names(conn: &Connection, names: &[String]) -> Result<bool> {
    let mut cleaned: Vec<String> = Vec::new();
    for name in names {
        let value = name.trim();
        if value.is_empty() || cleaned.iter().any(|existing| existing == value) {
            continue;
        }
        cleaned.push(value.chars().take(60).collect());
    }

    if let Some(raw) = meta_get(conn, "family_names")? {
        if serde_json::from_str::<Vec<String>>(&raw).ok().as_deref() == Some(cleaned.as_slice()) {
            return Ok(false);
        }
    }

    meta_set(conn, "family_names", &serde_json::to_string(&cleaned)?)?;
    Ok(true)
}

pub fn sync_seed_rules(conn: &Connection) -> Result<()> {
    let current: i64 = meta_get(conn, "seed_rules_version")?
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    if current >= SEED_RULES_VERSION {
        return Ok(());
    }

    let rules = load_rules(conn)?;
    let rows: Vec<(i64, String, String, Option<String>)> = conn
        .prepare(
            "SELECT id, counterparty, description, category FROM transactions WHERE source = 'rule'",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?
        .collect::<std::result::Result<_, _>>()?;

    for (id, counterparty, description, category) in rows {
        let Some(rule) = rules
            .iter()
            .find(|rule| rule_matches(rule, &counterparty, &description))
        else {
            continue;
        };
        if category.as_deref() != Some(rule.category.as_str()) {
            conn.execute(
                "UPDATE transactions SET category = ?, matched_rule = ?, needs_review = 0 WHERE id = ?",
                (&rule.category, &rule.pattern, id),
            )?;
        }
    }

    meta_set(conn, "seed_rules_version", &SEED_RULES_VERSION.to_string())?;
    Ok(())
}

pub fn reclassify_rule_transactions(conn: &Connection) -> Result<usize> {
    let rules = load_rules(conn)?;
    let categories = category_map(conn)?;

    type ReclassifyRow = (i64, String, String, Option<String>, Option<String>);
    let rows: Vec<ReclassifyRow> = conn
        .prepare(
            "SELECT id, counterparty, description, category, matched_rule \
             FROM transactions WHERE source IN ('rule', 'none')",
        )?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;

    let mut changed = 0;
    for (id, counterparty, description, category, matched_rule) in rows {
        let matched = rules
            .iter()
            .find(|rule| rule_matches(rule, &counterparty, &description));
        let next_category = matched
            .filter(|rule| categories.contains_key(&rule.category))
            .map(|rule| rule.category.clone());
        let next_pattern = next_category
            .as_ref()
            .and_then(|_| matched.map(|rule| rule.pattern.clone()));

        if category == next_category && matched_rule == next_pattern {
            continue;
        }

        let source = if next_category.is_some() {
            "rule"
        } else {
            "none"
        };
        conn.execute(
            "UPDATE transactions SET category = ?, matched_rule = ?, needs_review = ?, source = ? WHERE id = ?",
            (
                &next_category,
                &next_pattern,
                if next_category.is_none() { 1 } else { 0 },
                source,
                id,
            ),
        )?;
        changed += 1;
    }
    Ok(changed)
}

pub fn create_rule(
    conn: &Connection,
    pattern: &str,
    category: &str,
    field: &str,
    apply_existing: bool,
) -> Result<CreateRuleResult> {
    if !category_map(conn)?.contains_key(category) {
        return Err(DbError::Invalid(format!("Tundmatu kategooria: {category}")));
    }
    let field = RuleField::parse(field)
        .ok_or_else(|| DbError::Invalid(format!("Tundmatu väli: {field}")))?;

    let clean = normalize_pattern(pattern);
    if clean.is_empty() {
        return Err(DbError::Invalid("Muster on tühi".to_string()));
    }

    conn.execute(
        "INSERT OR IGNORE INTO rules (pattern, category, field, priority, source, created_at) \
         VALUES (?, ?, ?, -1, 'learned', ?)",
        (&clean, category, field.as_str(), now_iso()),
    )?;
    let id: i64 = conn.query_row(
        "SELECT id FROM rules WHERE pattern = ? AND field = ? AND category = ?",
        (&clean, field.as_str(), category),
        |row| row.get(0),
    )?;

    let rule = Rule {
        pattern: clean.clone(),
        category: category.to_string(),
        field,
        priority: -1,
    };
    let applied = if apply_existing {
        apply_rule_to_existing(conn, &rule)?
    } else {
        0
    };

    Ok(CreateRuleResult {
        id,
        pattern: clean,
        category: category.to_string(),
        field: field.as_str().to_string(),
        applied,
    })
}

pub fn apply_rule_to_existing(conn: &Connection, rule: &Rule) -> Result<usize> {
    let rows: Vec<(i64, String, String)> = conn
        .prepare("SELECT id, counterparty, description FROM transactions WHERE source != 'manual'")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<std::result::Result<_, _>>()?;

    let mut changed = 0;
    for (id, counterparty, description) in rows {
        if rule_matches(rule, &counterparty, &description) {
            conn.execute(
                "UPDATE transactions SET category = ?, matched_rule = ?, needs_review = 0, source = 'rule' WHERE id = ?",
                (&rule.category, &rule.pattern, id),
            )?;
            changed += 1;
        }
    }
    Ok(changed)
}

pub fn delete_rule(conn: &Connection, rule_id: i64) -> Result<()> {
    let changed = conn.execute("DELETE FROM rules WHERE id = ?", [rule_id])?;
    if changed == 0 {
        return Err(DbError::NotFound(format!("Reeglit {rule_id} ei ole")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggest_pattern_strips_noise_and_numbers() {
        assert_eq!(suggest_pattern("K-Rauta Raadi 60532 Raadi"), "k rauta");
        assert_eq!(suggest_pattern("PUUMARKET AS"), "puumarket");
        assert_eq!(
            suggest_pattern("EUR OPENCODE 94115 SAN FRANCISCO"),
            "opencode"
        );
        assert_eq!(suggest_pattern("Anne Selver 11624 Tallinn"), "anne selver");
        assert_eq!(suggest_pattern("TELIA EESTI AS"), "telia");
        assert_eq!(suggest_pattern(""), "");
    }
}
