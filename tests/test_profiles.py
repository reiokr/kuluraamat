"""Profiilid: register, migreerimine ja eraldatus."""

from pathlib import Path

import pytest

from kuluraamat import profiles


def test_ensure_default_creates_first_profile(tmp_path) -> None:
    profile = profiles.ensure_default(tmp_path)

    assert profile.name == "Mina"
    assert profile.slug == "mina"
    assert (tmp_path / "profiles.json").exists()
    assert profiles.default_slug(tmp_path) == "mina"


def test_ensure_default_is_idempotent(tmp_path) -> None:
    first = profiles.ensure_default(tmp_path)
    second = profiles.ensure_default(tmp_path)

    assert first.slug == second.slug
    assert len(profiles.read_profiles(tmp_path)) == 1


def test_legacy_database_is_migrated(tmp_path) -> None:
    legacy = tmp_path / "kuluraamat.sqlite3"
    legacy.write_bytes(b"fake sqlite")

    profile = profiles.ensure_default(tmp_path)

    assert not legacy.exists()
    assert profiles.db_path(tmp_path, profile.slug).read_bytes() == b"fake sqlite"


def test_duplicate_names_get_unique_slugs(tmp_path) -> None:
    first = profiles.create_profile(tmp_path, "Mari")
    second = profiles.create_profile(tmp_path, "Mari")

    assert first.slug == "mari"
    assert second.slug == "mari-2"


def test_slugify_estonian_characters() -> None:
    assert profiles.slugify("Märt Õun") == "mart-oun"
    assert profiles.slugify("  ") == "profiil"


def test_delete_profile_removes_database(tmp_path) -> None:
    keep = profiles.create_profile(tmp_path, "Mina")
    drop = profiles.create_profile(tmp_path, "Külaline")
    database = profiles.db_path(tmp_path, drop.slug)
    database.write_bytes(b"x")

    profiles.delete_profile(tmp_path, drop.slug)

    assert not database.exists()
    assert [p.slug for p in profiles.read_profiles(tmp_path)] == [keep.slug]


def test_last_profile_cannot_be_deleted(tmp_path) -> None:
    profile = profiles.create_profile(tmp_path, "Ainus")

    with pytest.raises(ValueError):
        profiles.delete_profile(tmp_path, profile.slug)


def test_delete_unknown_profile(tmp_path) -> None:
    with pytest.raises(KeyError):
        profiles.delete_profile(tmp_path, "olematu")


def test_profiles_are_stored_separately(tmp_path) -> None:
    a = profiles.create_profile(tmp_path, "A")
    b = profiles.create_profile(tmp_path, "B")

    assert profiles.db_path(tmp_path, a.slug) != profiles.db_path(tmp_path, b.slug)
