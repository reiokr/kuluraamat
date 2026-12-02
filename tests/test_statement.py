"""Golden-test anonüümitud novembri väljavõtte peal.

Need numbrid on lepingu põhi: kui mõni neist muutub, on parser või reeglid
katki — mitte "asi lihtsalt muutus".
"""

from decimal import Decimal
from pathlib import Path

import pytest

from kuluraamat.classify import classify_statement
from kuluraamat.model import Direction, Kind
from kuluraamat.parse import parse_statement
from kuluraamat.report import money, summarise
from kuluraamat.rules import Rule, rule_matches

FIXTURE = Path(__file__).parent / "fixtures" / "statement.csv"


@pytest.fixture(scope="module")
def statement():
    parsed = parse_statement(FIXTURE)
    classify_statement(parsed, family_names=["maasikas"])
    return parsed


@pytest.fixture(scope="module")
def summary(statement):
    return summarise(statement)


def test_file_is_ut8_semicolon(statement) -> None:
    assert statement.encoding == "utf-8"
    assert statement.delimiter == ";"


def test_row_types_are_separated_from_transactions(statement) -> None:
    # 74 andmerida = 4 kontrollrida + 70 tehingut
    assert len(statement.transactions) == 70
    assert statement.skipped_rows == 0


def test_balances(statement) -> None:
    assert statement.opening_balance == Decimal("578.65")
    assert statement.closing_balance == Decimal("798.03")
    assert statement.turnover_debit == Decimal("1655.11")
    assert statement.turnover_credit == Decimal("1874.49")


def test_reconciliation(statement) -> None:
    assert statement.total_debit == Decimal("1655.11")
    assert statement.total_credit == Decimal("1874.49")
    assert statement.reconciled
    assert all(check.ok for check in statement.checks())


def test_savings_roundups_are_separate(statement, summary) -> None:
    savings = [tx for tx in statement.transactions if tx.category == "Säästmine (ümardus)"]
    assert len(savings) == 27
    assert sum((tx.amount for tx in savings), Decimal("0")) == Decimal("14.27")
    assert summary.savings_net == Decimal("-14.27")


def test_family_transfers_are_not_income(statement, summary) -> None:
    by_name = {}
    for tx in statement.transactions:
        if tx.category == "Ülekanne pereliikmega":
            by_name[tx.counterparty] = tx

    incoming = by_name["JAAN MAASIKAS"]
    outgoing = by_name["PEETER MAASIKAS"]

    assert incoming.direction is Direction.CREDIT
    assert incoming.amount == Decimal("1000.00")
    assert outgoing.direction is Direction.DEBIT
    assert outgoing.amount == Decimal("200.00")
    assert summary.transfer_net == Decimal("800.00")


def test_month_totals(summary) -> None:
    assert summary.income_total == Decimal("874.49")
    assert summary.expense_total == Decimal("1440.84")
    assert summary.net == Decimal("219.38")


def test_every_transaction_is_categorised(statement, summary) -> None:
    assert summary.unreviewed == []
    assert all(tx.category for tx in statement.transactions)


def test_expense_rows_count(summary) -> None:
    # 66 deebetit - 27 ümardust - 1 pereliikme ülekanne = 38 kulu
    assert sum(line.count for line in summary.expense) == 38


def test_opencode_is_software_not_groceries(statement) -> None:
    """Regression: "KONVERTEERIMISTASU" sisaldab "rimi" — alamstring-otsing eksib."""
    opencode = [
        tx
        for tx in statement.transactions
        if "OPENCODE" in tx.counterparty and tx.amount == Decimal("9.10")
    ]
    assert len(opencode) == 1
    assert opencode[0].category == "Tarkvara"


def test_substring_matching_would_be_wrong() -> None:
    rimi = Rule(pattern="rimi", category="Toidukaubad", field="description")
    assert not rule_matches(rimi, "", "KONVERTEERIMISTASU 0.09 EUR")
    assert rule_matches(rimi, "", "RIMI TARTU")


def test_diacritics_do_not_matter() -> None:
    rule = Rule(pattern="jaatmejaam", category="Prügi & jäätmed", field="counterparty")
    assert rule_matches(rule, "JAAMAMÕISA JÄÄTMEJAAM", "")
    assert rule_matches(rule, "Jaamamõisa jäätmejaam", "")


def test_income_and_expense_blocks_reconcile_to_account(summary) -> None:
    """Tulud − kulud + liikumised peab andma konto tegeliku muutuse."""
    assert summary.income_total - summary.expense_total + summary.movement_net == Decimal(
        "219.38"
    )


def test_all_categories_exist_in_registry(statement) -> None:
    from kuluraamat.rules import CATEGORY_BY_NAME

    unknown = {tx.category for tx in statement.transactions} - set(CATEGORY_BY_NAME)
    assert unknown == set()


def test_kinds_are_right(statement) -> None:
    from kuluraamat.rules import CATEGORY_BY_NAME

    for tx in statement.transactions:
        kind = CATEGORY_BY_NAME[tx.category].kind
        if kind is Kind.INCOME:
            assert tx.direction is Direction.CREDIT
        if kind is Kind.EXPENSE:
            assert tx.direction is Direction.DEBIT


def test_money_formatting() -> None:
    assert money(Decimal("1440.84")) == "1 440,84"
    assert money(Decimal("874.49")) == "874,49"
    assert money(Decimal("-14.27")) == "-14,27"
    assert money(Decimal("0")) == "0,00"
    assert money(Decimal("800"), signed=True) == "+800,00"


def test_weekend_eeden_is_clothing_not_groceries(statement) -> None:
    row = next(
        tx for tx in statement.transactions if tx.counterparty.startswith("WEEKEND EEDEN")
    )
    assert row.amount == Decimal("29.39")
    assert row.category == "Rõivad & jalatsid"


def test_magaziin_is_home_goods_not_groceries(statement) -> None:
    row = next(tx for tx in statement.transactions if tx.counterparty.startswith("MAGAZIIN"))
    assert row.category == "Kodu & remont"
