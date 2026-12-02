//! Golden-test anonüümitud novembri väljavõtte peal.
//!
//! Need numbrid on lepingu põhi: kui mõni neist muutub, on parser või
//! reeglid katki — mitte "asi lihtsalt muutus".

use std::path::PathBuf;

use kuluraamat_core::classify::classify_statement;
use kuluraamat_core::model::{Direction, Kind};
use kuluraamat_core::parse::parse_statement;
use kuluraamat_core::report::{money, summarise};
use kuluraamat_core::rules::{category_map, rule_matches, Rule, RuleField};
use rust_decimal_macros::dec;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/statement.csv")
}

fn parsed() -> kuluraamat_core::Statement {
    let mut statement = parse_statement(fixture()).expect("fixture peab parsima");
    classify_statement(&mut statement, None, None, &["maasikas".to_string()]);
    statement
}

#[test]
fn file_is_utf8_semicolon() {
    let statement = parsed();
    assert_eq!(statement.encoding, "utf-8");
    assert_eq!(statement.delimiter, ';');
}

#[test]
fn row_types_are_separated_from_transactions() {
    let statement = parsed();
    assert_eq!(statement.transactions.len(), 70);
    assert_eq!(statement.skipped_rows, 0);
}

#[test]
fn balances_and_turnover() {
    let statement = parsed();
    assert_eq!(statement.opening_balance, Some(dec!(578.65)));
    assert_eq!(statement.closing_balance, Some(dec!(798.03)));
    assert_eq!(statement.turnover_debit, Some(dec!(1655.11)));
    assert_eq!(statement.turnover_credit, Some(dec!(1874.49)));
}

#[test]
fn reconciliation() {
    let statement = parsed();
    assert_eq!(statement.total_debit(), dec!(1655.11));
    assert_eq!(statement.total_credit(), dec!(1874.49));
    assert!(statement.reconciled());
    assert!(statement.checks().iter().all(|check| check.ok));
}

#[test]
fn savings_roundups_are_separate() {
    let statement = parsed();
    let summary = summarise(&statement);
    let savings: Vec<_> = statement
        .transactions
        .iter()
        .filter(|tx| tx.category.as_deref() == Some("Säästmine (ümardus)"))
        .collect();
    assert_eq!(savings.len(), 27);
    assert_eq!(
        savings
            .iter()
            .map(|tx| tx.amount)
            .sum::<rust_decimal::Decimal>(),
        dec!(14.27)
    );
    assert_eq!(summary.savings_net(), dec!(-14.27));
}

#[test]
fn family_transfers_are_not_income() {
    let statement = parsed();
    let summary = summarise(&statement);
    let incoming = statement
        .transactions
        .iter()
        .find(|tx| tx.counterparty == "JAAN MAASIKAS")
        .expect("sissetulev pereliikme ülekanne");
    let outgoing = statement
        .transactions
        .iter()
        .find(|tx| tx.counterparty == "PEETER MAASIKAS")
        .expect("väljaminev pereliikme ülekanne");

    assert_eq!(incoming.direction, Direction::Credit);
    assert_eq!(incoming.amount, dec!(1000.00));
    assert_eq!(outgoing.direction, Direction::Debit);
    assert_eq!(outgoing.amount, dec!(200.00));
    assert_eq!(summary.transfer_net(), dec!(800.00));
}

#[test]
fn month_totals() {
    let statement = parsed();
    let summary = summarise(&statement);
    assert_eq!(summary.income_total(), dec!(874.49));
    assert_eq!(summary.expense_total(), dec!(1440.84));
    assert_eq!(summary.net(), dec!(219.38));
}

#[test]
fn every_transaction_is_categorised() {
    let statement = parsed();
    let summary = summarise(&statement);
    assert!(summary.unreviewed.is_empty());
    assert!(statement
        .transactions
        .iter()
        .all(|tx| tx.category.is_some()));
}

#[test]
fn expense_rows_count() {
    let statement = parsed();
    let summary = summarise(&statement);
    assert_eq!(
        summary.expense.iter().map(|line| line.count).sum::<usize>(),
        38
    );
}

#[test]
fn opencode_is_software_not_groceries() {
    let statement = parsed();
    let opencode = statement
        .transactions
        .iter()
        .find(|tx| tx.counterparty.contains("OPENCODE") && tx.amount == dec!(9.10))
        .expect("OpenCode rida");
    assert_eq!(opencode.category.as_deref(), Some("Tarkvara"));
}

#[test]
fn weekend_eeden_is_clothing_not_groceries() {
    let statement = parsed();
    let row = statement
        .transactions
        .iter()
        .find(|tx| tx.counterparty.starts_with("WEEKEND EEDEN"))
        .expect("Weekend Eeden rida");
    assert_eq!(row.amount, dec!(29.39));
    assert_eq!(row.category.as_deref(), Some("Rõivad & jalatsid"));
}

#[test]
fn magaziin_is_home_goods_not_groceries() {
    let statement = parsed();
    let row = statement
        .transactions
        .iter()
        .find(|tx| tx.counterparty.starts_with("MAGAZIIN"))
        .expect("Magaziin rida");
    assert_eq!(row.category.as_deref(), Some("Kodu & remont"));
}

#[test]
fn korteriuhistu_is_generic() {
    let statement = parsed();
    let row = statement
        .transactions
        .iter()
        .find(|tx| tx.counterparty.contains("KORTERIÜHISTU"))
        .expect("korteriühistu rida");
    assert_eq!(row.category.as_deref(), Some("Korteriühistu"));
}

#[test]
fn money_formatting() {
    assert_eq!(money(Some(dec!(1440.84)), false), "1 440,84");
    assert_eq!(money(Some(dec!(874.49)), false), "874,49");
    assert_eq!(money(Some(dec!(-14.27)), false), "-14,27");
    assert_eq!(money(Some(dec!(0)), false), "0,00");
    assert_eq!(money(Some(dec!(800)), true), "+800,00");
    assert_eq!(money(None, false), "—");
}

#[test]
fn income_and_expense_blocks_reconcile_to_account() {
    let statement = parsed();
    let summary = summarise(&statement);
    assert_eq!(
        summary.income_total() - summary.expense_total() + summary.movement_net(),
        dec!(219.38)
    );
}

#[test]
fn kinds_are_right() {
    let statement = parsed();
    let registry = category_map();
    for tx in &statement.transactions {
        let category = registry
            .get(tx.category.as_deref().unwrap_or(""))
            .expect("kategooria peab registris olema");
        if category.kind == Kind::Income {
            assert_eq!(tx.direction, Direction::Credit);
        }
        if category.kind == Kind::Expense {
            assert_eq!(tx.direction, Direction::Debit);
        }
    }
}

#[test]
fn substring_matching_would_be_wrong() {
    let rimi = Rule::new("rimi", "Toidukaubad", RuleField::Description, 50);
    assert!(!rule_matches(&rimi, "", "KONVERTEERIMISTASU 0.09 EUR"));
    assert!(rule_matches(&rimi, "", "RIMI TARTU"));
}

#[test]
fn diacritics_do_not_matter() {
    let rule = Rule::new("jaatmejaam", "Prügi & jäätmed", RuleField::Counterparty, 50);
    assert!(rule_matches(&rule, "JAAMAMÕISA JÄÄTMEJAAM", ""));
    assert!(rule_matches(&rule, "Jaamamõisa jäätmejaam", ""));
}
