"""FastAPI rakendus: profiilid, JSON API ja staatiline veebivaade."""

from __future__ import annotations

import re
import uuid
from dataclasses import asdict
from datetime import date
from decimal import Decimal, InvalidOperation
from pathlib import Path

from fastapi import Depends, FastAPI, File, HTTPException, Query, Response, UploadFile
from fastapi.responses import FileResponse
from fastapi.staticfiles import StaticFiles
from pydantic import BaseModel, Field

from . import db, household, profiles
from .model import Direction
from .parse import ParseError

WEB_DIR = Path(__file__).resolve().parent.parent / "web"
_MONTH_RE = re.compile(r"^\d{4}-(0[1-9]|1[0-2])$")

ALLOWED_EXTENSIONS = {".jpg", ".jpeg", ".png", ".webp", ".heic", ".pdf"}
MAX_ATTACHMENT_SIZE = 10 * 1024 * 1024
ATTACHMENTS_DIR = "attachments"


class CategoryUpdate(BaseModel):
    category: str = Field(min_length=1, max_length=80)


class ProfileCreate(BaseModel):
    name: str = Field(min_length=1, max_length=60)


class RuleCreate(BaseModel):
    pattern: str = Field(min_length=1, max_length=120)
    category: str = Field(min_length=1, max_length=80)
    field: str = "both"
    apply_existing: bool = True


class BudgetUpdate(BaseModel):
    amount: str = Field(default="0", max_length=20)


class CategoryRename(BaseModel):
    name: str = Field(min_length=1, max_length=80)


class CategoryCreate(BaseModel):
    name: str = Field(min_length=1, max_length=80)
    kind: str = Field(pattern="^(expense|income|transfer|savings)$")


class CategoryMerge(BaseModel):
    target: str = Field(min_length=1, max_length=80)


class ShareUpdate(BaseModel):
    mode: str = Field(pattern="^(shared|direct|excluded|inherit)$")


class SettingsUpdate(BaseModel):
    household_size: int | None = None
    ward_profile: str | None = None
    period_start: str | None = None
    housing_value: float | None = None
    meals_value: float | None = None
    laundry_value: float | None = None
    vehicle_value: float | None = None
    court_note: str | None = None
    family_names: list[str] | None = None


class ManualTransaction(BaseModel):
    date: str = Field(min_length=10, max_length=10)
    direction: str = Field(pattern="^[DK]$")
    amount: str = Field(min_length=1, max_length=20)
    category: str = Field(min_length=1, max_length=80)
    counterparty: str = Field(default="", max_length=120)
    description: str = Field(default="", max_length=200)
    receipt: str = Field(default="", max_length=120)
    share_mode: str = Field(default="inherit", pattern="^(inherit|shared|direct|excluded)$")


def _check_month(month: str) -> str:
    if not _MONTH_RE.match(month):
        raise HTTPException(status_code=400, detail="Kuu formaat peab olema YYYY-MM")
    return month


def create_app(data_dir: str | Path | None = None) -> FastAPI:
    root = (
        Path(data_dir).expanduser().resolve()
        if data_dir
        else db.DEFAULT_DATA_DIR.expanduser()
    )
    root.mkdir(parents=True, exist_ok=True)
    profiles.ensure_default(root)
    household.union_categories(root)
    household.sync_family_names(root)

    app = FastAPI(
        title="Kuluraamat",
        description="Panga kuu väljavõttest tulud, kulud ja liikumised.",
        docs_url="/api/docs",
        openapi_url="/api/openapi.json",
    )

    def get_db(profile: str | None = Query(default=None)):
        slug = profile or profiles.default_slug(root)
        if profiles.get_profile(root, slug) is None:
            raise HTTPException(status_code=404, detail=f"Profiili {slug} ei ole")
        conn = db.connect(profiles.db_path(root, slug))
        try:
            yield conn
        finally:
            conn.close()

    def active_slug(profile: str | None) -> str:
        return profile or profiles.default_slug(root)

    @app.get("/api/health")
    def health() -> dict:
        return {
            "ok": True,
            "data_dir": str(root),
            "profiles": len(profiles.read_profiles(root)),
        }

    # --- profiilid ---

    @app.get("/api/profiles")
    def list_profiles() -> list[dict]:
        return [asdict(profile) for profile in profiles.read_profiles(root)]

    @app.post("/api/profiles")
    def create_profile(body: ProfileCreate, profile: str | None = None) -> dict:
        try:
            created = profiles.create_profile(root, body.name)
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc

        try:
            household.copy_categories(root, active_slug(profile), created.slug)
        except (KeyError, OSError):
            pass

        created_conn = db.connect(profiles.db_path(root, created.slug))
        try:
            db.set_family_names(
                created_conn, household.read_settings(root).get("family_names") or []
            )
        finally:
            created_conn.close()

        return asdict(created)

    @app.delete("/api/profiles/{slug}")
    def delete_profile(slug: str) -> dict:
        try:
            profiles.delete_profile(root, slug)
        except KeyError as exc:
            raise HTTPException(status_code=404, detail=str(exc)) from exc
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc
        return {"deleted": slug}

    # --- kuud ---

    @app.get("/api/months")
    def months(conn=Depends(get_db)) -> list[dict]:
        return db.list_months(conn)

    @app.get("/api/months/{month}")
    def month_detail(month: str, conn=Depends(get_db)) -> dict:
        return db.month_detail(conn, _check_month(month))

    @app.get("/api/months/{month}/export.csv")
    def export_month(month: str, conn=Depends(get_db)) -> Response:
        _check_month(month)
        return Response(
            content=db.export_month_csv(conn, month),
            media_type="text/csv; charset=utf-8",
            headers={
                "Content-Disposition": f'attachment; filename="kuluraamat-{month}.csv"'
            },
        )

    # --- tehingud ---

    @app.get("/api/transactions")
    def transactions(
        month: str | None = None,
        category: str | None = None,
        review: bool | None = None,
        q: str | None = None,
        conn=Depends(get_db),
    ) -> list[dict]:
        if month:
            _check_month(month)
        return db.list_transactions(
            conn, month=month, category=category, review=review, search=q
        )

    @app.patch("/api/transactions/{tx_id}")
    def patch_transaction(
        tx_id: int, body: CategoryUpdate, conn=Depends(get_db)
    ) -> dict:
        try:
            return db.update_category(conn, tx_id, body.category)
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc
        except KeyError as exc:
            raise HTTPException(status_code=404, detail=str(exc)) from exc

    @app.post("/api/transactions")
    def create_transaction(body: ManualTransaction, conn=Depends(get_db)) -> dict:
        try:
            day = date.fromisoformat(body.date)
        except ValueError as exc:
            raise HTTPException(
                status_code=400, detail="Kuupäev peab olema kujul AAAA-KK-PP"
            ) from exc

        try:
            amount = Decimal(body.amount.replace(",", ".").strip())
        except InvalidOperation as exc:
            raise HTTPException(status_code=400, detail="Summa ei ole number") from exc

        try:
            return db.add_manual_transaction(
                conn,
                day=day,
                direction=Direction(body.direction),
                amount=amount,
                category=body.category,
                counterparty=body.counterparty,
                description=body.description,
                share_mode=body.share_mode,
                receipt=body.receipt,
            )
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc

    @app.delete("/api/transactions/{tx_id}")
    def delete_transaction(tx_id: int, conn=Depends(get_db)) -> dict:
        files = []
        try:
            for attachment in db.attachments_for(conn, tx_id):
                files.append(db.get_attachment(conn, attachment["id"])["stored_name"])
            db.delete_manual_transaction(conn, tx_id)
        except KeyError as exc:
            raise HTTPException(status_code=404, detail=str(exc)) from exc
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc

        for stored_name in files:
            (root / ATTACHMENTS_DIR / stored_name).unlink(missing_ok=True)
        return {"deleted": tx_id}

    # --- kategooriad ja reeglid ---

    @app.get("/api/categories")
    def get_categories(conn=Depends(get_db)) -> list[dict]:
        return db.categories(conn)

    @app.post("/api/categories")
    def create_category(
        body: CategoryCreate,
        profile: str | None = None,
        conn=Depends(get_db),
    ) -> dict:
        try:
            created = db.create_category(conn, body.name, body.kind)
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc
        household.sync_category(
            root, active_slug(profile), db.create_category, body.name, body.kind
        )
        return created

    @app.put("/api/categories/{name}")
    def rename_category(
        name: str,
        body: CategoryRename,
        profile: str | None = None,
        conn=Depends(get_db),
    ) -> dict:
        try:
            renamed = db.rename_category(conn, name, body.name)
        except KeyError as exc:
            raise HTTPException(status_code=404, detail=str(exc)) from exc
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc
        household.sync_category(
            root, active_slug(profile), db.rename_category, name, body.name
        )
        return renamed

    @app.post("/api/categories/{name}/merge")
    def merge_category(
        name: str,
        body: CategoryMerge,
        profile: str | None = None,
        conn=Depends(get_db),
    ) -> dict:
        try:
            merged = db.merge_category(conn, name, body.target)
        except KeyError as exc:
            raise HTTPException(status_code=404, detail=str(exc)) from exc
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc
        household.sync_category(
            root, active_slug(profile), db.merge_category, name, body.target
        )
        return merged

    @app.put("/api/categories/{name}/share")
    def set_category_share(
        name: str,
        body: ShareUpdate,
        profile: str | None = None,
        conn=Depends(get_db),
    ) -> dict:
        try:
            result = db.set_category_share(conn, name, body.mode)
        except KeyError as exc:
            raise HTTPException(status_code=404, detail=str(exc)) from exc
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc
        household.sync_category(
            root, active_slug(profile), db.set_category_share, name, body.mode
        )
        return result

    @app.put("/api/transactions/{tx_id}/share")
    def set_transaction_share(tx_id: int, body: ShareUpdate, conn=Depends(get_db)) -> dict:
        try:
            return db.update_share_mode(conn, tx_id, body.mode)
        except KeyError as exc:
            raise HTTPException(status_code=404, detail=str(exc)) from exc
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc

    # --- manused ---------------------------------------------------------

    @app.post("/api/transactions/{tx_id}/attachments")
    async def upload_attachment(
        tx_id: int, file: UploadFile = File(...), conn=Depends(get_db)
    ) -> dict:
        filename = file.filename or "tsekk"
        extension = Path(filename).suffix.lower()
        if extension not in ALLOWED_EXTENSIONS:
            raise HTTPException(
                status_code=400, detail="Lubatud on pildid (jpg, png, webp) ja PDF"
            )

        raw = await file.read()
        if not raw:
            raise HTTPException(status_code=400, detail="Fail on tühi")
        if len(raw) > MAX_ATTACHMENT_SIZE:
            raise HTTPException(status_code=400, detail="Fail on liiga suur (max 10 MB)")

        folder = root / ATTACHMENTS_DIR
        folder.mkdir(parents=True, exist_ok=True)
        stored_name = f"{uuid.uuid4().hex}{extension}"
        (folder / stored_name).write_bytes(raw)

        try:
            return db.add_attachment(
                conn,
                tx_id,
                filename,
                stored_name,
                file.content_type or "application/octet-stream",
                len(raw),
            )
        except KeyError as exc:
            (folder / stored_name).unlink(missing_ok=True)
            raise HTTPException(status_code=404, detail=str(exc)) from exc

    @app.get("/api/attachments/{attachment_id}")
    def download_attachment(attachment_id: int, conn=Depends(get_db)):
        try:
            attachment = db.get_attachment(conn, attachment_id)
        except KeyError as exc:
            raise HTTPException(status_code=404, detail=str(exc)) from exc

        path = root / ATTACHMENTS_DIR / attachment["stored_name"]
        if not path.exists():
            raise HTTPException(status_code=404, detail="Fail on kadunud")
        return FileResponse(path, media_type=attachment["content_type"])

    @app.delete("/api/attachments/{attachment_id}")
    def remove_attachment(attachment_id: int, conn=Depends(get_db)) -> dict:
        try:
            attachment = db.delete_attachment(conn, attachment_id)
        except KeyError as exc:
            raise HTTPException(status_code=404, detail=str(exc)) from exc
        (root / ATTACHMENTS_DIR / attachment["stored_name"]).unlink(missing_ok=True)
        return {"deleted": attachment_id}

    # --- leibkond ja eestkoste ---

    @app.get("/api/settings")
    def get_settings() -> dict:
        return household.read_settings(root)

    @app.put("/api/settings")
    def put_settings(body: SettingsUpdate) -> dict:
        changes = body.model_dump(exclude_unset=True)
        try:
            settings = household.write_settings(root, **changes)
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc
        household.sync_family_names(root, reclassify="family_names" in changes)
        return settings

    @app.get("/api/guardianship/month")
    def guardianship_month(month: str) -> dict:
        return household.month_summary(root, _check_month(month))

    @app.get("/api/guardianship/period")
    def guardianship_period() -> dict:
        return household.period_summary(root)

    @app.get("/api/rules")
    def rules(conn=Depends(get_db)) -> list[dict]:
        return db.list_rules(conn)

    @app.post("/api/rules")
    def create_rule(body: RuleCreate, conn=Depends(get_db)) -> dict:
        try:
            return db.create_rule(
                conn,
                pattern=body.pattern,
                category=body.category,
                field=body.field,
                apply_existing=body.apply_existing,
            )
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc

    @app.delete("/api/rules/{rule_id}")
    def delete_rule(rule_id: int, conn=Depends(get_db)) -> dict:
        try:
            db.delete_rule(conn, rule_id)
        except KeyError as exc:
            raise HTTPException(status_code=404, detail=str(exc)) from exc
        return {"deleted": rule_id}

    # --- eelarved ---

    @app.get("/api/budgets")
    def budgets(conn=Depends(get_db)) -> list[dict]:
        return db.list_budgets(conn)

    @app.put("/api/budgets/{category}")
    def put_budget(category: str, body: BudgetUpdate, conn=Depends(get_db)) -> dict:
        raw = (body.amount or "").replace(",", ".").strip()
        try:
            amount = Decimal(raw or "0")
        except InvalidOperation as exc:
            raise HTTPException(status_code=400, detail="Summa ei ole number") from exc
        try:
            return db.set_budget(conn, category, amount)
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc

    # --- import ---

    @app.get("/api/imports")
    def imports(conn=Depends(get_db)) -> list[dict]:
        return db.list_imports(conn)

    @app.post("/api/import")
    async def upload(
        file: UploadFile = File(...), conn=Depends(get_db)
    ) -> dict:
        raw = await file.read()
        if not raw:
            raise HTTPException(status_code=400, detail="Fail on tühi")
        try:
            result = db.import_bytes(conn, raw, file.filename or "statement.csv")
        except ParseError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc

        payload = asdict(result)
        payload["month_label"] = db.month_label(result.month) if result.month else None
        return payload

    if WEB_DIR.exists():
        app.mount("/", StaticFiles(directory=WEB_DIR, html=True), name="web")

    return app
