"""SQLite kiht: import, dedupe, kuu koondid.

Raha hoitakse sentides (täisarv), et SUM() ei koguks ujukoma vigu.
Väljapoole antakse alati Decimal/string.
"""

from __future__ import annotations

import hashlib
import json
import sqlite3
import uuid
from calendar import monthrange
from dataclasses import dataclass
from datetime import date, datetime, timezone
from decimal import Decimal
from pathlib import Path

from .classify import classify_statement
from .model import Category, Check, Direction, Kind, Statement, Transaction
from .parse import parse_statement, parse_statement_bytes
from .report import Summary, build_summary
from .rules import (
    CATEGORIES,
    SEED_RULES_VERSION,
    Rule,
    default_rules,
    normalize_pattern,
    rule_matches,
)
from .text import tokens

SCHEMA_VERSION = 1

DEFAULT_DATA_DIR = Path("~/.local/share/kuluraamat")
DEFAULT_DB = DEFAULT_DATA_DIR / "kuluraamat.sqlite3"

_MONTHS_ET = (
    "jaanuar",
    "veebruar",
    "märts",
    "aprill",
    "mai",
    "juuni",
    "juuli",
    "august",
    "september",
    "oktoober",
    "november",
    "detsember",
)

_SCHEMA = """
CREATE TABLE IF NOT EXISTS accounts (
    id      INTEGER PRIMARY KEY,
    iban    TEXT NOT NULL UNIQUE,
    name    TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS imports (
    id               INTEGER PRIMARY KEY,
    account_id       INTEGER NOT NULL REFERENCES accounts(id),
    filename         TEXT NOT NULL,
    sha256           TEXT NOT NULL,
    encoding         TEXT NOT NULL,
    delimiter        TEXT NOT NULL,
    bank             TEXT,
    period_start     TEXT,
    period_end       TEXT,
    opening_balance  TEXT,
    closing_balance  TEXT,
    turnover_debit   TEXT,
    turnover_credit  TEXT,
    transaction_count INTEGER NOT NULL DEFAULT 0,
    duplicate_count  INTEGER NOT NULL DEFAULT 0,
    reconciled       INTEGER NOT NULL DEFAULT 0,
    warnings         TEXT NOT NULL DEFAULT '[]',
    imported_at      TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_imports_sha ON imports(sha256);
CREATE INDEX IF NOT EXISTS idx_imports_period ON imports(period_start, period_end);

CREATE TABLE IF NOT EXISTS transactions (
    id           INTEGER PRIMARY KEY,
    import_id    INTEGER NOT NULL REFERENCES imports(id) ON DELETE CASCADE,
    account_id   INTEGER NOT NULL REFERENCES accounts(id),
    row_no       INTEGER NOT NULL,
    tx_date      TEXT NOT NULL,
    month        TEXT NOT NULL,
    counterparty TEXT NOT NULL DEFAULT '',
    description  TEXT NOT NULL DEFAULT '',
    amount_cents INTEGER NOT NULL,
    currency     TEXT NOT NULL DEFAULT 'EUR',
    direction    TEXT NOT NULL,
    archive_id   TEXT NOT NULL DEFAULT '',
    tx_type      TEXT NOT NULL DEFAULT '',
    reference    TEXT NOT NULL DEFAULT '',
    document     TEXT NOT NULL DEFAULT '',
    category     TEXT,
    matched_rule TEXT,
    needs_review INTEGER NOT NULL DEFAULT 0,
    source       TEXT NOT NULL DEFAULT 'rule',
    note         TEXT NOT NULL DEFAULT '',
    dedupe_key   TEXT NOT NULL,
    UNIQUE(account_id, dedupe_key)
);

CREATE INDEX IF NOT EXISTS idx_tx_month ON transactions(month);
CREATE INDEX IF NOT EXISTS idx_tx_category ON transactions(category);
CREATE INDEX IF NOT EXISTS idx_tx_import ON transactions(import_id);

CREATE TABLE IF NOT EXISTS rules (
    id         INTEGER PRIMARY KEY,
    pattern    TEXT NOT NULL,
    category   TEXT NOT NULL,
    field      TEXT NOT NULL DEFAULT 'both',
    priority   INTEGER NOT NULL DEFAULT -1,
    source     TEXT NOT NULL DEFAULT 'learned',
    created_at TEXT NOT NULL,
    UNIQUE(pattern, field, category)
);

CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS budgets (
    category     TEXT PRIMARY KEY,
    amount_cents INTEGER NOT NULL,
    updated_at   TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS categories (
    name       TEXT PRIMARY KEY,
    kind       TEXT NOT NULL,
    color      TEXT NOT NULL DEFAULT '#8a8a8a',
    sort       INTEGER NOT NULL DEFAULT 0,
    share_mode TEXT NOT NULL DEFAULT 'shared'
);

CREATE TABLE IF NOT EXISTS category_aliases (
    alias    TEXT PRIMARY KEY,
    category TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS attachments (
    id             INTEGER PRIMARY KEY,
    transaction_id INTEGER NOT NULL REFERENCES transactions(id) ON DELETE CASCADE,
    filename       TEXT NOT NULL,
    stored_name    TEXT NOT NULL,
    content_type   TEXT NOT NULL DEFAULT 'application/octet-stream',
    size           INTEGER NOT NULL DEFAULT 0,
    created_at     TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_attachments_tx ON attachments(transaction_id);
"""


@dataclass(slots=True)
class ImportResult:
    filename: str
    import_id: int | None
    new: int
    duplicate: int
    already_imported: bool
    reconciled: bool
    month: str | None
    message: str
    period_start: str | None = None
    period_end: str | None = None
    bank: str = ""
    profile: str = ""
    check_count: int = 0
    unreviewed: int = 0


def to_cents(value: Decimal) -> int:
    return int((value * 100).quantize(Decimal("1")))


def from_cents(cents: int) -> Decimal:
    return (Decimal(cents) / Decimal(100)).quantize(Decimal("0.01"))


def month_of(day: str) -> str:
    return day[:7]


def month_label(month: str) -> str:
    try:
        year, index = month.split("-")
        return f"{_MONTHS_ET[int(index) - 1].capitalize()} {year}"
    except (ValueError, IndexError):
        return month


def connect(path: str | Path | None = None) -> sqlite3.Connection:
    """Ühendus päringu kohta.

    `check_same_thread=False` on vajalik, sest FastAPI sünkroonne dependency ja
    asünkroonne endpoint võivad töötada eri lõimedes. Ühendus on ikkagi
    päringupõhine, seega kaks lõime ei puutu kunagi sama ühendust korraga.
    """
    target = Path(path).expanduser() if path else DEFAULT_DB.expanduser()
    target.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(target, isolation_level=None, check_same_thread=False)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA foreign_keys = ON")
    conn.execute("PRAGMA journal_mode = WAL")
    init_db(conn)
    return conn


def init_db(conn: sqlite3.Connection) -> None:
    conn.executescript(_SCHEMA)
    conn.execute(f"PRAGMA user_version = {SCHEMA_VERSION}")
    _migrate(conn)
    _seed_categories(conn)
    _sync_seed_rules(conn)


def _migrate(conn: sqlite3.Connection) -> None:
    """Lisa puuduvad veerud vanadele andmebaasidele."""
    category_columns = {row["name"] for row in conn.execute("PRAGMA table_info(categories)")}
    if "share_mode" not in category_columns:
        conn.execute(
            "ALTER TABLE categories ADD COLUMN share_mode TEXT NOT NULL DEFAULT 'shared'"
        )
        # Vanad read said vaikimisi 'shared' — sea tüübi ja nime järgi õiged.
        for row in conn.execute("SELECT name, kind FROM categories").fetchall():
            conn.execute(
                "UPDATE categories SET share_mode = ? WHERE name = ?",
                (default_share_mode(row["name"], row["kind"]), row["name"]),
            )

    import_columns = {
        row["name"] for row in conn.execute("PRAGMA table_info(imports)")
    }
    if "bank" not in import_columns:
        conn.execute("ALTER TABLE imports ADD COLUMN bank TEXT")

    transaction_columns = {
        row["name"] for row in conn.execute("PRAGMA table_info(transactions)")
    }
    if "share_mode" not in transaction_columns:
        conn.execute("ALTER TABLE transactions ADD COLUMN share_mode TEXT")
    if "covers_month" not in transaction_columns:
        conn.execute("ALTER TABLE transactions ADD COLUMN covers_month TEXT")
    if "receipt" not in transaction_columns:
        conn.execute("ALTER TABLE transactions ADD COLUMN receipt TEXT")

    # Ühekordne korrastus: varasem migratsioon pani kõigile 'shared'.
    marker = conn.execute(
        "SELECT value FROM meta WHERE key = 'share_defaults_v1'"
    ).fetchone()
    if marker is None:
        for category in conn.execute("SELECT name, kind FROM categories").fetchall():
            conn.execute(
                "UPDATE categories SET share_mode = ? WHERE name = ?",
                (
                    default_share_mode(category["name"], category["kind"]),
                    category["name"],
                ),
            )
        conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('share_defaults_v1', '1')"
        )

    # Vanematele andmebaasidele lisa tervisekategooria, kui seda veel ei ole.
    health_marker = conn.execute(
        "SELECT value FROM meta WHERE key = 'health_category_v1'"
    ).fetchone()
    if health_marker is None:
        count = conn.execute("SELECT COUNT(*) AS n FROM categories").fetchone()["n"]
        if count:
            exists = conn.execute(
                "SELECT 1 FROM categories WHERE name = 'Ravimid ja ravikulud' "
                "UNION SELECT 1 FROM category_aliases WHERE alias = 'Ravimid ja ravikulud' "
                "LIMIT 1"
            ).fetchone()
            if exists is None:
                category = next(
                    (item for item in CATEGORIES if item.name == "Ravimid ja ravikulud"),
                    None,
                )
                if category is not None:
                    sort = conn.execute(
                        "SELECT COALESCE(MAX(sort), 0) + 10 AS next FROM categories WHERE kind = ?",
                        (category.kind.value,),
                    ).fetchone()["next"]
                    conn.execute(
                        "INSERT INTO categories (name, kind, color, sort, share_mode) "
                        "VALUES (?, ?, ?, ?, ?)",
                        (
                            category.name,
                            category.kind.value,
                            category.color,
                            sort,
                            default_share_mode(category.name, category.kind.value),
                        ),
                    )
            conn.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('health_category_v1', '1')"
            )


_SHARE_DEFAULTS = {
    "Kodu & remont": "excluded",
    "Rõivad & jalatsid": "direct",
    "Pangatasu": "excluded",
    "Tarkvara": "excluded",
    "Ravimid ja ravikulud": "direct",
}


def default_share_mode(name: str, kind: str) -> str:
    if kind != Kind.EXPENSE.value:
        return "excluded"
    return _SHARE_DEFAULTS.get(name, "shared")


def _seed_categories(conn: sqlite3.Connection) -> None:
    """Seemenda kategooriad ainult tühja tabelisse.

    Kui tabelis on juba ridu, ei tohi seemneid uuesti lisada — muidu tuleks
    ümber nimetatud kategooria vana nimi tagasi.
    """
    count = conn.execute("SELECT COUNT(*) AS n FROM categories").fetchone()["n"]
    if count:
        return
    conn.executemany(
        "INSERT INTO categories (name, kind, color, sort, share_mode) VALUES (?, ?, ?, ?, ?)",
        [
            (
                category.name,
                category.kind.value,
                category.color,
                category.sort,
                default_share_mode(category.name, category.kind.value),
            )
            for category in CATEGORIES
        ],
    )


def category_map(conn: sqlite3.Connection) -> dict[str, Category]:
    return {
        row["name"]: Category(
            name=row["name"],
            kind=Kind(row["kind"]),
            color=row["color"],
            sort=row["sort"],
            share_mode=row["share_mode"],
        )
        for row in conn.execute("SELECT * FROM categories")
    }


def categories(conn: sqlite3.Connection) -> list[dict]:
    return [
        {
            "name": category.name,
            "kind": category.kind.value,
            "color": category.color,
            "sort": category.sort,
            "share_mode": category.share_mode,
        }
        for category in sorted(
            category_map(conn).values(), key=lambda c: (c.kind.value, c.sort)
        )
    ]


def _aliases(conn: sqlite3.Connection) -> dict[str, str]:
    return {
        row["alias"]: row["category"]
        for row in conn.execute("SELECT alias, category FROM category_aliases")
    }


_DEFAULT_COLORS = {
    Kind.EXPENSE: "#8a5a7a",
    Kind.INCOME: "#3aa76d",
    Kind.TRANSFER: "#8e7cc3",
    Kind.SAVINGS: "#9b8bb4",
}


def create_category(conn: sqlite3.Connection, name: str, kind: str) -> dict:
    clean = name.strip()
    if not clean:
        raise ValueError("Nimi ei tohi olla tühi")
    if len(clean) > 80:
        raise ValueError("Nimi on liiga pikk")

    try:
        target_kind = Kind(kind)
    except ValueError as exc:
        raise ValueError(f"Tundmatu tüüp: {kind}") from exc

    existing = {
        row["name"].lower()
        for row in conn.execute("SELECT name FROM categories").fetchall()
    }
    if clean.lower() in existing:
        raise ValueError("Sellise nimega kategooria on juba olemas")

    sort = conn.execute(
        "SELECT COALESCE(MAX(sort), 0) + 10 AS next FROM categories WHERE kind = ?",
        (target_kind.value,),
    ).fetchone()["next"]

    conn.execute(
        "INSERT INTO categories (name, kind, color, sort, share_mode) VALUES (?, ?, ?, ?, ?)",
        (
            clean,
            target_kind.value,
            _DEFAULT_COLORS[target_kind],
            sort,
            default_share_mode(clean, target_kind.value),
        ),
    )

    return {
        "name": clean,
        "kind": target_kind.value,
        "color": _DEFAULT_COLORS[target_kind],
        "sort": sort,
        "share_mode": default_share_mode(clean, target_kind.value),
    }


def rename_category(conn: sqlite3.Connection, old: str, new: str) -> dict:
    name = new.strip()
    if not name:
        raise ValueError("Nimi ei tohi olla tühi")
    if len(name) > 80:
        raise ValueError("Nimi on liiga pikk")
    if name == old:
        return {"name": name}

    if conn.execute("SELECT 1 FROM categories WHERE name = ?", (old,)).fetchone() is None:
        raise KeyError(f"Kategooriat {old} ei ole")
    if conn.execute("SELECT 1 FROM categories WHERE name = ?", (name,)).fetchone() is not None:
        raise ValueError("Sellise nimega kategooria on juba olemas — kasuta liitmist")

    _begin(conn)
    try:
        conn.execute("UPDATE categories SET name = ? WHERE name = ?", (name, old))
        conn.execute("UPDATE transactions SET category = ? WHERE category = ?", (name, old))
        conn.execute("UPDATE budgets SET category = ? WHERE category = ?", (name, old))
        conn.execute("UPDATE OR IGNORE rules SET category = ? WHERE category = ?", (name, old))
        conn.execute("DELETE FROM rules WHERE category = ?", (old,))
        conn.execute("UPDATE category_aliases SET category = ? WHERE category = ?", (name, old))
        conn.execute(
            "INSERT OR REPLACE INTO category_aliases (alias, category) VALUES (?, ?)",
            (old, name),
        )
        _commit(conn)
    except Exception:
        _rollback(conn)
        raise

    return {"name": name}


def merge_category(conn: sqlite3.Connection, source: str, target: str) -> dict:
    if source == target:
        raise ValueError("Vali kaks eri kategooriat")

    registry = category_map(conn)
    src = registry.get(source)
    dst = registry.get(target)
    if src is None:
        raise KeyError(f"Kategooriat {source} ei ole")
    if dst is None:
        raise KeyError(f"Kategooriat {target} ei ole")
    if src.kind is not dst.kind:
        raise ValueError("Liita saab ainult sama tüüpi kategooriaid")

    moved = conn.execute(
        "SELECT COUNT(*) AS n FROM transactions WHERE category = ?", (source,)
    ).fetchone()["n"]

    _begin(conn)
    try:
        source_budget = conn.execute(
            "SELECT amount_cents FROM budgets WHERE category = ?", (source,)
        ).fetchone()
        if source_budget is not None:
            target_budget = conn.execute(
                "SELECT amount_cents FROM budgets WHERE category = ?", (target,)
            ).fetchone()
            total = source_budget["amount_cents"] + (
                target_budget["amount_cents"] if target_budget else 0
            )
            conn.execute(
                """
                INSERT INTO budgets (category, amount_cents, updated_at) VALUES (?, ?, ?)
                ON CONFLICT(category) DO UPDATE SET amount_cents = excluded.amount_cents
                """,
                (target, total, _now()),
            )
            conn.execute("DELETE FROM budgets WHERE category = ?", (source,))

        conn.execute(
            "UPDATE transactions SET category = ? WHERE category = ?", (target, source)
        )
        conn.execute("UPDATE OR IGNORE rules SET category = ? WHERE category = ?", (target, source))
        conn.execute("DELETE FROM rules WHERE category = ?", (source,))
        conn.execute("DELETE FROM categories WHERE name = ?", (source,))
        conn.execute(
            "UPDATE category_aliases SET category = ? WHERE category = ?", (target, source)
        )
        conn.execute(
            "INSERT OR REPLACE INTO category_aliases (alias, category) VALUES (?, ?)",
            (source, target),
        )
        _commit(conn)
    except Exception:
        _rollback(conn)
        raise

    return {"name": target, "moved": moved}


def _now() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def _begin(conn: sqlite3.Connection) -> None:
    conn.execute("BEGIN IMMEDIATE")


def _commit(conn: sqlite3.Connection) -> None:
    conn.execute("COMMIT")


def _rollback(conn: sqlite3.Connection) -> None:
    conn.execute("ROLLBACK")


def _sync_seed_rules(conn: sqlite3.Connection) -> None:
    """Arvuta reeglipõhised read uuesti üle, kui seemnereeglid muutusid.

    Käsitsi määratud kategooriad (source='manual') jäävad puutumata.
    """
    row = conn.execute(
        "SELECT value FROM meta WHERE key = 'seed_rules_version'"
    ).fetchone()
    current = int(row["value"]) if row else 0
    if current >= SEED_RULES_VERSION:
        return

    rules = load_rules(conn)
    for tx in conn.execute(
        "SELECT id, counterparty, description, category FROM transactions "
        "WHERE source = 'rule'"
    ).fetchall():
        for rule in rules:
            if not rule_matches(rule, tx["counterparty"], tx["description"]):
                continue
            if tx["category"] != rule.category:
                conn.execute(
                    """
                    UPDATE transactions
                    SET category = ?, matched_rule = ?, needs_review = 0
                    WHERE id = ?
                    """,
                    (rule.category, rule.pattern, tx["id"]),
                )
            break

    conn.execute(
        """
        INSERT INTO meta (key, value) VALUES ('seed_rules_version', ?)
        ON CONFLICT(key) DO UPDATE SET value = excluded.value
        """,
        (str(SEED_RULES_VERSION),),
    )


# --- import ----------------------------------------------------------------


def _dedupe_key(tx: Transaction) -> str:
    if tx.archive_id:
        return f"a:{tx.archive_id}"
    basis = "|".join(
        [
            tx.date.isoformat(),
            str(tx.amount),
            tx.direction.value,
            tx.counterparty,
            tx.description,
        ]
    )
    return "f:" + hashlib.sha1(basis.encode("utf-8")).hexdigest()


def import_statement(conn: sqlite3.Connection, path: str | Path) -> ImportResult:
    path = Path(path)
    return _store(conn, parse_statement(path), path.name)


def import_bytes(
    conn: sqlite3.Connection, raw: bytes, filename: str
) -> ImportResult:
    return _store(conn, parse_statement_bytes(raw, filename), filename)


def store_statement(
    conn: sqlite3.Connection, statement: Statement, filename: str
) -> ImportResult:
    """Salvesta juba parsitud väljavõte (korduskasutus CLI-le ja API-le)."""
    return _store(conn, statement, filename)


def _store(conn: sqlite3.Connection, statement: Statement, filename: str) -> ImportResult:
    classify_statement(statement, load_rules(conn), category_map(conn))
    unreviewed = sum(1 for tx in statement.transactions if tx.needs_review)
    period_start, period_end = statement.period
    month = month_of(period_start.isoformat()) if period_start else None

    existing = conn.execute(
        "SELECT id FROM imports WHERE sha256 = ?", (statement.sha256,)
    ).fetchone()
    if existing is not None:
        return ImportResult(
            filename=filename,
            import_id=existing["id"],
            new=0,
            duplicate=len(statement.transactions),
            already_imported=True,
            reconciled=bool(statement.reconciled),
            month=month,
            message="See fail on juba imporditud — midagi ei lisatud.",
            period_start=period_start.isoformat() if period_start else None,
            period_end=period_end.isoformat() if period_end else None,
            bank=statement.bank,
            profile=statement.profile,
            check_count=len(statement.checks()),
            unreviewed=unreviewed,
        )

    account_id = _account_id(conn, statement.account or "TUNDMATU")

    conn.execute("BEGIN IMMEDIATE")
    try:
        cursor = conn.execute(
            """
            INSERT INTO imports (
                account_id, filename, sha256, encoding, delimiter, bank,
                period_start, period_end, opening_balance, closing_balance,
                turnover_debit, turnover_credit, transaction_count,
                reconciled, warnings, imported_at
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
            """,
            (
                account_id,
                filename,
                statement.sha256,
                statement.encoding,
                statement.delimiter,
                statement.bank,
                period_start.isoformat() if period_start else None,
                period_end.isoformat() if period_end else None,
                str(statement.opening_balance) if statement.opening_balance is not None else None,
                str(statement.closing_balance) if statement.closing_balance is not None else None,
                str(statement.turnover_debit) if statement.turnover_debit is not None else None,
                str(statement.turnover_credit) if statement.turnover_credit is not None else None,
                len(statement.transactions),
                int(statement.reconciled),
                json.dumps(statement.warnings, ensure_ascii=False),
                datetime.now(timezone.utc).isoformat(timespec="seconds"),
            ),
        )
        import_id = int(cursor.lastrowid)

        new = 0
        duplicate = 0
        for tx in statement.transactions:
            inserted = conn.execute(
                """
                INSERT OR IGNORE INTO transactions (
                    import_id, account_id, row_no, tx_date, month,
                    counterparty, description, amount_cents, currency, direction,
                    archive_id, tx_type, reference, document,
                    category, matched_rule, needs_review, source, dedupe_key
                ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
                """,
                (
                    import_id,
                    account_id,
                    tx.row_no,
                    tx.date.isoformat(),
                    month_of(tx.date.isoformat()),
                    tx.counterparty,
                    tx.description,
                    to_cents(tx.amount),
                    tx.currency,
                    tx.direction.value,
                    tx.archive_id,
                    tx.tx_type,
                    tx.reference,
                    tx.document,
                    tx.category,
                    tx.matched_rule,
                    int(tx.needs_review),
                    "rule" if tx.category else "none",
                    _dedupe_key(tx),
                ),
            )
            if inserted.rowcount:
                new += 1
            else:
                duplicate += 1

        if new == 0:
            conn.execute("ROLLBACK")
            return ImportResult(
                filename=filename,
                import_id=None,
                new=0,
                duplicate=duplicate,
                already_imported=True,
                reconciled=bool(statement.reconciled),
                month=month,
                message="Kõik read on juba olemas — midagi ei lisatud.",
                period_start=period_start.isoformat() if period_start else None,
                period_end=period_end.isoformat() if period_end else None,
                bank=statement.bank,
                profile=statement.profile,
                check_count=len(statement.checks()),
                unreviewed=unreviewed,
            )

        conn.execute(
            "UPDATE imports SET duplicate_count = ? WHERE id = ?", (duplicate, import_id)
        )
        conn.execute("COMMIT")
    except Exception:
        conn.execute("ROLLBACK")
        raise

    message = f"{new} uut tehingut"
    if duplicate:
        message += f", {duplicate} oli juba olemas"
    return ImportResult(
        filename=filename,
        import_id=import_id,
        new=new,
        duplicate=duplicate,
        already_imported=False,
        reconciled=bool(statement.reconciled),
        month=month,
        message=message,
        period_start=period_start.isoformat() if period_start else None,
        period_end=period_end.isoformat() if period_end else None,
        bank=statement.bank,
        profile=statement.profile,
        check_count=len(statement.checks()),
        unreviewed=unreviewed,
    )


def _account_id(conn: sqlite3.Connection, iban: str) -> int:
    row = conn.execute("SELECT id FROM accounts WHERE iban = ?", (iban,)).fetchone()
    if row is not None:
        return int(row["id"])
    cursor = conn.execute("INSERT INTO accounts (iban) VALUES (?)", (iban,))
    return int(cursor.lastrowid)


# --- päringud --------------------------------------------------------------


def list_imports(conn: sqlite3.Connection) -> list[dict]:
    rows = conn.execute(
        """
        SELECT i.*, a.iban
        FROM imports i JOIN accounts a ON a.id = i.account_id
        ORDER BY i.imported_at DESC, i.id DESC
        """
    ).fetchall()
    return [
        {
            "id": row["id"],
            "filename": row["filename"],
            "iban": row["iban"],
            "bank": row["bank"],
            "imported_at": row["imported_at"],
            "period_start": row["period_start"],
            "period_end": row["period_end"],
            "transaction_count": row["transaction_count"],
            "duplicate_count": row["duplicate_count"],
            "reconciled": bool(row["reconciled"]),
            "opening_balance": row["opening_balance"],
            "closing_balance": row["closing_balance"],
        }
        for row in rows
    ]


def _month_counts(conn: sqlite3.Connection, month: str | None = None):
    query = """
        SELECT month, category, direction, SUM(amount_cents) AS cents, COUNT(*) AS n
        FROM transactions
        WHERE 1 = 1
    """
    params: tuple = ()
    if month:
        query += " AND month = ?"
        params = (month,)
    query += " GROUP BY month, category, direction"
    return conn.execute(query, params).fetchall()


def _summary_from_rows(rows, categories) -> Summary:
    items = [
        (
            row["category"],
            Direction(row["direction"]),
            from_cents(row["cents"]),
            row["n"],
        )
        for row in rows
    ]
    return build_summary(items, categories)


def _unreviewed_by_month(conn: sqlite3.Connection) -> dict[str, int]:
    rows = conn.execute(
        "SELECT month, COUNT(*) AS n FROM transactions WHERE category IS NULL GROUP BY month"
    ).fetchall()
    return {row["month"]: row["n"] for row in rows}


def list_months(conn: sqlite3.Connection) -> list[dict]:
    registry = category_map(conn)
    grouped: dict[str, list] = {}
    for row in _month_counts(conn):
        grouped.setdefault(row["month"], []).append(row)

    unreviewed = _unreviewed_by_month(conn)
    totals = {
        row["month"]: row["n"]
        for row in conn.execute(
            "SELECT month, COUNT(*) AS n FROM transactions GROUP BY month"
        )
    }

    months = sorted(set(grouped) | set(unreviewed), reverse=True)
    result = []
    for month in months:
        summary = _summary_from_rows(grouped.get(month, []), registry)
        result.append(
            {
                "month": month,
                "label": month_label(month),
                "income_total": str(summary.income_total),
                "expense_total": str(summary.expense_total),
                "transfer_net": str(summary.transfer_net),
                "savings_net": str(summary.savings_net),
                "net": str(summary.net),
                "unreviewed": unreviewed.get(month, 0),
                "transactions": totals.get(month, 0),
                "reconciled": _month_reconciled(conn, month),
            }
        )
    return result


def _month_bounds(month: str) -> tuple[str, str]:
    year, index = (int(part) for part in month.split("-"))
    if index == 12:
        next_year, next_index = year + 1, 1
    else:
        next_year, next_index = year, index + 1
    return f"{month}-01", f"{next_year}-{next_index:02d}-01"


def _imports_for_month(conn: sqlite3.Connection, month: str) -> list[sqlite3.Row]:
    start, next_start = _month_bounds(month)
    return conn.execute(
        """
        SELECT * FROM imports
        WHERE period_start < ? AND period_end >= ?
        ORDER BY period_start, id
        """,
        (next_start, start),
    ).fetchall()


def _month_reconciled(conn: sqlite3.Connection, month: str) -> bool:
    imports = _imports_for_month(conn, month)
    return bool(imports) and all(row["reconciled"] for row in imports)


def month_detail(conn: sqlite3.Connection, month: str) -> dict:
    registry = category_map(conn)
    summary = _summary_from_rows(_month_counts(conn, month), registry)
    imports = _imports_for_month(conn, month)

    # Käsitsi kandel saldot ei ole — see ei tohi pangasaldo välja tõrjuda.
    bank_imports = [
        row
        for row in imports
        if row["opening_balance"] is not None or row["closing_balance"] is not None
    ]
    opening = bank_imports[0]["opening_balance"] if bank_imports else None
    closing = bank_imports[-1]["closing_balance"] if bank_imports else None
    unreviewed = conn.execute(
        "SELECT COUNT(*) AS n FROM transactions WHERE month = ? AND category IS NULL",
        (month,),
    ).fetchone()["n"]
    total = conn.execute(
        "SELECT COUNT(*) AS n FROM transactions WHERE month = ?", (month,)
    ).fetchone()["n"]

    manual_rows = conn.execute(
        """
        SELECT t.direction, COALESCE(SUM(t.amount_cents), 0) AS cents
        FROM transactions t
        JOIN imports i ON i.id = t.import_id
        WHERE t.month = ? AND i.filename = 'käsitsi'
        GROUP BY t.direction
        """,
        (month,),
    ).fetchall()
    manual = {row["direction"]: from_cents(row["cents"]) for row in manual_rows}

    checks: list[Check] = []
    for row in imports:
        checks.extend(_checks_for_import(conn, row))

    return {
        "month": month,
        "label": month_label(month),
        "summary": _summary_dict(summary),
        "unreviewed": unreviewed,
        "transaction_count": total,
        "manual": {
            "debit": str(manual.get("D", Decimal("0.00"))),
            "credit": str(manual.get("K", Decimal("0.00"))),
        },
        "balances": {"opening": opening, "closing": closing},
        "checks": [
            {
                "label": c.label,
                "expected": str(c.expected) if c.expected is not None else None,
                "actual": str(c.actual) if c.actual is not None else None,
                "ok": c.ok,
            }
            for c in checks
        ],
        "budgets": _budget_progress(conn, summary),
        "imports": [
            {
                "id": row["id"],
                "filename": row["filename"],
                "bank": row["bank"],
                "imported_at": row["imported_at"],
                "period_start": row["period_start"],
                "period_end": row["period_end"],
                "transaction_count": row["transaction_count"],
                "duplicate_count": row["duplicate_count"],
                "reconciled": bool(row["reconciled"]),
            }
            for row in imports
        ],
        "reconciled": bool(imports) and all(row["reconciled"] for row in imports),
    }


def _checks_for_import(conn: sqlite3.Connection, row: sqlite3.Row) -> list[Check]:
    totals = conn.execute(
        """
        SELECT
            COALESCE(SUM(CASE WHEN direction = 'D' THEN amount_cents END), 0) AS debit,
            COALESCE(SUM(CASE WHEN direction = 'K' THEN amount_cents END), 0) AS credit
        FROM transactions WHERE import_id = ?
        """,
        (row["id"],),
    ).fetchone()

    debit = from_cents(totals["debit"])
    credit = from_cents(totals["credit"])
    checks: list[Check] = []

    if row["turnover_debit"] is not None:
        expected = Decimal(row["turnover_debit"])
        checks.append(Check("Deebet (faili käive)", expected, debit, _eq(expected, debit)))
    if row["turnover_credit"] is not None:
        expected = Decimal(row["turnover_credit"])
        checks.append(
            Check("Kreedit (faili käive)", expected, credit, _eq(expected, credit))
        )
    if row["opening_balance"] is not None and row["closing_balance"] is not None:
        expected = Decimal(row["closing_balance"])
        actual = Decimal(row["opening_balance"]) - debit + credit
        checks.append(Check("Lõppsaldo", expected, actual, _eq(expected, actual)))

    return checks


def _eq(a: Decimal, b: Decimal) -> bool:
    return abs(a - b) <= Decimal("0.005")


def _summary_dict(summary: Summary) -> dict:
    def line(line) -> dict:
        return {
            "name": line.name,
            "kind": line.kind.value,
            "debit": str(line.debit),
            "credit": str(line.credit),
            "net": str(line.net),
            "count": line.count,
        }

    return {
        "income_total": str(summary.income_total),
        "expense_total": str(summary.expense_total),
        "transfer_net": str(summary.transfer_net),
        "savings_net": str(summary.savings_net),
        "net": str(summary.net),
        "income": [line(l) for l in summary.income],
        "expense": [line(l) for l in summary.expense],
        "transfers": [line(l) for l in summary.transfers],
        "savings": [line(l) for l in summary.savings],
    }


def list_transactions(
    conn: sqlite3.Connection,
    month: str | None = None,
    category: str | None = None,
    review: bool | None = None,
    search: str | None = None,
    limit: int = 500,
) -> list[dict]:
    query = """
        SELECT t.*, i.filename AS import_filename
        FROM transactions t
        JOIN imports i ON i.id = t.import_id
        WHERE 1 = 1
    """
    params: list = []

    if month:
        query += " AND t.month = ?"
        params.append(month)
    if category:
        query += " AND t.category = ?"
        params.append(category)
    if review is True:
        query += " AND t.category IS NULL"
    elif review is False:
        query += " AND t.category IS NOT NULL"
    if search:
        query += " AND (t.counterparty LIKE ? OR t.description LIKE ?)"
        needle = f"%{search}%"
        params.extend([needle, needle])

    query += " ORDER BY t.tx_date, t.id LIMIT ?"
    params.append(limit)

    rows = conn.execute(query, params).fetchall()

    attachments: dict[int, list] = {}
    for item in conn.execute("SELECT id, transaction_id, filename FROM attachments"):
        attachments.setdefault(item["transaction_id"], []).append(
            {
                "id": item["id"],
                "filename": item["filename"],
                "url": f"/api/attachments/{item['id']}",
            }
        )

    return [
        {
            "id": row["id"],
            "date": row["tx_date"],
            "month": row["month"],
            "counterparty": row["counterparty"],
            "description": row["description"],
            "amount": str(from_cents(row["amount_cents"])),
            "direction": row["direction"],
            "currency": row["currency"],
            "category": row["category"],
            "needs_review": bool(row["needs_review"]),
            "source": row["source"],
            "manual_entry": row["import_filename"] == "käsitsi",
            "matched_rule": row["matched_rule"],
            "import_id": row["import_id"],
            "archive_id": row["archive_id"],
            "share_mode": row["share_mode"],
            "receipt": row["receipt"],
            "attachments": attachments.get(row["id"], []),
            "suggested_pattern": suggest_pattern(row["counterparty"]),
        }
        for row in rows
    ]


def update_category(conn: sqlite3.Connection, tx_id: int, category: str) -> dict:
    if category not in category_map(conn):
        raise ValueError(f"Tundmatu kategooria: {category}")
    cursor = conn.execute(
        """
        UPDATE transactions
        SET category = ?, needs_review = 0, source = 'manual', matched_rule = NULL
        WHERE id = ?
        """,
        (category, tx_id),
    )
    if cursor.rowcount == 0:
        raise KeyError(f"Tehingut {tx_id} ei ole")

    row = conn.execute("SELECT * FROM transactions WHERE id = ?", (tx_id,)).fetchone()
    return {
        "id": row["id"],
        "date": row["tx_date"],
        "month": row["month"],
        "counterparty": row["counterparty"],
        "description": row["description"],
        "amount": str(from_cents(row["amount_cents"])),
        "direction": row["direction"],
        "category": row["category"],
        "needs_review": bool(row["needs_review"]),
        "source": row["source"],
    }


def update_share_mode(conn: sqlite3.Connection, tx_id: int, mode: str | None) -> dict:
    """Määra tehingu jagamistüüp. None = kategooria järgi."""
    value = None if mode in (None, "", "inherit") else mode
    if value is not None and value not in ("shared", "direct", "excluded"):
        raise ValueError(f"Tundmatu jagamistüüp: {mode}")

    cursor = conn.execute(
        "UPDATE transactions SET share_mode = ? WHERE id = ?", (value, tx_id)
    )
    if cursor.rowcount == 0:
        raise KeyError(f"Tehingut {tx_id} ei ole")
    return {"id": tx_id, "share_mode": value}


def set_category_share(conn: sqlite3.Connection, name: str, mode: str) -> dict:
    if mode not in ("shared", "direct", "excluded"):
        raise ValueError(f"Tundmatu jagamistüüp: {mode}")
    cursor = conn.execute(
        "UPDATE categories SET share_mode = ? WHERE name = ?", (mode, name)
    )
    if cursor.rowcount == 0:
        raise KeyError(f"Kategooriat {name} ei ole")
    return {"name": name, "share_mode": mode}


# --- manused ---------------------------------------------------------------

def add_attachment(
    conn: sqlite3.Connection,
    tx_id: int,
    filename: str,
    stored_name: str,
    content_type: str,
    size: int,
) -> dict:
    if conn.execute("SELECT 1 FROM transactions WHERE id = ?", (tx_id,)).fetchone() is None:
        raise KeyError(f"Tehingut {tx_id} ei ole")

    cursor = conn.execute(
        """
        INSERT INTO attachments (transaction_id, filename, stored_name, content_type, size, created_at)
        VALUES (?, ?, ?, ?, ?, ?)
        """,
        (
            tx_id,
            filename,
            stored_name,
            content_type,
            size,
            datetime.now(timezone.utc).isoformat(timespec="seconds"),
        ),
    )
    return {
        "id": int(cursor.lastrowid),
        "filename": filename,
        "content_type": content_type,
        "size": size,
    }


def get_attachment(conn: sqlite3.Connection, attachment_id: int) -> dict:
    row = conn.execute(
        "SELECT * FROM attachments WHERE id = ?", (attachment_id,)
    ).fetchone()
    if row is None:
        raise KeyError(f"Manust {attachment_id} ei ole")
    return {
        "id": row["id"],
        "transaction_id": row["transaction_id"],
        "filename": row["filename"],
        "stored_name": row["stored_name"],
        "content_type": row["content_type"],
        "size": row["size"],
    }


def delete_attachment(conn: sqlite3.Connection, attachment_id: int) -> dict:
    row = get_attachment(conn, attachment_id)
    conn.execute("DELETE FROM attachments WHERE id = ?", (attachment_id,))
    return row


def attachments_for(conn: sqlite3.Connection, tx_id: int) -> list[dict]:
    return [
        {
            "id": row["id"],
            "filename": row["filename"],
            "content_type": row["content_type"],
            "size": row["size"],
        }
        for row in conn.execute(
            "SELECT * FROM attachments WHERE transaction_id = ? ORDER BY id", (tx_id,)
        )
    ]


# --- käsitsi kanded --------------------------------------------------------

def _default_account_id(conn: sqlite3.Connection) -> int:
    row = conn.execute("SELECT id FROM accounts ORDER BY id LIMIT 1").fetchone()
    if row is not None:
        return int(row["id"])
    return _account_id(conn, "KÄSITSI")


def _manual_import_id(conn: sqlite3.Connection, account_id: int, month: str) -> int:
    """Käsitsi kanded elavad oma impordi all, et ajalugu oleks aus."""
    row = conn.execute(
        "SELECT id FROM imports WHERE filename = 'käsitsi' AND period_start = ?",
        (f"{month}-01",),
    ).fetchone()
    if row is not None:
        return int(row["id"])

    year, index = (int(part) for part in month.split("-"))
    last_day = monthrange(year, index)[1]
    cursor = conn.execute(
        """
        INSERT INTO imports (
            account_id, filename, sha256, encoding, delimiter,
            period_start, period_end, transaction_count, reconciled, warnings, imported_at
        ) VALUES (?, 'käsitsi', ?, 'utf-8', ';', ?, ?, 0, 1, '[]', ?)
        """,
        (
            account_id,
            f"manual:{month}:{uuid.uuid4().hex}",
            f"{month}-01",
            f"{month}-{last_day:02d}",
            datetime.now(timezone.utc).isoformat(timespec="seconds"),
        ),
    )
    return int(cursor.lastrowid)


def add_manual_transaction(
    conn: sqlite3.Connection,
    *,
    day: date,
    direction: Direction,
    amount: Decimal,
    category: str,
    counterparty: str = "",
    description: str = "",
    share_mode: str | None = None,
    receipt: str = "",
) -> dict:
    target = category_map(conn).get(category)
    if target is None:
        raise ValueError(f"Tundmatu kategooria: {category}")
    if amount <= 0:
        raise ValueError("Summa peab olema suurem kui 0")
    if direction is Direction.DEBIT and target.kind is not Kind.EXPENSE:
        raise ValueError("Kulukande jaoks vali kulukategooria")
    if direction is Direction.CREDIT and target.kind is not Kind.INCOME:
        raise ValueError("Tulukande jaoks vali tulukategooria")

    share = None if share_mode in (None, "", "inherit") else share_mode
    if share is not None and share not in ("shared", "direct", "excluded"):
        raise ValueError(f"Tundmatu jagamistüüp: {share_mode}")

    month = day.isoformat()[:7]
    account_id = _default_account_id(conn)
    import_id = _manual_import_id(conn, account_id, month)

    cursor = conn.execute(
        """
        INSERT INTO transactions (
            import_id, account_id, row_no, tx_date, month,
            counterparty, description, amount_cents, currency, direction,
            category, needs_review, source, dedupe_key, share_mode, receipt
        ) VALUES (?, ?, 0, ?, ?, ?, ?, ?, 'EUR', ?, ?, 0, 'manual', ?, ?, ?)
        """,
        (
            import_id,
            account_id,
            day.isoformat(),
            month,
            counterparty.strip(),
            description.strip(),
            to_cents(amount),
            direction.value,
            category,
            "m:" + uuid.uuid4().hex,
            share,
            receipt.strip(),
        ),
    )
    conn.execute(
        "UPDATE imports SET transaction_count = transaction_count + 1 WHERE id = ?",
        (import_id,),
    )

    return {
        "id": int(cursor.lastrowid),
        "date": day.isoformat(),
        "month": month,
        "direction": direction.value,
        "amount": str(amount.quantize(Decimal("0.01"))),
        "category": category,
        "source": "manual",
    }


def delete_manual_transaction(conn: sqlite3.Connection, tx_id: int) -> None:
    row = conn.execute(
        """
        SELECT t.import_id, i.filename
        FROM transactions t
        JOIN imports i ON i.id = t.import_id
        WHERE t.id = ?
        """,
        (tx_id,),
    ).fetchone()
    if row is None:
        raise KeyError(f"Tehingut {tx_id} ei ole")
    if row["filename"] != "käsitsi":
        raise ValueError("Kustutada saab ainult käsitsi lisatud kannet")

    conn.execute("DELETE FROM transactions WHERE id = ?", (tx_id,))
    conn.execute(
        "UPDATE imports SET transaction_count = MAX(transaction_count - 1, 0) WHERE id = ?",
        (row["import_id"],),
    )


def export_month_csv(conn: sqlite3.Connection, month: str) -> str:
    rows = conn.execute(
        "SELECT * FROM transactions WHERE month = ? ORDER BY tx_date, id", (month,)
    ).fetchall()

    lines = ["Kuupäev;Saaja;Selgitus;Kategooria;Summa;Valuuta;Deebet/Kreedit"]
    for row in rows:
        amount = from_cents(row["amount_cents"])
        lines.append(
            ";".join(
                [
                    row["tx_date"],
                    _csv_cell(row["counterparty"]),
                    _csv_cell(row["description"]),
                    _csv_cell(row["category"] or ""),
                    f"{amount:.2f}".replace(".", ","),
                    row["currency"],
                    row["direction"],
                ]
            )
        )
    return "\ufeff" + "\n".join(lines) + "\n"


def _csv_cell(value: str) -> str:
    text = str(value or "")
    if any(char in text for char in ';"\n'):
        return '"' + text.replace('"', '""') + '"'
    return text


# --- eelarved --------------------------------------------------------------

def list_budgets(conn: sqlite3.Connection) -> list[dict]:
    rows = conn.execute(
        "SELECT category, amount_cents FROM budgets ORDER BY category"
    ).fetchall()
    return [
        {"category": row["category"], "amount": str(from_cents(row["amount_cents"]))}
        for row in rows
    ]


def set_budget(conn: sqlite3.Connection, category: str, amount: Decimal) -> dict:
    target = category_map(conn).get(category)
    if target is None:
        raise ValueError(f"Tundmatu kategooria: {category}")
    if target.kind is not Kind.EXPENSE:
        raise ValueError("Eelarve saab olla ainult kulukategoorial")

    if amount <= 0:
        conn.execute("DELETE FROM budgets WHERE category = ?", (category,))
        return {"category": category, "amount": None}

    conn.execute(
        """
        INSERT INTO budgets (category, amount_cents, updated_at) VALUES (?, ?, ?)
        ON CONFLICT(category) DO UPDATE
        SET amount_cents = excluded.amount_cents, updated_at = excluded.updated_at
        """,
        (
            category,
            to_cents(amount),
            datetime.now(timezone.utc).isoformat(timespec="seconds"),
        ),
    )
    return {"category": category, "amount": str(amount.quantize(Decimal("0.01")))}


def _budget_progress(conn: sqlite3.Connection, summary: Summary) -> dict:
    limits = {
        row["category"]: from_cents(row["amount_cents"])
        for row in conn.execute("SELECT category, amount_cents FROM budgets")
    }
    spent = {line.name: line.debit - line.credit for line in summary.expense}

    items = []
    for category, limit in limits.items():
        used = spent.get(category, Decimal("0"))
        items.append(
            {
                "category": category,
                "limit": str(limit),
                "spent": str(used),
                "remaining": str(limit - used),
                "share": float(used / limit) if limit > 0 else 0.0,
            }
        )
    items.sort(key=lambda item: item["share"], reverse=True)

    limit_total = sum(limits.values(), Decimal("0"))
    spent_total = sum((Decimal(item["spent"]) for item in items), Decimal("0"))

    return {
        "items": items,
        "limit_total": str(limit_total),
        "spent_total": str(spent_total),
        "remaining_total": str(limit_total - spent_total),
    }


# --- õpitud reeglid --------------------------------------------------------

_NOISE_WORDS = frozenset({"eur", "eek", "as", "ou", "uab", "mt", "eesti", "firma"})


def suggest_pattern(counterparty: str) -> str:
    """Paku reegli muster vastaspoole nimest.

    "K-Rauta Raadi 60532 Raadi" → "k rauta", "PUUMARKET AS" → "puumarket".
    Kasutaja saab dialoogis mustrit enne salvestamist muuta.
    """
    words = [
        word
        for word in tokens(counterparty)
        if not word.isdigit() and word not in _NOISE_WORDS
    ]
    if not words:
        return ""
    if len(words[0]) > 5:
        return words[0]
    return " ".join(words[:2])


def list_rules(conn: sqlite3.Connection) -> list[dict]:
    rows = conn.execute("SELECT * FROM rules ORDER BY id DESC").fetchall()
    return [
        {
            "id": row["id"],
            "pattern": row["pattern"],
            "category": row["category"],
            "field": row["field"],
            "source": row["source"],
            "created_at": row["created_at"],
        }
        for row in rows
    ]


def load_rules(conn: sqlite3.Connection) -> list[Rule]:
    """Õpitud reeglid on seemnereeglitest ees (prioriteet -1).

    Kategoorianimed tõlgitakse aliase kaudu — nii jäävad koodis olevad
    seemnereeglid tööle ka pärast kategooria ümbernimetamist.
    Pereliikmete nimed tulevad profiili meta-tabelist, sest need on
    isiklikud ega kuulu avalikku koodi.
    """
    aliases = _aliases(conn)

    learned = [
        Rule(
            pattern=row["pattern"],
            category=aliases.get(row["category"], row["category"]),
            field=row["field"],
            priority=-1,
        )
        for row in conn.execute("SELECT * FROM rules ORDER BY id DESC").fetchall()
    ]

    seeds = [
        Rule(
            pattern=rule.pattern,
            category=aliases.get(rule.category, rule.category),
            field=rule.field,
            priority=rule.priority,
        )
        for rule in default_rules(get_family_names(conn))
    ]

    return learned + seeds


def get_family_names(conn: sqlite3.Connection) -> list[str]:
    """Pereliikmete nimed, mille ülekanded ei ole tulu ega kulu."""
    row = conn.execute(
        "SELECT value FROM meta WHERE key = 'family_names'"
    ).fetchone()
    if row is None:
        return []
    try:
        payload = json.loads(row["value"])
    except (TypeError, json.JSONDecodeError):
        return []
    if not isinstance(payload, list):
        return []
    return [str(name).strip() for name in payload if str(name).strip()]


def set_family_names(conn: sqlite3.Connection, names: list[str]) -> bool:
    cleaned: list[str] = []
    for name in names:
        value = str(name).strip()
        if value and value not in cleaned:
            cleaned.append(value[:60])
    row = conn.execute(
        "SELECT value FROM meta WHERE key = 'family_names'"
    ).fetchone()
    if row is not None:
        try:
            if json.loads(row["value"]) == cleaned:
                return False
        except (TypeError, json.JSONDecodeError):
            pass
    conn.execute(
        "INSERT INTO meta (key, value) VALUES ('family_names', ?) "
        "ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        (json.dumps(cleaned, ensure_ascii=False),),
    )
    return True


def reclassify_rule_transactions(conn: sqlite3.Connection) -> int:
    """Rakenda reeglid uuesti ridadele, mille kategooria tuli reeglist.

    Käsitsi määratud ridu ei puututa. Kasutatakse siis, kui pereliikmete
    nimed muutuvad — nii ei jää vana nimi valesse kategooriasse.
    """
    rules = load_rules(conn)
    categories = category_map(conn)
    changed = 0
    rows = conn.execute(
        "SELECT id, counterparty, description, category, matched_rule "
        "FROM transactions WHERE source IN ('rule', 'none')"
    ).fetchall()
    for tx in rows:
        match = next(
            (
                rule
                for rule in rules
                if rule_matches(rule, tx["counterparty"], tx["description"])
            ),
            None,
        )
        category = match.category if match is not None and match.category in categories else None
        pattern = match.pattern if category is not None else None
        if tx["category"] == category and tx["matched_rule"] == pattern:
            continue
        conn.execute(
            "UPDATE transactions SET category = ?, matched_rule = ?, needs_review = ?, "
            "source = ? WHERE id = ?",
            (
                category,
                pattern,
                0 if category is not None else 1,
                "rule" if category is not None else "none",
                tx["id"],
            ),
        )
        changed += 1
    return changed


def create_rule(
    conn: sqlite3.Connection,
    pattern: str,
    category: str,
    field: str = "both",
    apply_existing: bool = True,
) -> dict:
    if category not in category_map(conn):
        raise ValueError(f"Tundmatu kategooria: {category}")
    if field not in {"counterparty", "description", "both"}:
        raise ValueError(f"Tundmatu väli: {field}")

    clean = normalize_pattern(pattern)
    if not clean:
        raise ValueError("Muster on tühi")

    now = datetime.now(timezone.utc).isoformat(timespec="seconds")
    conn.execute(
        """
        INSERT OR IGNORE INTO rules (pattern, category, field, priority, source, created_at)
        VALUES (?, ?, ?, -1, 'learned', ?)
        """,
        (clean, category, field, now),
    )
    row = conn.execute(
        "SELECT * FROM rules WHERE pattern = ? AND field = ? AND category = ?",
        (clean, field, category),
    ).fetchone()

    rule = Rule(pattern=clean, category=category, field=field, priority=-1)
    applied = apply_rule_to_existing(conn, rule) if apply_existing else 0

    return {
        "id": row["id"],
        "pattern": row["pattern"],
        "category": row["category"],
        "field": row["field"],
        "applied": applied,
    }


def apply_rule_to_existing(conn: sqlite3.Connection, rule: Rule) -> int:
    """Rakenda reegel juba imporditud tehingutele.

    Käsitsi määratud kategooriaid ei puutu — ainult neid, mis on reegli või
    vaikimisi määratud.
    """
    rows = conn.execute(
        "SELECT id, counterparty, description FROM transactions WHERE source != 'manual'"
    ).fetchall()

    changed = 0
    for row in rows:
        if rule_matches(rule, row["counterparty"], row["description"]):
            conn.execute(
                """
                UPDATE transactions
                SET category = ?, matched_rule = ?, needs_review = 0, source = 'rule'
                WHERE id = ?
                """,
                (rule.category, rule.pattern, row["id"]),
            )
            changed += 1
    return changed


def delete_rule(conn: sqlite3.Connection, rule_id: int) -> None:
    cursor = conn.execute("DELETE FROM rules WHERE id = ?", (rule_id,))
    if cursor.rowcount == 0:
        raise KeyError(f"Reeglit {rule_id} ei ole")
