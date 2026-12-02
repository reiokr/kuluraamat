"""Tehingute kategoriseerimine reeglitega.

Rakendus ei mõtle vaikselt välja: kui ükski reegel ei sobi, jääb tehing
`needs_review` olekusse ja jõuab ekraanil "Ülevaatamiseks" järjekorda.
"""

from __future__ import annotations

from .model import Category, Direction, Kind, Statement, Transaction
from .rules import CATEGORY_BY_NAME, Rule, default_rules, rule_matches


def classify_transaction(
    tx: Transaction, rules: list[Rule], categories: dict[str, Category]
) -> None:
    for rule in rules:
        if rule_matches(rule, tx.counterparty, tx.description):
            tx.category = rule.category
            tx.matched_rule = rule.pattern
            break
    else:
        tx.category = None
        tx.needs_review = True
        return

    category = categories.get(tx.category)
    if category is None:
        tx.needs_review = True
        return

    if tx.direction is Direction.DEBIT and category.kind is Kind.INCOME:
        note = f"tulukategooria '{category.name}' on deebetreal — kontrolli suunda"
        if note not in tx.notes:
            tx.notes.append(note)
    if tx.direction is Direction.CREDIT and category.kind is Kind.EXPENSE:
        note = f"kulukategooria '{category.name}' on kreeditreal — tõenäoliselt tagastus"
        if note not in tx.notes:
            tx.notes.append(note)


def classify_statement(
    statement: Statement,
    rules: list[Rule] | None = None,
    categories: dict[str, Category] | None = None,
    family_names: tuple[str, ...] | list[str] = (),
) -> list[str]:
    """Kategoriseeri kõik tehingud. Tagastab hoiatuste nimekirja."""
    active_rules = rules if rules is not None else default_rules(family_names)
    active_categories = categories if categories is not None else CATEGORY_BY_NAME

    for tx in statement.transactions:
        classify_transaction(tx, active_rules, active_categories)

    warnings: list[str] = []
    for tx in statement.transactions:
        warnings.extend(f"Rida {tx.row_no}: {note}" for note in tx.notes)

    return warnings
