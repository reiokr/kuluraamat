"""Pangaprofiilid: veerukaardid ja automaatne tuvastus.

Iga pank annab väljavõtte eri veergudega. Profiil kirjeldab, kuidas faili
päis meie ühisteks väljadeks tõlkida, kas failis on reatüübid (10/20/82/86)
ja kas summa on märgiga või tuleb suund eraldi veerust.

Parser ei eelda fikseeritud veerupositsioone: päis loetakse failist ja
veerud kaardistatakse nime järgi. Profiil valitakse automaatselt selle
järgi, milline veerukaart faili päisega kõige paremini sobib.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Mapping

from .text import fold


def _alias_map(pairs: Mapping[str, str]) -> dict[str, str]:
    return {fold(source): target for source, target in pairs.items()}


# Kõigile pankadele ühised veerunimed (eesti ja inglise keeles).
COMMON_ALIASES: dict[str, str] = _alias_map(
    {
        "Kliendi konto": "account",
        "Konto": "account",
        "Account": "account",
        "Client account": "account",
        "Reatüüp": "row_type",
        "Row type": "row_type",
        "Kuupäev": "date",
        "Date": "date",
        "Saaja/Maksja": "counterparty",
        "Saaja/maksja nimi": "counterparty",
        "Payee": "counterparty",
        "Counterparty": "counterparty",
        "Saaja/maksja konto": "counterparty_account",
        "Selgitus": "description",
        "Description": "description",
        "Summa": "amount",
        "Amount": "amount",
        "Valuuta": "currency",
        "Currency": "currency",
        "Deebet/Kreedit": "direction",
        "Deebet/kreedit": "direction",
        "Deebet/kreedit (D/C)": "direction",
        "Deebet/Kreedit (D/C)": "direction",
        "Debit/Credit": "direction",
        "Debit/Credit (D/C)": "direction",
        "Debit credit": "direction",
        "Deebet": "debit",
        "Kreedit": "credit",
        "Debit": "debit",
        "Credit": "credit",
        "Deebet summa": "debit",
        "Kreedit summa": "credit",
        "Arhiveerimistunnus": "archive_id",
        "Archival ID": "archive_id",
        "Archive ID": "archive_id",
        "Tehingu tüüp": "tx_type",
        "Transaction type": "tx_type",
        "Viitenumber": "reference",
        "Reference": "reference",
        "Reference number": "reference",
        "Dokumendi number": "document",
        "Document number": "document",
        "Tühi (ei kasutata)": "_ignored",
        "Tühi": "_ignored",
        "Empty": "_ignored",
        "Saaja/maksja panga kood": "counterparty_bank",
        "Beneficiary’s/remitter’s bank code": "counterparty_bank",
    }
)


@dataclass(frozen=True, slots=True)
class BankProfile:
    """Ühe panga väljavõtte skeem."""

    id: str
    name: str
    aliases: Mapping[str, str]
    required: tuple[str, ...]
    row_types: bool = False
    priority: int = 0
    distinctive: tuple[str, ...] = ()

    def map_header(self, header: list[str]) -> tuple[dict[str, int], list[str]]:
        mapping: dict[str, int] = {}
        unknown: list[str] = []
        for index, cell in enumerate(header):
            key = fold(cell)
            canonical = self.aliases.get(key)
            if canonical is None:
                if key:
                    unknown.append(cell.strip())
                continue
            if canonical == "_ignored":
                continue
            mapping.setdefault(canonical, index)
        return mapping, unknown


SWEDBANK = BankProfile(
    id="swedbank",
    name="Swedbank",
    aliases=COMMON_ALIASES,
    required=("row_type", "date", "amount", "direction"),
    row_types=True,
    priority=30,
    distinctive=("row_type",),
)

LHV_ALIASES = {
    **COMMON_ALIASES,
    **_alias_map(
        {
            "Beneficiary’s/remitter’s account": "counterparty_account",
            "Beneficiary’s/remitter’s name": "counterparty",
        }
    ),
}

LHV = BankProfile(
    id="lhv",
    name="LHV",
    aliases=LHV_ALIASES,
    required=("date", "amount"),
    priority=20,
    distinctive=("reference", "archive_id"),
)

SEB_ALIASES = {
    **COMMON_ALIASES,
    **_alias_map(
        {
            "Saaja/maksja panga kood": "counterparty_bank",
            "Beneficiary’s/remitter’s account": "counterparty_account",
            "Beneficiary’s/remitter’s name": "counterparty",
        }
    ),
}

SEB = BankProfile(
    id="seb",
    name="SEB",
    aliases=SEB_ALIASES,
    required=("date", "amount"),
    priority=20,
    distinctive=("counterparty_bank",),
)

GENERIC = BankProfile(
    id="generic",
    name="Üldine",
    aliases=COMMON_ALIASES,
    required=("date",),
    priority=0,
)

PROFILES: tuple[BankProfile, ...] = (SWEDBANK, LHV, SEB, GENERIC)


@dataclass(frozen=True, slots=True)
class ProfileMatch:
    profile: BankProfile
    mapping: dict[str, int]
    unknown: list[str]


def _required_ok(profile: BankProfile, mapping: Mapping[str, int]) -> bool:
    if profile.id == GENERIC.id:
        return "date" in mapping and any(
            field in mapping for field in ("amount", "debit", "credit")
        )
    if profile.id == LHV.id:
        return (
            all(field in mapping for field in profile.required)
            and ("reference" in mapping or "archive_id" in mapping)
        )
    if profile.id == SEB.id:
        return all(field in mapping for field in profile.required) and (
            "counterparty_bank" in mapping
        )
    return all(field in mapping for field in profile.required)


def _score(
    profile: BankProfile, mapping: Mapping[str, int]
) -> tuple[int, int, int, int]:
    distinctive = sum(1 for field in profile.distinctive if field in mapping)
    # Reatüübi veerg on struktuurne tunnus: kui see on olemas, eelista
    # profiili, mis oskab neid ridu tõlgendada (Swedbank).
    row_type_bonus = 100 if profile.row_types and "row_type" in mapping else 0
    return (
        1 if _required_ok(profile, mapping) else 0,
        row_type_bonus + distinctive,
        len(mapping),
        profile.priority,
    )


def detect_profile(header: list[str]) -> ProfileMatch:
    """Vali päise järgi parim profiil.

    Kui ükski profiil ei ole täielik, tagastatakse üldine profiil — parser
    annab siis arusaadava vea puuduvate veergude kohta.
    """
    # Reatüübi veerg on selge struktuurne tunnus — ainult Swedbanki profiil
    # oskab neid ridu tõlgendada. Kontrollime seda enne üldist punktiarvet,
    # et puuduv veerg annaks ikka Swedbanki vea, mitte ei läheks üldiseks.
    for profile in PROFILES:
        if not profile.row_types:
            continue
        mapping, unknown = profile.map_header(header)
        if "row_type" in mapping:
            return ProfileMatch(profile=profile, mapping=mapping, unknown=unknown)

    candidates: list[tuple[tuple[int, int, int, int], ProfileMatch]] = []
    for profile in PROFILES:
        mapping, unknown = profile.map_header(header)
        candidates.append(
            (
                _score(profile, mapping),
                ProfileMatch(profile=profile, mapping=mapping, unknown=unknown),
            )
        )

    candidates.sort(key=lambda item: item[0], reverse=True)
    best_score, best = candidates[0]
    if best_score[0]:
        return best

    for profile in PROFILES:
        if profile.id == GENERIC.id:
            mapping, unknown = profile.map_header(header)
            return ProfileMatch(profile=profile, mapping=mapping, unknown=unknown)
    return best


def missing_fields(match: ProfileMatch) -> list[str]:
    """Puuduvad kohustuslikud väljad valitud profiili jaoks."""
    if match.profile.id == GENERIC.id:
        if "date" not in match.mapping:
            return ["date"]
        if not any(field in match.mapping for field in ("amount", "debit", "credit")):
            return ["amount"]
        return []
    return [field for field in match.profile.required if field not in match.mapping]
