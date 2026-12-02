//! SQLite kiht: import, dedupe, kuu koondid.
//!
//! Raha hoitakse sentides (täisarv), et SUM() ei koguks ujukoma vigu.
//! Väljapoole antakse alati Decimal/string.

pub mod attachments;
pub mod budgets;
pub mod categories;
pub mod imports;
pub mod reports;
pub mod rules;
pub mod transactions;

use std::fs;
use std::path::Path;

use chrono::{DateTime, Utc};
use rusqlite::Connection;
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::model::Kind;
use crate::parse::ParseError;
use crate::rules::categories as seed_category_data;

pub const SCHEMA_VERSION: i64 = 1;

const MONTHS_ET: [&str; 12] = [
    "jaanuar",
    "veebruar",
    "märts",
    "aprill",
    "mai",
    "juuni",
    "juuli",
    "august",
    "september",
    "oktoober",
    "november",
    "detsember",
];

#[derive(Debug, Error)]
pub enum DbError {
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error(transparent)]
    Parse(#[from] ParseError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, DbError>;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS accounts (
    id      INTEGER PRIMARY KEY,
    iban    TEXT NOT NULL UNIQUE,
    name    TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS imports (
    id               INTEGER PRIMARY KEY,
    account_id       INTEGER NOT NULL REFERENCES accounts(id),
    filename         TEXT NOT NULL,
    sha256           TEXT NOT NULL,
    encoding         TEXT NOT NULL,
    delimiter        TEXT NOT NULL,
    bank             TEXT,
    period_start     TEXT,
    period_end       TEXT,
    opening_balance  TEXT,
    closing_balance  TEXT,
    turnover_debit   TEXT,
    turnover_credit  TEXT,
    transaction_count INTEGER NOT NULL DEFAULT 0,
    duplicate_count  INTEGER NOT NULL DEFAULT 0,
    reconciled       INTEGER NOT NULL DEFAULT 0,
    warnings         TEXT NOT NULL DEFAULT '[]',
    imported_at      TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_imports_sha ON imports(sha256);
CREATE INDEX IF NOT EXISTS idx_imports_period ON imports(period_start, period_end);

CREATE TABLE IF NOT EXISTS transactions (
    id           INTEGER PRIMARY KEY,
    import_id    INTEGER NOT NULL REFERENCES imports(id) ON DELETE CASCADE,
    account_id   INTEGER NOT NULL REFERENCES accounts(id),
    row_no       INTEGER NOT NULL,
    tx_date      TEXT NOT NULL,
    month        TEXT NOT NULL,
    counterparty TEXT NOT NULL DEFAULT '',
    description  TEXT NOT NULL DEFAULT '',
    amount_cents INTEGER NOT NULL,
    currency     TEXT NOT NULL DEFAULT 'EUR',
    direction    TEXT NOT NULL,
    archive_id   TEXT NOT NULL DEFAULT '',
    tx_type      TEXT NOT NULL DEFAULT '',
    reference    TEXT NOT NULL DEFAULT '',
    document     TEXT NOT NULL DEFAULT '',
    category     TEXT,
    matched_rule TEXT,
    needs_review INTEGER NOT NULL DEFAULT 0,
    source       TEXT NOT NULL DEFAULT 'rule',
    note         TEXT NOT NULL DEFAULT '',
    dedupe_key   TEXT NOT NULL,
    share_mode   TEXT,
    covers_month TEXT,
    receipt      TEXT,
    UNIQUE(account_id, dedupe_key)
);

CREATE INDEX IF NOT EXISTS idx_tx_month ON transactions(month);
CREATE INDEX IF NOT EXISTS idx_tx_category ON transactions(category);
CREATE INDEX IF NOT EXISTS idx_tx_import ON transactions(import_id);

CREATE TABLE IF NOT EXISTS rules (
    id         INTEGER PRIMARY KEY,
    pattern    TEXT NOT NULL,
    category   TEXT NOT NULL,
    field      TEXT NOT NULL DEFAULT 'both',
    priority   INTEGER NOT NULL DEFAULT -1,
    source     TEXT NOT NULL DEFAULT 'learned',
    created_at TEXT NOT NULL,
    UNIQUE(pattern, field, category)
);

CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS budgets (
    category     TEXT PRIMARY KEY,
    amount_cents INTEGER NOT NULL,
    updated_at   TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS categories (
    name       TEXT PRIMARY KEY,
    kind       TEXT NOT NULL,
    color      TEXT NOT NULL DEFAULT '#8a8a8a',
    sort       INTEGER NOT NULL DEFAULT 0,
    share_mode TEXT NOT NULL DEFAULT 'shared'
);

CREATE TABLE IF NOT EXISTS category_aliases (
    alias    TEXT PRIMARY KEY,
    category TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS attachments (
    id             INTEGER PRIMARY KEY,
    transaction_id INTEGER NOT NULL REFERENCES transactions(id) ON DELETE CASCADE,
    filename       TEXT NOT NULL,
    stored_name    TEXT NOT NULL,
    content_type   TEXT NOT NULL DEFAULT 'application/octet-stream',
    size           INTEGER NOT NULL DEFAULT 0,
    created_at     TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_attachments_tx ON attachments(transaction_id);
"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportResult {
    pub filename: String,
    pub import_id: Option<i64>,
    pub new: usize,
    pub duplicate: usize,
    pub already_imported: bool,
    pub reconciled: bool,
    pub month: Option<String>,
    pub message: String,
    pub period_start: Option<String>,
    pub period_end: Option<String>,
    pub bank: String,
    pub profile: String,
    pub check_count: usize,
    pub unreviewed: usize,
}

pub fn to_cents(value: Decimal) -> i64 {
    (value * Decimal::from(100))
        .round()
        .to_i64()
        .unwrap_or_default()
}

pub fn from_cents(cents: i64) -> Decimal {
    Decimal::new(cents, 2)
}

pub fn month_of(day: &str) -> String {
    day.get(..7).unwrap_or(day).to_string()
}

pub fn month_label(month: &str) -> String {
    let mut parts = month.split('-');
    let (Some(year), Some(index)) = (parts.next(), parts.next()) else {
        return month.to_string();
    };
    let Ok(index) = index.parse::<usize>() else {
        return month.to_string();
    };
    let Some(name) = MONTHS_ET.get(index.wrapping_sub(1)) else {
        return month.to_string();
    };
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => format!("{}{} {year}", first.to_uppercase(), chars.as_str()),
        None => month.to_string(),
    }
}

pub fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn now_datetime() -> DateTime<Utc> {
    Utc::now()
}

pub fn open(path: impl AsRef<Path>) -> Result<Connection> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")?;
    init_db(&conn)?;
    Ok(conn)
}

pub fn open_in_memory() -> Result<Connection> {
    let conn = Connection::open_in_memory()?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    init_db(&conn)?;
    Ok(conn)
}

pub fn init_db(conn: &Connection) -> Result<()> {
    conn.execute_batch(SCHEMA)?;
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    migrate(conn)?;
    seed_categories(conn)?;
    rules::sync_seed_rules(conn)?;
    Ok(())
}

fn migrate(conn: &Connection) -> Result<()> {
    let category_columns: Vec<String> = conn
        .prepare("PRAGMA table_info(categories)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<std::result::Result<_, _>>()?;

    if !category_columns.iter().any(|name| name == "share_mode") {
        conn.execute(
            "ALTER TABLE categories ADD COLUMN share_mode TEXT NOT NULL DEFAULT 'shared'",
            [],
        )?;
        let rows: Vec<(String, String)> = conn
            .prepare("SELECT name, kind FROM categories")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<std::result::Result<_, _>>()?;
        for (name, kind) in rows {
            conn.execute(
                "UPDATE categories SET share_mode = ? WHERE name = ?",
                (&default_share_mode(&name, &kind), &name),
            )?;
        }
    }

    let import_columns: Vec<String> = conn
        .prepare("PRAGMA table_info(imports)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<std::result::Result<_, _>>()?;
    if !import_columns.iter().any(|name| name == "bank") {
        conn.execute("ALTER TABLE imports ADD COLUMN bank TEXT", [])?;
    }

    let transaction_columns: Vec<String> = conn
        .prepare("PRAGMA table_info(transactions)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<std::result::Result<_, _>>()?;
    if !transaction_columns.iter().any(|name| name == "share_mode") {
        conn.execute("ALTER TABLE transactions ADD COLUMN share_mode TEXT", [])?;
    }
    if !transaction_columns
        .iter()
        .any(|name| name == "covers_month")
    {
        conn.execute("ALTER TABLE transactions ADD COLUMN covers_month TEXT", [])?;
    }
    if !transaction_columns.iter().any(|name| name == "receipt") {
        conn.execute("ALTER TABLE transactions ADD COLUMN receipt TEXT", [])?;
    }

    let marker: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'share_defaults_v1'",
            [],
            |row| row.get(0),
        )
        .ok();
    if marker.is_none() {
        let rows: Vec<(String, String)> = conn
            .prepare("SELECT name, kind FROM categories")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<std::result::Result<_, _>>()?;
        for (name, kind) in rows {
            conn.execute(
                "UPDATE categories SET share_mode = ? WHERE name = ?",
                (&default_share_mode(&name, &kind), &name),
            )?;
        }
        conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('share_defaults_v1', '1')",
            [],
        )?;
    }

    // Vanematele andmebaasidele lisa tervisekategooria, kui seda veel ei ole.
    if meta_get(conn, "health_category_v1")?.is_none() {
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM categories", [], |row| row.get(0))?;
        if count > 0 {
            let exists = conn
                .query_row(
                    "SELECT 1 FROM categories WHERE name = 'Ravimid ja ravikulud'                      UNION SELECT 1 FROM category_aliases                      WHERE alias = 'Ravimid ja ravikulud' LIMIT 1",
                    [],
                    |_| Ok(true),
                )
                .unwrap_or(false);
            if !exists {
                if let Some(category) = seed_category_data()
                    .into_iter()
                    .find(|category| category.name == "Ravimid ja ravikulud")
                {
                    let sort: i32 = conn.query_row(
                        "SELECT COALESCE(MAX(sort), 0) + 10 FROM categories WHERE kind = ?",
                        [category.kind.as_str()],
                        |row| row.get(0),
                    )?;
                    conn.execute(
                        "INSERT INTO categories (name, kind, color, sort, share_mode)                          VALUES (?, ?, ?, ?, ?)",
                        (
                            &category.name,
                            category.kind.as_str(),
                            &category.color,
                            sort,
                            default_share_mode(&category.name, category.kind.as_str()),
                        ),
                    )?;
                }
            }
            meta_set(conn, "health_category_v1", "1")?;
        }
    }

    Ok(())
}

fn seed_categories(conn: &Connection) -> Result<()> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM categories", [], |row| row.get(0))?;
    if count > 0 {
        return Ok(());
    }
    let mut statement = conn.prepare(
        "INSERT INTO categories (name, kind, color, sort, share_mode) VALUES (?, ?, ?, ?, ?)",
    )?;
    for category in seed_category_data() {
        let kind = category.kind.as_str();
        statement.execute((
            &category.name,
            kind,
            &category.color,
            category.sort,
            default_share_mode(&category.name, kind),
        ))?;
    }
    Ok(())
}

pub fn default_share_mode(name: &str, kind: &str) -> String {
    if kind != Kind::Expense.as_str() {
        return "excluded".to_string();
    }
    match name {
        "Kodu & remont" | "Pangatasu" | "Tarkvara" => "excluded",
        "Rõivad & jalatsid" | "Ravimid ja ravikulud" => "direct",
        _ => "shared",
    }
    .to_string()
}

pub fn meta_get(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM meta WHERE key = ?", [key], |row| {
            row.get(0)
        })
        .ok())
}

pub fn meta_set(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?, ?) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        (key, value),
    )?;
    Ok(())
}
