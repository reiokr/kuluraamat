"""Tervise- ja korteriühistu vaikimisi reeglid."""

from kuluraamat import db
from kuluraamat.classify import classify_statement
from kuluraamat.parse import parse_statement_bytes
from kuluraamat.text import fold

RAW = (
    "Kuupäev;Saaja/Maksja;Selgitus;Summa;Deebet/Kreedit\n"
    "01.11.2026;EEDENI KESKUSE APTEEK;apteek;10,21;D\n"
    "02.11.2026;Annelinna Sudameapteek;apteek;20,39;D\n"
    "03.11.2026;TARTU VTHK SA;visiit;4,50;D\n"
    "04.11.2026;Meliva Ulikool;visiit;5,00;D\n"
    "05.11.2026;TARTU LINN, SÕPRUSE PST 3 KÜ;november;321,98;D\n"
)


def test_health_and_korteriuhistu_rules() -> None:
    statement = parse_statement_bytes(RAW.encode("utf-8"), "rules.csv")
    classify_statement(statement, family_names=["kruusement"])

    by_name = {tx.counterparty: tx for tx in statement.transactions}

    assert by_name["EEDENI KESKUSE APTEEK"].category == "Ravimid ja ravikulud"
    assert by_name["Annelinna Sudameapteek"].category == "Ravimid ja ravikulud"
    assert by_name["TARTU VTHK SA"].category == "Ravimid ja ravikulud"
    assert by_name["Meliva Ulikool"].category == "Ravimid ja ravikulud"
    assert by_name["TARTU LINN, SÕPRUSE PST 3 KÜ"].category == "Korteriühistu"


def test_health_category_is_direct_by_default() -> None:
    assert db.default_share_mode("Ravimid ja ravikulud", "expense") == "direct"


def test_ku_rule_matches_only_whole_token() -> None:
    from kuluraamat.rules import Rule, rule_matches

    rule = Rule(pattern="ku", category="Korteriühistu", field="counterparty")
    assert rule_matches(rule, "TARTU LINN, SÕPRUSE PST 3 KÜ", "")
    assert not rule_matches(rule, "KAUPLUS", "")
    assert not rule_matches(rule, "KUU", "")
    assert fold("KÜ") == "ku"
