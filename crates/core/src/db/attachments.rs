//! Tšekid ja muud manused.

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

use super::{now_iso, DbError, Result};

pub fn add_attachment(
    conn: &Connection,
    tx_id: i64,
    filename: &str,
    stored_name: &str,
    content_type: &str,
    size: i64,
) -> Result<Value> {
    let exists: bool = conn
        .query_row("SELECT 1 FROM transactions WHERE id = ?", [tx_id], |_| {
            Ok(true)
        })
        .unwrap_or(false);
    if !exists {
        return Err(DbError::NotFound(format!("Tehingut {tx_id} ei ole")));
    }

    conn.execute(
        "INSERT INTO attachments (transaction_id, filename, stored_name, content_type, size, created_at) \
         VALUES (?, ?, ?, ?, ?, ?)",
        (tx_id, filename, stored_name, content_type, size, now_iso()),
    )?;
    Ok(json!({
        "id": conn.last_insert_rowid(),
        "filename": filename,
        "content_type": content_type,
        "size": size,
    }))
}

pub fn get_attachment(conn: &Connection, attachment_id: i64) -> Result<Value> {
    let row = conn
        .query_row(
            "SELECT id, transaction_id, filename, stored_name, content_type, size \
             FROM attachments WHERE id = ?",
            [attachment_id],
            |row| {
                Ok(json!({
                    "id": row.get::<_, i64>(0)?,
                    "transaction_id": row.get::<_, i64>(1)?,
                    "filename": row.get::<_, String>(2)?,
                    "stored_name": row.get::<_, String>(3)?,
                    "content_type": row.get::<_, String>(4)?,
                    "size": row.get::<_, i64>(5)?,
                }))
            },
        )
        .optional()?;
    row.ok_or_else(|| DbError::NotFound(format!("Manust {attachment_id} ei ole")))
}

pub fn delete_attachment(conn: &Connection, attachment_id: i64) -> Result<Value> {
    let attachment = get_attachment(conn, attachment_id)?;
    conn.execute("DELETE FROM attachments WHERE id = ?", [attachment_id])?;
    Ok(attachment)
}

pub fn attachments_for(conn: &Connection, tx_id: i64) -> Result<Vec<Value>> {
    let mut statement = conn.prepare(
        "SELECT id, filename, content_type, size FROM attachments \
         WHERE transaction_id = ? ORDER BY id",
    )?;
    let rows = statement.query_map([tx_id], |row| {
        Ok(json!({
            "id": row.get::<_, i64>(0)?,
            "filename": row.get::<_, String>(1)?,
            "content_type": row.get::<_, String>(2)?,
            "size": row.get::<_, i64>(3)?,
        }))
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}
