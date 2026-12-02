"""Õpitud reeglid: soovitus, salvestamine ja rakendamine."""

from pathlib import Path

import pytest

from kuluraamat import db

FIXTURE = Path(__file__).parent / "fixtures" / "statement.csv"


@pytest.fixture()
def conn(tmp_path):
    connection = db.connect(tmp_path / "rules.sqlite3")
    yield connection
    connection.close()


@pytest.mark.parametrize(
    ("counterparty", "expected"),
    [
        ("K-Rauta Raadi 60532 Raadi", "k rauta"),
        ("PUUMARKET AS", "puumarket"),
        ("EUR OPENCODE 94115 SAN FRANCISCO", "opencode"),
        ("Anne Selver 11624 Tallinn", "anne selver"),
        ("TELIA EESTI AS", "telia"),
        ("", ""),
    ],
)
def test_suggest_pattern(counterparty: str, expected: str) -> None:
    assert db.suggest_pattern(counterparty) == expected


def test_create_rule_normalises_pattern(conn) -> None:
    rule = db.create_rule(conn, "K-Rauta", "Kodu & remont", apply_existing=False)

    assert rule["pattern"] == "k rauta"
    assert rule["category"] == "Kodu & remont"


def test_create_rule_rejects_unknown_category(conn) -> None:
    with pytest.raises(ValueError):
        db.create_rule(conn, "k rauta", "Olematu")


def test_create_rule_rejects_empty_pattern(conn) -> None:
    with pytest.raises(ValueError):
        db.create_rule(conn, "   ", "Kodu & remont")


def test_learned_rule_beats_seed_on_import(conn) -> None:
    db.create_rule(conn, "opencode", "Muu tulu", field="counterparty")
    db.import_statement(conn, FIXTURE)

    row = conn.execute(
        "SELECT category FROM transactions WHERE counterparty LIKE '%OPENCODE%' AND amount_cents = 910"
    ).fetchone()

    assert row["category"] == "Muu tulu"


def test_rule_applies_to_existing_transactions(conn) -> None:
    db.import_statement(conn, FIXTURE)

    result = db.create_rule(
        conn, "opencode", "Tehnika & seadmed", field="counterparty", apply_existing=True
    )

    assert result["applied"] == 1
    row = conn.execute(
        "SELECT category FROM transactions WHERE counterparty LIKE '%OPENCODE%' AND amount_cents = 910"
    ).fetchone()
    assert row["category"] == "Tehnika & seadmed"


def test_rule_does_not_overwrite_manual_category(conn) -> None:
    db.import_statement(conn, FIXTURE)
    tx = conn.execute(
        "SELECT id FROM transactions WHERE counterparty LIKE 'K-Rauta%' LIMIT 1"
    ).fetchone()
    db.update_category(conn, tx["id"], "Toidukaubad")

    db.create_rule(conn, "k rauta", "Tehnika & seadmed", field="counterparty")

    row = conn.execute(
        "SELECT category FROM transactions WHERE id = ?", (tx["id"],)
    ).fetchone()
    assert row["category"] == "Toidukaubad"


def test_learned_rules_come_first(conn) -> None:
    db.create_rule(conn, "k rauta", "Kodu & remont")
    rules = db.load_rules(conn)

    assert rules[0].priority == -1
    assert rules[0].pattern == "k rauta"


def test_list_and_delete_rule(conn) -> None:
    created = db.create_rule(conn, "k rauta", "Kodu & remont")

    listed = db.list_rules(conn)
    assert [rule["id"] for rule in listed] == [created["id"]]

    db.delete_rule(conn, created["id"])
    assert db.list_rules(conn) == []

    with pytest.raises(KeyError):
        db.delete_rule(conn, 9999)


def test_duplicate_rule_is_not_created_twice(conn) -> None:
    first = db.create_rule(conn, "k rauta", "Kodu & remont")
    second = db.create_rule(conn, "K-RAUTA", "Kodu & remont")

    assert first["id"] == second["id"]
    assert len(db.list_rules(conn)) == 1


def test_counterparty_rule_does_not_touch_roundup_rows(conn) -> None:
    """Regression: "opencode" reegel ei tohi tabada ümardusrida, mille
    selgituses on sama kaupmehe nimi — muidu liigub säästmine kuludesse."""
    db.import_statement(conn, FIXTURE)
    savings_before = conn.execute(
        "SELECT SUM(amount_cents) AS s FROM transactions WHERE category = 'Säästmine (ümardus)'"
    ).fetchone()["s"]

    db.create_rule(conn, "opencode", "Tehnika & seadmed", field="counterparty")

    savings_after = conn.execute(
        "SELECT SUM(amount_cents) AS s FROM transactions WHERE category = 'Säästmine (ümardus)'"
    ).fetchone()["s"]
    card = conn.execute(
        "SELECT category FROM transactions WHERE counterparty LIKE '%OPENCODE%' AND amount_cents = 910"
    ).fetchone()

    assert savings_before == savings_after
    assert card["category"] == "Tehnika & seadmed"
