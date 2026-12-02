"""Andmemudel: tehing, kategooria, väljavõte ja kontrollid.

Mudel on tahtlikult raamistikuvaba — sama kuju kasutab hiljem SQLite kiht
ja veebi-API, ilma et loogikat peaks ümber kirjutama.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from datetime import date
from decimal import Decimal

from enum import StrEnum


class Direction(StrEnum):
    """Raha liikumise suund pangaväljavõttel."""

    DEBIT = "D"  # raha välja
    CREDIT = "K"  # raha sisse


class Kind(StrEnum):
    """Millega on tegu raamatupidamise mõttes.

    Ülekanne ja säästmine liigutavad raha, aga ei ole tulu ega kulu.
    """

    INCOME = "income"
    EXPENSE = "expense"
    TRANSFER = "transfer"
    SAVINGS = "savings"


class RowType(StrEnum):
    """Pangaväljavõtte reatüüp."""

    OPENING = "10"  # algsaldo
    TRANSACTION = "20"  # päris tehing
    TURNOVER = "82"  # käive (kontrollread)
    CLOSING = "86"  # lõppsaldo


@dataclass(frozen=True, slots=True)
class Category:
    name: str
    kind: Kind
    color: str = "#8a8a8a"
    sort: int = 0
    share_mode: str = "shared"


@dataclass(slots=True)
class Transaction:
    row_no: int
    account: str
    date: date
    counterparty: str
    description: str
    amount: Decimal  # alati positiivne, suund on `direction`
    currency: str
    direction: Direction
    archive_id: str = ""
    tx_type: str = ""
    reference: str = ""
    document: str = ""

    category: str | None = None
    matched_rule: str | None = None
    needs_review: bool = False
    notes: list[str] = field(default_factory=list)

    @property
    def signed_amount(self) -> Decimal:
        if self.direction is Direction.CREDIT:
            return self.amount
        return -self.amount


@dataclass(frozen=True, slots=True)
class Check:
    """Üks kontrollarvutus: mida fail väidab vs mida me lugesime."""

    label: str
    expected: Decimal | None
    actual: Decimal | None
    ok: bool


@dataclass(slots=True)
class Statement:
    source: str = ""
    encoding: str = ""
    delimiter: str = ";"
    sha256: str = ""
    account: str = ""
    bank: str = ""
    profile: str = ""

    opening_balance: Decimal | None = None
    closing_balance: Decimal | None = None
    turnover_debit: Decimal | None = None
    turnover_credit: Decimal | None = None

    transactions: list[Transaction] = field(default_factory=list)
    warnings: list[str] = field(default_factory=list)
    skipped_rows: int = 0

    @property
    def total_debit(self) -> Decimal:
        return sum(
            (t.amount for t in self.transactions if t.direction is Direction.DEBIT),
            Decimal("0"),
        )

    @property
    def total_credit(self) -> Decimal:
        return sum(
            (t.amount for t in self.transactions if t.direction is Direction.CREDIT),
            Decimal("0"),
        )

    @property
    def period(self) -> tuple[date | None, date | None]:
        if not self.transactions:
            return None, None
        dates = [t.date for t in self.transactions]
        return min(dates), max(dates)

    @property
    def net_change(self) -> Decimal:
        return self.total_credit - self.total_debit

    def checks(self) -> list[Check]:
        """Kontrollid, mis peavad iga impordi järel rohelised olema."""
        out: list[Check] = []

        if self.turnover_debit is not None:
            out.append(
                Check(
                    "Deebet (faili käive)",
                    self.turnover_debit,
                    self.total_debit,
                    _same(self.turnover_debit, self.total_debit),
                )
            )

        if self.turnover_credit is not None:
            out.append(
                Check(
                    "Kreedit (faili käive)",
                    self.turnover_credit,
                    self.total_credit,
                    _same(self.turnover_credit, self.total_credit),
                )
            )

        if self.opening_balance is not None and self.closing_balance is not None:
            calculated = self.opening_balance - self.total_debit + self.total_credit
            out.append(
                Check(
                    "Lõppsaldo",
                    self.closing_balance,
                    calculated,
                    _same(self.closing_balance, calculated),
                )
            )

        return out

    @property
    def reconciled(self) -> bool:
        checks = self.checks()
        return bool(checks) and all(c.ok for c in checks)


def _same(a: Decimal, b: Decimal) -> bool:
    return abs(a - b) <= Decimal("0.005")
