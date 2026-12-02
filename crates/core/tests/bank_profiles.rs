//! Pangaprofiilid: automaatne tuvastus ja eri pankade vormingud.

use kuluraamat_core::bank_profiles::detect_profile;
use kuluraamat_core::model::Direction;
use kuluraamat_core::parse::{parse_statement, parse_statement_bytes};
use rust_decimal_macros::dec;
use std::path::PathBuf;

const LHV_HEADER: &str = "Kliendi konto;Dokumendi number;Kuupäev;Saaja/maksja konto;Saaja/maksja nimi;Deebet/kreedit (D/C);Summa;Viitenumber;Arhiveerimistunnus";
const LHV_ROWS: &str =
    "EE1;1;01.11.2026;EE2;RIMI;D;-12,34;123;A1\nEE1;2;02.11.2026;EE3;TÖÖTASU;K;1000,00;124;A2\n";

const SEB_HEADER: &str = "Kliendi konto;Dokumendi number;Kuupäev;Saaja/maksja konto;Saaja/maksja nimi;Saaja/maksja panga kood;Tühi (ei kasutata);Deebet/kreedit (D/C);Summa";
const SEB_ROWS: &str = "EE1;1;01.11.2026;EE2;RIMI;LHVBEE22; ;D;-12,34\nEE1;2;02.11.2026;EE3;TÖÖTASU;LHVBEE22; ;K;1000,00\n";

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/statement.csv")
}

#[test]
fn swedbank_fixture_is_detected() {
    let statement = parse_statement(fixture()).unwrap();
    assert_eq!(statement.bank, "Swedbank");
    assert_eq!(statement.profile, "swedbank");
    assert_eq!(statement.opening_balance, Some(dec!(578.65)));
    assert!(statement.reconciled());
}

#[test]
fn lhv_uses_signed_amount_and_no_row_types() {
    let raw = format!("{LHV_HEADER}\n{LHV_ROWS}");
    let statement = parse_statement_bytes(raw.as_bytes(), "lhv.csv").unwrap();

    assert_eq!(statement.bank, "LHV");
    assert_eq!(statement.profile, "lhv");
    assert_eq!(statement.transactions.len(), 2);
    assert_eq!(statement.transactions[0].direction, Direction::Debit);
    assert_eq!(statement.transactions[0].amount, dec!(12.34));
    assert_eq!(statement.transactions[0].counterparty, "RIMI");
    assert_eq!(statement.transactions[1].direction, Direction::Credit);
    assert_eq!(statement.transactions[1].amount, dec!(1000.00));
    assert!(statement.opening_balance.is_none());
    assert!(statement.checks().is_empty());
}

#[test]
fn seb_uses_bank_code_as_distinctive_column() {
    let raw = format!("{SEB_HEADER}\n{SEB_ROWS}");
    let statement = parse_statement_bytes(raw.as_bytes(), "seb.csv").unwrap();

    assert_eq!(statement.bank, "SEB");
    assert_eq!(statement.profile, "seb");
    assert_eq!(statement.transactions.len(), 2);
    assert_eq!(statement.transactions[0].direction, Direction::Debit);
    assert_eq!(statement.transactions[1].direction, Direction::Credit);
}

#[test]
fn generic_signed_amount_derives_direction() {
    let raw = "Kuupäev;Selgitus;Summa\n01.11.2026;RIMI;-12,34\n02.11.2026;TÖÖTASU;1000,00\n";
    let statement = parse_statement_bytes(raw.as_bytes(), "generic.csv").unwrap();

    assert_eq!(statement.bank, "Üldine");
    assert_eq!(statement.profile, "generic");
    assert_eq!(statement.transactions[0].direction, Direction::Debit);
    assert_eq!(statement.transactions[1].direction, Direction::Credit);
}

#[test]
fn generic_separate_debit_and_credit_columns() {
    let raw =
        "Kuupäev;Selgitus;Deebet;Kreedit\n01.11.2026;RIMI;12,34;\n02.11.2026;TÖÖTASU;;1000,00\n";
    let statement = parse_statement_bytes(raw.as_bytes(), "separate.csv").unwrap();

    assert_eq!(statement.profile, "generic");
    assert_eq!(statement.transactions[0].direction, Direction::Debit);
    assert_eq!(statement.transactions[0].amount, dec!(12.34));
    assert_eq!(statement.transactions[1].direction, Direction::Credit);
    assert_eq!(statement.transactions[1].amount, dec!(1000.00));
}

#[test]
fn unknown_format_reports_missing_columns_and_headers() {
    let raw = b"Foo;Bar\n1;2\n";
    let error = parse_statement_bytes(raw, "unknown.csv").unwrap_err();
    let message = error.to_string();
    assert!(message.contains("puuduvad veerud"));
    assert!(message.contains("Foo"));
    assert!(message.contains("Bar"));
}

#[test]
fn detect_profile_prefers_swedbank_for_row_types() {
    let header = [
        "Kliendi konto",
        "Reatüüp",
        "Kuupäev",
        "Saaja/Maksja",
        "Selgitus",
        "Summa",
        "Valuuta",
        "Deebet/Kreedit",
    ]
    .map(ToOwned::to_owned);
    let match_ = detect_profile(&header);
    assert_eq!(match_.profile.id, "swedbank");
    assert_eq!(match_.mapping["row_type"], 1);
}

#[test]
fn preamble_line_before_header_is_skipped() {
    let raw = "Pangakonto väljavõte 01.11.2026\nKuupäev;Selgitus;Summa\n01.11.2026;RIMI;-12,34\n";
    let statement = parse_statement_bytes(raw.as_bytes(), "preamble.csv").unwrap();

    assert_eq!(statement.profile, "generic");
    assert_eq!(statement.transactions.len(), 1);
    assert!(statement
        .warnings
        .iter()
        .any(|warning| warning.contains("päisrida")));
}
