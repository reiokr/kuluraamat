"""Kuu kokkuvõte: tulud, kulud, liikumised ja kontroll.

Siin on ainus koht, kus otsustatakse, mida "kulu" all näidatakse.
Ülekanne ja säästmine on eraldi plokk — nad liigutavad raha, aga ei ole
ei tulu ega kulu.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from decimal import Decimal

from .model import Check, Direction, Kind, Statement, Transaction
from .rules import CATEGORY_BY_NAME

_SEP = "═" * 62
_THIN = "─" * 60


@dataclass(slots=True)
class Line:
    name: str
    kind: Kind
    debit: Decimal = Decimal("0")
    credit: Decimal = Decimal("0")
    count: int = 0

    @property
    def net(self) -> Decimal:
        return self.credit - self.debit

    @property
    def expense_total(self) -> Decimal:
        """Kulu netosumma: tagastus vähendab kulu."""
        return self.debit - self.credit

    @property
    def income_total(self) -> Decimal:
        return self.credit - self.debit


@dataclass(slots=True)
class Summary:
    income: list[Line] = field(default_factory=list)
    expense: list[Line] = field(default_factory=list)
    transfers: list[Line] = field(default_factory=list)
    savings: list[Line] = field(default_factory=list)
    unreviewed: list[Transaction] = field(default_factory=list)

    @property
    def income_total(self) -> Decimal:
        return sum((l.income_total for l in self.income), Decimal("0"))

    @property
    def expense_total(self) -> Decimal:
        return sum((l.expense_total for l in self.expense), Decimal("0"))

    @property
    def transfer_net(self) -> Decimal:
        return sum((l.net for l in self.transfers), Decimal("0"))

    @property
    def savings_net(self) -> Decimal:
        return sum((l.net for l in self.savings), Decimal("0"))

    @property
    def movement_net(self) -> Decimal:
        return self.transfer_net + self.savings_net

    @property
    def net(self) -> Decimal:
        return self.income_total - self.expense_total + self.movement_net

    @property
    def counts(self) -> dict[str, int]:
        return {
            "tulu": sum(l.count for l in self.income),
            "kulu": sum(l.count for l in self.expense),
            "ülekanne": sum(l.count for l in self.transfers),
            "säästmine": sum(l.count for l in self.savings),
        }


def summarise(statement: Statement) -> Summary:
    items = [
        (tx.category, tx.direction, tx.amount, 1) for tx in statement.transactions
    ]
    summary = build_summary(items)
    summary.unreviewed = [tx for tx in statement.transactions if tx.needs_review]
    return summary


UNCATEGORISED = "Kategoriseerimata"


def build_summary(items, categories=None) -> Summary:
    """Koonda (kategooria, suund, summa, ridade arv) kirjetest kuu kokkuvõte.

    `kategooria=None` tähendab kategoriseerimata rida: see läheb oma reale
    "Kategoriseerimata", et kuu summad ei jätaks raha vaikselt välja.
    Tundmatu kategorianimi koheldakse samamoodi — nii ei kao raha ka siis,
    kui kategooria on ümber nimetatud või kustutatud.

    Sama funktsioon teenindab nii CSV-parserit kui SQLite'i — nii ei saa
    kaks vaadet kunagi eri numbreid näidata.
    """
    registry = categories if categories is not None else CATEGORY_BY_NAME
    buckets: dict[str, Line] = {}

    for name, direction, amount, count in items:
        category = registry.get(name) if name is not None else None

        if category is not None:
            line = buckets.get(category.name)
            if line is None:
                line = Line(name=category.name, kind=category.kind)
                buckets[category.name] = line
        else:
            key = f"__uncat_{direction.value}"
            line = buckets.get(key)
            if line is None:
                kind = Kind.EXPENSE if direction is Direction.DEBIT else Kind.INCOME
                line = Line(name=UNCATEGORISED, kind=kind)
                buckets[key] = line

        if direction is Direction.DEBIT:
            line.debit += amount
        else:
            line.credit += amount
        line.count += count

    summary = Summary()
    for line in buckets.values():
        target = {
            Kind.INCOME: summary.income,
            Kind.EXPENSE: summary.expense,
            Kind.TRANSFER: summary.transfers,
            Kind.SAVINGS: summary.savings,
        }[line.kind]
        target.append(line)

    for group in (
        summary.income,
        summary.expense,
        summary.transfers,
        summary.savings,
    ):
        group.sort(key=lambda l: (-abs(l.net), l.name))

    return summary


# --- vormindus -------------------------------------------------------------


def money(value: Decimal | None, *, signed: bool = False) -> str:
    if value is None:
        return "—"
    quantized = value.quantize(Decimal("0.01"))
    text = f"{quantized:,.2f}".replace(",", " ").replace(".", ",")
    if signed and quantized > 0:
        text = "+" + text
    return text


def _row(name: str, amount: str, count: int = 0) -> str:
    if count:
        return f"  {name:<34}{amount:>14}{count:>5}"
    return f"  {name:<34}{amount:>14}"


def _direction_rows(line: Line) -> list[str]:
    rows: list[str] = []
    if line.credit:
        rows.append(f"  {line.name:<34}{'sisse':>8}{money(line.credit):>19}")
    if line.debit:
        rows.append(f"  {line.name:<34}{'välja':>8}{money(line.debit):>19}")
    return rows


def render(statement: Statement, summary: Summary) -> str:
    out: list[str] = []
    start, end = statement.period

    out.append(_SEP)
    out.append(
        f" {statement.source} · {statement.encoding} · eraldaja {statement.delimiter!r}"
    )
    if statement.account:
        period = f"{start:%d.%m.%Y} – {end:%d.%m.%Y}" if start and end else "periood teadmata"
        out.append(f" {statement.account} · {period}")
    out.append(_SEP)
    out.append("")

    out.append("TULUD")
    for line in summary.income:
        out.append(_row(line.name, money(line.income_total), line.count))
    out.append(f"  {_THIN}")
    out.append(_row("TULUD KOKKU", money(summary.income_total), sum(l.count for l in summary.income)))
    out.append("")

    out.append("KULUD")
    for line in summary.expense:
        out.append(_row(line.name, money(line.expense_total), line.count))
    out.append(f"  {_THIN}")
    out.append(_row("KULUD KOKKU", money(summary.expense_total), sum(l.count for l in summary.expense)))
    out.append("")

    out.append("ÜLEKANDED JA SÄÄSTMINE")
    for line in summary.transfers:
        out.extend(_direction_rows(line))
    for line in summary.savings:
        out.extend(_direction_rows(line))
    out.append(f"  {_THIN}")
    out.append(_row("LIIKUMISED KOKKU", money(summary.movement_net, signed=True)))
    out.append("")

    out.append("KONTROLL")
    checks = statement.checks()
    for check in checks:
        mark = "✓" if check.ok else "✗"
        expected = money(check.expected)
        actual = money(check.actual)
        if check.ok:
            out.append(f"  {mark} {check.label:<24}{actual:>10}  = faili {expected}")
        else:
            out.append(f"  {mark} {check.label:<24}{actual:>10}  ≠ faili {expected}  ← VIGA")

    if summary.unreviewed:
        out.append(
            f"  ✗ {len(summary.unreviewed)} tehingut vajab käsitsi kategoriseerimist:"
        )
        for tx in summary.unreviewed[:10]:
            out.append(
                f"      rida {tx.row_no}: {tx.date:%d.%m.%Y}  {money(tx.amount):>10}  {tx.counterparty[:34]}"
            )
        if len(summary.unreviewed) > 10:
            out.append(f"      … ja veel {len(summary.unreviewed) - 10}")
    else:
        out.append(f"  ✓ Kõik {len(statement.transactions)} tehingut kategoriseeritud")

    if statement.skipped_rows:
        out.append(f"  ✗ {statement.skipped_rows} rida jäi lugemata")

    out.append(_SEP)
    if statement.opening_balance is not None and statement.closing_balance is not None:
        out.append(
            f" SALDO  {money(statement.opening_balance)} → {money(statement.closing_balance)}"
            f"   ({money(summary.net, signed=True)})"
        )
    if statement.warnings:
        out.append("")
        out.append("HOIATUSED")
        for warning in statement.warnings:
            out.append(f"  · {warning}")
    out.append(_SEP)
    return "\n".join(out)


def to_dict(statement: Statement, summary: Summary) -> dict:
    checks: list[Check] = statement.checks()
    start, end = statement.period

    def line_dict(line: Line) -> dict:
        return {
            "name": line.name,
            "kind": line.kind.value,
            "debit": str(line.debit),
            "credit": str(line.credit),
            "net": str(line.net),
            "count": line.count,
        }

    return {
        "source": statement.source,
        "sha256": statement.sha256,
        "encoding": statement.encoding,
        "account": statement.account,
        "bank": statement.bank,
        "profile": statement.profile,
        "period": {
            "from": start.isoformat() if start else None,
            "to": end.isoformat() if end else None,
        },
        "balances": {
            "opening": str(statement.opening_balance) if statement.opening_balance is not None else None,
            "closing": str(statement.closing_balance) if statement.closing_balance is not None else None,
        },
        "summary": {
            "income_total": str(summary.income_total),
            "expense_total": str(summary.expense_total),
            "transfer_net": str(summary.transfer_net),
            "savings_net": str(summary.savings_net),
            "net": str(summary.net),
            "income": [line_dict(l) for l in summary.income],
            "expense": [line_dict(l) for l in summary.expense],
            "transfers": [line_dict(l) for l in summary.transfers],
            "savings": [line_dict(l) for l in summary.savings],
        },
        "checks": [
            {
                "label": c.label,
                "expected": str(c.expected),
                "actual": str(c.actual),
                "ok": c.ok,
            }
            for c in checks
        ],
        "unreviewed": [
            {
                "row_no": tx.row_no,
                "date": tx.date.isoformat(),
                "amount": str(tx.amount),
                "direction": tx.direction.value,
                "counterparty": tx.counterparty,
                "description": tx.description,
            }
            for tx in summary.unreviewed
        ],
        "transaction_count": len(statement.transactions),
        "skipped_rows": statement.skipped_rows,
        "warnings": statement.warnings,
        "reconciled": statement.reconciled,
    }
