//! Kuude koondid ja kuuvaate andmed.

use std::collections::{HashMap, HashSet};

use rusqlite::Connection;
use rust_decimal::Decimal;
use serde_json::{json, Value};

use super::budgets::budget_progress;
use super::categories::category_map;
use super::{from_cents, month_label, DbError, Result};
use crate::model::{Check, Direction};
use crate::report::{build_summary, summary_dict, Summary, SummaryItem};

#[derive(Debug, Clone)]
pub struct ImportRow {
    pub id: i64,
    pub filename: String,
    pub bank: Option<String>,
    pub imported_at: String,
    pub period_start: Option<String>,
    pub period_end: Option<String>,
    pub opening_balance: Option<String>,
    pub closing_balance: Option<String>,
    pub turnover_debit: Option<String>,
    pub turnover_credit: Option<String>,
    pub transaction_count: i64,
    pub duplicate_count: i64,
    pub reconciled: bool,
}

type MonthCountRow = (String, Option<String>, String, i64, i64);

fn month_counts(conn: &Connection, month: Option<&str>) -> Result<Vec<MonthCountRow>> {
    let mut query = String::from(
        "SELECT month, category, direction, SUM(amount_cents) AS cents, COUNT(*) AS n \
         FROM transactions WHERE 1 = 1",
    );
    if month.is_some() {
        query.push_str(" AND month = ?");
    }
    query.push_str(" GROUP BY month, category, direction");

    let mut statement = conn.prepare(&query)?;
    let mapper = |row: &rusqlite::Row<'_>| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, i64>(4)?,
        ))
    };

    let rows = if let Some(month) = month {
        statement
            .query_map([month], mapper)?
            .collect::<std::result::Result<Vec<_>, _>>()?
    } else {
        statement
            .query_map([], mapper)?
            .collect::<std::result::Result<Vec<_>, _>>()?
    };
    Ok(rows)
}

fn summary_from_rows(
    rows: &[MonthCountRow],
    registry: &HashMap<String, crate::model::Category>,
) -> Result<Summary> {
    let items: Vec<SummaryItem<'_>> = rows
        .iter()
        .map(|(_, category, direction, cents, count)| {
            Ok(SummaryItem {
                category: category.as_deref(),
                direction: Direction::parse(direction)
                    .ok_or_else(|| DbError::Invalid(format!("Tundmatu suund: {direction}")))?,
                amount: from_cents(*cents),
                count: *count as usize,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(build_summary(&items, Some(registry)))
}

fn unreviewed_by_month(conn: &Connection) -> Result<HashMap<String, i64>> {
    let mut statement = conn.prepare(
        "SELECT month, COUNT(*) FROM transactions WHERE category IS NULL GROUP BY month",
    )?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let mut map = HashMap::new();
    for row in rows {
        let (month, count) = row?;
        map.insert(month, count);
    }
    Ok(map)
}

pub fn list_months(conn: &Connection) -> Result<Vec<Value>> {
    let registry = category_map(conn)?;
    let mut grouped: HashMap<String, Vec<MonthCountRow>> = HashMap::new();
    for row in month_counts(conn, None)? {
        grouped.entry(row.0.clone()).or_default().push(row);
    }

    let unreviewed = unreviewed_by_month(conn)?;
    let mut totals: HashMap<String, i64> = HashMap::new();
    let mut statement = conn.prepare("SELECT month, COUNT(*) FROM transactions GROUP BY month")?;
    let total_rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    for row in total_rows {
        let (month, count) = row?;
        totals.insert(month, count);
    }

    let mut months: Vec<String> = grouped
        .keys()
        .chain(unreviewed.keys())
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    months.sort_by(|a, b| b.cmp(a));

    let mut result = Vec::new();
    for month in months {
        let summary = summary_from_rows(
            grouped.get(&month).map(Vec::as_slice).unwrap_or(&[]),
            &registry,
        )?;
        result.push(json!({
            "month": month,
            "label": month_label(&month),
            "income_total": summary.income_total().to_string(),
            "expense_total": summary.expense_total().to_string(),
            "transfer_net": summary.transfer_net().to_string(),
            "savings_net": summary.savings_net().to_string(),
            "net": summary.net().to_string(),
            "unreviewed": unreviewed.get(&month).copied().unwrap_or(0),
            "transactions": totals.get(&month).copied().unwrap_or(0),
            "reconciled": month_reconciled(conn, &month)?,
        }));
    }
    Ok(result)
}

fn month_bounds(month: &str) -> Result<(String, String)> {
    let (year, index) = month
        .split_once('-')
        .ok_or_else(|| DbError::Invalid(format!("Kuu formaat peab olema YYYY-MM: {month}")))?;
    let year: i32 = year
        .parse()
        .map_err(|_| DbError::Invalid(format!("Kuu formaat peab olema YYYY-MM: {month}")))?;
    let index: u32 = index
        .parse()
        .map_err(|_| DbError::Invalid(format!("Kuu formaat peab olema YYYY-MM: {month}")))?;
    if !(1..=12).contains(&index) {
        return Err(DbError::Invalid(format!("Tundmatu kuu: {month}")));
    }
    let (next_year, next_index) = if index == 12 {
        (year + 1, 1)
    } else {
        (year, index + 1)
    };
    Ok((
        format!("{month}-01"),
        format!("{next_year}-{next_index:02}-01"),
    ))
}

fn imports_for_month(conn: &Connection, month: &str) -> Result<Vec<ImportRow>> {
    let (start, next_start) = month_bounds(month)?;
    let mut statement = conn.prepare(
        "SELECT id, filename, bank, imported_at, period_start, period_end, opening_balance, \
         closing_balance, turnover_debit, turnover_credit, transaction_count, \
         duplicate_count, reconciled FROM imports \
         WHERE period_start < ? AND period_end >= ? ORDER BY period_start, id",
    )?;
    let rows = statement.query_map((&next_start, &start), |row| {
        Ok(ImportRow {
            id: row.get(0)?,
            filename: row.get(1)?,
            bank: row.get(2)?,
            imported_at: row.get(3)?,
            period_start: row.get(4)?,
            period_end: row.get(5)?,
            opening_balance: row.get(6)?,
            closing_balance: row.get(7)?,
            turnover_debit: row.get(8)?,
            turnover_credit: row.get(9)?,
            transaction_count: row.get(10)?,
            duplicate_count: row.get(11)?,
            reconciled: row.get::<_, i64>(12)? != 0,
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

fn month_reconciled(conn: &Connection, month: &str) -> Result<bool> {
    let imports = imports_for_month(conn, month)?;
    Ok(!imports.is_empty() && imports.iter().all(|row| row.reconciled))
}

pub fn month_detail(conn: &Connection, month: &str) -> Result<Value> {
    let registry = category_map(conn)?;
    let summary = summary_from_rows(&month_counts(conn, Some(month))?, &registry)?;
    let imports = imports_for_month(conn, month)?;

    let bank_imports: Vec<&ImportRow> = imports
        .iter()
        .filter(|row| row.opening_balance.is_some() || row.closing_balance.is_some())
        .collect();
    let opening = bank_imports
        .first()
        .and_then(|row| row.opening_balance.clone());
    let closing = bank_imports
        .last()
        .and_then(|row| row.closing_balance.clone());

    let unreviewed: i64 = conn.query_row(
        "SELECT COUNT(*) FROM transactions WHERE month = ? AND category IS NULL",
        [month],
        |row| row.get(0),
    )?;
    let total: i64 = conn.query_row(
        "SELECT COUNT(*) FROM transactions WHERE month = ?",
        [month],
        |row| row.get(0),
    )?;

    let mut manual: HashMap<String, Decimal> = HashMap::new();
    let mut manual_statement = conn.prepare(
        "SELECT t.direction, COALESCE(SUM(t.amount_cents), 0) FROM transactions t \
         JOIN imports i ON i.id = t.import_id \
         WHERE t.month = ? AND i.filename = 'käsitsi' GROUP BY t.direction",
    )?;
    let manual_rows = manual_statement.query_map([month], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    for row in manual_rows {
        let (direction, cents) = row?;
        manual.insert(direction, from_cents(cents));
    }

    let mut checks: Vec<Check> = Vec::new();
    for row in &imports {
        checks.extend(checks_for_import(conn, row)?);
    }

    let mut import_values = Vec::new();
    for row in &imports {
        import_values.push(json!({
            "id": row.id,
            "filename": row.filename,
            "bank": row.bank,
            "imported_at": row.imported_at,
            "period_start": row.period_start,
            "period_end": row.period_end,
            "transaction_count": row.transaction_count,
            "duplicate_count": row.duplicate_count,
            "reconciled": row.reconciled,
        }));
    }

    Ok(json!({
        "month": month,
        "label": month_label(month),
        "summary": summary_dict(&summary),
        "unreviewed": unreviewed,
        "transaction_count": total,
        "manual": {
            "debit": manual.get("D").copied().unwrap_or(Decimal::new(0, 2)).to_string(),
            "credit": manual.get("K").copied().unwrap_or(Decimal::new(0, 2)).to_string(),
        },
        "balances": {"opening": opening, "closing": closing},
        "checks": checks.iter().map(|check| json!({
            "label": check.label,
            "expected": check.expected.map(|value| value.to_string()),
            "actual": check.actual.map(|value| value.to_string()),
            "ok": check.ok,
        })).collect::<Vec<_>>(),
        "budgets": budget_progress(conn, &summary)?,
        "imports": import_values,
        "reconciled": !imports.is_empty() && imports.iter().all(|row| row.reconciled),
    }))
}

fn checks_for_import(conn: &Connection, row: &ImportRow) -> Result<Vec<Check>> {
    let (debit_cents, credit_cents): (i64, i64) = conn.query_row(
        "SELECT \
            COALESCE(SUM(CASE WHEN direction = 'D' THEN amount_cents END), 0), \
            COALESCE(SUM(CASE WHEN direction = 'K' THEN amount_cents END), 0) \
         FROM transactions WHERE import_id = ?",
        [row.id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let debit = from_cents(debit_cents);
    let credit = from_cents(credit_cents);
    let mut checks = Vec::new();

    if let Some(expected) = row.turnover_debit.as_deref().and_then(|v| v.parse().ok()) {
        checks.push(Check {
            label: "Deebet (faili käive)".to_string(),
            expected: Some(expected),
            actual: Some(debit),
            ok: eq(expected, debit),
        });
    }
    if let Some(expected) = row.turnover_credit.as_deref().and_then(|v| v.parse().ok()) {
        checks.push(Check {
            label: "Kreedit (faili käive)".to_string(),
            expected: Some(expected),
            actual: Some(credit),
            ok: eq(expected, credit),
        });
    }
    if let (Some(opening), Some(closing)) = (
        row.opening_balance
            .as_deref()
            .and_then(|v| v.parse::<Decimal>().ok()),
        row.closing_balance
            .as_deref()
            .and_then(|v| v.parse::<Decimal>().ok()),
    ) {
        let actual = opening - debit + credit;
        checks.push(Check {
            label: "Lõppsaldo".to_string(),
            expected: Some(closing),
            actual: Some(actual),
            ok: eq(closing, actual),
        });
    }

    Ok(checks)
}

fn eq(a: Decimal, b: Decimal) -> bool {
    (a - b).abs() <= Decimal::new(5, 3)
}
