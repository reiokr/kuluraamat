//! SQLite kiht: import, dedupe, kuu koondid.

use std::path::PathBuf;

use kuluraamat_core::db;
use kuluraamat_core::model::Direction;
use rusqlite::Connection;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/statement.csv")
}

fn connection() -> Connection {
    let conn = db::open_in_memory().expect("in-memory db");
    db::rules::set_family_names(&conn, &["maasikas".to_string()]).unwrap();
    conn
}

#[test]
fn import_stores_all_transactions() {
    let conn = connection();
    let result = db::imports::import_statement(&conn, fixture()).unwrap();

    assert_eq!(result.new, 70);
    assert_eq!(result.duplicate, 0);
    assert!(result.reconciled);
    assert_eq!(result.bank, "Swedbank");
    assert_eq!(result.profile, "swedbank");
    assert_eq!(result.check_count, 3);
    assert_eq!(result.unreviewed, 0);
    assert_eq!(result.month.as_deref(), Some("2026-11"));

    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM transactions", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 70);

    let imports = db::imports::list_imports(&conn).unwrap();
    assert_eq!(imports[0]["bank"], "Swedbank");
}

#[test]
fn import_is_idempotent() {
    let conn = connection();
    db::imports::import_statement(&conn, fixture()).unwrap();
    let second = db::imports::import_statement(&conn, fixture()).unwrap();

    assert!(second.already_imported);
    assert_eq!(second.new, 0);
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM transactions", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 70);
}

#[test]
fn every_row_is_categorised() {
    let conn = connection();
    db::imports::import_statement(&conn, fixture()).unwrap();

    let unreviewed: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM transactions WHERE category IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(unreviewed, 0);

    let savings: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM transactions WHERE category = 'Säästmine (ümardus)'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(savings, 27);

    let transfers: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM transactions WHERE category = 'Ülekanne pereliikmega'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(transfers, 2);
}

#[test]
fn amounts_are_stored_in_cents() {
    let conn = connection();
    db::imports::import_statement(&conn, fixture()).unwrap();

    let cents: i64 = conn
        .query_row(
            "SELECT SUM(amount_cents) FROM transactions WHERE direction = 'D'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(cents, 165_511);
}

#[test]
fn categories_are_seeded_once() {
    let conn = connection();
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM categories", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 20);

    // Teine init ei tohi seemneid juurde lisada.
    db::init_db(&conn).unwrap();
    let again: i64 = conn
        .query_row("SELECT COUNT(*) FROM categories", [], |row| row.get(0))
        .unwrap();
    assert_eq!(again, 20);
}

#[test]
fn month_summary_matches_parser() {
    let conn = connection();
    db::imports::import_statement(&conn, fixture()).unwrap();
    let detail = db::reports::month_detail(&conn, "2026-11").unwrap();
    let summary = &detail["summary"];

    assert_eq!(summary["income_total"], "874.49");
    assert_eq!(summary["expense_total"], "1440.84");
    assert_eq!(summary["transfer_net"], "800.00");
    assert_eq!(summary["savings_net"], "-14.27");
    assert_eq!(summary["net"], "219.38");
}

#[test]
fn month_detail_reports_balances_and_checks() {
    let conn = connection();
    db::imports::import_statement(&conn, fixture()).unwrap();
    let detail = db::reports::month_detail(&conn, "2026-11").unwrap();

    assert_eq!(detail["balances"]["opening"], "578.65");
    assert_eq!(detail["balances"]["closing"], "798.03");
    assert_eq!(detail["transaction_count"], 70);
    assert_eq!(detail["unreviewed"], 0);
    assert_eq!(detail["reconciled"], true);
    assert_eq!(detail["imports"][0]["bank"], "Swedbank");
    assert!(detail["checks"]
        .as_array()
        .unwrap()
        .iter()
        .all(|check| check["ok"] == true));
}

#[test]
fn list_months_reports_totals() {
    let conn = connection();
    db::imports::import_statement(&conn, fixture()).unwrap();
    let months = db::reports::list_months(&conn).unwrap();

    assert_eq!(months.len(), 1);
    assert_eq!(months[0]["month"], "2026-11");
    assert_eq!(months[0]["label"], "November 2026");
    assert_eq!(months[0]["expense_total"], "1440.84");
    assert_eq!(months[0]["transactions"], 70);
    assert_eq!(months[0]["reconciled"], true);
}

#[test]
fn manual_entry_does_not_hide_bank_balance() {
    let conn = connection();
    db::imports::import_statement(&conn, fixture()).unwrap();

    let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
    db::transactions::add_manual_transaction(
        &conn,
        &db::transactions::ManualTransaction {
            day,
            direction: Direction::Debit,
            amount: rust_decimal_macros::dec!(12.50),
            category: "Toidukaubad",
            counterparty: "Turg",
            description: "värske kala",
            share_mode: None,
            receipt: "",
        },
    )
    .unwrap();

    let detail = db::reports::month_detail(&conn, "2026-11").unwrap();
    assert_eq!(detail["balances"]["opening"], "578.65");
    assert_eq!(detail["balances"]["closing"], "798.03");
    assert_eq!(detail["manual"]["debit"], "12.50");
    assert_eq!(detail["transaction_count"], 71);
}
