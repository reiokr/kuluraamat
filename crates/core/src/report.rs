//! Kuu kokkuvõte: tulud, kulud, liikumised ja kontroll.
//!
//! Siin on ainus koht, kus otsustatakse, mida "kulu" all näidatakse.
//! Ülekanne ja säästmine on eraldi plokk — nad liigutavad raha, aga ei ole
//! ei tulu ega kulu.

use std::collections::HashMap;

use chrono::Datelike;
use rust_decimal::Decimal;
use serde_json::{json, Value};

use crate::model::{Category, Check, Direction, Kind, Statement, Transaction};
use crate::rules::category_map;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub name: String,
    pub kind: Kind,
    pub debit: Decimal,
    pub credit: Decimal,
    pub count: usize,
}

impl Line {
    pub fn net(&self) -> Decimal {
        self.credit - self.debit
    }

    /// Kulu netosumma: tagastus vähendab kulu.
    pub fn expense_total(&self) -> Decimal {
        self.debit - self.credit
    }

    pub fn income_total(&self) -> Decimal {
        self.credit - self.debit
    }
}

#[derive(Debug, Clone, Default)]
pub struct Summary {
    pub income: Vec<Line>,
    pub expense: Vec<Line>,
    pub transfers: Vec<Line>,
    pub savings: Vec<Line>,
    pub unreviewed: Vec<Transaction>,
}

impl Summary {
    pub fn income_total(&self) -> Decimal {
        self.income.iter().map(Line::income_total).sum()
    }

    pub fn expense_total(&self) -> Decimal {
        self.expense.iter().map(Line::expense_total).sum()
    }

    pub fn transfer_net(&self) -> Decimal {
        self.transfers.iter().map(Line::net).sum()
    }

    pub fn savings_net(&self) -> Decimal {
        self.savings.iter().map(Line::net).sum()
    }

    pub fn movement_net(&self) -> Decimal {
        self.transfer_net() + self.savings_net()
    }

    pub fn net(&self) -> Decimal {
        self.income_total() - self.expense_total() + self.movement_net()
    }

    pub fn counts(&self) -> HashMap<&'static str, usize> {
        HashMap::from([
            ("tulu", self.income.iter().map(|l| l.count).sum()),
            ("kulu", self.expense.iter().map(|l| l.count).sum()),
            ("ülekanne", self.transfers.iter().map(|l| l.count).sum()),
            ("säästmine", self.savings.iter().map(|l| l.count).sum()),
        ])
    }
}

#[derive(Debug, Clone)]
pub struct SummaryItem<'a> {
    pub category: Option<&'a str>,
    pub direction: Direction,
    pub amount: Decimal,
    pub count: usize,
}

pub fn summarise(statement: &Statement) -> Summary {
    let items: Vec<SummaryItem<'_>> = statement
        .transactions
        .iter()
        .map(|tx| SummaryItem {
            category: tx.category.as_deref(),
            direction: tx.direction,
            amount: tx.amount,
            count: 1,
        })
        .collect();
    let mut summary = build_summary(&items, None);
    summary.unreviewed = statement
        .transactions
        .iter()
        .filter(|tx| tx.needs_review)
        .cloned()
        .collect();
    summary
}

pub const UNCATEGORISED: &str = "Kategoriseerimata";

/// Koonda (kategooria, suund, summa, ridade arv) kirjetest kuu kokkuvõte.
///
/// `kategooria=None` tähendab kategoriseerimata rida: see läheb oma reale
/// "Kategoriseerimata", et kuu summad ei jätaks raha vaikselt välja.
pub fn build_summary(
    items: &[SummaryItem<'_>],
    categories: Option<&HashMap<String, Category>>,
) -> Summary {
    let registry = categories.cloned().unwrap_or_else(category_map);
    let mut buckets: Vec<(String, Line)> = Vec::new();

    for item in items {
        let category = item.category.and_then(|name| registry.get(name));

        let key = match category {
            Some(category) => category.name.clone(),
            None => format!("__uncat_{}", item.direction.as_str()),
        };

        let index = buckets
            .iter()
            .position(|(bucket_key, _)| bucket_key == &key);
        let line = match index {
            Some(index) => &mut buckets[index].1,
            None => {
                let kind = match category {
                    Some(category) => category.kind,
                    None => match item.direction {
                        Direction::Debit => Kind::Expense,
                        Direction::Credit => Kind::Income,
                    },
                };
                let name = match category {
                    Some(category) => category.name.clone(),
                    None => UNCATEGORISED.to_string(),
                };
                buckets.push((
                    key,
                    Line {
                        name,
                        kind,
                        debit: Decimal::ZERO,
                        credit: Decimal::ZERO,
                        count: 0,
                    },
                ));
                &mut buckets.last_mut().expect("värskelt lisatud rida").1
            }
        };

        match item.direction {
            Direction::Debit => line.debit += item.amount,
            Direction::Credit => line.credit += item.amount,
        }
        line.count += item.count;
    }

    let mut summary = Summary::default();
    for (_, line) in buckets {
        match line.kind {
            Kind::Income => summary.income.push(line),
            Kind::Expense => summary.expense.push(line),
            Kind::Transfer => summary.transfers.push(line),
            Kind::Savings => summary.savings.push(line),
        }
    }

    for group in [
        &mut summary.income,
        &mut summary.expense,
        &mut summary.transfers,
        &mut summary.savings,
    ] {
        group.sort_by(|a, b| {
            b.net()
                .abs()
                .cmp(&a.net().abs())
                .then_with(|| a.name.cmp(&b.name))
        });
    }

    summary
}

// --- vormindus -------------------------------------------------------------

pub fn money(value: Option<Decimal>, signed: bool) -> String {
    let Some(value) = value else {
        return "—".to_string();
    };
    let quantized = value.round_dp(2);
    let negative = quantized.is_sign_negative() && !quantized.is_zero();
    let absolute = quantized.abs();
    let formatted = format!("{absolute:.2}");
    let (integer, fraction) = formatted.split_once('.').unwrap_or((&formatted, "00"));

    let mut grouped = String::new();
    for (index, ch) in integer.chars().rev().enumerate() {
        if index > 0 && index % 3 == 0 {
            grouped.push(' ');
        }
        grouped.push(ch);
    }
    let grouped: String = grouped.chars().rev().collect();

    let mut text = format!("{grouped},{fraction}");
    if negative {
        text.insert(0, '-');
    } else if signed && !quantized.is_zero() {
        text.insert(0, '+');
    }
    text
}

fn row(name: &str, amount: &str, count: usize) -> String {
    if count > 0 {
        format!("  {name:<34}{amount:>14}{count:>5}")
    } else {
        format!("  {name:<34}{amount:>14}")
    }
}

fn direction_rows(line: &Line) -> Vec<String> {
    let mut rows = Vec::new();
    if !line.credit.is_zero() {
        rows.push(format!(
            "  {:<34}{:>8}{:>19}",
            line.name,
            "sisse",
            money(Some(line.credit), false)
        ));
    }
    if !line.debit.is_zero() {
        rows.push(format!(
            "  {:<34}{:>8}{:>19}",
            line.name,
            "välja",
            money(Some(line.debit), false)
        ));
    }
    rows
}

pub fn render(statement: &Statement, summary: &Summary) -> String {
    const SEP: &str = "══════════════════════════════════════════════════════════════";
    const THIN: &str = "────────────────────────────────────────────────────────────";

    let mut out: Vec<String> = Vec::new();
    let period = statement.period();

    out.push(SEP.to_string());
    out.push(format!(
        " {} · {} · eraldaja {:?}",
        statement.source, statement.encoding, statement.delimiter
    ));
    if !statement.account.is_empty() {
        let period_text = match period {
            Some((start, end)) => format!(
                "{:02}.{:02}.{:04} – {:02}.{:02}.{:04}",
                start.day(),
                start.month(),
                start.year(),
                end.day(),
                end.month(),
                end.year()
            ),
            None => "periood teadmata".to_string(),
        };
        out.push(format!(" {} · {}", statement.account, period_text));
    }
    out.push(SEP.to_string());
    out.push(String::new());

    out.push("TULUD".to_string());
    for line in &summary.income {
        out.push(row(
            &line.name,
            &money(Some(line.income_total()), false),
            line.count,
        ));
    }
    out.push(format!("  {THIN}"));
    out.push(row(
        "TULUD KOKKU",
        &money(Some(summary.income_total()), false),
        summary.income.iter().map(|l| l.count).sum(),
    ));
    out.push(String::new());

    out.push("KULUD".to_string());
    for line in &summary.expense {
        out.push(row(
            &line.name,
            &money(Some(line.expense_total()), false),
            line.count,
        ));
    }
    out.push(format!("  {THIN}"));
    out.push(row(
        "KULUD KOKKU",
        &money(Some(summary.expense_total()), false),
        summary.expense.iter().map(|l| l.count).sum(),
    ));
    out.push(String::new());

    out.push("ÜLEKANDED JA SÄÄSTMINE".to_string());
    for line in &summary.transfers {
        out.extend(direction_rows(line));
    }
    for line in &summary.savings {
        out.extend(direction_rows(line));
    }
    out.push(format!("  {THIN}"));
    out.push(row(
        "LIIKUMISED KOKKU",
        &money(Some(summary.movement_net()), true),
        0,
    ));
    out.push(String::new());

    out.push("KONTROLL".to_string());
    for check in statement.checks() {
        let mark = if check.ok { "✓" } else { "✗" };
        let expected = money(check.expected, false);
        let actual = money(check.actual, false);
        if check.ok {
            out.push(format!(
                "  {mark} {:<24}{:>10}  = faili {expected}",
                check.label, actual
            ));
        } else {
            out.push(format!(
                "  {mark} {:<24}{:>10}  ≠ faili {expected}  ← VIGA",
                check.label, actual
            ));
        }
    }

    if summary.unreviewed.is_empty() {
        out.push(format!(
            "  ✓ Kõik {} tehingut kategoriseeritud",
            statement.transactions.len()
        ));
    } else {
        out.push(format!(
            "  ✗ {} tehingut vajab käsitsi kategoriseerimist:",
            summary.unreviewed.len()
        ));
        for tx in summary.unreviewed.iter().take(10) {
            out.push(format!(
                "      rida {}: {:02}.{:02}.{:04}  {:>10}  {}",
                tx.row_no,
                tx.date.day(),
                tx.date.month(),
                tx.date.year(),
                money(Some(tx.amount), false),
                truncate(&tx.counterparty, 34)
            ));
        }
        if summary.unreviewed.len() > 10 {
            out.push(format!("      … ja veel {}", summary.unreviewed.len() - 10));
        }
    }

    if statement.skipped_rows > 0 {
        out.push(format!("  ✗ {} rida jäi lugemata", statement.skipped_rows));
    }

    out.push(SEP.to_string());
    if let (Some(opening), Some(closing)) = (statement.opening_balance, statement.closing_balance) {
        out.push(format!(
            " SALDO  {} → {}   ({})",
            money(Some(opening), false),
            money(Some(closing), false),
            money(Some(summary.net()), true)
        ));
    }
    if !statement.warnings.is_empty() {
        out.push(String::new());
        out.push("HOIATUSED".to_string());
        for warning in &statement.warnings {
            out.push(format!("  · {warning}"));
        }
    }
    out.push(SEP.to_string());
    out.join("\n")
}

fn truncate(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

pub fn to_dict(statement: &Statement, summary: &Summary) -> Value {
    let checks: Vec<Check> = statement.checks();
    let period = statement.period();

    json!({
        "source": statement.source,
        "sha256": statement.sha256,
        "encoding": statement.encoding,
        "account": statement.account,
        "bank": statement.bank,
        "profile": statement.profile,
        "period": {
            "from": period.map(|(start, _)| start.to_string()),
            "to": period.map(|(_, end)| end.to_string()),
        },
        "balances": {
            "opening": statement.opening_balance.map(|value| value.to_string()),
            "closing": statement.closing_balance.map(|value| value.to_string()),
        },
        "summary": summary_dict(summary),
        "checks": checks.iter().map(|check| json!({
            "label": check.label,
            "expected": check.expected.map(|value| value.to_string()),
            "actual": check.actual.map(|value| value.to_string()),
            "ok": check.ok,
        })).collect::<Vec<_>>(),
        "unreviewed": summary.unreviewed.iter().map(|tx| json!({
            "row_no": tx.row_no,
            "date": tx.date.to_string(),
            "amount": tx.amount.to_string(),
            "direction": tx.direction.as_str(),
            "counterparty": tx.counterparty,
            "description": tx.description,
        })).collect::<Vec<_>>(),
        "transaction_count": statement.transactions.len(),
        "skipped_rows": statement.skipped_rows,
        "warnings": statement.warnings,
        "reconciled": statement.reconciled(),
    })
}

pub fn summary_dict(summary: &Summary) -> Value {
    let line_dict = |line: &Line| {
        json!({
            "name": line.name,
            "kind": line.kind.as_str(),
            "debit": line.debit.to_string(),
            "credit": line.credit.to_string(),
            "net": line.net().to_string(),
            "count": line.count,
        })
    };

    json!({
        "income_total": summary.income_total().to_string(),
        "expense_total": summary.expense_total().to_string(),
        "transfer_net": summary.transfer_net().to_string(),
        "savings_net": summary.savings_net().to_string(),
        "net": summary.net().to_string(),
        "income": summary.income.iter().map(line_dict).collect::<Vec<_>>(),
        "expense": summary.expense.iter().map(line_dict).collect::<Vec<_>>(),
        "transfers": summary.transfers.iter().map(line_dict).collect::<Vec<_>>(),
        "savings": summary.savings.iter().map(line_dict).collect::<Vec<_>>(),
    })
}
