//! Leibkonna tasand: seaded, ühised kategooriad ja eestkoste arvutus.

use chrono::NaiveDate;
use kuluraamat_core::db;
use kuluraamat_core::db::transactions::ManualTransaction;
use kuluraamat_core::household;
use kuluraamat_core::model::Direction;
use kuluraamat_core::profiles;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde_json::{json, Map, Value};

fn patch(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

fn day(value: &str) -> NaiveDate {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").unwrap()
}

fn setup_profile(root: &std::path::Path, name: &str) -> (profiles::Profile, rusqlite::Connection) {
    let profile = profiles::create_profile(root, name).unwrap();
    let conn = db::open(profiles::db_path(root, &profile.slug)).unwrap();
    (profile, conn)
}

fn add_manual(
    conn: &rusqlite::Connection,
    date: &str,
    direction: Direction,
    amount: Decimal,
    category: &str,
) -> Value {
    db::transactions::add_manual_transaction(
        conn,
        &ManualTransaction {
            day: day(date),
            direction,
            amount,
            category,
            counterparty: "",
            description: "",
            share_mode: None,
            receipt: "",
        },
    )
    .unwrap()
}

#[test]
fn settings_defaults_and_update() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = household::read_settings(tmp.path()).unwrap();
    assert_eq!(settings.household_size, 3);
    assert!(settings.ward_profile.is_none());
    assert!(!settings.period_start.is_empty());

    household::write_settings(tmp.path(), &patch(json!({"household_size": 4}))).unwrap();
    assert_eq!(
        household::read_settings(tmp.path()).unwrap().household_size,
        4
    );
}

#[test]
fn month_summary_splits_shared_and_excluded() {
    let tmp = tempfile::tempdir().unwrap();
    household::write_settings(tmp.path(), &patch(json!({"period_start": "2026-11-01"}))).unwrap();

    let (_, conn) = setup_profile(tmp.path(), "Mina");
    add_manual(
        &conn,
        "2026-11-05",
        Direction::Debit,
        dec!(90),
        "Toidukaubad",
    );
    add_manual(
        &conn,
        "2026-11-06",
        Direction::Debit,
        dec!(60),
        "Kodu & remont",
    );
    drop(conn);

    let data = household::month_summary(tmp.path(), "2026-11").unwrap();
    assert_eq!(data["shared_total"], "90.00");
    assert_eq!(data["excluded_total"], "60.00");
    assert_eq!(data["ward_share"], "30.00");
    assert_eq!(data["ward_total"], "30.00");
}

#[test]
fn transaction_override_changes_summary() {
    let tmp = tempfile::tempdir().unwrap();
    household::write_settings(tmp.path(), &patch(json!({"period_start": "2026-11-01"}))).unwrap();

    let (_, conn) = setup_profile(tmp.path(), "Mina");
    let created = add_manual(
        &conn,
        "2026-11-05",
        Direction::Debit,
        dec!(90),
        "Kodu & remont",
    );
    db::transactions::update_share_mode(&conn, created["id"].as_i64().unwrap(), Some("shared"))
        .unwrap();
    drop(conn);

    let data = household::month_summary(tmp.path(), "2026-11").unwrap();
    assert_eq!(data["shared_total"], "90.00");
    assert_eq!(data["ward_share"], "30.00");
}

#[test]
fn period_summary_income_from_ward() {
    let tmp = tempfile::tempdir().unwrap();
    household::write_settings(
        tmp.path(),
        &patch(json!({"ward_profile": "mari", "period_start": "2026-11-01"})),
    )
    .unwrap();

    let (_, mina) = setup_profile(tmp.path(), "Mina");
    drop(mina);

    let (_, conn) = setup_profile(tmp.path(), "Mari");
    db::categories::create_category(&conn, "Töövõimetuspension", "income").unwrap();
    add_manual(
        &conn,
        "2026-11-05",
        Direction::Credit,
        dec!(700),
        "Töövõimetuspension",
    );
    add_manual(
        &conn,
        "2026-11-07",
        Direction::Debit,
        dec!(150),
        "Toidukaubad",
    );
    drop(conn);

    let data = household::period_summary(tmp.path()).unwrap();
    assert_eq!(data["ward"]["slug"], "mari");
    assert_eq!(data["period_start"], "2026-11-01");
    assert_eq!(data["period_end"], "2027-10-31");
    assert_eq!(data["income_total"], "700.00");
    assert_eq!(data["months_count"], 1);
    assert_eq!(data["expense_total"], "150.00");
    assert_eq!(data["expense_average"], "150.00");
    assert_eq!(data["shared_total"], "0");
}

fn add_transfer(
    conn: &rusqlite::Connection,
    date: &str,
    cents: i64,
    dedupe: &str,
    covers_month: Option<&str>,
) {
    let (import_id, account_id): (i64, i64) = conn
        .query_row(
            "SELECT import_id, account_id FROM transactions LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    conn.execute(
        "INSERT INTO transactions (
            import_id, account_id, row_no, tx_date, month, counterparty,
            description, amount_cents, currency, direction, category,
            needs_review, source, dedupe_key, covers_month
        ) VALUES (?, ?, 0, ?, ?, 'Zina', 'elamiskulud', ?, 'EUR', 'D',
                  'Ülekanne pereliikmega', 0, 'rule', ?, ?)",
        rusqlite::params![
            import_id,
            account_id,
            date,
            &date[..7],
            cents,
            dedupe,
            covers_month,
        ],
    )
    .unwrap();
}

#[test]
fn ward_transfers_cover_previous_month() {
    let tmp = tempfile::tempdir().unwrap();
    household::write_settings(
        tmp.path(),
        &patch(json!({"ward_profile": "mari", "period_start": "2026-11-11"})),
    )
    .unwrap();

    let (_, conn) = setup_profile(tmp.path(), "Mari");
    add_manual(
        &conn,
        "2026-11-05",
        Direction::Credit,
        dec!(700),
        "Toetused",
    );
    add_transfer(&conn, "2026-12-05", 30_000, "pay-nov", None);
    add_transfer(&conn, "2026-11-07", 20_000, "pay-oct", None);
    drop(conn);

    let november = household::month_summary(tmp.path(), "2026-11").unwrap();
    assert_eq!(november["paid_total"], "300.00");
    assert_eq!(november["payments"][0]["covers"], "2026-11");
    assert_eq!(november["made_payments"][0]["covers"], "2026-10");

    let period = household::period_summary(tmp.path()).unwrap();
    assert_eq!(period["paid_total"], "300.00");
    assert_eq!(period["transfers"][0]["covers"], "2026-11");
}

#[test]
fn covers_month_override() {
    let tmp = tempfile::tempdir().unwrap();
    household::write_settings(tmp.path(), &patch(json!({"ward_profile": "mari"}))).unwrap();
    let (_, conn) = setup_profile(tmp.path(), "Mari");
    add_manual(
        &conn,
        "2026-11-05",
        Direction::Credit,
        dec!(700),
        "Toetused",
    );
    add_transfer(
        &conn,
        "2026-11-07",
        30_000,
        "test-payment-2",
        Some("2026-11"),
    );
    drop(conn);

    let november = household::month_summary(tmp.path(), "2026-11").unwrap();
    assert_eq!(november["paid_total"], "300.00");
}

#[test]
fn union_categories_copies_between_profiles() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, conn) = setup_profile(tmp.path(), "Mina");
    db::categories::create_category(&conn, "Ravimid ja ravikulud", "expense").unwrap();
    drop(conn);

    let second = profiles::create_profile(tmp.path(), "Mari").unwrap();
    let conn = db::open(profiles::db_path(tmp.path(), &second.slug)).unwrap();
    drop(conn);

    household::union_categories(tmp.path()).unwrap();

    let conn = db::open(profiles::db_path(tmp.path(), &second.slug)).unwrap();
    let names = db::categories::category_map(&conn).unwrap();
    assert!(names.contains_key("Ravimid ja ravikulud"));
}

#[test]
fn ward_paid_direct_is_not_in_transfer() {
    let tmp = tempfile::tempdir().unwrap();
    household::write_settings(
        tmp.path(),
        &patch(json!({"ward_profile": "mari", "period_start": "2026-11-01"})),
    )
    .unwrap();

    let (_, mina) = setup_profile(tmp.path(), "Mina");
    add_manual(
        &mina,
        "2026-11-05",
        Direction::Debit,
        dec!(90),
        "Toidukaubad",
    );
    add_manual(
        &mina,
        "2026-11-06",
        Direction::Debit,
        dec!(30),
        "Rõivad & jalatsid",
    );
    drop(mina);

    let (_, conn) = setup_profile(tmp.path(), "Mari");
    add_manual(
        &conn,
        "2026-11-07",
        Direction::Debit,
        dec!(60),
        "Rõivad & jalatsid",
    );
    drop(conn);

    let data = household::month_summary(tmp.path(), "2026-11").unwrap();
    assert_eq!(data["shared_total"], "90.00");
    assert_eq!(data["direct_ward"], "60.00");
    assert_eq!(data["direct_others"], "30.00");
    assert_eq!(data["direct_total"], "90.00");
    assert_eq!(data["ward_total"], "120.00");
    assert_eq!(data["transfer_total"], "60.00");
}

#[test]
fn family_contribution_in_month() {
    let tmp = tempfile::tempdir().unwrap();
    household::write_settings(
        tmp.path(),
        &patch(json!({
            "ward_profile": "mari",
            "period_start": "2026-11-01",
            "housing_value": 300,
            "meals_value": 240,
            "laundry_value": 40,
            "vehicle_value": 30,
        })),
    )
    .unwrap();

    let (_, mina) = setup_profile(tmp.path(), "Mina");
    add_manual(
        &mina,
        "2026-11-05",
        Direction::Debit,
        dec!(90),
        "Toidukaubad",
    );
    drop(mina);

    let (_, conn) = setup_profile(tmp.path(), "Mari");
    add_manual(&conn, "2026-11-05", Direction::Credit, dec!(50), "Toetused");
    add_manual(
        &conn,
        "2026-11-06",
        Direction::Debit,
        dec!(30),
        "Rõivad & jalatsid",
    );
    drop(conn);

    let data = household::month_summary(tmp.path(), "2026-11").unwrap();
    assert_eq!(data["ward_total"], "60.00");
    assert_eq!(data["income_total"], "50.00");
    assert_eq!(data["family"]["cash_gap"], "10.00");
    assert_eq!(data["family"]["in_kind_total"], "610.00");
    assert_eq!(data["family"]["total"], "620.00");
}

#[test]
fn court_note_is_in_reports() {
    let tmp = tempfile::tempdir().unwrap();
    household::write_settings(
        tmp.path(),
        &patch(json!({"court_note": "Kinnisvara kuulub omanikele."})),
    )
    .unwrap();

    let month = household::month_summary(tmp.path(), "2026-11").unwrap();
    let period = household::period_summary(tmp.path()).unwrap();
    assert_eq!(month["court_note"], "Kinnisvara kuulub omanikele.");
    assert_eq!(period["court_note"], "Kinnisvara kuulub omanikele.");
}
