"""Parser: vormingud, kodeeringud ja veakäsitlus."""

from datetime import date
from decimal import Decimal

import pytest

from kuluraamat.parse import ParseError, decode, parse_amount, parse_date, parse_statement


@pytest.mark.parametrize(
    ("raw", "expected"),
    [
        ("1 655,11", Decimal("1655.11")),
        ("1655,11", Decimal("1655.11")),
        ("39.07", Decimal("39.07")),
        ("1,234.56", Decimal("1234.56")),
        ("1.234,56", Decimal("1234.56")),
        ("1.234", Decimal("1234")),
        ("0,00", Decimal("0.00")),
        ("-5,00", Decimal("-5.00")),
        ("(5,00)", Decimal("-5.00")),
        ("1\u00a0655,11", Decimal("1655.11")),
    ],
)
def test_parse_amount(raw: str, expected: Decimal) -> None:
    assert parse_amount(raw) == expected


def test_parse_amount_empty() -> None:
    assert parse_amount("") is None
    assert parse_amount("   ") is None
    assert parse_amount(None) is None


def test_parse_amount_garbage_raises() -> None:
    with pytest.raises(ParseError):
        parse_amount("kakssada")


@pytest.mark.parametrize(
    ("raw", "expected"),
    [
        ("1/11/2026", date(2026, 11, 1)),
        ("13.11.2026", date(2026, 11, 13)),
        ("2026-11-05", date(2026, 11, 5)),
        ("31/12/2026", date(2026, 12, 31)),
    ],
)
def test_parse_date(raw: str, expected: date) -> None:
    assert parse_date(raw) == expected


def test_parse_date_is_day_first() -> None:
    """1/11/2026 on 1. november, mitte 11. jaanuar."""
    parsed = parse_date("1/11/2026")
    assert (parsed.day, parsed.month) == (1, 11)


def test_parse_date_garbage_raises() -> None:
    with pytest.raises(ParseError):
        parse_date("eile")


def test_decode_cp1257(tmp_path) -> None:
    path = tmp_path / "cp1257.csv"
    path.write_bytes("Kuupäev;Selgitus\n1.02.2026;Õun\n".encode("cp1257"))

    text, encoding = decode(path.read_bytes())

    assert encoding == "cp1257"
    assert "Õun" in text


def test_decode_utf8_bom(tmp_path) -> None:
    path = tmp_path / "bom.csv"
    path.write_bytes("\ufeffSumma\n1,00\n".encode("utf-8"))

    text, encoding = decode(path.read_bytes())

    assert encoding == "utf-8-sig"
    assert text.startswith("Summa")


def test_missing_required_column_raises(tmp_path) -> None:
    path = tmp_path / "bad.csv"
    path.write_text(
        "Reatüüp;Kuupäev;Saaja/Maksja;Selgitus;Summa;Valuuta\n"
        "20;1.11.2026;Pood;Ost;10,00;EUR\n",
        encoding="utf-8",
    )

    with pytest.raises(ParseError, match="puuduvad veerud"):
        parse_statement(path)


def test_unknown_row_type_is_warned_not_silent(tmp_path) -> None:
    path = tmp_path / "unknown.csv"
    path.write_text(
        "Kliendi konto;Reatüüp;Kuupäev;Saaja/Maksja;Selgitus;Summa;Valuuta;Deebet/Kreedit\n"
        "EE1;10;1.11.2026;;Algsaldo;100,00;EUR;K\n"
        "EE1;20;2.11.2026;Pood;Ost;10,00;EUR;D\n"
        "EE1;99;3.11.2026;;Imelik rida;1,00;EUR;D\n"
        "EE1;86;30.11.2026;;lõppsaldo;90,00;EUR;K\n",
        encoding="utf-8",
    )

    statement = parse_statement(path)

    assert len(statement.transactions) == 1
    assert statement.skipped_rows == 1
    assert any("tundmatu reatüüp" in w for w in statement.warnings)


def test_unreadable_amount_is_skipped_but_counted(tmp_path) -> None:
    path = tmp_path / "broken_amount.csv"
    path.write_text(
        "Kliendi konto;Reatüüp;Kuupäev;Saaja/Maksja;Selgitus;Summa;Valuuta;Deebet/Kreedit\n"
        "EE1;20;2.11.2026;Pood;Ost;ei ole number;EUR;D\n",
        encoding="utf-8",
    )

    statement = parse_statement(path)

    assert statement.transactions == []
    assert statement.skipped_rows == 1
