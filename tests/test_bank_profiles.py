"""Pangaprofiilid: automaatne tuvastus ja eri pankade vormingud."""

from decimal import Decimal
from pathlib import Path

import pytest

from kuluraamat.bank_profiles import detect_profile
from kuluraamat.model import Direction
from kuluraamat.parse import ParseError, parse_statement, parse_statement_bytes

FIXTURE = Path(__file__).parent / "fixtures" / "statement.csv"

LHV_HEADER = (
    "Kliendi konto;Dokumendi number;Kuupäev;Saaja/maksja konto;"
    "Saaja/maksja nimi;Deebet/kreedit (D/C);Summa;Viitenumber;"
    "Arhiveerimistunnus"
)
LHV_ROWS = (
    "EE1;1;01.11.2026;EE2;RIMI;D;-12,34;123;A1\n"
    "EE1;2;02.11.2026;EE3;TÖÖTASU;K;1000,00;124;A2\n"
)

SEB_HEADER = (
    "Kliendi konto;Dokumendi number;Kuupäev;Saaja/maksja konto;"
    "Saaja/maksja nimi;Saaja/maksja panga kood;Tühi (ei kasutata);"
    "Deebet/kreedit (D/C);Summa"
)
SEB_ROWS = (
    "EE1;1;01.11.2026;EE2;RIMI;LHVBEE22; ;D;-12,34\n"
    "EE1;2;02.11.2026;EE3;TÖÖTASU;LHVBEE22; ;K;1000,00\n"
)


def test_swedbank_fixture_is_detected() -> None:
    statement = parse_statement(FIXTURE)

    assert statement.bank == "Swedbank"
    assert statement.profile == "swedbank"
    assert statement.opening_balance == Decimal("578.65")
    assert statement.reconciled


def test_lhv_uses_signed_amount_and_no_row_types() -> None:
    statement = parse_statement_bytes(
        (LHV_HEADER + "\n" + LHV_ROWS).encode("utf-8"), "lhv.csv"
    )

    assert statement.bank == "LHV"
    assert statement.profile == "lhv"
    assert len(statement.transactions) == 2
    assert statement.transactions[0].direction is Direction.DEBIT
    assert statement.transactions[0].amount == Decimal("12.34")
    assert statement.transactions[0].counterparty == "RIMI"
    assert statement.transactions[1].direction is Direction.CREDIT
    assert statement.transactions[1].amount == Decimal("1000.00")
    assert statement.opening_balance is None
    assert not statement.checks()


def test_seb_uses_bank_code_as_distinctive_column() -> None:
    statement = parse_statement_bytes(
        (SEB_HEADER + "\n" + SEB_ROWS).encode("utf-8"), "seb.csv"
    )

    assert statement.bank == "SEB"
    assert statement.profile == "seb"
    assert len(statement.transactions) == 2
    assert statement.transactions[0].direction is Direction.DEBIT
    assert statement.transactions[1].direction is Direction.CREDIT


def test_generic_signed_amount_derives_direction() -> None:
    raw = (
        "Kuupäev;Selgitus;Summa\n"
        "01.11.2026;RIMI;-12,34\n"
        "02.11.2026;TÖÖTASU;1000,00\n"
    )
    statement = parse_statement_bytes(raw.encode("utf-8"), "generic.csv")

    assert statement.bank == "Üldine"
    assert statement.profile == "generic"
    assert statement.transactions[0].direction is Direction.DEBIT
    assert statement.transactions[1].direction is Direction.CREDIT


def test_generic_separate_debit_and_credit_columns() -> None:
    raw = (
        "Kuupäev;Selgitus;Deebet;Kreedit\n"
        "01.11.2026;RIMI;12,34;\n"
        "02.11.2026;TÖÖTASU;;1000,00\n"
    )
    statement = parse_statement_bytes(raw.encode("utf-8"), "separate.csv")

    assert statement.profile == "generic"
    assert statement.transactions[0].direction is Direction.DEBIT
    assert statement.transactions[0].amount == Decimal("12.34")
    assert statement.transactions[1].direction is Direction.CREDIT
    assert statement.transactions[1].amount == Decimal("1000.00")


def test_unknown_format_reports_missing_columns_and_headers() -> None:
    raw = "Foo;Bar\n1;2\n".encode("utf-8")

    with pytest.raises(ParseError) as error:
        parse_statement_bytes(raw, "unknown.csv")

    message = str(error.value)
    assert "puuduvad veerud" in message
    assert "Foo" in message
    assert "Bar" in message


def test_preamble_line_before_header_is_skipped() -> None:
    raw = (
        "Pangakonto väljavõte 01.11.2026\n"
        "Kuupäev;Selgitus;Summa\n"
        "01.11.2026;RIMI;-12,34\n"
    )
    statement = parse_statement_bytes(raw.encode("utf-8"), "preamble.csv")

    assert statement.profile == "generic"
    assert len(statement.transactions) == 1
    assert any("päisrida" in warning for warning in statement.warnings)


def test_detect_profile_prefers_swedbank_for_row_types() -> None:
    match = detect_profile(
        [
            "Kliendi konto",
            "Reatüüp",
            "Kuupäev",
            "Saaja/Maksja",
            "Selgitus",
            "Summa",
            "Valuuta",
            "Deebet/Kreedit",
        ]
    )

    assert match.profile.id == "swedbank"
    assert match.mapping["row_type"] == 1
