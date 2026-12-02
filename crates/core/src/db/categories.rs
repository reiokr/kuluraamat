//! Kategooriad ja aliased.

use std::collections::HashMap;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::{now_iso, DbError, Result};
use crate::db::default_share_mode;
use crate::model::{Category, Kind};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenameResult {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergeResult {
    pub name: String,
    pub moved: i64,
}

pub fn category_map(conn: &Connection) -> Result<HashMap<String, Category>> {
    let mut statement =
        conn.prepare("SELECT name, kind, color, sort, share_mode FROM categories")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i32>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;

    let mut map = HashMap::new();
    for row in rows {
        let (name, kind_raw, color, sort, share_mode) = row?;
        let kind = Kind::parse(&kind_raw)
            .ok_or_else(|| DbError::Invalid(format!("Tundmatu kategooria tüüp: {kind_raw}")))?;
        map.insert(
            name.clone(),
            Category {
                name,
                kind,
                color,
                sort,
                share_mode,
            },
        );
    }
    Ok(map)
}

pub fn categories(conn: &Connection) -> Result<Vec<Category>> {
    let mut values: Vec<Category> = category_map(conn)?.into_values().collect();
    values.sort_by(|a, b| (a.kind.as_str(), a.sort).cmp(&(b.kind.as_str(), b.sort)));
    Ok(values)
}

pub fn aliases(conn: &Connection) -> Result<HashMap<String, String>> {
    let mut statement = conn.prepare("SELECT alias, category FROM category_aliases")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let mut map = HashMap::new();
    for row in rows {
        let (alias, category) = row?;
        map.insert(alias, category);
    }
    Ok(map)
}

fn default_color(kind: Kind) -> &'static str {
    match kind {
        Kind::Expense => "#8a5a7a",
        Kind::Income => "#3aa76d",
        Kind::Transfer => "#8e7cc3",
        Kind::Savings => "#9b8bb4",
    }
}

pub fn create_category(conn: &Connection, name: &str, kind: &str) -> Result<Category> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err(DbError::Invalid("Nimi ei tohi olla tühi".to_string()));
    }
    if clean.chars().count() > 80 {
        return Err(DbError::Invalid("Nimi on liiga pikk".to_string()));
    }

    let target_kind =
        Kind::parse(kind).ok_or_else(|| DbError::Invalid(format!("Tundmatu tüüp: {kind}")))?;

    let existing: Vec<String> = conn
        .prepare("SELECT name FROM categories")?
        .query_map([], |row| row.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    if existing
        .iter()
        .any(|existing| existing.to_lowercase() == clean.to_lowercase())
    {
        return Err(DbError::Invalid(
            "Sellise nimega kategooria on juba olemas".to_string(),
        ));
    }

    let sort: i32 = conn.query_row(
        "SELECT COALESCE(MAX(sort), 0) + 10 FROM categories WHERE kind = ?",
        [target_kind.as_str()],
        |row| row.get(0),
    )?;

    let color = default_color(target_kind);
    let share_mode = default_share_mode(clean, target_kind.as_str());
    conn.execute(
        "INSERT INTO categories (name, kind, color, sort, share_mode) VALUES (?, ?, ?, ?, ?)",
        (clean, target_kind.as_str(), color, sort, &share_mode),
    )?;

    Ok(Category {
        name: clean.to_string(),
        kind: target_kind,
        color: color.to_string(),
        sort,
        share_mode,
    })
}

pub fn rename_category(conn: &Connection, old: &str, new: &str) -> Result<RenameResult> {
    let name = new.trim();
    if name.is_empty() {
        return Err(DbError::Invalid("Nimi ei tohi olla tühi".to_string()));
    }
    if name.chars().count() > 80 {
        return Err(DbError::Invalid("Nimi on liiga pikk".to_string()));
    }
    if name == old {
        return Ok(RenameResult {
            name: name.to_string(),
        });
    }

    let old_exists: bool = conn
        .query_row("SELECT 1 FROM categories WHERE name = ?", [old], |_| {
            Ok(true)
        })
        .unwrap_or(false);
    if !old_exists {
        return Err(DbError::NotFound(format!("Kategooriat {old} ei ole")));
    }
    let new_exists: bool = conn
        .query_row("SELECT 1 FROM categories WHERE name = ?", [name], |_| {
            Ok(true)
        })
        .unwrap_or(false);
    if new_exists {
        return Err(DbError::Invalid(
            "Sellise nimega kategooria on juba olemas — kasuta liitmist".to_string(),
        ));
    }

    conn.execute_batch("BEGIN IMMEDIATE")?;
    let result = (|| -> Result<()> {
        conn.execute("UPDATE categories SET name = ? WHERE name = ?", (name, old))?;
        conn.execute(
            "UPDATE transactions SET category = ? WHERE category = ?",
            (name, old),
        )?;
        conn.execute(
            "UPDATE budgets SET category = ? WHERE category = ?",
            (name, old),
        )?;
        conn.execute(
            "UPDATE OR IGNORE rules SET category = ? WHERE category = ?",
            (name, old),
        )?;
        conn.execute("DELETE FROM rules WHERE category = ?", [old])?;
        conn.execute(
            "UPDATE category_aliases SET category = ? WHERE category = ?",
            (name, old),
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO category_aliases (alias, category) VALUES (?, ?)",
            (old, name),
        )?;
        Ok(())
    })();

    match result {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            Ok(RenameResult {
                name: name.to_string(),
            })
        }
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

pub fn merge_category(conn: &Connection, source: &str, target: &str) -> Result<MergeResult> {
    if source == target {
        return Err(DbError::Invalid("Vali kaks eri kategooriat".to_string()));
    }

    let registry = category_map(conn)?;
    let src = registry
        .get(source)
        .ok_or_else(|| DbError::NotFound(format!("Kategooriat {source} ei ole")))?;
    let dst = registry
        .get(target)
        .ok_or_else(|| DbError::NotFound(format!("Kategooriat {target} ei ole")))?;
    if src.kind != dst.kind {
        return Err(DbError::Invalid(
            "Liita saab ainult sama tüüpi kategooriaid".to_string(),
        ));
    }

    let moved: i64 = conn.query_row(
        "SELECT COUNT(*) FROM transactions WHERE category = ?",
        [source],
        |row| row.get(0),
    )?;

    conn.execute_batch("BEGIN IMMEDIATE")?;
    let result = (|| -> Result<()> {
        let source_budget: Option<i64> = conn
            .query_row(
                "SELECT amount_cents FROM budgets WHERE category = ?",
                [source],
                |row| row.get(0),
            )
            .ok();
        if let Some(source_amount) = source_budget {
            let target_budget: Option<i64> = conn
                .query_row(
                    "SELECT amount_cents FROM budgets WHERE category = ?",
                    [target],
                    |row| row.get(0),
                )
                .ok();
            let total = source_amount + target_budget.unwrap_or(0);
            conn.execute(
                "INSERT INTO budgets (category, amount_cents, updated_at) VALUES (?, ?, ?) \
                 ON CONFLICT(category) DO UPDATE SET amount_cents = excluded.amount_cents",
                (target, total, now_iso()),
            )?;
            conn.execute("DELETE FROM budgets WHERE category = ?", [source])?;
        }

        conn.execute(
            "UPDATE transactions SET category = ? WHERE category = ?",
            (target, source),
        )?;
        conn.execute(
            "UPDATE OR IGNORE rules SET category = ? WHERE category = ?",
            (target, source),
        )?;
        conn.execute("DELETE FROM rules WHERE category = ?", [source])?;
        conn.execute("DELETE FROM categories WHERE name = ?", [source])?;
        conn.execute(
            "UPDATE category_aliases SET category = ? WHERE category = ?",
            (target, source),
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO category_aliases (alias, category) VALUES (?, ?)",
            (source, target),
        )?;
        Ok(())
    })();

    match result {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            Ok(MergeResult {
                name: target.to_string(),
                moved,
            })
        }
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}
