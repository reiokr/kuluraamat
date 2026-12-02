"""Leibkonna tasand: ühised kategooriad, jagamise seaded ja eestkoste arvutus.

Kategooriad on leibkonna ühised — need hoitakse iga profiili baasis, aga
luuakse/ümber nimetatakse kõikides korraga. Eestkoste aruanne käib
perioodi kohta (vaikimisi 11.11 – 10.11), mitte kalendriaasta kohta.
"""

from __future__ import annotations

import json
from datetime import date, timedelta
from decimal import Decimal
from pathlib import Path

from . import db, profiles
from .model import Kind

SETTINGS_FILE = "settings.json"
SHARE_MODES = ("shared", "direct", "excluded")


# --- seaded ----------------------------------------------------------------


def default_period_start() -> str:
    """Jooksev aruandeperiood algab 11.11 (kui see on juba möödas)."""
    today = date.today()
    candidate = date(today.year, 11, 11)
    if today < candidate:
        candidate = date(today.year - 1, 11, 11)
    return candidate.isoformat()


def _defaults() -> dict:
    return {
        "household_size": 3,
        "ward_profile": None,
        "period_start": default_period_start(),
        "housing_value": 0.0,
        "meals_value": 0.0,
        "laundry_value": 0.0,
        "vehicle_value": 0.0,
        "court_note": "",
        "family_names": [],
    }


def read_settings(data_dir: str | Path) -> dict:
    path = Path(data_dir).expanduser() / SETTINGS_FILE
    settings = _defaults()
    if not path.exists():
        return settings
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return settings
    for key in settings:
        if key in payload:
            settings[key] = payload[key]
    return settings


def write_settings(data_dir: str | Path, **changes) -> dict:
    root = Path(data_dir).expanduser()
    settings = read_settings(root)
    settings.update({k: v for k, v in changes.items() if k in settings})

    size = int(settings.get("household_size") or 3)
    if size < 1 or size > 20:
        raise ValueError("Leibkonnaliikmete arv peab olema 1–20")
    settings["household_size"] = size

    if settings.get("period_start"):
        try:
            date.fromisoformat(str(settings["period_start"]))
        except ValueError as exc:
            raise ValueError("Perioodi algus peab olema kujul AAAA-KK-PP") from exc

    for key in ("housing_value", "meals_value", "laundry_value", "vehicle_value"):
        try:
            value = float(settings.get(key) or 0)
        except (TypeError, ValueError) as exc:
            raise ValueError(f"{key} peab olema number") from exc
        if value < 0 or value > 10000:
            raise ValueError("Pere panuse väärtus peab olema 0–10000")
        settings[key] = round(value, 2)

    settings["court_note"] = str(settings.get("court_note") or "")[:2000]

    names = settings.get("family_names") or []
    if isinstance(names, str):
        names = [names]
    if not isinstance(names, list):
        raise ValueError("Pereliikmete nimed peavad olema loend")
    cleaned: list[str] = []
    for name in names:
        value = str(name).strip()
        if not value:
            continue
        if len(value) > 60:
            raise ValueError("Pereliikme nimi on liiga pikk")
        if value not in cleaned:
            cleaned.append(value)
    if len(cleaned) > 30:
        raise ValueError("Pereliikmete nimesid on liiga palju")
    settings["family_names"] = cleaned

    root.mkdir(parents=True, exist_ok=True)
    (root / SETTINGS_FILE).write_text(
        json.dumps(settings, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    return settings


def period_bounds(settings: dict) -> tuple[date, date]:
    start = date.fromisoformat(settings["period_start"])
    end = date(start.year + 1, start.month, start.day) - timedelta(days=1)
    return start, end


def family_values(settings: dict) -> dict:
    """Pere poolt tasuta pakutavate teenuste hinnanguline väärtus kuus."""
    def value(key: str) -> Decimal:
        return Decimal(str(settings.get(key) or 0)).quantize(Decimal("0.01"))

    return {
        "housing": value("housing_value"),
        "meals": value("meals_value"),
        "laundry": value("laundry_value"),
        "vehicle": value("vehicle_value"),
    }


def month_bounds(month: str) -> tuple[date, date]:
    year, index = (int(part) for part in month.split("-"))
    start = date(year, index, 1)
    if index == 12:
        end = date(year, 12, 31)
    else:
        end = date(year, index + 1, 1) - timedelta(days=1)
    return start, end


def previous_month(month: str) -> str:
    year, index = (int(part) for part in month.split("-"))
    if index == 1:
        return f"{year - 1}-12"
    return f"{year}-{index - 1:02d}"


def next_month(month: str) -> str:
    year, index = (int(part) for part in month.split("-"))
    if index == 12:
        return f"{year + 1}-01"
    return f"{year}-{index + 1:02d}"


# --- ühised kategooriad ----------------------------------------------------


def _connections(root: Path):
    for profile in profiles.read_profiles(root):
        conn = db.connect(profiles.db_path(root, profile.slug))
        try:
            yield profile, conn
        finally:
            conn.close()


def union_categories(root: str | Path) -> int:
    """Ühenda kõigi profiilide kategooriad (ühekordne, märgitakse meta tabelis)."""
    root = Path(root).expanduser()
    profile_list = profiles.read_profiles(root)
    if len(profile_list) < 2:
        return 0

    conns: dict[str, object] = {}
    pending = False
    for profile in profile_list:
        conn = db.connect(profiles.db_path(root, profile.slug))
        conns[profile.slug] = conn
        row = conn.execute(
            "SELECT value FROM meta WHERE key = 'categories_union'"
        ).fetchone()
        if row is None:
            pending = True

    if not pending:
        for conn in conns.values():
            conn.close()
        return 0

    union: dict[str, dict] = {}
    for conn in conns.values():
        for row in conn.execute("SELECT * FROM categories"):
            union.setdefault(
                row["name"],
                {
                    "kind": row["kind"],
                    "color": row["color"],
                    "share_mode": row["share_mode"],
                },
            )

    added = 0
    for conn in conns.values():
        existing = {row["name"] for row in conn.execute("SELECT name FROM categories")}
        for name, meta in union.items():
            if name in existing:
                continue
            sort = conn.execute(
                "SELECT COALESCE(MAX(sort), 0) + 10 AS next FROM categories WHERE kind = ?",
                (meta["kind"],),
            ).fetchone()["next"]
            conn.execute(
                "INSERT INTO categories (name, kind, color, sort, share_mode) "
                "VALUES (?, ?, ?, ?, ?)",
                (name, meta["kind"], meta["color"], sort, meta["share_mode"]),
            )
            added += 1
        conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('categories_union', '1')"
        )
        conn.close()
    return added


def sync_family_names(root: str | Path, reclassify: bool = False) -> None:
    """Kirjuta pereliikmete nimed kõikidesse profiilidesse."""
    root = Path(root).expanduser()
    names = read_settings(root).get("family_names") or []
    for _, conn in _connections(root):
        if db.set_family_names(conn, names) and reclassify:
            db.reclassify_rule_transactions(conn)


def sync_category(root: str | Path, skip_slug: str, action, *args) -> None:
    """Rakenda kategooria muudatus kõikides teistes profiilides."""
    root = Path(root).expanduser()
    for profile in profiles.read_profiles(root):
        if profile.slug == skip_slug:
            continue
        conn = db.connect(profiles.db_path(root, profile.slug))
        try:
            action(conn, *args)
        except (KeyError, ValueError):
            pass
        finally:
            conn.close()


def copy_categories(root: str | Path, source_slug: str, target_slug: str) -> int:
    """Anna uuele profiilile lähteprofiili kategooriad."""
    root = Path(root).expanduser()
    source = db.connect(profiles.db_path(root, source_slug))
    target = db.connect(profiles.db_path(root, target_slug))
    try:
        added = 0
        for row in source.execute("SELECT * FROM categories"):
            cursor = target.execute(
                "INSERT OR IGNORE INTO categories (name, kind, color, sort, share_mode) "
                "VALUES (?, ?, ?, ?, ?)",
                (row["name"], row["kind"], row["color"], row["sort"], row["share_mode"]),
            )
            added += cursor.rowcount
        return added
    finally:
        source.close()
        target.close()


# --- eestkoste arvutus -----------------------------------------------------


def _effective_share(share_mode, category) -> str:
    if share_mode in SHARE_MODES:
        return share_mode
    if category is not None:
        return category.share_mode
    return "excluded"


def _profile_range(conn, start: date, end: date, registry, is_ward: bool = False) -> dict:
    totals = {"shared": Decimal("0"), "direct": Decimal("0"), "excluded": Decimal("0")}
    counts = {"shared": 0, "direct": 0, "excluded": 0}
    per_category: dict[str, dict] = {}

    rows = conn.execute(
        "SELECT * FROM transactions WHERE tx_date BETWEEN ? AND ?",
        (start.isoformat(), end.isoformat()),
    ).fetchall()

    for row in rows:
        category = registry.get(row["category"])

        # Eestkoste aruanne on kulude kohta: tulud, ülekanded ja säästmine
        # ei kuulu jagamisse.
        if category is not None and category.kind is not Kind.EXPENSE:
            continue
        if category is None and row["direction"] == "K":
            continue

        # Eestkostetava konto on isiklik: tema kulud on alati otsesed.
        mode = "direct" if is_ward else _effective_share(row["share_mode"], category)
        amount = db.from_cents(row["amount_cents"])
        if row["direction"] == "K":
            amount = -amount

        totals[mode] += amount
        counts[mode] += 1

        name = row["category"] or "Kategoriseerimata"
        entry = per_category.setdefault(
            name,
            {
                "name": name,
                "kind": category.kind.value if category else None,
                "shared": Decimal("0"),
                "direct": Decimal("0"),
                "excluded": Decimal("0"),
                "count": 0,
            },
        )
        entry[mode] += amount
        entry["count"] += 1

    return {"totals": totals, "counts": counts, "categories": per_category}


def _payments_for_month(conn, month: str, registry) -> list[dict]:
    """Eestkostetava ülekanded, mis katavad selle kuu."""
    months = (previous_month(month), month, next_month(month))
    rows = conn.execute(
        "SELECT * FROM transactions WHERE month IN (?, ?, ?)", months
    ).fetchall()

    payments = []
    for row in rows:
        category = registry.get(row["category"])
        if category is None or category.kind is not Kind.TRANSFER:
            continue
        if row["direction"] != "D":
            continue
        covered = row["covers_month"] or previous_month(row["month"])
        if covered != month:
            continue
        payments.append(
            {
                "date": row["tx_date"],
                "month": row["month"],
                "covers": covered,
                "counterparty": row["counterparty"],
                "description": row["description"],
                "amount": str(db.from_cents(row["amount_cents"])),
            }
        )
    return payments


def _payments_made(conn, month: str, registry) -> list[dict]:
    """Selle kuu jooksul tehtud ülekanded (mida iganes need katavad)."""
    rows = conn.execute(
        "SELECT * FROM transactions WHERE month = ?", (month,)
    ).fetchall()
    payments = []
    for row in rows:
        category = registry.get(row["category"])
        if category is None or category.kind is not Kind.TRANSFER:
            continue
        if row["direction"] != "D":
            continue
        covered = row["covers_month"] or previous_month(row["month"])
        payments.append(
            {
                "date": row["tx_date"],
                "month": row["month"],
                "covers": covered,
                "counterparty": row["counterparty"],
                "description": row["description"],
                "amount": str(db.from_cents(row["amount_cents"])),
            }
        )
    return payments


def month_summary(root: str | Path, month: str) -> dict:
    root = Path(root).expanduser()
    settings = read_settings(root)
    size = int(settings["household_size"])
    ward_slug = settings.get("ward_profile")
    # Kuu on tervik: oktoobri arved, mis makstakse novembris, on novembri kulud.
    start, end = month_bounds(month)
    period_start, period_end = period_bounds(settings)

    shared = Decimal("0")
    direct = Decimal("0")
    direct_ward = Decimal("0")
    direct_others = Decimal("0")
    excluded = Decimal("0")
    by_category: dict[str, dict] = {}
    by_profile = []
    counts = {"shared": 0, "direct": 0, "excluded": 0}
    payments: list[dict] = []
    made_payments: list[dict] = []
    ward_income = Decimal("0")
    family_base = family_values(settings)

    for profile, conn in _connections(root):
        registry = db.category_map(conn)
        is_ward = bool(ward_slug) and profile.slug == ward_slug
        data = _profile_range(conn, start, end, registry, is_ward)

        shared += data["totals"]["shared"]
        direct += data["totals"]["direct"]
        if is_ward:
            direct_ward += data["totals"]["direct"]
        else:
            direct_others += data["totals"]["direct"]
        excluded += data["totals"]["excluded"]
        for key in counts:
            counts[key] += data["counts"][key]

        if is_ward:
            payments.extend(_payments_for_month(conn, month, registry))
            made_payments.extend(_payments_made(conn, month, registry))
            for income_row in conn.execute(
                "SELECT * FROM transactions WHERE month = ? AND direction = 'K'",
                (month,),
            ).fetchall():
                income_category = registry.get(income_row["category"])
                if income_category is not None and income_category.kind is Kind.INCOME:
                    ward_income += db.from_cents(income_row["amount_cents"])

        by_profile.append(
            {
                "slug": profile.slug,
                "name": profile.name,
                "shared": str(data["totals"]["shared"]),
                "direct": str(data["totals"]["direct"]),
                "excluded": str(data["totals"]["excluded"]),
            }
        )

        for name, entry in data["categories"].items():
            target = by_category.setdefault(
                name,
                {
                    "name": name,
                    "kind": entry["kind"],
                    "shared": Decimal("0"),
                    "direct": Decimal("0"),
                    "direct_ward": Decimal("0"),
                    "direct_others": Decimal("0"),
                    "excluded": Decimal("0"),
                    "count": 0,
                },
            )
            target["shared"] += entry["shared"]
            target["direct"] += entry["direct"]
            if is_ward:
                target["direct_ward"] += entry["direct"]
            else:
                target["direct_others"] += entry["direct"]
            target["excluded"] += entry["excluded"]
            target["count"] += entry["count"]

    ward_share = (shared / size).quantize(Decimal("0.01")) if size else Decimal("0")
    ward_total = ward_share + direct
    # Ülekandega tasutakse ainult see, mille on maksnud teised; oma kontolt
    # makstud otsesed kulud on juba tasutud.
    transfer_total = ward_share + direct_others
    paid_total = sum((Decimal(item["amount"]) for item in payments), Decimal("0"))

    in_kind_total = sum(family_base.values(), Decimal("0"))
    cash_gap = max(Decimal("0"), ward_total - ward_income)
    family_total = cash_gap + in_kind_total
    surplus = max(Decimal("0"), ward_income - ward_total)

    def serialize(entry: dict) -> dict:
        return {
            "name": entry["name"],
            "kind": entry["kind"],
            "shared": str(entry["shared"]),
            "direct": str(entry["direct"]),
            "direct_ward": str(entry["direct_ward"]),
            "direct_others": str(entry["direct_others"]),
            "excluded": str(entry["excluded"]),
            "count": entry["count"],
        }

    return {
        "month": month,
        "label": db.month_label(month),
        "household_size": size,
        "period_start": period_start.isoformat(),
        "period_end": period_end.isoformat(),
        "court_note": settings.get("court_note") or "",
        "shared_total": str(shared),
        "shared_count": counts["shared"],
        "ward_share": str(ward_share),
        "direct_total": str(direct),
        "direct_ward": str(direct_ward),
        "direct_others": str(direct_others),
        "direct_count": counts["direct"],
        "ward_total": str(ward_total),
        "transfer_total": str(transfer_total),
        "income_total": str(ward_income),
        "family": {
            "housing": str(family_base["housing"]),
            "meals": str(family_base["meals"]),
            "laundry": str(family_base["laundry"]),
            "vehicle": str(family_base["vehicle"]),
            "in_kind_total": str(in_kind_total),
            "cash_gap": str(cash_gap),
            "total": str(family_total),
            "surplus": str(surplus),
        },
        "paid_total": str(paid_total),
        "difference": str(paid_total - transfer_total),
        "payments": payments,
        "made_payments": made_payments,
        "excluded_total": str(excluded),
        "excluded_count": counts["excluded"],
        "profiles": by_profile,
        "categories": [
            serialize(entry)
            for entry in sorted(
                by_category.values(),
                key=lambda item: -(item["shared"] + item["direct"]),
            )
        ],
    }


def period_summary(root: str | Path) -> dict:
    root = Path(root).expanduser()
    settings = read_settings(root)
    size = int(settings["household_size"])
    ward_slug = settings.get("ward_profile")
    start, end = period_bounds(settings)
    first_month = start.isoformat()[:7]
    end_month = end.isoformat()[:7]
    # Kui periood lõpeb keset kuud (nt 10.11), siis see kuu veel täielikult
    # ei kuulu; kui kuu viimase päevaga, kuulub.
    if end >= month_bounds(end_month)[1]:
        last_month = end_month
    else:
        last_month = previous_month(end_month)

    # Periood katab täiskuud: november 2026 – oktoober 2027.
    months_list = []
    cursor = first_month
    while cursor <= last_month:
        months_list.append(cursor)
        cursor = next_month(cursor)
    if not months_list:
        months_list = [first_month]
    month_set = set(months_list)
    placeholders = ",".join("?" for _ in months_list)

    months: dict[str, dict] = {}
    income: dict[str, dict] = {}
    income_total = Decimal("0")
    transfers: list[dict] = []
    paid_total = Decimal("0")

    for profile, conn in _connections(root):
        registry = db.category_map(conn)
        is_ward = bool(ward_slug) and profile.slug == ward_slug

        rows = conn.execute(
            f"SELECT * FROM transactions WHERE month IN ({placeholders})",
            months_list,
        ).fetchall()

        for row in rows:
            category = registry.get(row["category"])

            if category is not None and category.kind is not Kind.EXPENSE:
                if (
                    is_ward
                    and category.kind in (Kind.INCOME, Kind.TRANSFER)
                    and row["direction"] == "K"
                ):
                    name = row["category"]
                    entry = income.setdefault(
                        name, {"name": name, "total": Decimal("0"), "count": 0}
                    )
                    entry["total"] += db.from_cents(row["amount_cents"])
                    entry["count"] += 1
                continue

            if category is None and row["direction"] == "K":
                continue

            mode = "direct" if is_ward else _effective_share(row["share_mode"], category)
            amount = db.from_cents(row["amount_cents"])
            if row["direction"] == "K":
                amount = -amount

            entry = months.setdefault(
                row["month"],
                {
                    "month": row["month"],
                    "label": db.month_label(row["month"]),
                    "shared": Decimal("0"),
                    "direct_ward": Decimal("0"),
                    "direct_others": Decimal("0"),
                },
            )
            if mode == "shared":
                entry["shared"] += amount
            elif mode == "direct":
                if is_ward:
                    entry["direct_ward"] += amount
                else:
                    entry["direct_others"] += amount

        if is_ward:
            # Ülekanded loetakse katmise kuu järgi; viimase kuu eest tehtud
            # ülekanne võib olla juba järgmises kuus.
            payment_months = months_list + [next_month(last_month)]
            payment_placeholders = ",".join("?" for _ in payment_months)
            payment_rows = conn.execute(
                f"SELECT * FROM transactions WHERE month IN ({payment_placeholders})",
                payment_months,
            ).fetchall()
            for row in payment_rows:
                category = registry.get(row["category"])
                if (
                    category is None
                    or category.kind is not Kind.TRANSFER
                    or row["direction"] != "D"
                ):
                    continue
                covered = row["covers_month"] or previous_month(row["month"])
                if covered not in month_set:
                    continue
                amount = db.from_cents(row["amount_cents"])
                paid_total += amount
                transfers.append(
                    {
                        "date": row["tx_date"],
                        "month": row["month"],
                        "covers": covered,
                        "counterparty": row["counterparty"],
                        "description": row["description"],
                        "amount": str(amount),
                    }
                )

    month_rows = []
    expense_total = Decimal("0")
    transfer_grand_total = Decimal("0")
    shared_total = Decimal("0")
    direct_total = Decimal("0")
    direct_ward_total = Decimal("0")
    for key in sorted(months):
        data = months[key]
        share = (data["shared"] / size).quantize(Decimal("0.01")) if size else Decimal("0")
        direct_month = data["direct_ward"] + data["direct_others"]
        total = share + direct_month
        transfer = share + data["direct_others"]
        month_rows.append(
            {
                "month": key,
                "label": data["label"],
                "shared_total": str(data["shared"]),
                "ward_share": str(share),
                "direct": str(direct_month),
                "direct_ward": str(data["direct_ward"]),
                "direct_others": str(data["direct_others"]),
                "transfer": str(transfer),
                "ward_total": str(total),
            }
        )
        shared_total += data["shared"]
        direct_total += direct_month
        direct_ward_total += data["direct_ward"]
        expense_total += total
        transfer_grand_total += transfer

    count = len(month_rows) or 1
    for entry in income.values():
        income_total += entry["total"]

    family_base = family_values(settings)
    in_kind_month = sum(family_base.values(), Decimal("0"))
    in_kind_total = in_kind_month * len(month_rows)
    cash_gap = max(Decimal("0"), expense_total - income_total)
    family_total = cash_gap + in_kind_total
    surplus = max(Decimal("0"), income_total - expense_total)

    ward = next((p for p in profiles.read_profiles(root) if p.slug == ward_slug), None)

    return {
        "period_start": start.isoformat(),
        "period_end": end.isoformat(),
        "court_note": settings.get("court_note") or "",
        "household_size": size,
        "ward": {"slug": ward.slug, "name": ward.name} if ward else None,
        "income": [
            {"name": item["name"], "total": str(item["total"]), "count": item["count"]}
            for item in sorted(income.values(), key=lambda item: -item["total"])
        ],
        "income_total": str(income_total),
        "months": month_rows,
        "months_count": len(month_rows),
        "shared_total": str(shared_total),
        "direct_total": str(direct_total),
        "expense_total": str(expense_total),
        "expense_average": str((expense_total / count).quantize(Decimal("0.01"))),
        "direct_ward_total": str(direct_ward_total),
        "transfer_total": str(transfer_grand_total),
        "family": {
            "housing": str(family_base["housing"]),
            "meals": str(family_base["meals"]),
            "laundry": str(family_base["laundry"]),
            "vehicle": str(family_base["vehicle"]),
            "in_kind_month": str(in_kind_month),
            "in_kind_total": str(in_kind_total),
            "cash_gap": str(cash_gap),
            "total": str(family_total),
            "surplus": str(surplus),
        },
        "paid_total": str(paid_total),
        "difference": str(paid_total - transfer_grand_total),
        "transfers": sorted(transfers, key=lambda item: item["date"]),
    }
