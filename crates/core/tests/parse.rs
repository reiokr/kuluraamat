//! Parser: vormingud, kodeeringud ja veakäsitlus.

use chrono::NaiveDate;
use kuluraamat_core::parse::{
    decode, parse_amount, parse_date, parse_statement, parse_statement_bytes,
};
use rust_decimal_macros::dec;
use std::io::Write;

#[test]
fn amounts() {
    for (raw, expected) in [
        ("1 655,11", dec!(1655.11)),
        ("1655,11", dec!(1655.11)),
        ("39.07", dec!(39.07)),
        ("1,234.56", dec!(1234.56)),
        ("1.234,56", dec!(1234.56)),
        ("1.234", dec!(1234)),
        ("0,00", dec!(0.00)),
        ("-5,00", dec!(-5.00)),
        ("(5,00)", dec!(-5.00)),
        ("1\u{a0}655,11", dec!(1655.11)),
    ] {
        assert_eq!(parse_amount(raw).unwrap(), Some(expected), "{raw}");
    }
}

#[test]
fn empty_amount_is_none() {
    assert_eq!(parse_amount("").unwrap(), None);
    assert_eq!(parse_amount("   ").unwrap(), None);
}

#[test]
fn garbage_amount_is_error() {
    assert!(parse_amount("kakssada").is_err());
}

#[test]
fn dates_are_day_first() {
    for (raw, year, month, day) in [
        ("1/11/2026", 2026, 11, 1),
        ("13.11.2026", 2026, 11, 13),
        ("2026-11-05", 2026, 11, 5),
        ("31/12/2026", 2026, 12, 31),
    ] {
        let parsed = parse_date(raw).unwrap().unwrap();
        assert_eq!(parsed, NaiveDate::from_ymd_opt(year, month, day).unwrap());
    }
    assert!(parse_date("eile").is_err());
}

#[test]
fn decode_cp1257() {
    let (encoded, _, _) = encoding_rs::WINDOWS_1257.encode("Kuupäev;Selgitus\n1.02.2026;Õun\n");
    let (text, encoding) = decode(&encoded);
    assert_eq!(encoding, "cp1257");
    assert!(text.contains("Õun"));
}

#[test]
fn decode_utf8_bom() {
    let mut raw = vec![0xEF, 0xBB, 0xBF];
    raw.extend_from_slice("Summa\n1,00\n".as_bytes());
    let (text, encoding) = decode(&raw);
    assert_eq!(encoding, "utf-8-sig");
    assert!(text.starts_with("Summa"));
}

#[test]
fn missing_required_column_is_error() {
    let raw = "Reatüüp;Kuupäev;Saaja/Maksja;Selgitus;Summa;Valuuta\n\
               20;1.11.2026;Pood;Ost;10,00;EUR\n";
    let error = parse_statement_bytes(raw.as_bytes(), "bad.csv").unwrap_err();
    assert!(error.to_string().contains("puuduvad veerud"));
}

#[test]
fn unknown_row_type_is_warned() {
    let raw = "Kliendi konto;Reatüüp;Kuupäev;Saaja/Maksja;Selgitus;Summa;Valuuta;Deebet/Kreedit\n\
               EE1;10;1.11.2026;;Algsaldo;100,00;EUR;K\n\
               EE1;20;2.11.2026;Pood;Ost;10,00;EUR;D\n\
               EE1;99;3.11.2026;;Imelik rida;1,00;EUR;D\n\
               EE1;86;30.11.2026;;lõppsaldo;90,00;EUR;K\n";
    let statement = parse_statement_bytes(raw.as_bytes(), "unknown.csv").unwrap();
    assert_eq!(statement.transactions.len(), 1);
    assert_eq!(statement.skipped_rows, 1);
    assert!(statement
        .warnings
        .iter()
        .any(|warning| warning.contains("tundmatu reatüüp")));
}

#[test]
fn unreadable_amount_is_skipped_but_counted() {
    let raw = "Kliendi konto;Reatüüp;Kuupäev;Saaja/Maksja;Selgitus;Summa;Valuuta;Deebet/Kreedit\n\
               EE1;20;2.11.2026;Pood;Ost;ei ole number;EUR;D\n";
    let statement = parse_statement_bytes(raw.as_bytes(), "broken_amount.csv").unwrap();
    assert!(statement.transactions.is_empty());
    assert_eq!(statement.skipped_rows, 1);
}

#[test]
fn parse_statement_reads_file() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    writeln!(
        file,
        "Kliendi konto;Reatüüp;Kuupäev;Saaja/Maksja;Selgitus;Summa;Valuuta;Deebet/Kreedit"
    )
    .unwrap();
    writeln!(file, "EE1;20;1/11/2026;Pood;Ost;10,00;EUR;D").unwrap();
    let statement = parse_statement(file.path()).unwrap();
    assert_eq!(statement.transactions.len(), 1);
    assert_eq!(
        statement.source,
        file.path().file_name().unwrap().to_string_lossy()
    );
}
