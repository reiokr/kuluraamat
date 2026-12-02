//! Väljavõtte import, dedupe ja kontroll.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension};
use sha1::{Digest, Sha1};

use super::categories::category_map;
use super::rules::load_rules;
use super::{month_of, now_iso, to_cents, ImportResult, Result};
use crate::classify::classify_statement;
use crate::model::{Statement, Transaction};
use crate::parse::{parse_statement, parse_statement_bytes};

pub fn dedupe_key(tx: &Transaction) -> String {
    if !tx.archive_id.is_empty() {
        return format!("a:{}", tx.archive_id);
    }
    let basis = format!(
        "{}|{}|{}|{}|{}",
        tx.date,
        tx.amount,
        tx.direction.as_str(),
        tx.counterparty,
        tx.description
    );
    format!("f:{}", hex::encode(Sha1::digest(basis.as_bytes())))
}

pub fn import_statement(conn: &Connection, path: impl AsRef<Path>) -> Result<ImportResult> {
    let path = path.as_ref();
    let statement = parse_statement(path)?;
    store_statement(
        conn,
        statement,
        &path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
    )
}

pub fn import_bytes(conn: &Connection, raw: &[u8], filename: &str) -> Result<ImportResult> {
    let statement = parse_statement_bytes(raw, filename)?;
    store_statement(conn, statement, filename)
}

/// Salvesta juba parsitud väljavõte (korduskasutus CLI-le ja API-le).
pub fn store_statement(
    conn: &Connection,
    mut statement: Statement,
    filename: &str,
) -> Result<ImportResult> {
    let rules = load_rules(conn)?;
    let registry = category_map(conn)?;
    classify_statement(&mut statement, Some(&rules), Some(&registry), &[]);
    let unreviewed = statement
        .transactions
        .iter()
        .filter(|tx| tx.needs_review)
        .count();

    let period = statement.period();
    let month = period.map(|(start, _)| month_of(&start.to_string()));
    let period_start = period.map(|(start, _)| start.to_string());
    let period_end = period.map(|(_, end)| end.to_string());
    let reconciled = statement.reconciled();

    let existing: Option<i64> = conn
        .query_row(
            "SELECT id FROM imports WHERE sha256 = ?",
            [&statement.sha256],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(import_id) = existing {
        return Ok(ImportResult {
            filename: filename.to_string(),
            import_id: Some(import_id),
            new: 0,
            duplicate: statement.transactions.len(),
            already_imported: true,
            reconciled,
            month,
            message: "See fail on juba imporditud — midagi ei lisatud.".to_string(),
            period_start,
            period_end,
            bank: statement.bank.clone(),
            profile: statement.profile.clone(),
            check_count: statement.checks().len(),
            unreviewed,
        });
    }

    let account = if statement.account.is_empty() {
        "TUNDMATU"
    } else {
        &statement.account
    };
    let account_id = account_id(conn, account)?;

    conn.execute_batch("BEGIN IMMEDIATE")?;
    let result = (|| -> Result<(i64, usize, usize)> {
        conn.execute(
            "INSERT INTO imports (
                account_id, filename, sha256, encoding, delimiter, bank,
                period_start, period_end, opening_balance, closing_balance,
                turnover_debit, turnover_credit, transaction_count,
                reconciled, warnings, imported_at
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            (
                account_id,
                filename,
                &statement.sha256,
                &statement.encoding,
                statement.delimiter.to_string(),
                &statement.bank,
                &period_start,
                &period_end,
                statement.opening_balance.map(|v| v.to_string()),
                statement.closing_balance.map(|v| v.to_string()),
                statement.turnover_debit.map(|v| v.to_string()),
                statement.turnover_credit.map(|v| v.to_string()),
                statement.transactions.len() as i64,
                if reconciled { 1 } else { 0 },
                serde_json::to_string(&statement.warnings)?,
                now_iso(),
            ),
        )?;
        let import_id = conn.last_insert_rowid();

        let mut new = 0usize;
        let mut duplicate = 0usize;
        let mut insert = conn.prepare(
            "INSERT OR IGNORE INTO transactions (
                import_id, account_id, row_no, tx_date, month,
                counterparty, description, amount_cents, currency, direction,
                archive_id, tx_type, reference, document,
                category, matched_rule, needs_review, source, dedupe_key
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )?;

        for tx in &statement.transactions {
            let inserted = insert.execute(rusqlite::params![
                import_id,
                account_id,
                tx.row_no as i64,
                tx.date.to_string(),
                month_of(&tx.date.to_string()),
                &tx.counterparty,
                &tx.description,
                to_cents(tx.amount),
                &tx.currency,
                tx.direction.as_str(),
                &tx.archive_id,
                &tx.tx_type,
                &tx.reference,
                &tx.document,
                tx.category.as_deref(),
                tx.matched_rule.as_deref(),
                if tx.needs_review { 1 } else { 0 },
                if tx.category.is_some() {
                    "rule"
                } else {
                    "none"
                },
                dedupe_key(tx),
            ])?;
            if inserted > 0 {
                new += 1;
            } else {
                duplicate += 1;
            }
        }
        drop(insert);

        if new == 0 {
            return Ok((import_id, new, duplicate));
        }

        conn.execute(
            "UPDATE imports SET duplicate_count = ? WHERE id = ?",
            (duplicate as i64, import_id),
        )?;
        Ok((import_id, new, duplicate))
    })();

    let (import_id, new, duplicate) = match result {
        Ok(values) => {
            if values.1 == 0 {
                let _ = conn.execute_batch("ROLLBACK");
                return Ok(ImportResult {
                    filename: filename.to_string(),
                    import_id: None,
                    new: 0,
                    duplicate: values.2,
                    already_imported: true,
                    reconciled,
                    month,
                    message: "Kõik read on juba olemas — midagi ei lisatud.".to_string(),
                    period_start,
                    period_end,
                    bank: statement.bank.clone(),
                    profile: statement.profile.clone(),
                    check_count: statement.checks().len(),
                    unreviewed,
                });
            }
            conn.execute_batch("COMMIT")?;
            values
        }
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(error);
        }
    };

    let mut message = format!("{new} uut tehingut");
    if duplicate > 0 {
        message.push_str(&format!(", {duplicate} oli juba olemas"));
    }

    Ok(ImportResult {
        filename: filename.to_string(),
        import_id: Some(import_id),
        new,
        duplicate,
        already_imported: false,
        reconciled,
        month,
        message,
        period_start,
        period_end,
        bank: statement.bank.clone(),
        profile: statement.profile.clone(),
        check_count: statement.checks().len(),
        unreviewed,
    })
}

pub fn account_id(conn: &Connection, iban: &str) -> Result<i64> {
    if let Some(id) = conn
        .query_row("SELECT id FROM accounts WHERE iban = ?", [iban], |row| {
            row.get::<_, i64>(0)
        })
        .optional()?
    {
        return Ok(id);
    }
    conn.execute("INSERT INTO accounts (iban) VALUES (?)", [iban])?;
    Ok(conn.last_insert_rowid())
}

pub fn list_imports(conn: &Connection) -> Result<Vec<serde_json::Value>> {
    use serde_json::json;

    let mut statement = conn.prepare(
        "SELECT i.*, a.iban FROM imports i JOIN accounts a ON a.id = i.account_id \
         ORDER BY i.imported_at DESC, i.id DESC",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(json!({
            "id": row.get::<_, i64>("id")?,
            "filename": row.get::<_, String>("filename")?,
            "iban": row.get::<_, String>("iban")?,
            "bank": row.get::<_, Option<String>>("bank")?,
            "imported_at": row.get::<_, String>("imported_at")?,
            "period_start": row.get::<_, Option<String>>("period_start")?,
            "period_end": row.get::<_, Option<String>>("period_end")?,
            "transaction_count": row.get::<_, i64>("transaction_count")?,
            "duplicate_count": row.get::<_, i64>("duplicate_count")?,
            "reconciled": row.get::<_, i64>("reconciled")? != 0,
            "opening_balance": row.get::<_, Option<String>>("opening_balance")?,
            "closing_balance": row.get::<_, Option<String>>("closing_balance")?,
        }))
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}
