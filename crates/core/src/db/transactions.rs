//! Tehingute päringud ja muudatused.

use std::collections::HashMap;

use chrono::{Datelike, NaiveDate};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension};
use rust_decimal::Decimal;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

use super::categories::category_map;
use super::imports::account_id;
use super::rules::suggest_pattern;
use super::{from_cents, now_iso, to_cents, DbError, Result};
use crate::model::{Direction, Kind};

pub struct TransactionFilter<'a> {
    pub month: Option<&'a str>,
    pub category: Option<&'a str>,
    pub review: Option<bool>,
    pub search: Option<&'a str>,
    pub limit: i64,
}

impl Default for TransactionFilter<'_> {
    fn default() -> Self {
        Self {
            month: None,
            category: None,
            review: None,
            search: None,
            limit: 500,
        }
    }
}

pub fn list_transactions(
    conn: &Connection,
    filter: &TransactionFilter<'_>,
) -> Result<Vec<JsonValue>> {
    let mut query = String::from(
        "SELECT t.*, i.filename AS import_filename \
         FROM transactions t JOIN imports i ON i.id = t.import_id WHERE 1 = 1",
    );
    let mut params: Vec<Value> = Vec::new();

    if let Some(month) = filter.month {
        query.push_str(" AND t.month = ?");
        params.push(Value::Text(month.to_string()));
    }
    if let Some(category) = filter.category {
        query.push_str(" AND t.category = ?");
        params.push(Value::Text(category.to_string()));
    }
    match filter.review {
        Some(true) => query.push_str(" AND t.category IS NULL"),
        Some(false) => query.push_str(" AND t.category IS NOT NULL"),
        None => {}
    }
    if let Some(search) = filter.search {
        query.push_str(" AND (t.counterparty LIKE ? OR t.description LIKE ?)");
        let needle = format!("%{search}%");
        params.push(Value::Text(needle.clone()));
        params.push(Value::Text(needle));
    }

    query.push_str(" ORDER BY t.tx_date, t.id LIMIT ?");
    params.push(Value::Integer(filter.limit));

    let mut attachments: HashMap<i64, Vec<JsonValue>> = HashMap::new();
    let mut attachment_statement =
        conn.prepare("SELECT id, transaction_id, filename FROM attachments")?;
    let attachment_rows = attachment_statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    for row in attachment_rows {
        let (id, transaction_id, filename) = row?;
        attachments.entry(transaction_id).or_default().push(json!({
            "id": id,
            "filename": filename,
            "url": format!("/api/attachments/{id}"),
        }));
    }

    let mut statement = conn.prepare(&query)?;
    let rows = statement.query_map(rusqlite::params_from_iter(params.iter()), |row| {
        let id: i64 = row.get("id")?;
        let import_filename: String = row.get("import_filename")?;
        let counterparty: String = row.get("counterparty")?;
        Ok(json!({
            "id": id,
            "date": row.get::<_, String>("tx_date")?,
            "month": row.get::<_, String>("month")?,
            "counterparty": counterparty,
            "description": row.get::<_, String>("description")?,
            "amount": from_cents(row.get::<_, i64>("amount_cents")?).to_string(),
            "direction": row.get::<_, String>("direction")?,
            "currency": row.get::<_, String>("currency")?,
            "category": row.get::<_, Option<String>>("category")?,
            "needs_review": row.get::<_, i64>("needs_review")? != 0,
            "source": row.get::<_, String>("source")?,
            "manual_entry": import_filename == "käsitsi",
            "matched_rule": row.get::<_, Option<String>>("matched_rule")?,
            "import_id": row.get::<_, i64>("import_id")?,
            "archive_id": row.get::<_, String>("archive_id")?,
            "share_mode": row.get::<_, Option<String>>("share_mode")?,
            "receipt": row.get::<_, Option<String>>("receipt")?,
            "attachments": attachments.get(&id).cloned().unwrap_or_default(),
            "suggested_pattern": suggest_pattern(&counterparty),
        }))
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

pub fn update_category(conn: &Connection, tx_id: i64, category: &str) -> Result<JsonValue> {
    if !category_map(conn)?.contains_key(category) {
        return Err(DbError::Invalid(format!("Tundmatu kategooria: {category}")));
    }
    let changed = conn.execute(
        "UPDATE transactions SET category = ?, needs_review = 0, source = 'manual', \
         matched_rule = NULL WHERE id = ?",
        (category, tx_id),
    )?;
    if changed == 0 {
        return Err(DbError::NotFound(format!("Tehingut {tx_id} ei ole")));
    }
    let row = conn.query_row(
        "SELECT id, tx_date, month, counterparty, description, amount_cents, direction, \
         category, needs_review, source FROM transactions WHERE id = ?",
        [tx_id],
        |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "date": row.get::<_, String>(1)?,
                "month": row.get::<_, String>(2)?,
                "counterparty": row.get::<_, String>(3)?,
                "description": row.get::<_, String>(4)?,
                "amount": from_cents(row.get::<_, i64>(5)?).to_string(),
                "direction": row.get::<_, String>(6)?,
                "category": row.get::<_, Option<String>>(7)?,
                "needs_review": row.get::<_, i64>(8)? != 0,
                "source": row.get::<_, String>(9)?,
            }))
        },
    )?;
    Ok(row)
}

pub fn update_share_mode(conn: &Connection, tx_id: i64, mode: Option<&str>) -> Result<JsonValue> {
    let value = match mode {
        None | Some("") | Some("inherit") => None,
        Some(value @ ("shared" | "direct" | "excluded")) => Some(value),
        Some(other) => return Err(DbError::Invalid(format!("Tundmatu jagamistüüp: {other}"))),
    };
    let changed = conn.execute(
        "UPDATE transactions SET share_mode = ? WHERE id = ?",
        (value, tx_id),
    )?;
    if changed == 0 {
        return Err(DbError::NotFound(format!("Tehingut {tx_id} ei ole")));
    }
    Ok(json!({"id": tx_id, "share_mode": value}))
}

pub fn set_category_share(conn: &Connection, name: &str, mode: &str) -> Result<JsonValue> {
    if !matches!(mode, "shared" | "direct" | "excluded") {
        return Err(DbError::Invalid(format!("Tundmatu jagamistüüp: {mode}")));
    }
    let changed = conn.execute(
        "UPDATE categories SET share_mode = ? WHERE name = ?",
        (mode, name),
    )?;
    if changed == 0 {
        return Err(DbError::NotFound(format!("Kategooriat {name} ei ole")));
    }
    Ok(json!({"name": name, "share_mode": mode}))
}

pub struct ManualTransaction<'a> {
    pub day: NaiveDate,
    pub direction: Direction,
    pub amount: Decimal,
    pub category: &'a str,
    pub counterparty: &'a str,
    pub description: &'a str,
    pub share_mode: Option<&'a str>,
    pub receipt: &'a str,
}

pub fn add_manual_transaction(
    conn: &Connection,
    entry: &ManualTransaction<'_>,
) -> Result<JsonValue> {
    let registry = category_map(conn)?;
    let target = registry
        .get(entry.category)
        .ok_or_else(|| DbError::Invalid(format!("Tundmatu kategooria: {}", entry.category)))?;
    if entry.amount <= Decimal::ZERO {
        return Err(DbError::Invalid(
            "Summa peab olema suurem kui 0".to_string(),
        ));
    }
    if entry.direction == Direction::Debit && target.kind != Kind::Expense {
        return Err(DbError::Invalid(
            "Kulukande jaoks vali kulukategooria".to_string(),
        ));
    }
    if entry.direction == Direction::Credit && target.kind != Kind::Income {
        return Err(DbError::Invalid(
            "Tulukande jaoks vali tulukategooria".to_string(),
        ));
    }

    let share = match entry.share_mode {
        None | Some("") | Some("inherit") => None,
        Some(value @ ("shared" | "direct" | "excluded")) => Some(value),
        Some(other) => return Err(DbError::Invalid(format!("Tundmatu jagamistüüp: {other}"))),
    };

    let month = entry.day.format("%Y-%m").to_string();
    let account_id = default_account_id(conn)?;
    let import_id = manual_import_id(conn, account_id, &month)?;

    conn.execute(
        "INSERT INTO transactions (
            import_id, account_id, row_no, tx_date, month,
            counterparty, description, amount_cents, currency, direction,
            category, needs_review, source, dedupe_key, share_mode, receipt
        ) VALUES (?, ?, 0, ?, ?, ?, ?, ?, 'EUR', ?, ?, 0, 'manual', ?, ?, ?)",
        (
            import_id,
            account_id,
            entry.day.to_string(),
            &month,
            entry.counterparty.trim(),
            entry.description.trim(),
            to_cents(entry.amount),
            entry.direction.as_str(),
            entry.category,
            format!("m:{}", Uuid::new_v4().simple()),
            share,
            entry.receipt.trim(),
        ),
    )?;
    let id = conn.last_insert_rowid();
    conn.execute(
        "UPDATE imports SET transaction_count = transaction_count + 1 WHERE id = ?",
        [import_id],
    )?;

    Ok(json!({
        "id": id,
        "date": entry.day.to_string(),
        "month": month,
        "direction": entry.direction.as_str(),
        "amount": entry.amount.round_dp(2).to_string(),
        "category": entry.category,
        "source": "manual",
    }))
}

pub fn delete_manual_transaction(conn: &Connection, tx_id: i64) -> Result<()> {
    let row: Option<(i64, String)> = conn
        .query_row(
            "SELECT t.import_id, i.filename FROM transactions t \
             JOIN imports i ON i.id = t.import_id WHERE t.id = ?",
            [tx_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((import_id, filename)) = row else {
        return Err(DbError::NotFound(format!("Tehingut {tx_id} ei ole")));
    };
    if filename != "käsitsi" {
        return Err(DbError::Invalid(
            "Kustutada saab ainult käsitsi lisatud kannet".to_string(),
        ));
    }

    conn.execute("DELETE FROM transactions WHERE id = ?", [tx_id])?;
    conn.execute(
        "UPDATE imports SET transaction_count = MAX(transaction_count - 1, 0) WHERE id = ?",
        [import_id],
    )?;
    Ok(())
}

fn default_account_id(conn: &Connection) -> Result<i64> {
    if let Some(id) = conn
        .query_row("SELECT id FROM accounts ORDER BY id LIMIT 1", [], |row| {
            row.get::<_, i64>(0)
        })
        .optional()?
    {
        return Ok(id);
    }
    account_id(conn, "KÄSITSI")
}

fn manual_import_id(conn: &Connection, account_id: i64, month: &str) -> Result<i64> {
    let period_start = format!("{month}-01");
    if let Some(id) = conn
        .query_row(
            "SELECT id FROM imports WHERE filename = 'käsitsi' AND period_start = ?",
            [&period_start],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
    {
        return Ok(id);
    }

    let (year, month_number) = month
        .split_once('-')
        .ok_or_else(|| DbError::Invalid(format!("Kuu formaat peab olema YYYY-MM: {month}")))?;
    let year: i32 = year
        .parse()
        .map_err(|_| DbError::Invalid(format!("Kuu formaat peab olema YYYY-MM: {month}")))?;
    let month_number: u32 = month_number
        .parse()
        .map_err(|_| DbError::Invalid(format!("Kuu formaat peab olema YYYY-MM: {month}")))?;
    let first = NaiveDate::from_ymd_opt(year, month_number, 1)
        .ok_or_else(|| DbError::Invalid(format!("Tundmatu kuu: {month}")))?;
    let last_day = first
        .with_day(1)
        .and_then(|date| {
            let (next_year, next_month) = if date.month() == 12 {
                (date.year() + 1, 1)
            } else {
                (date.year(), date.month() + 1)
            };
            NaiveDate::from_ymd_opt(next_year, next_month, 1)
        })
        .map(|next| next.pred_opt().unwrap_or(next))
        .unwrap_or(first);

    conn.execute(
        "INSERT INTO imports (
            account_id, filename, sha256, encoding, delimiter,
            period_start, period_end, transaction_count, reconciled, warnings, imported_at
        ) VALUES (?, 'käsitsi', ?, 'utf-8', ';', ?, ?, 0, 1, '[]', ?)",
        (
            account_id,
            format!("manual:{month}:{}", Uuid::new_v4().simple()),
            &period_start,
            last_day.to_string(),
            now_iso(),
        ),
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn export_month_csv(conn: &Connection, month: &str) -> Result<String> {
    let mut statement = conn.prepare(
        "SELECT tx_date, counterparty, description, category, amount_cents, currency, direction \
         FROM transactions WHERE month = ? ORDER BY tx_date, id",
    )?;
    let rows = statement.query_map([month], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
        ))
    })?;

    let mut lines =
        vec!["Kuupäev;Saaja;Selgitus;Kategooria;Summa;Valuuta;Deebet/Kreedit".to_string()];
    for row in rows {
        let (date, counterparty, description, category, cents, currency, direction) = row?;
        let amount = format!("{:.2}", from_cents(cents)).replace('.', ",");
        lines.push(
            [
                date,
                csv_cell(&counterparty),
                csv_cell(&description),
                csv_cell(category.as_deref().unwrap_or("")),
                amount,
                currency,
                direction,
            ]
            .join(";"),
        );
    }
    Ok(format!("\u{feff}{}\n", lines.join("\n")))
}

fn csv_cell(value: &str) -> String {
    if value.chars().any(|c| matches!(c, ';' | '"' | '\n')) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}
