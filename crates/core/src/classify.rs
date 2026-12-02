//! Tehingute kategoriseerimine reeglitega.
//!
//! Rakendus ei mõtle vaikselt välja: kui ükski reegel ei sobi, jääb tehing
//! `needs_review` olekusse ja jõuab ekraanil "Ülevaatamiseks" järjekorda.

use std::collections::HashMap;

use crate::model::{Category, Direction, Kind, Statement, Transaction};
use crate::rules::{category_map, default_rules, rule_matches, Rule};

pub fn classify_transaction(
    tx: &mut Transaction,
    rules: &[Rule],
    categories: &HashMap<String, Category>,
) {
    let matched = rules
        .iter()
        .find(|rule| rule_matches(rule, &tx.counterparty, &tx.description));

    let Some(rule) = matched else {
        tx.category = None;
        tx.matched_rule = None;
        tx.needs_review = true;
        return;
    };

    tx.category = Some(rule.category.clone());
    tx.matched_rule = Some(rule.pattern.clone());

    let Some(category) = categories.get(&rule.category) else {
        tx.needs_review = true;
        return;
    };

    if tx.direction == Direction::Debit && category.kind == Kind::Income {
        let note = format!(
            "tulukategooria '{}' on deebetreal — kontrolli suunda",
            category.name
        );
        if !tx.notes.contains(&note) {
            tx.notes.push(note);
        }
    }
    if tx.direction == Direction::Credit && category.kind == Kind::Expense {
        let note = format!(
            "kulukategooria '{}' on kreeditreal — tõenäoliselt tagastus",
            category.name
        );
        if !tx.notes.contains(&note) {
            tx.notes.push(note);
        }
    }
}

/// Kategoriseeri kõik tehingud. Tagastab hoiatuste nimekirja.
pub fn classify_statement(
    statement: &mut Statement,
    rules: Option<&[Rule]>,
    categories: Option<&HashMap<String, Category>>,
    family_names: &[String],
) -> Vec<String> {
    let active_rules = rules
        .map(|rules| rules.to_vec())
        .unwrap_or_else(|| default_rules(family_names));
    let active_categories = categories.cloned().unwrap_or_else(category_map);

    for tx in &mut statement.transactions {
        classify_transaction(tx, &active_rules, &active_categories);
    }

    let mut warnings = Vec::new();
    for tx in &statement.transactions {
        for note in &tx.notes {
            warnings.push(format!("Rida {}: {note}", tx.row_no));
        }
    }
    warnings
}
