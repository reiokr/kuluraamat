"""Profiilid: iga profiil on oma andmebaas samas kaustas.

Profiilid hoitakse `profiles.json` failis, andmed `<slug>.sqlite3` failides.
Nii ei saa ühe profiili päringud teise andmeid näha isegi kogemata.
"""

from __future__ import annotations

import json
import re
import unicodedata
from dataclasses import asdict, dataclass
from datetime import datetime, timezone
from pathlib import Path

PROFILES_FILE = "profiles.json"
LEGACY_DB = "kuluraamat.sqlite3"
DEFAULT_NAME = "Mina"


@dataclass(slots=True)
class Profile:
    slug: str
    name: str
    created_at: str


def _now() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def slugify(name: str) -> str:
    decomposed = unicodedata.normalize("NFKD", name)
    ascii_name = "".join(ch for ch in decomposed if not unicodedata.combining(ch))
    slug = re.sub(r"[^a-z0-9]+", "-", ascii_name.lower()).strip("-")
    return slug[:40] or "profiil"


def _registry(data_dir: Path) -> Path:
    return data_dir / PROFILES_FILE


def read_profiles(data_dir: str | Path) -> list[Profile]:
    path = _registry(Path(data_dir).expanduser())
    if not path.exists():
        return []
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return []
    profiles = []
    for item in payload if isinstance(payload, list) else []:
        try:
            profiles.append(
                Profile(
                    slug=str(item["slug"]),
                    name=str(item["name"]),
                    created_at=str(item.get("created_at", _now())),
                )
            )
        except (KeyError, TypeError):
            continue
    return profiles


def _write_profiles(data_dir: Path, profiles: list[Profile]) -> None:
    data_dir.mkdir(parents=True, exist_ok=True)
    _registry(data_dir).write_text(
        json.dumps([asdict(profile) for profile in profiles], ensure_ascii=False, indent=2),
        encoding="utf-8",
    )


def db_path(data_dir: str | Path, slug: str) -> Path:
    return Path(data_dir).expanduser() / f"{slug}.sqlite3"


def get_profile(data_dir: str | Path, slug: str) -> Profile | None:
    return next((p for p in read_profiles(data_dir) if p.slug == slug), None)


def create_profile(data_dir: str | Path, name: str) -> Profile:
    data_dir = Path(data_dir).expanduser()
    name = name.strip()
    if not name:
        raise ValueError("Profiili nimi ei tohi olla tühi")

    profiles = read_profiles(data_dir)
    base = slugify(name)
    slug = base
    index = 2
    while any(profile.slug == slug for profile in profiles):
        slug = f"{base}-{index}"
        index += 1

    profile = Profile(slug=slug, name=name, created_at=_now())
    profiles.append(profile)
    _write_profiles(data_dir, profiles)
    return profile


def delete_profile(data_dir: str | Path, slug: str) -> None:
    data_dir = Path(data_dir).expanduser()
    profiles = read_profiles(data_dir)
    if not any(profile.slug == slug for profile in profiles):
        raise KeyError(f"Profiili {slug} ei ole")
    if len(profiles) == 1:
        raise ValueError("Viimast profiili ei saa kustutada")

    _write_profiles(data_dir, [p for p in profiles if p.slug != slug])

    target = db_path(data_dir, slug)
    for suffix in ("", "-wal", "-shm"):
        Path(str(target) + suffix).unlink(missing_ok=True)


def default_slug(data_dir: str | Path) -> str:
    profiles = read_profiles(data_dir)
    if not profiles:
        return ensure_default(data_dir).slug
    return profiles[0].slug


def ensure_default(data_dir: str | Path) -> Profile:
    """Tagab, et vähemalt üks profiil on olemas.

    Kui vana ühe failiga andmebaas on juba olemas, teisaldatakse see esimese
    profiili alla — kasutaja imporditud kuud ei lähe kaduma.
    """
    data_dir = Path(data_dir).expanduser()
    profiles = read_profiles(data_dir)
    if profiles:
        return profiles[0]

    profile = create_profile(data_dir, DEFAULT_NAME)
    legacy = data_dir / LEGACY_DB
    if legacy.exists():
        legacy.rename(db_path(data_dir, profile.slug))
    return profile
