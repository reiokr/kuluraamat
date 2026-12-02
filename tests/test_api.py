"""Veebi-API leping: import, kuuvaade, kategooria muutmine."""

from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from kuluraamat.api import create_app

FIXTURE = Path(__file__).parent / "fixtures" / "statement.csv"


@pytest.fixture()
def client(tmp_path):
    app = create_app(tmp_path / "data")
    with TestClient(app) as test_client:
        test_client.put("/api/settings", json={"family_names": ["maasikas"]})
        yield test_client


def upload(client, path: Path = FIXTURE):
    with path.open("rb") as handle:
        return client.post(
            "/api/import", files={"file": (path.name, handle, "text/csv")}
        )


def test_health(client) -> None:
    response = client.get("/api/health")
    assert response.status_code == 200
    assert response.json()["ok"] is True


def test_index_is_served(client) -> None:
    response = client.get("/")
    assert response.status_code == 200
    assert "Kuluraamat" in response.text


def test_import_and_month(client) -> None:
    response = upload(client)
    assert response.status_code == 200
    payload = response.json()
    assert payload["new"] == 70
    assert payload["reconciled"] is True
    assert payload["bank"] == "Swedbank"
    assert payload["profile"] == "swedbank"
    assert payload["check_count"] == 3
    assert payload["unreviewed"] == 0
    assert payload["month"] == "2026-11"
    assert payload["month_label"] == "November 2026"

    months = client.get("/api/months").json()
    assert months[0]["expense_total"] == "1440.84"

    detail = client.get("/api/months/2026-11").json()
    assert detail["summary"]["income_total"] == "874.49"
    assert detail["unreviewed"] == 0
    assert detail["balances"]["closing"] == "798.03"
    assert detail["imports"][0]["bank"] == "Swedbank"


def test_reimport_is_reported(client) -> None:
    upload(client)
    payload = upload(client).json()

    assert payload["already_imported"] is True
    assert payload["new"] == 0


def test_transactions_endpoint(client) -> None:
    upload(client)
    rows = client.get("/api/transactions", params={"month": "2026-11"}).json()
    assert len(rows) == 70

    groceries = client.get(
        "/api/transactions", params={"month": "2026-11", "category": "Toidukaubad"}
    ).json()
    assert len(groceries) == 11
    assert all(row["category"] == "Toidukaubad" for row in groceries)

    search = client.get("/api/transactions", params={"q": "prisma"}).json()
    assert len(search) >= 2


def test_patch_category(client) -> None:
    upload(client)
    row = client.get("/api/transactions", params={"month": "2026-11"}).json()[0]

    response = client.patch(
        f"/api/transactions/{row['id']}", json={"category": "Muu tulu"}
    )

    assert response.status_code == 200
    assert response.json()["category"] == "Muu tulu"
    assert response.json()["source"] == "manual"


def test_patch_category_validation(client) -> None:
    upload(client)
    row = client.get("/api/transactions").json()[0]

    bad = client.patch(f"/api/transactions/{row['id']}", json={"category": "Olematu"})
    assert bad.status_code == 400

    missing = client.patch("/api/transactions/99999", json={"category": "Toidukaubad"})
    assert missing.status_code == 404


def test_bad_month_format(client) -> None:
    assert client.get("/api/months/2026-13").status_code == 400
    assert client.get("/api/months/november").status_code == 400


def test_bad_file_returns_400(client) -> None:
    response = client.post(
        "/api/import",
        files={"file": ("broken.csv", b"see ei ole csv", "text/csv")},
    )
    assert response.status_code == 400
    assert "puuduvad veerud" in response.json()["detail"]


def test_categories_endpoint(client) -> None:
    categories = client.get("/api/categories").json()
    names = {category["name"] for category in categories}

    assert "Toidukaubad" in names
    assert "Ülekanne pereliikmega" in names
    assert "Säästmine (ümardus)" in names
    assert all("kind" in category for category in categories)


def test_profiles_endpoints(client) -> None:
    profiles = client.get("/api/profiles").json()
    assert len(profiles) == 1
    assert profiles[0]["slug"] == "mina"

    created = client.post("/api/profiles", json={"name": "Külaline"}).json()
    assert created["slug"] == "kulaline"
    assert len(client.get("/api/profiles").json()) == 2

    assert client.delete(f"/api/profiles/{created['slug']}").status_code == 200
    assert len(client.get("/api/profiles").json()) == 1


def test_profiles_are_isolated(client) -> None:
    other = client.post("/api/profiles", json={"name": "Teine"}).json()
    upload(client)

    assert len(client.get("/api/months").json()) == 1
    assert client.get("/api/months", params={"profile": other["slug"]}).json() == []


def test_unknown_profile(client) -> None:
    response = client.get("/api/months", params={"profile": "olematu"})
    assert response.status_code == 404


def test_last_profile_cannot_be_deleted(client) -> None:
    slug = client.get("/api/profiles").json()[0]["slug"]
    response = client.delete(f"/api/profiles/{slug}")
    assert response.status_code == 400


def test_rules_endpoints(client) -> None:
    created = client.post(
        "/api/rules", json={"pattern": "K-Rauta", "category": "Kodu & remont"}
    ).json()
    assert created["pattern"] == "k rauta"

    rules = client.get("/api/rules").json()
    assert len(rules) == 1

    assert client.delete(f"/api/rules/{created['id']}").status_code == 200
    assert client.get("/api/rules").json() == []


def test_rule_validation(client) -> None:
    assert (
        client.post("/api/rules", json={"pattern": "x", "category": "Olematu"}).status_code
        == 400
    )
    assert (
        client.post("/api/rules", json={"pattern": "", "category": "Toidukaubad"}).status_code
        == 422
    )


def test_learned_rule_is_used_on_import(client) -> None:
    client.post(
        "/api/rules",
        json={"pattern": "opencode", "category": "Muu tulu", "field": "counterparty"},
    )
    upload(client)

    rows = client.get("/api/transactions", params={"q": "OPENCODE"}).json()
    card = next(row for row in rows if row["amount"] == "9.10")
    assert card["category"] == "Muu tulu"


def test_transactions_expose_suggested_pattern(client) -> None:
    upload(client)
    rows = client.get("/api/transactions", params={"q": "K-Rauta"}).json()
    card = next(row for row in rows if row["counterparty"].startswith("K-Rauta"))
    assert card["suggested_pattern"] == "k rauta"


def test_budget_endpoints(client) -> None:
    upload(client)

    response = client.put("/api/budgets/Toidukaubad", json={"amount": "300,00"})
    assert response.status_code == 200
    assert response.json()["amount"] == "300.00"

    assert client.get("/api/budgets").json() == [
        {"category": "Toidukaubad", "amount": "300.00"}
    ]

    detail = client.get("/api/months/2026-11").json()
    assert detail["budgets"]["items"][0]["spent"] == "209.75"

    assert client.put("/api/budgets/Üüritulu", json={"amount": "100"}).status_code == 400
    assert client.put("/api/budgets/Toidukaubad", json={"amount": "ei ole"}).status_code == 400

    assert client.put("/api/budgets/Toidukaubad", json={"amount": "0"}).json()["amount"] is None
    assert client.get("/api/budgets").json() == []


def test_manual_transaction_endpoints(client) -> None:
    upload(client)

    created = client.post(
        "/api/transactions",
        json={
            "date": "2026-11-15",
            "direction": "D",
            "amount": "12,50",
            "category": "Toidukaubad",
            "counterparty": "Turg",
            "description": "värske kala",
        },
    )
    assert created.status_code == 200
    assert created.json()["source"] == "manual"

    detail = client.get("/api/months/2026-11").json()
    assert detail["summary"]["expense_total"] == "1453.34"
    assert detail["transaction_count"] == 71

    tx_id = created.json()["id"]
    assert client.delete(f"/api/transactions/{tx_id}").status_code == 200
    assert client.get("/api/months/2026-11").json()["transaction_count"] == 70


def test_manual_transaction_validation(client) -> None:
    upload(client)

    base = {
        "date": "2026-11-15",
        "direction": "D",
        "amount": "10",
        "category": "Toidukaubad",
    }

    assert (
        client.post("/api/transactions", json={**base, "category": "Üüritulu"}).status_code
        == 400
    )
    assert (
        client.post("/api/transactions", json={**base, "date": "15.11.2026"}).status_code
        == 400
    )
    assert (
        client.post("/api/transactions", json={**base, "amount": "kakssada"}).status_code
        == 400
    )


def test_imported_transaction_delete_is_refused(client) -> None:
    upload(client)
    tx = client.get("/api/transactions").json()[0]

    assert client.delete(f"/api/transactions/{tx['id']}").status_code == 400


def test_export_endpoint(client) -> None:
    upload(client)

    response = client.get("/api/months/2026-11/export.csv")

    assert response.status_code == 200
    assert "text/csv" in response.headers["content-type"]
    assert "attachment" in response.headers["content-disposition"]
    assert response.text.startswith("\ufeff")
    assert len(response.text.strip().splitlines()) == 71


def test_category_rename_endpoint(client) -> None:
    upload(client)

    response = client.put("/api/categories/Toidukaubad", json={"name": "Söök ja jook"})
    assert response.status_code == 200

    detail = client.get("/api/months/2026-11").json()
    assert any(line["name"] == "Söök ja jook" for line in detail["summary"]["expense"])

    conflict = client.put("/api/categories/Söök ja jook", json={"name": "Kodu & remont"})
    assert conflict.status_code == 400


def test_category_merge_endpoint(client) -> None:
    upload(client)

    response = client.post(
        "/api/categories/Tarkvara/merge", json={"target": "Tehnika & seadmed"}
    )
    assert response.status_code == 200
    assert response.json()["moved"] == 1

    names = [category["name"] for category in client.get("/api/categories").json()]
    assert "Tarkvara" not in names

    wrong_kind = client.post(
        "/api/categories/Toidukaubad/merge", json={"target": "Üüritulu"}
    )
    assert wrong_kind.status_code == 400


def test_category_create_endpoint(client) -> None:
    response = client.post(
        "/api/categories", json={"name": "Lemmikloomad", "kind": "expense"}
    )
    assert response.status_code == 200
    assert response.json()["name"] == "Lemmikloomad"

    names = [category["name"] for category in client.get("/api/categories").json()]
    assert "Lemmikloomad" in names

    duplicate = client.post(
        "/api/categories", json={"name": "lemmikloomad", "kind": "expense"}
    )
    assert duplicate.status_code == 400

    invalid = client.post("/api/categories", json={"name": "X", "kind": "vale"})
    assert invalid.status_code == 422


def test_manual_transaction_share_mode(client) -> None:
    upload(client)

    response = client.post(
        "/api/transactions",
        json={
            "date": "2026-11-30",
            "direction": "D",
            "amount": "5",
            "category": "Kodu & remont",
            "counterparty": "Test-TV",
            "share_mode": "shared",
        },
    )

    assert response.status_code == 200
    row = next(
        item
        for item in client.get("/api/transactions").json()
        if item["counterparty"] == "Test-TV"
    )
    assert row["share_mode"] == "shared"


def test_manual_transaction_to_other_profile_with_receipt(client) -> None:
    upload(client)
    other = client.post("/api/profiles", json={"name": "Mari"}).json()

    response = client.post(
        "/api/transactions",
        params={"profile": other["slug"]},
        json={
            "date": "2026-11-30",
            "direction": "D",
            "amount": "24,99",
            "category": "Rõivad & jalatsid",
            "counterparty": "Magaziin",
            "description": "sularaha, jalatsid",
            "receipt": "tšekk 123, 02.12.2026",
        },
    )

    assert response.status_code == 200

    rows = client.get("/api/transactions", params={"profile": other["slug"]}).json()
    assert len(rows) == 1
    assert rows[0]["receipt"] == "tšekk 123, 02.12.2026"
    assert rows[0]["category"] == "Rõivad & jalatsid"

    # Põhiprofiili see kanne ei lähe.
    default_rows = client.get("/api/transactions").json()
    assert len(default_rows) == 70
    assert all(row["counterparty"] != "Magaziin" or row["source"] == "rule" for row in default_rows)


def test_attachment_endpoints(client) -> None:
    upload(client)
    tx = client.get("/api/transactions").json()[0]
    png = (
        b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01"
        b"\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\rIDATx\x9cc\xf8\xcf"
        b"\xc0P\x0f\x00\x04\x85\x01\x80\x84\xa9\x8c!\x00\x00\x00\x00IEND\xaeB`\x82"
    )

    response = client.post(
        f"/api/transactions/{tx['id']}/attachments",
        files={"file": ("tsekk.png", png, "image/png")},
    )
    assert response.status_code == 200
    attachment_id = response.json()["id"]

    rows = client.get("/api/transactions").json()
    row = next(item for item in rows if item["id"] == tx["id"])
    assert [item["filename"] for item in row["attachments"]] == ["tsekk.png"]

    download = client.get(f"/api/attachments/{attachment_id}")
    assert download.status_code == 200
    assert download.content == png

    assert client.delete(f"/api/attachments/{attachment_id}").status_code == 200
    assert client.get(f"/api/attachments/{attachment_id}").status_code == 404


def test_attachment_rejects_unknown_type(client) -> None:
    upload(client)
    tx = client.get("/api/transactions").json()[0]

    response = client.post(
        f"/api/transactions/{tx['id']}/attachments",
        files={"file": ("fail.exe", b"x", "application/octet-stream")},
    )

    assert response.status_code == 400
