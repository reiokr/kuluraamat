"""Leibkonna tasand: seaded, ühised kategooriad ja eestkoste arvutus."""

from datetime import date
from decimal import Decimal

import pytest

from kuluraamat import db, household, profiles
from kuluraamat.model import Direction


def setup_profile(root, name="Mina"):
    profile = profiles.create_profile(root, name)
    conn = db.connect(profiles.db_path(root, profile.slug))
    return profile, conn


def test_settings_defaults_and_update(tmp_path) -> None:
    settings = household.read_settings(tmp_path)
    assert settings["household_size"] == 3
    assert settings["ward_profile"] is None
    assert settings["period_start"]

    household.write_settings(tmp_path, household_size=4)
    assert household.read_settings(tmp_path)["household_size"] == 4


def test_month_summary_splits_shared_and_excluded(tmp_path) -> None:
    household.write_settings(tmp_path, period_start="2026-11-01")
    profile, conn = setup_profile(tmp_path)
    db.add_manual_transaction(
        conn,
        day=date(2026, 11, 5),
        direction=Direction.DEBIT,
        amount=Decimal("90"),
        category="Toidukaubad",
    )
    db.add_manual_transaction(
        conn,
        day=date(2026, 11, 6),
        direction=Direction.DEBIT,
        amount=Decimal("60"),
        category="Kodu & remont",
    )
    conn.close()

    data = household.month_summary(tmp_path, "2026-11")

    assert data["shared_total"] == "90.00"
    assert data["excluded_total"] == "60.00"
    assert data["ward_share"] == "30.00"
    assert data["ward_total"] == "30.00"


def test_transaction_override_changes_summary(tmp_path) -> None:
    household.write_settings(tmp_path, period_start="2026-11-01")
    profile, conn = setup_profile(tmp_path)
    created = db.add_manual_transaction(
        conn,
        day=date(2026, 11, 5),
        direction=Direction.DEBIT,
        amount=Decimal("90"),
        category="Kodu & remont",
    )
    db.update_share_mode(conn, created["id"], "shared")
    conn.close()

    data = household.month_summary(tmp_path, "2026-11")

    assert data["shared_total"] == "90.00"
    assert data["ward_share"] == "30.00"


def test_period_summary_income_from_ward(tmp_path) -> None:
    household.write_settings(
        tmp_path, ward_profile="mari", period_start="2026-11-01"
    )
    _, mie = setup_profile(tmp_path, "Mina")
    mie.close()

    mari = profiles.create_profile(tmp_path, "Mari")
    conn = db.connect(profiles.db_path(tmp_path, mari.slug))
    db.create_category(conn, "Töövõimetuspension", "income")
    db.add_manual_transaction(
        conn,
        day=date(2026, 11, 5),
        direction=Direction.CREDIT,
        amount=Decimal("700"),
        category="Töövõimetuspension",
    )
    db.add_manual_transaction(
        conn,
        day=date(2026, 11, 7),
        direction=Direction.DEBIT,
        amount=Decimal("150"),
        category="Toidukaubad",
    )
    conn.close()

    data = household.period_summary(tmp_path)

    assert data["ward"]["slug"] == "mari"
    assert data["period_start"] == "2026-11-01"
    assert data["period_end"] == "2027-10-31"
    assert data["income_total"] == "700.00"
    assert data["months_count"] == 1
    # Eestkostetava konto on isiklik: tema 150 € toit on otsene, mitte ühine.
    assert data["expense_total"] == "150.00"
    assert data["expense_average"] == "150.00"
    assert data["shared_total"] == "0"


def test_ward_transfers_cover_previous_month(tmp_path) -> None:
    household.write_settings(
        tmp_path, ward_profile="mari", period_start="2026-11-11"
    )

    mari = profiles.create_profile(tmp_path, "Mari")
    conn = db.connect(profiles.db_path(tmp_path, mari.slug))
    db.add_manual_transaction(
        conn,
        day=date(2026, 11, 5),
        direction=Direction.CREDIT,
        amount=Decimal("700"),
        category="Toetused",
    )
    account = conn.execute(
        "SELECT import_id, account_id FROM transactions LIMIT 1"
    ).fetchone()

    def add_transfer(day: str, amount_cents: int, dedupe: str) -> None:
        conn.execute(
            """
            INSERT INTO transactions (
                import_id, account_id, row_no, tx_date, month, counterparty,
                description, amount_cents, currency, direction, category,
                needs_review, source, dedupe_key
            ) VALUES (?, ?, 0, ?, ?, 'Zina', 'elamiskulud', ?, 'EUR', 'D',
                      'Ülekanne pereliikmega', 0, 'rule', ?)
            """,
            (
                account["import_id"],
                account["account_id"],
                day,
                day[:7],
                amount_cents,
                dedupe,
            ),
        )

    # Detsembris tehtud ülekanne katab novembri (perioodi sees).
    add_transfer("2026-12-05", 30000, "pay-nov")
    # Novembri alguses tehtud ülekanne katab oktoobrit (eelmine periood).
    add_transfer("2026-11-07", 20000, "pay-oct")
    conn.close()

    november = household.month_summary(tmp_path, "2026-11")

    assert november["paid_total"] == "300.00"
    assert november["payments"][0]["covers"] == "2026-11"
    assert [item["covers"] for item in november["made_payments"]] == ["2026-10"]

    period = household.period_summary(tmp_path)

    assert period["paid_total"] == "300.00"
    assert [item["covers"] for item in period["transfers"]] == ["2026-11"]


def test_covers_month_override(tmp_path) -> None:
    household.write_settings(tmp_path, ward_profile="mari")
    mari = profiles.create_profile(tmp_path, "Mari")
    conn = db.connect(profiles.db_path(tmp_path, mari.slug))
    db.add_manual_transaction(
        conn,
        day=date(2026, 11, 5),
        direction=Direction.CREDIT,
        amount=Decimal("700"),
        category="Toetused",
    )
    row = conn.execute("SELECT import_id, account_id FROM transactions LIMIT 1").fetchone()
    conn.execute(
        """
        INSERT INTO transactions (
            import_id, account_id, row_no, tx_date, month, counterparty,
            description, amount_cents, currency, direction, category,
            needs_review, source, dedupe_key, covers_month
        ) VALUES (?, ?, 0, '2026-11-07', '2026-11', 'Zina',
                  'novembri kulud', 30000, 'EUR', 'D', 'Ülekanne pereliikmega',
                  0, 'rule', 'test-payment-2', '2026-11')
        """,
        (row["import_id"], row["account_id"]),
    )
    conn.close()

    november = household.month_summary(tmp_path, "2026-11")

    assert november["paid_total"] == "300.00"


def test_union_categories_copies_between_profiles(tmp_path) -> None:
    first, conn = setup_profile(tmp_path, "Mina")
    db.create_category(conn, "Ravimid ja ravikulud", "expense")
    conn.close()

    second = profiles.create_profile(tmp_path, "Mari")
    conn = db.connect(profiles.db_path(tmp_path, second.slug))
    conn.close()

    household.union_categories(tmp_path)

    conn = db.connect(profiles.db_path(tmp_path, second.slug))
    names = {row["name"] for row in conn.execute("SELECT name FROM categories")}
    conn.close()
    assert "Ravimid ja ravikulud" in names


def test_ward_paid_direct_is_not_in_transfer(tmp_path) -> None:
    household.write_settings(
        tmp_path, ward_profile="mari", period_start="2026-11-01"
    )

    _, mina = setup_profile(tmp_path, "Mina")
    db.add_manual_transaction(
        mina,
        day=date(2026, 11, 5),
        direction=Direction.DEBIT,
        amount=Decimal("90"),
        category="Toidukaubad",
    )
    # Otsene kulu, mille maksis teine pereliige.
    db.add_manual_transaction(
        mina,
        day=date(2026, 11, 6),
        direction=Direction.DEBIT,
        amount=Decimal("30"),
        category="Rõivad & jalatsid",
    )
    mina.close()

    mari = profiles.create_profile(tmp_path, "Mari")
    conn = db.connect(profiles.db_path(tmp_path, mari.slug))
    # Otsene kulu, mille eestkostetav ise maksis.
    db.add_manual_transaction(
        conn,
        day=date(2026, 11, 7),
        direction=Direction.DEBIT,
        amount=Decimal("60"),
        category="Rõivad & jalatsid",
    )
    conn.close()

    data = household.month_summary(tmp_path, "2026-11")

    assert data["shared_total"] == "90.00"
    assert data["direct_ward"] == "60.00"
    assert data["direct_others"] == "30.00"
    assert data["direct_total"] == "90.00"
    assert data["ward_total"] == "120.00"  # 90/3 + 90
    assert data["transfer_total"] == "60.00"  # 90/3 + 30


def test_family_values_settings(tmp_path) -> None:
    household.write_settings(
        tmp_path,
        housing_value=300,
        meals_value=240,
        laundry_value=40,
        vehicle_value=30,
    )

    settings = household.read_settings(tmp_path)

    assert settings["housing_value"] == 300
    assert settings["meals_value"] == 240
    assert settings["laundry_value"] == 40
    assert settings["vehicle_value"] == 30

    with pytest.raises(ValueError):
        household.write_settings(tmp_path, housing_value=-1)


def test_family_contribution_in_month(tmp_path) -> None:
    household.write_settings(
        tmp_path,
        ward_profile="mari",
        period_start="2026-11-01",
        housing_value=300,
        meals_value=240,
        laundry_value=40,
        vehicle_value=30,
    )

    _, mina = setup_profile(tmp_path, "Mina")
    db.add_manual_transaction(
        mina,
        day=date(2026, 11, 5),
        direction=Direction.DEBIT,
        amount=Decimal("90"),
        category="Toidukaubad",
    )
    mina.close()

    mari = profiles.create_profile(tmp_path, "Mari")
    conn = db.connect(profiles.db_path(tmp_path, mari.slug))
    db.add_manual_transaction(
        conn,
        day=date(2026, 11, 5),
        direction=Direction.CREDIT,
        amount=Decimal("50"),
        category="Toetused",
    )
    db.add_manual_transaction(
        conn,
        day=date(2026, 11, 6),
        direction=Direction.DEBIT,
        amount=Decimal("30"),
        category="Rõivad & jalatsid",
    )
    conn.close()

    data = household.month_summary(tmp_path, "2026-11")

    assert data["ward_total"] == "60.00"
    assert data["income_total"] == "50.00"
    assert data["family"]["cash_gap"] == "10.00"
    assert data["family"]["in_kind_total"] == "610.00"
    assert data["family"]["total"] == "620.00"


def test_court_note_is_in_reports(tmp_path) -> None:
    household.write_settings(tmp_path, court_note="Kinnisvara kuulub omanikele.")

    month = household.month_summary(tmp_path, "2026-11")
    period = household.period_summary(tmp_path)

    assert month["court_note"] == "Kinnisvara kuulub omanikele."
    assert period["court_note"] == "Kinnisvara kuulub omanikele."


def test_family_names_are_saved_and_synced(tmp_path) -> None:
    first, first_conn = setup_profile(tmp_path, "Mina")
    first_conn.close()
    second, second_conn = setup_profile(tmp_path, "Teine")
    second_conn.close()

    household.write_settings(tmp_path, family_names=["Maasikas", " Maasikas ", "Tamm"])
    household.sync_family_names(tmp_path)

    assert household.read_settings(tmp_path)["family_names"] == ["Maasikas", "Tamm"]
    for profile in (first, second):
        conn = db.connect(profiles.db_path(tmp_path, profile.slug))
        assert db.get_family_names(conn) == ["Maasikas", "Tamm"]
        conn.close()

    with pytest.raises(ValueError):
        household.write_settings(tmp_path, family_names=["x" * 61])


def test_family_names_reclassify_existing_import(tmp_path) -> None:
    from pathlib import Path

    profile, conn = setup_profile(tmp_path)
    fixture = Path(__file__).parent / "fixtures" / "statement.csv"
    db.import_statement(conn, fixture)

    before = conn.execute(
        "SELECT category FROM transactions WHERE counterparty = 'PEETER MAASIKAS'"
    ).fetchone()
    assert before["category"] is None
    conn.close()

    household.write_settings(tmp_path, family_names=["maasikas"])
    household.sync_family_names(tmp_path, reclassify=True)

    conn = db.connect(profiles.db_path(tmp_path, profile.slug))
    after = conn.execute(
        "SELECT category FROM transactions WHERE counterparty = 'PEETER MAASIKAS'"
    ).fetchone()
    support = conn.execute(
        "SELECT category FROM transactions WHERE counterparty = 'TARTU LINNAVALITSUS'"
    ).fetchone()
    conn.close()

    assert after["category"] == "Ülekanne pereliikmega"
    assert support["category"] == "Toetused"
