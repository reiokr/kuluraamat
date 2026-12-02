"""SQLite kiht: import, dedupe, kuu koondid."""

from datetime import date
from decimal import Decimal
from pathlib import Path

import pytest

from kuluraamat import db
from kuluraamat.model import Direction

FIXTURE = Path(__file__).parent / "fixtures" / "statement.csv"

HEADER = (
    "Kliendi konto;Reatüüp;Kuupäev;Saaja/Maksja;Selgitus;Summa;Valuuta;"
    "Deebet/Kreedit;Arhiveerimistunnus;Tehingu tüüp;Viitenumber;Dokumendi number\n"
)


@pytest.fixture()
def conn(tmp_path):
    connection = db.connect(tmp_path / "test.sqlite3")
    db.set_family_names(connection, ["maasikas"])
    yield connection
    connection.close()


def test_import_stores_all_transactions(conn) -> None:
    result = db.import_statement(conn, FIXTURE)

    assert result.new == 70
    assert result.duplicate == 0
    assert result.reconciled
    assert result.month == "2026-11"

    row = conn.execute("SELECT COUNT(*) AS n FROM transactions").fetchone()
    assert row["n"] == 70


def test_import_is_idempotent(conn) -> None:
    db.import_statement(conn, FIXTURE)
    second = db.import_statement(conn, FIXTURE)

    assert second.already_imported
    assert second.new == 0
    assert conn.execute("SELECT COUNT(*) AS n FROM transactions").fetchone()["n"] == 70


def test_month_summary_matches_parser(conn) -> None:
    db.import_statement(conn, FIXTURE)
    detail = db.month_detail(conn, "2026-11")
    summary = detail["summary"]

    assert summary["income_total"] == "874.49"
    assert summary["expense_total"] == "1440.84"
    assert summary["transfer_net"] == "800.00"
    assert summary["savings_net"] == "-14.27"
    assert summary["net"] == "219.38"


def test_month_detail_reports_balances_and_checks(conn) -> None:
    db.import_statement(conn, FIXTURE)
    detail = db.month_detail(conn, "2026-11")

    assert detail["balances"] == {"opening": "578.65", "closing": "798.03"}
    assert detail["reconciled"] is True
    assert [check["label"] for check in detail["checks"]] == [
        "Deebet (faili käive)",
        "Kreedit (faili käive)",
        "Lõppsaldo",
    ]
    assert all(check["ok"] for check in detail["checks"])


def test_checks_recompute_from_stored_rows(conn) -> None:
    """Kontroll peab kehtima ka andmebaasist, mitte ainult impordi hetkel."""
    db.import_statement(conn, FIXTURE)
    conn.execute("UPDATE transactions SET amount_cents = amount_cents + 100 WHERE id = 1")

    detail = db.month_detail(conn, "2026-11")

    assert any(check["ok"] is False for check in detail["checks"])


def test_list_months(conn) -> None:
    db.import_statement(conn, FIXTURE)
    months = db.list_months(conn)

    assert len(months) == 1
    assert months[0]["month"] == "2026-11"
    assert months[0]["label"] == "November 2026"
    assert months[0]["transactions"] == 70
    assert months[0]["unreviewed"] == 0


def test_update_category(conn) -> None:
    db.import_statement(conn, FIXTURE)
    tx = db.list_transactions(conn)[0]

    updated = db.update_category(conn, tx["id"], "Toidukaubad")

    assert updated["category"] == "Toidukaubad"
    assert updated["source"] == "manual"
    assert updated["needs_review"] is False


def test_update_category_rejects_unknown(conn) -> None:
    db.import_statement(conn, FIXTURE)
    tx = db.list_transactions(conn)[0]

    with pytest.raises(ValueError):
        db.update_category(conn, tx["id"], "Olematu kategooria")


def test_update_category_missing_transaction(conn) -> None:
    with pytest.raises(KeyError):
        db.update_category(conn, 9999, "Toidukaubad")


def test_overlapping_import_adds_only_new_rows(conn, tmp_path) -> None:
    first = tmp_path / "a.csv"
    first.write_text(
        HEADER
        + "EE1;10;1.11.2026;;Algsaldo;100,00;EUR;K;;AS;;\n"
        + "EE1;20;2.11.2026;Selver;ost;10,00;EUR;D;A1;K;;\n"
        + "EE1;20;3.11.2026;Prisma;ost;5,00;EUR;D;A2;K;;\n"
        + "EE1;86;30.11.2026;;lõppsaldo;85,00;EUR;K;;LS;;\n",
        encoding="utf-8",
    )
    second = tmp_path / "b.csv"
    second.write_text(
        HEADER
        + "EE1;20;3.11.2026;Prisma;ost;5,00;EUR;D;A2;K;;\n"
        + "EE1;20;4.11.2026;Telia;arve;20,00;EUR;D;A3;K;;\n",
        encoding="utf-8",
    )

    db.import_statement(conn, first)
    overlap = db.import_statement(conn, second)

    assert overlap.new == 1
    assert overlap.duplicate == 1
    assert conn.execute("SELECT COUNT(*) AS n FROM transactions").fetchone()["n"] == 3


def test_transactions_without_archive_id_get_fingerprint(conn, tmp_path) -> None:
    path = tmp_path / "no-archive.csv"
    path.write_text(
        HEADER
        + "EE1;20;2.11.2026;Selver;ost;10,00;EUR;D;;K;;\n",
        encoding="utf-8",
    )

    db.import_statement(conn, path)
    row = conn.execute("SELECT dedupe_key FROM transactions").fetchone()

    assert row["dedupe_key"].startswith("f:")


def test_month_label() -> None:
    assert db.month_label("2026-11") == "November 2026"
    assert db.month_label("2026-01") == "Jaanuar 2026"
    assert db.month_label("2026-12") == "Detsember 2026"


def test_cents_roundtrip() -> None:
    assert db.to_cents(Decimal("1440.84")) == 144084
    assert db.from_cents(144084) == Decimal("1440.84")


def test_seed_rule_change_reclassifies_existing_rows(conn) -> None:
    """Weekend Eeden oli varem toidukaupades; reegli parandus peab jõudma
    ka juba imporditud ridadeni, käsitsi määratud ridu puutumata."""
    db.import_statement(conn, FIXTURE)
    conn.execute(
        "UPDATE transactions SET category = 'Toidukaubad', matched_rule = 'weekend eeden' "
        "WHERE counterparty LIKE 'WEEKEND EEDEN%'"
    )
    manual = conn.execute(
        "SELECT id FROM transactions WHERE counterparty LIKE 'K-Rauta%' LIMIT 1"
    ).fetchone()
    db.update_category(conn, manual["id"], "Toidukaubad")
    conn.execute("UPDATE meta SET value = '1' WHERE key = 'seed_rules_version'")

    db.init_db(conn)

    weekend = conn.execute(
        "SELECT category FROM transactions WHERE counterparty LIKE 'WEEKEND EEDEN%'"
    ).fetchone()
    manual_after = conn.execute(
        "SELECT category, source FROM transactions WHERE id = ?", (manual["id"],)
    ).fetchone()

    assert weekend["category"] == "Rõivad & jalatsid"
    assert manual_after["category"] == "Toidukaubad"
    assert manual_after["source"] == "manual"


def test_uncategorised_rows_are_not_marked_manual(conn, tmp_path) -> None:
    """Kategoriseerimata rida ei tohi olla "manual" — muidu ei saa hilisem
    reegel seda enam parandada."""
    path = tmp_path / "unknown-merchant.csv"
    path.write_text(
        "Kliendi konto;Reatüüp;Kuupäev;Saaja/Maksja;Selgitus;Summa;Valuuta;Deebet/Kreedit;Arhiveerimistunnus\n"
        "EE1;20;2.11.2026;TUNDMATU OÜ;ost;10,00;EUR;D;X1\n",
        encoding="utf-8",
    )
    db.import_statement(conn, path)

    row = conn.execute("SELECT source, category FROM transactions").fetchone()
    assert row["source"] == "none"
    assert row["category"] is None

    db.create_rule(conn, "tundmatu", "Muu tulu", field="counterparty")

    fixed = conn.execute("SELECT category, source FROM transactions").fetchone()
    assert fixed["category"] == "Muu tulu"
    assert fixed["source"] == "rule"


def test_uncategorised_rows_stay_in_month_totals(conn, tmp_path) -> None:
    """Kategoriseerimata rida ei tohi kuu summadest vaikselt kaduda."""
    path = tmp_path / "uncat.csv"
    path.write_text(
        "Kliendi konto;Reatüüp;Kuupäev;Saaja/Maksja;Selgitus;Summa;Valuuta;Deebet/Kreedit;Arhiveerimistunnus\n"
        "EE1;20;2.11.2026;TUNDMATU OÜ;ost;42,50;EUR;D;U1\n",
        encoding="utf-8",
    )
    db.import_statement(conn, path)

    detail = db.month_detail(conn, "2026-11")
    names = [line["name"] for line in detail["summary"]["expense"]]

    assert "Kategoriseerimata" in names
    assert detail["summary"]["expense_total"] == "42.50"
    assert detail["summary"]["net"] == "-42.50"
    assert detail["unreviewed"] == 1


def test_set_and_list_budget(conn) -> None:
    db.set_budget(conn, "Toidukaubad", Decimal("400"))

    assert db.list_budgets(conn) == [{"category": "Toidukaubad", "amount": "400.00"}]


def test_budget_only_for_expense_categories(conn) -> None:
    with pytest.raises(ValueError):
        db.set_budget(conn, "Üüritulu", Decimal("100"))
    with pytest.raises(ValueError):
        db.set_budget(conn, "Olematu kategooria", Decimal("100"))


def test_zero_budget_removes_it(conn) -> None:
    db.set_budget(conn, "Toidukaubad", Decimal("400"))
    db.set_budget(conn, "Toidukaubad", Decimal("0"))

    assert db.list_budgets(conn) == []


def test_month_detail_reports_budget_progress(conn) -> None:
    db.import_statement(conn, FIXTURE)
    db.set_budget(conn, "Toidukaubad", Decimal("300"))

    budgets = db.month_detail(conn, "2026-11")["budgets"]
    item = budgets["items"][0]

    assert item["category"] == "Toidukaubad"
    assert item["limit"] == "300.00"
    assert item["spent"] == "209.75"
    assert item["remaining"] == "90.25"
    assert 0.69 < item["share"] < 0.70
    assert budgets["limit_total"] == "300.00"
    assert budgets["remaining_total"] == "90.25"


def test_budget_can_be_exceeded(conn) -> None:
    db.import_statement(conn, FIXTURE)
    db.set_budget(conn, "Toidukaubad", Decimal("100"))

    item = db.month_detail(conn, "2026-11")["budgets"]["items"][0]

    assert item["remaining"] == "-109.75"
    assert item["share"] > 1


def test_add_manual_expense(conn) -> None:
    created = db.add_manual_transaction(
        conn,
        day=date(2026, 11, 15),
        direction=Direction.DEBIT,
        amount=Decimal("12.50"),
        category="Toidukaubad",
        counterparty="Turg",
        description="värske kala",
    )

    assert created["source"] == "manual"
    detail = db.month_detail(conn, "2026-11")
    assert detail["summary"]["expense_total"] == "12.50"
    assert detail["transaction_count"] == 1
    assert any(item["filename"] == "käsitsi" for item in detail["imports"])


def test_manual_direction_must_match_category(conn) -> None:
    with pytest.raises(ValueError):
        db.add_manual_transaction(
            conn,
            day=date(2026, 11, 15),
            direction=Direction.DEBIT,
            amount=Decimal("10"),
            category="Üüritulu",
        )
    with pytest.raises(ValueError):
        db.add_manual_transaction(
            conn,
            day=date(2026, 11, 15),
            direction=Direction.CREDIT,
            amount=Decimal("10"),
            category="Toidukaubad",
        )
    with pytest.raises(ValueError):
        db.add_manual_transaction(
            conn,
            day=date(2026, 11, 15),
            direction=Direction.DEBIT,
            amount=Decimal("0"),
            category="Toidukaubad",
        )


def test_delete_manual_transaction(conn) -> None:
    created = db.add_manual_transaction(
        conn,
        day=date(2026, 11, 15),
        direction=Direction.DEBIT,
        amount=Decimal("12.50"),
        category="Toidukaubad",
    )

    db.delete_manual_transaction(conn, created["id"])

    assert db.month_detail(conn, "2026-11")["transaction_count"] == 0


def test_imported_transaction_cannot_be_deleted(conn) -> None:
    db.import_statement(conn, FIXTURE)
    tx = db.list_transactions(conn)[0]

    with pytest.raises(ValueError):
        db.delete_manual_transaction(conn, tx["id"])


def test_export_month_csv(conn) -> None:
    db.import_statement(conn, FIXTURE)

    text = db.export_month_csv(conn, "2026-11")
    lines = text.strip().splitlines()

    assert text.startswith("\ufeff")
    assert lines[0].endswith("Deebet/Kreedit")
    assert len(lines) == 71
    assert "Toidukaubad" in text


def test_export_quotes_separators(conn) -> None:
    db.add_manual_transaction(
        conn,
        day=date(2026, 11, 2),
        direction=Direction.DEBIT,
        amount=Decimal("5"),
        category="Toidukaubad",
        counterparty='Kohvik "Nurk"',
        description="kohv; saiake",
    )

    text = db.export_month_csv(conn, "2026-11")

    assert '"kohv; saiake"' in text
    assert '"Kohvik ""Nurk"""' in text


def test_manual_entry_does_not_hide_bank_balance(conn) -> None:
    db.import_statement(conn, FIXTURE)
    db.add_manual_transaction(
        conn,
        day=date(2026, 11, 30),
        direction=Direction.DEBIT,
        amount=Decimal("12.50"),
        category="Toidukaubad",
    )

    detail = db.month_detail(conn, "2026-11")

    assert detail["balances"] == {"opening": "578.65", "closing": "798.03"}
    assert detail["manual"] == {"debit": "12.50", "credit": "0.00"}
    assert detail["summary"]["expense_total"] == "1453.34"


def test_manually_categorised_bank_row_cannot_be_deleted(conn) -> None:
    db.import_statement(conn, FIXTURE)
    tx = db.list_transactions(conn)[0]
    db.update_category(conn, tx["id"], "Muu tulu")

    with pytest.raises(ValueError):
        db.delete_manual_transaction(conn, tx["id"])


def test_manual_entry_flag_is_only_for_manual_rows(conn) -> None:
    db.import_statement(conn, FIXTURE)
    created = db.add_manual_transaction(
        conn,
        day=date(2026, 11, 30),
        direction=Direction.DEBIT,
        amount=Decimal("12.50"),
        category="Toidukaubad",
    )

    rows = db.list_transactions(conn, month="2026-11")
    manual = [row for row in rows if row["manual_entry"]]

    assert len(manual) == 1
    assert manual[0]["id"] == created["id"]


def test_rename_category_moves_transactions(conn) -> None:
    db.import_statement(conn, FIXTURE)

    db.rename_category(conn, "Toidukaubad", "Söök ja jook")

    detail = db.month_detail(conn, "2026-11")
    names = [line["name"] for line in detail["summary"]["expense"]]
    assert "Söök ja jook" in names
    assert "Toidukaubad" not in names
    assert detail["summary"]["expense_total"] == "1440.84"


def test_rename_updates_budget_and_rules(conn) -> None:
    db.import_statement(conn, FIXTURE)
    db.set_budget(conn, "Toidukaubad", Decimal("300"))
    db.create_rule(conn, "kohvik", "Toidukaubad")

    db.rename_category(conn, "Toidukaubad", "Söök")

    assert db.list_budgets(conn) == [{"category": "Söök", "amount": "300.00"}]
    assert any(rule["category"] == "Söök" for rule in db.list_rules(conn))


def test_rename_validation(conn) -> None:
    with pytest.raises(ValueError):
        db.rename_category(conn, "Toidukaubad", "Kodu & remont")
    with pytest.raises(ValueError):
        db.rename_category(conn, "Toidukaubad", "   ")
    with pytest.raises(KeyError):
        db.rename_category(conn, "Olematu kategooria", "Uus")


def test_rename_keeps_seed_rules_working(conn) -> None:
    """Vanad koodireeglid viitavad vanale nimele — alias peab selle tõlkima."""
    db.rename_category(conn, "Toidukaubad", "Söök")

    db.import_statement(conn, FIXTURE)

    assert len(db.list_transactions(conn, category="Söök")) == 11
    assert db.list_transactions(conn, category="Toidukaubad") == []


def test_merge_moves_transactions_and_budgets(conn) -> None:
    db.import_statement(conn, FIXTURE)
    db.set_budget(conn, "Tarkvara", Decimal("20"))
    db.set_budget(conn, "Tehnika & seadmed", Decimal("100"))

    result = db.merge_category(conn, "Tarkvara", "Tehnika & seadmed")

    assert result["moved"] == 1
    assert db.list_budgets(conn) == [
        {"category": "Tehnika & seadmed", "amount": "120.00"}
    ]
    assert len(db.list_transactions(conn, category="Tehnika & seadmed")) == 2
    assert "Tarkvara" not in [c["name"] for c in db.categories(conn)]


def test_merge_refuses_different_kinds(conn) -> None:
    with pytest.raises(ValueError):
        db.merge_category(conn, "Toidukaubad", "Üüritulu")
    with pytest.raises(ValueError):
        db.merge_category(conn, "Toidukaubad", "Toidukaubad")
    with pytest.raises(KeyError):
        db.merge_category(conn, "Olematu", "Toidukaubad")


def test_merge_keeps_seed_rules_working(conn) -> None:
    db.merge_category(conn, "Tarkvara", "Tehnika & seadmed")

    db.import_statement(conn, FIXTURE)

    rows = [r for r in db.list_transactions(conn, search="OPENCODE") if r["amount"] == "9.10"]
    assert rows[0]["category"] == "Tehnika & seadmed"


def test_create_category(conn) -> None:
    created = db.create_category(conn, "Lemmikloomad", "expense")

    assert created["kind"] == "expense"
    expenses = [c for c in db.categories(conn) if c["kind"] == "expense"]
    assert expenses[-1]["name"] == "Lemmikloomad"
    assert created["sort"] == expenses[-1]["sort"]


def test_create_category_validation(conn) -> None:
    with pytest.raises(ValueError):
        db.create_category(conn, "   ", "expense")
    with pytest.raises(ValueError):
        db.create_category(conn, "Midagi", "vale")

    db.create_category(conn, "Lemmikloomad", "expense")
    with pytest.raises(ValueError):
        db.create_category(conn, "lemmikloomad", "expense")


def test_created_category_can_be_used(conn) -> None:
    db.create_category(conn, "Lemmikloomad", "expense")

    db.add_manual_transaction(
        conn,
        day=date(2026, 11, 10),
        direction=Direction.DEBIT,
        amount=Decimal("15"),
        category="Lemmikloomad",
    )

    detail = db.month_detail(conn, "2026-11")
    line = next(
        item for item in detail["summary"]["expense"] if item["name"] == "Lemmikloomad"
    )
    assert line["debit"] == "15.00"
    assert detail["summary"]["expense_total"] == "15.00"


def test_manual_transaction_share_mode(conn) -> None:
    db.add_manual_transaction(
        conn,
        day=date(2026, 11, 30),
        direction=Direction.DEBIT,
        amount=Decimal("5"),
        category="Kodu & remont",
        counterparty="Test-TV",
        share_mode="shared",
    )

    row = db.list_transactions(conn)[0]
    assert row["share_mode"] == "shared"


def test_manual_transaction_share_mode_validation(conn) -> None:
    with pytest.raises(ValueError):
        db.add_manual_transaction(
            conn,
            day=date(2026, 11, 30),
            direction=Direction.DEBIT,
            amount=Decimal("5"),
            category="Toidukaubad",
            share_mode="vale",
        )
