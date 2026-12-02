//! Swedbanki panga väljavõtte CSV parser.
//!
//! Kolm asja, mille peale see fail on ehitatud:
//! 1. Summa on eesti vormingus (koma decimal, tühik tuhandeliste sees).
//! 2. Kuupäev on **päev enne kuud** ja failis on kaks eri vormingut korraga.
//! 3. Reatüübid 10/82/86 ei ole tehingud — need on saldo ja käibe kontroll.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::bank_profiles::{detect_profile, missing_fields};
use crate::model::{Direction, RowType, Statement, Transaction};
use crate::text::{clean_counterparty, fold};

#[derive(Debug, Error)]
pub enum ParseError {
    #[error("{0}")]
    Message(String),
    #[error("Faili ei saa lugeda: {0}")]
    Io(#[from] std::io::Error),
    #[error("CSV viga: {0}")]
    Csv(#[from] csv::Error),
}

/// Tuvasta kodeering: UTF-8 (BOM-iga või ilma), siis cp1257, lõpuks latin-1.
pub fn decode(raw: &[u8]) -> (String, &'static str) {
    if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return (String::from_utf8_lossy(&raw[3..]).into_owned(), "utf-8-sig");
    }
    if let Ok(text) = std::str::from_utf8(raw) {
        return (text.to_string(), "utf-8");
    }
    let (decoded, _encoding, had_errors) = encoding_rs::WINDOWS_1257.decode(raw);
    if !had_errors {
        return (decoded.into_owned(), "cp1257");
    }
    let latin1: String = raw.iter().map(|b| *b as char).collect();
    (latin1, "latin-1")
}

pub fn detect_delimiter(first_line: &str) -> char {
    let candidates = [';', '\t', ','];
    let mut best = ';';
    let mut best_count = 0;
    for candidate in candidates {
        let count = first_line.chars().filter(|c| *c == candidate).count();
        if count > best_count {
            best = candidate;
            best_count = count;
        }
    }
    best
}

/// `1 655,11` → `Decimal("1655.11")`. Tühi väärtus → `None`.
///
/// Ainult punktid ja täpselt kolm numbrit viimases rühmas (`1.234`) loetakse
/// tuhandelisteks — eesti panga väljavõttes on koma decimal.
pub fn parse_amount(raw: &str) -> Result<Option<Decimal>, ParseError> {
    let mut value: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{a0}' && *c != '\u{202f}' && *c != '\u{2009}')
        .collect();
    value = value.replace('€', "").replace("EUR", "");

    if value.is_empty() || value == "-" || value == "." {
        return Ok(None);
    }

    let mut negative = false;
    if value.starts_with('(') && value.ends_with(')') {
        negative = true;
        value = value[1..value.len() - 1].to_string();
    }
    if let Some(rest) = value.strip_prefix('-') {
        negative = true;
        value = rest.to_string();
    } else if let Some(rest) = value.strip_prefix('+') {
        value = rest.to_string();
    }

    if value.contains(',') && value.contains('.') {
        if value.rfind(',') > value.rfind('.') {
            value = value.replace('.', "").replace(',', ".");
        } else {
            value = value.replace(',', "");
        }
    } else if value.contains(',') {
        value = value.replace(',', ".");
    } else if is_thousands(&value) {
        value = value.replace('.', "");
    }

    let number = value
        .parse::<Decimal>()
        .map_err(|_| ParseError::Message(format!("Summat ei saa lugeda: {raw:?}")))?;
    Ok(Some(if negative { -number } else { number }))
}

fn is_thousands(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    if parts.len() < 2 {
        return false;
    }
    let first = parts[0];
    if first.is_empty() || first.len() > 3 || !first.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    parts[1..]
        .iter()
        .all(|part| part.len() == 3 && part.chars().all(|c| c.is_ascii_digit()))
}

pub fn parse_date(raw: &str) -> Result<Option<NaiveDate>, ParseError> {
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    for format in [
        "%d/%m/%Y", "%d.%m.%Y", "%d-%m-%Y", "%Y-%m-%d", "%d/%m/%y", "%d.%m.%y", "%Y%m%d",
    ] {
        if let Ok(date) = NaiveDate::parse_from_str(value, format) {
            return Ok(Some(date));
        }
    }
    Err(ParseError::Message(format!(
        "Kuupäeva ei saa lugeda: {raw:?}"
    )))
}

pub fn parse_direction(raw: &str) -> Option<Direction> {
    match fold(raw).as_str() {
        "d" | "deebet" | "debit" | "dr" => Some(Direction::Debit),
        "k" | "kreedit" | "credit" | "cr" => Some(Direction::Credit),
        _ => None,
    }
}

fn amount_and_direction(
    record: &HashMap<String, String>,
) -> Result<(Option<Decimal>, Option<Direction>), ParseError> {
    let amount_raw = record
        .get("amount")
        .map(String::as_str)
        .unwrap_or("")
        .trim();
    if !amount_raw.is_empty() {
        let Some(amount) = parse_amount(amount_raw)? else {
            return Ok((None, None));
        };
        let direction = parse_direction(record.get("direction").map(String::as_str).unwrap_or(""))
            .or_else(|| {
                Some(if amount < Decimal::ZERO {
                    Direction::Debit
                } else {
                    Direction::Credit
                })
            });
        return Ok((Some(amount.abs()), direction));
    }

    let debit_raw = record.get("debit").map(String::as_str).unwrap_or("").trim();
    let credit_raw = record
        .get("credit")
        .map(String::as_str)
        .unwrap_or("")
        .trim();
    if !debit_raw.is_empty() || !credit_raw.is_empty() {
        let debit = if debit_raw.is_empty() {
            None
        } else {
            parse_amount(debit_raw)?
        };
        let credit = if credit_raw.is_empty() {
            None
        } else {
            parse_amount(credit_raw)?
        };
        if let Some(debit) = debit.filter(|value| !value.is_zero()) {
            return Ok((Some(debit.abs()), Some(Direction::Debit)));
        }
        if let Some(credit) = credit.filter(|value| !value.is_zero()) {
            return Ok((Some(credit.abs()), Some(Direction::Credit)));
        }
    }

    Ok((None, None))
}

pub fn parse_statement(path: impl AsRef<Path>) -> Result<Statement, ParseError> {
    let path = path.as_ref();
    let raw = fs::read(path)?;
    let source = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    parse_statement_bytes(&raw, &source)
}

pub fn parse_statement_bytes(raw: &[u8], source: &str) -> Result<Statement, ParseError> {
    let (text, encoding) = decode(raw);
    let first = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    if first.is_empty() {
        return Err(ParseError::Message(format!("{source}: fail on tühi")));
    }

    let delimiter = detect_delimiter(first);
    let mut statement = Statement {
        source: source.to_string(),
        encoding: encoding.to_string(),
        delimiter,
        sha256: format!("{:x}", Sha256::digest(raw)),
        ..Statement::default()
    };

    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter as u8)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());

    let mut rows: Vec<csv::StringRecord> = Vec::new();
    for record in reader.records() {
        let record = record?;
        if record.iter().any(|cell| !cell.trim().is_empty()) {
            rows.push(record);
        }
    }

    if rows.is_empty() {
        return Err(ParseError::Message(format!("{source}: fail on tühi")));
    }

    let mut header_index = 0;
    for (index, candidate) in rows.iter().take(10).enumerate() {
        let candidate_header: Vec<String> = candidate.iter().map(ToOwned::to_owned).collect();
        let candidate_match = detect_profile(&candidate_header);
        if missing_fields(&candidate_match).is_empty() && candidate_match.mapping.len() >= 2 {
            header_index = index;
            break;
        }
    }
    if header_index > 0 {
        statement
            .warnings
            .push(format!("Vahele jäetud {header_index} päisrida"));
    }

    let header_record = rows.remove(header_index);
    let header: Vec<String> = header_record.iter().map(ToOwned::to_owned).collect();
    let match_ = detect_profile(&header);
    let mapping = &match_.mapping;
    statement.bank = match_.profile.name.to_string();
    statement.profile = match_.profile.id.to_string();
    for name in &match_.unknown {
        statement.warnings.push(format!("Tundmatu veerg: {name}"));
    }

    let missing = missing_fields(&match_);
    if !missing.is_empty() {
        let found = header
            .iter()
            .map(|cell| cell.trim())
            .filter(|cell| !cell.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(ParseError::Message(format!(
            "{source}: puuduvad veerud: {}. Leitud veerud: {found}",
            missing.join(", ")
        )));
    }

    for (offset, row) in rows.iter().enumerate() {
        let row_no = offset + 2;
        let field = |key: &str| -> &str {
            mapping
                .get(key)
                .and_then(|index| row.get(*index))
                .map(str::trim)
                .unwrap_or("")
        };

        if statement.account.is_empty() && !field("account").is_empty() {
            statement.account = field("account").to_string();
        }

        let (amount, direction) = if match_.profile.row_types {
            let amount = match parse_amount(field("amount")) {
                Ok(amount) => amount,
                Err(error) => {
                    statement
                        .warnings
                        .push(format!("Rida {row_no}: {error} — rida jäetud vahele"));
                    statement.skipped_rows += 1;
                    continue;
                }
            };

            let Some(amount) = amount else {
                statement
                    .warnings
                    .push(format!("Rida {row_no}: summa puudub — rida jäetud vahele"));
                statement.skipped_rows += 1;
                continue;
            };

            let row_type_raw = field("row_type");
            match RowType::parse(row_type_raw) {
                Some(RowType::Opening) => {
                    statement.opening_balance = Some(amount);
                    continue;
                }
                Some(RowType::Closing) => {
                    statement.closing_balance = Some(amount);
                    continue;
                }
                Some(RowType::Turnover) => {
                    match parse_direction(field("direction")) {
                        Some(Direction::Debit) => statement.turnover_debit = Some(amount),
                        Some(Direction::Credit) => statement.turnover_credit = Some(amount),
                        None => {
                            statement.warnings.push(format!(
                                "Rida {row_no}: käiberealt puudub deebet/kreedit — jäetud vahele"
                            ));
                            statement.skipped_rows += 1;
                        }
                    }
                    continue;
                }
                Some(RowType::Transaction) => {}
                None => {
                    statement.warnings.push(format!(
                        "Rida {row_no}: tundmatu reatüüp {row_type_raw:?} — rida jäetud vahele"
                    ));
                    statement.skipped_rows += 1;
                    continue;
                }
            }

            let Some(direction) = parse_direction(field("direction")) else {
                statement.warnings.push(format!(
                    "Rida {row_no}: deebet/kreedit puudub — rida jäetud vahele"
                ));
                statement.skipped_rows += 1;
                continue;
            };
            (amount.abs(), direction)
        } else {
            let mut record = HashMap::new();
            for (key, index) in mapping {
                if let Some(value) = row.get(*index) {
                    record.insert(key.clone(), value.trim().to_string());
                }
            }
            match amount_and_direction(&record) {
                Ok((Some(amount), Some(direction))) => (amount, direction),
                Ok(_) => {
                    statement.warnings.push(format!(
                        "Rida {row_no}: summa või deebet/kreedit puudub — rida jäetud vahele"
                    ));
                    statement.skipped_rows += 1;
                    continue;
                }
                Err(error) => {
                    statement
                        .warnings
                        .push(format!("Rida {row_no}: {error} — rida jäetud vahele"));
                    statement.skipped_rows += 1;
                    continue;
                }
            }
        };

        let date = match parse_date(field("date")) {
            Ok(date) => date,
            Err(error) => {
                statement
                    .warnings
                    .push(format!("Rida {row_no}: {error} — rida jäetud vahele"));
                statement.skipped_rows += 1;
                continue;
            }
        };
        let Some(date) = date else {
            statement.warnings.push(format!(
                "Rida {row_no}: kuupäev puudub — rida jäetud vahele"
            ));
            statement.skipped_rows += 1;
            continue;
        };

        statement.transactions.push(Transaction {
            row_no,
            account: field("account").to_string(),
            date,
            counterparty: clean_counterparty(field("counterparty")),
            description: field("description")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
            amount,
            currency: if field("currency").is_empty() {
                "EUR".to_string()
            } else {
                field("currency").to_string()
            },
            direction,
            archive_id: field("archive_id").to_string(),
            tx_type: field("tx_type").to_string(),
            reference: field("reference").to_string(),
            document: field("document").to_string(),
            category: None,
            matched_rule: None,
            needs_review: false,
            notes: Vec::new(),
        });
    }

    if statement.transactions.is_empty() {
        statement
            .warnings
            .push("Ühtegi tehingut ei leitud".to_string());
    }

    Ok(statement)
}
