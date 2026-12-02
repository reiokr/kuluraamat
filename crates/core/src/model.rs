//! Andmemudel: tehing, kategooria, väljavõte ja kontrollid.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// Raha liikumise suund pangaväljavõttel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    /// Raha välja.
    #[serde(rename = "D")]
    Debit,
    /// Raha sisse.
    #[serde(rename = "K")]
    Credit,
}

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Debit => "D",
            Self::Credit => "K",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "D" => Some(Self::Debit),
            "K" => Some(Self::Credit),
            _ => None,
        }
    }
}

/// Millega on tegu raamatupidamise mõttes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Income,
    Expense,
    Transfer,
    Savings,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Income => "income",
            Self::Expense => "expense",
            Self::Transfer => "transfer",
            Self::Savings => "savings",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "income" => Some(Self::Income),
            "expense" => Some(Self::Expense),
            "transfer" => Some(Self::Transfer),
            "savings" => Some(Self::Savings),
            _ => None,
        }
    }
}

/// Pangaväljavõtte reatüüp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowType {
    /// Algsaldo.
    Opening,
    /// Päris tehing.
    Transaction,
    /// Käive (kontrollread).
    Turnover,
    /// Lõppsaldo.
    Closing,
}

impl RowType {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "10" => Some(Self::Opening),
            "20" => Some(Self::Transaction),
            "82" => Some(Self::Turnover),
            "86" => Some(Self::Closing),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub name: String,
    pub kind: Kind,
    pub color: String,
    pub sort: i32,
    pub share_mode: String,
}

impl Category {
    pub fn new(name: &str, kind: Kind, color: &str, sort: i32) -> Self {
        Self {
            name: name.to_string(),
            kind,
            color: color.to_string(),
            sort,
            share_mode: "shared".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    pub row_no: usize,
    pub account: String,
    pub date: NaiveDate,
    pub counterparty: String,
    pub description: String,
    /// Alati positiivne, suund on `direction`.
    pub amount: Decimal,
    pub currency: String,
    pub direction: Direction,
    pub archive_id: String,
    pub tx_type: String,
    pub reference: String,
    pub document: String,

    pub category: Option<String>,
    pub matched_rule: Option<String>,
    pub needs_review: bool,
    pub notes: Vec<String>,
}

impl Transaction {
    pub fn signed_amount(&self) -> Decimal {
        match self.direction {
            Direction::Credit => self.amount,
            Direction::Debit => -self.amount,
        }
    }
}

/// Üks kontrollarvutus: mida fail väidab vs mida me lugesime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub label: String,
    pub expected: Option<Decimal>,
    pub actual: Option<Decimal>,
    pub ok: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Statement {
    pub source: String,
    pub encoding: String,
    pub delimiter: char,
    pub sha256: String,
    pub account: String,
    pub bank: String,
    pub profile: String,

    pub opening_balance: Option<Decimal>,
    pub closing_balance: Option<Decimal>,
    pub turnover_debit: Option<Decimal>,
    pub turnover_credit: Option<Decimal>,

    pub transactions: Vec<Transaction>,
    pub warnings: Vec<String>,
    pub skipped_rows: usize,
}

impl Statement {
    pub fn total_debit(&self) -> Decimal {
        self.transactions
            .iter()
            .filter(|t| t.direction == Direction::Debit)
            .map(|t| t.amount)
            .sum()
    }

    pub fn total_credit(&self) -> Decimal {
        self.transactions
            .iter()
            .filter(|t| t.direction == Direction::Credit)
            .map(|t| t.amount)
            .sum()
    }

    pub fn period(&self) -> Option<(NaiveDate, NaiveDate)> {
        let mut dates = self.transactions.iter().map(|t| t.date);
        let first = dates.next()?;
        Some(dates.fold((first, first), |(min, max), d| (min.min(d), max.max(d))))
    }

    pub fn net_change(&self) -> Decimal {
        self.total_credit() - self.total_debit()
    }

    /// Kontrollid, mis peavad iga impordi järel rohelised olema.
    pub fn checks(&self) -> Vec<Check> {
        let mut out = Vec::new();

        if let Some(expected) = self.turnover_debit {
            let actual = self.total_debit();
            out.push(Check {
                label: "Deebet (faili käive)".to_string(),
                expected: Some(expected),
                actual: Some(actual),
                ok: same(expected, actual),
            });
        }

        if let Some(expected) = self.turnover_credit {
            let actual = self.total_credit();
            out.push(Check {
                label: "Kreedit (faili käive)".to_string(),
                expected: Some(expected),
                actual: Some(actual),
                ok: same(expected, actual),
            });
        }

        if let (Some(opening), Some(closing)) = (self.opening_balance, self.closing_balance) {
            let calculated = opening - self.total_debit() + self.total_credit();
            out.push(Check {
                label: "Lõppsaldo".to_string(),
                expected: Some(closing),
                actual: Some(calculated),
                ok: same(closing, calculated),
            });
        }

        out
    }

    pub fn reconciled(&self) -> bool {
        let checks = self.checks();
        !checks.is_empty() && checks.iter().all(|c| c.ok)
    }
}

fn same(a: Decimal, b: Decimal) -> bool {
    (a - b).abs() <= Decimal::new(5, 3)
}
