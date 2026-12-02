"""Pangaväljavõtte CSV parser.

Kolm asja, mille peale see fail on ehitatud:
1. Summa on eesti vormingus (koma decimal, tühik tuhandeliste sees).
2. Kuupäev on **päev enne kuud** ja failis võib olla kaks eri vormingut.
3. Reatüübid 10/82/86 ei ole tehingud — need on saldo ja käibe kontroll.

Pank valitakse päise järgi automaatselt (`bank_profiles`). Veerud
kaardistatakse nime järgi, mitte positsiooni järgi.
"""

from __future__ import annotations

import csv
import hashlib
import io
import re
from datetime import date, datetime
from decimal import Decimal, InvalidOperation
from pathlib import Path

from .bank_profiles import detect_profile, missing_fields
from .model import Direction, RowType, Statement, Transaction
from .text import clean_counterparty, fold


class ParseError(Exception):
    """Faili ei saa usaldusväärselt lugeda."""


_ENCODINGS = ("utf-8", "cp1257", "latin-1")
_DELIMITERS = (";", "\t", ",")

# Päev enne kuud on esimene — USA vormingut siin failis ei ole.
_DATE_FORMATS = (
    "%d/%m/%Y",
    "%d.%m.%Y",
    "%d-%m-%Y",
    "%Y-%m-%d",
    "%d/%m/%y",
    "%d.%m.%y",
    "%Y%m%d",
)

_SPACE_RE = re.compile(r"[\s\u00a0\u202f\u2009]")
_THOUSANDS_RE = re.compile(r"^\d{1,3}(?:\.\d{3})+$")


def decode(raw: bytes) -> tuple[str, str]:
    """Tuvasta kodeering: UTF-8 (BOM-iga või ilma), siis cp1257, lõpuks latin-1."""
    if raw.startswith(b"\xef\xbb\xbf"):
        return raw.decode("utf-8-sig"), "utf-8-sig"

    for encoding in _ENCODINGS:
        try:
            text = raw.decode(encoding)
        except UnicodeDecodeError:
            continue
        return text.lstrip("\ufeff"), encoding
    raise ParseError("Faili kodeeringut ei õnnestunud tuvastada")


def detect_delimiter(first_line: str) -> str:
    counts = {d: first_line.count(d) for d in _DELIMITERS}
    delimiter = max(counts, key=lambda d: counts[d])
    return delimiter if counts[delimiter] else ";"


def parse_amount(raw: str | None) -> Decimal | None:
    """`1 655,11` → Decimal("1655.11"). Tühi väärtus → None.

    Ainult punktid ja täpselt kolm numbrit viimases rühmas (`1.234`) loetakse
    tuhandelisteks — eesti panga väljavõttes on koma decimal.
    """
    if raw is None:
        return None
    value = _SPACE_RE.sub("", str(raw)).replace("€", "").replace("EUR", "")
    if not value or value in {"-", "."}:
        return None

    negative = False
    if value.startswith("(") and value.endswith(")"):
        negative = True
        value = value[1:-1]
    if value.startswith("-"):
        negative = True
        value = value[1:]
    elif value.startswith("+"):
        value = value[1:]

    if "," in value and "." in value:
        # viimane eraldaja on decimal
        if value.rfind(",") > value.rfind("."):
            value = value.replace(".", "").replace(",", ".")
        else:
            value = value.replace(",", "")
    elif "," in value:
        value = value.replace(",", ".")
    elif _THOUSANDS_RE.match(value):
        value = value.replace(".", "")

    try:
        number = Decimal(value)
    except InvalidOperation as exc:
        raise ParseError(f"Summat ei saa lugeda: {raw!r}") from exc
    return -number if negative else number


def parse_date(raw: str | None) -> date | None:
    if raw is None:
        return None
    value = str(raw).strip()
    if not value:
        return None
    for fmt in _DATE_FORMATS:
        try:
            return datetime.strptime(value, fmt).date()
        except ValueError:
            continue
    raise ParseError(f"Kuupäeva ei saa lugeda: {raw!r}")


def parse_direction(raw: str | None) -> Direction | None:
    value = fold(str(raw or ""))
    if value in {"d", "deebet", "debit", "dr"}:
        return Direction.DEBIT
    if value in {"k", "kreedit", "credit", "cr"}:
        return Direction.CREDIT
    return None


def _amount_and_direction(record: dict[str, str]) -> tuple[Decimal | None, Direction | None]:
    """Tagasta summa ja suund kas ühisest või eraldi deebet/kreedit veerust."""
    amount_raw = record.get("amount", "").strip()
    if amount_raw:
        amount = parse_amount(amount_raw)
        if amount is None:
            return None, None
        direction = parse_direction(record.get("direction"))
        if direction is None:
            direction = Direction.DEBIT if amount < 0 else Direction.CREDIT
        return abs(amount), direction

    debit_raw = record.get("debit", "").strip()
    credit_raw = record.get("credit", "").strip()
    if debit_raw or credit_raw:
        debit = parse_amount(debit_raw) if debit_raw else None
        credit = parse_amount(credit_raw) if credit_raw else None
        if debit:
            return abs(debit), Direction.DEBIT
        if credit:
            return abs(credit), Direction.CREDIT
    return None, None


def parse_statement(path: str | Path) -> Statement:
    path = Path(path)
    return parse_statement_bytes(path.read_bytes(), path.name)


def parse_statement_bytes(raw: bytes, source: str = "") -> Statement:
    text, encoding = decode(raw)

    lines = text.splitlines()
    first = next((line for line in lines if line.strip()), "")
    if not first:
        raise ParseError(f"{source}: fail on tühi")

    statement = Statement(
        source=source,
        encoding=encoding,
        delimiter=detect_delimiter(first),
        sha256=hashlib.sha256(raw).hexdigest(),
    )

    reader = csv.reader(io.StringIO(text), delimiter=statement.delimiter)
    rows = [row for row in reader if any(cell.strip() for cell in row)]

    header_index = 0
    for index, candidate in enumerate(rows[:10]):
        candidate_match = detect_profile(candidate)
        if not missing_fields(candidate_match) and len(candidate_match.mapping) >= 2:
            header_index = index
            break
    if header_index:
        statement.warnings.append(f"Vahele jäetud {header_index} päisrida")

    header, data = rows[header_index], rows[header_index + 1 :]
    match = detect_profile(header)
    mapping = match.mapping
    statement.bank = match.profile.name
    statement.profile = match.profile.id
    statement.warnings.extend(f"Tundmatu veerg: {name}" for name in match.unknown)

    missing = missing_fields(match)
    if missing:
        raise ParseError(
            f"{source}: puuduvad veerud: {', '.join(missing)}. "
            f"Leitud veerud: {', '.join(cell.strip() for cell in header if cell.strip())}"
        )

    for row_no, row in enumerate(data, start=2):
        record = {
            key: (row[index].strip() if index < len(row) else "")
            for key, index in mapping.items()
        }

        if not statement.account and record.get("account"):
            statement.account = record["account"]

        if match.profile.row_types:
            try:
                amount = parse_amount(record.get("amount"))
            except ParseError as exc:
                statement.warnings.append(f"Rida {row_no}: {exc} — rida jäetud vahele")
                statement.skipped_rows += 1
                continue

            if amount is None:
                statement.warnings.append(
                    f"Rida {row_no}: summa puudub — rida jäetud vahele"
                )
                statement.skipped_rows += 1
                continue

            row_type = record.get("row_type", "").strip()

            if row_type == RowType.OPENING:
                statement.opening_balance = amount
                continue

            if row_type == RowType.CLOSING:
                statement.closing_balance = amount
                continue

            if row_type == RowType.TURNOVER:
                direction = parse_direction(record.get("direction"))
                if direction is Direction.DEBIT:
                    statement.turnover_debit = amount
                elif direction is Direction.CREDIT:
                    statement.turnover_credit = amount
                else:
                    statement.warnings.append(
                        f"Rida {row_no}: käiberealt puudub deebet/kreedit — jäetud vahele"
                    )
                    statement.skipped_rows += 1
                continue

            if row_type != RowType.TRANSACTION:
                statement.warnings.append(
                    f"Rida {row_no}: tundmatu reatüüp {row_type!r} — rida jäetud vahele"
                )
                statement.skipped_rows += 1
                continue

            direction = parse_direction(record.get("direction"))
            if direction is None:
                statement.warnings.append(
                    f"Rida {row_no}: deebet/kreedit puudub — rida jäetud vahele"
                )
                statement.skipped_rows += 1
                continue
            amount = abs(amount)
        else:
            try:
                amount, direction = _amount_and_direction(record)
            except ParseError as exc:
                statement.warnings.append(f"Rida {row_no}: {exc} — rida jäetud vahele")
                statement.skipped_rows += 1
                continue

            if amount is None:
                statement.warnings.append(
                    f"Rida {row_no}: summa puudub — rida jäetud vahele"
                )
                statement.skipped_rows += 1
                continue

            if direction is None:
                statement.warnings.append(
                    f"Rida {row_no}: deebet/kreedit puudub — rida jäetud vahele"
                )
                statement.skipped_rows += 1
                continue

        try:
            tx_date = parse_date(record.get("date"))
        except ParseError as exc:
            statement.warnings.append(f"Rida {row_no}: {exc} — rida jäetud vahele")
            statement.skipped_rows += 1
            continue

        if tx_date is None:
            statement.warnings.append(f"Rida {row_no}: kuupäev puudub — rida jäetud vahele")
            statement.skipped_rows += 1
            continue

        statement.transactions.append(
            Transaction(
                row_no=row_no,
                account=record.get("account", ""),
                date=tx_date,
                counterparty=clean_counterparty(record.get("counterparty", "")),
                description=" ".join(record.get("description", "").split()),
                amount=amount,
                currency=record.get("currency", "") or "EUR",
                direction=direction,
                archive_id=record.get("archive_id", ""),
                tx_type=record.get("tx_type", ""),
                reference=record.get("reference", ""),
                document=record.get("document", ""),
            )
        )

    if not statement.transactions:
        statement.warnings.append("Ühtegi tehingut ei leitud")

    return statement
