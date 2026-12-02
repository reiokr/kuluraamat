//! Eelarved.

use std::collections::HashMap;

use rusqlite::Connection;
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use serde_json::{json, Value};

use super::categories::category_map;
use super::{from_cents, now_iso, to_cents, DbError, Result};
use crate::model::Kind;
use crate::report::Summary;

pub fn list_budgets(conn: &Connection) -> Result<Vec<Value>> {
    let mut statement =
        conn.prepare("SELECT category, amount_cents FROM budgets ORDER BY category")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    let mut budgets = Vec::new();
    for row in rows {
        let (category, cents) = row?;
        budgets.push(json!({
            "category": category,
            "amount": from_cents(cents).to_string(),
        }));
    }
    Ok(budgets)
}

pub fn set_budget(conn: &Connection, category: &str, amount: Decimal) -> Result<Value> {
    let target = category_map(conn)?
        .get(category)
        .cloned()
        .ok_or_else(|| DbError::Invalid(format!("Tundmatu kategooria: {category}")))?;
    if target.kind != Kind::Expense {
        return Err(DbError::Invalid(
            "Eelarve saab olla ainult kulukategoorial".to_string(),
        ));
    }

    if amount <= Decimal::ZERO {
        conn.execute("DELETE FROM budgets WHERE category = ?", [category])?;
        return Ok(json!({"category": category, "amount": Value::Null}));
    }

    conn.execute(
        "INSERT INTO budgets (category, amount_cents, updated_at) VALUES (?, ?, ?) \
         ON CONFLICT(category) DO UPDATE SET amount_cents = excluded.amount_cents, \
         updated_at = excluded.updated_at",
        (category, to_cents(amount), now_iso()),
    )?;
    Ok(json!({
        "category": category,
        "amount": amount.round_dp(2).to_string(),
    }))
}

pub fn budget_progress(conn: &Connection, summary: &Summary) -> Result<Value> {
    let mut limits: HashMap<String, Decimal> = HashMap::new();
    let mut statement = conn.prepare("SELECT category, amount_cents FROM budgets")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    for row in rows {
        let (category, cents) = row?;
        limits.insert(category, from_cents(cents));
    }

    let mut spent: HashMap<String, Decimal> = HashMap::new();
    for line in &summary.expense {
        spent.insert(line.name.clone(), line.expense_total());
    }

    let mut items: Vec<Value> = limits
        .iter()
        .map(|(category, limit)| {
            let used = spent.get(category).copied().unwrap_or(Decimal::ZERO);
            let share = if *limit > Decimal::ZERO {
                (used / *limit).to_f64().unwrap_or(0.0)
            } else {
                0.0
            };
            json!({
                "category": category,
                "limit": limit.to_string(),
                "spent": used.to_string(),
                "remaining": (*limit - used).to_string(),
                "share": share,
            })
        })
        .collect();

    items.sort_by(|a, b| {
        let left = a["share"].as_f64().unwrap_or(0.0);
        let right = b["share"].as_f64().unwrap_or(0.0);
        right
            .partial_cmp(&left)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let limit_total: Decimal = limits.values().copied().sum();
    let spent_total: Decimal = items
        .iter()
        .filter_map(|item| item["spent"].as_str())
        .filter_map(|value| value.parse::<Decimal>().ok())
        .sum();

    Ok(json!({
        "items": items,
        "limit_total": limit_total.to_string(),
        "spent_total": spent_total.to_string(),
        "remaining_total": (limit_total - spent_total).to_string(),
    }))
}
