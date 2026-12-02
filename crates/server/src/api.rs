//! Axum API ja sissepakutud veebivaade.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Multipart, Path as AxumPath, Query, State};
use axum::http::{header, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use chrono::NaiveDate;
use include_dir::{include_dir, Dir};
use kuluraamat_core::db;
use kuluraamat_core::household;
use kuluraamat_core::model::Direction;
use kuluraamat_core::parse::ParseError;
use kuluraamat_core::profiles::{self, ProfileError};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tower_http::trace::TraceLayer;

static WEB: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../../web");

const ATTACHMENTS_DIR: &str = "attachments";
const MAX_ATTACHMENT_SIZE: usize = 10 * 1024 * 1024;
const ALLOWED_EXTENSIONS: [&str; 6] = [".jpg", ".jpeg", ".png", ".webp", ".heic", ".pdf"];

#[derive(Clone)]
pub struct AppState {
    pub root: Arc<PathBuf>,
}

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    detail: String,
}

impl ApiError {
    fn new(status: StatusCode, detail: impl Into<String>) -> Self {
        Self {
            status,
            detail: detail.into(),
        }
    }

    fn bad(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, detail)
    }

    fn not_found(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, detail)
    }

    fn server(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, detail)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({"detail": self.detail}))).into_response()
    }
}

impl From<db::DbError> for ApiError {
    fn from(error: db::DbError) -> Self {
        match error {
            db::DbError::NotFound(message) => Self::not_found(message),
            db::DbError::Invalid(message) => Self::bad(message),
            other => Self::server(other.to_string()),
        }
    }
}

impl From<ProfileError> for ApiError {
    fn from(error: ProfileError) -> Self {
        match error {
            ProfileError::NotFound(message) => Self::not_found(message),
            ProfileError::Invalid(message) => Self::bad(message),
            other => Self::server(other.to_string()),
        }
    }
}

impl From<household::HouseholdError> for ApiError {
    fn from(error: household::HouseholdError) -> Self {
        match error {
            household::HouseholdError::Invalid(message) => Self::bad(message),
            other => Self::server(other.to_string()),
        }
    }
}

impl From<ParseError> for ApiError {
    fn from(error: ParseError) -> Self {
        Self::bad(error.to_string())
    }
}

fn open_profile(root: &Path, profile: Option<&str>) -> Result<rusqlite::Connection, ApiError> {
    let slug = match profile {
        Some(slug) if !slug.is_empty() => slug.to_string(),
        _ => profiles::default_slug(root)?,
    };
    if profiles::get_profile(root, &slug)?.is_none() {
        return Err(ApiError::not_found(format!("Profiili {slug} ei ole")));
    }
    Ok(db::open(profiles::db_path(root, &slug))?)
}

fn check_month(month: &str) -> Result<(), ApiError> {
    let bytes = month.as_bytes();
    let valid = bytes.len() == 7
        && bytes[4] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..].iter().all(u8::is_ascii_digit)
        && (1..=12).contains(&month[5..].parse::<u32>().unwrap_or(0));
    if valid {
        Ok(())
    } else {
        Err(ApiError::bad("Kuu formaat peab olema YYYY-MM"))
    }
}

fn parse_amount(raw: &str) -> Result<Decimal, ApiError> {
    raw.trim()
        .replace(',', ".")
        .parse::<Decimal>()
        .map_err(|_| ApiError::bad("Summa ei ole number"))
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/profiles", get(list_profiles).post(create_profile))
        .route("/api/profiles/{slug}", delete(delete_profile))
        .route("/api/months", get(months))
        .route("/api/months/{month}", get(month_detail))
        .route("/api/months/{month}/export.csv", get(export_month))
        .route(
            "/api/transactions",
            get(list_transactions).post(create_transaction),
        )
        .route(
            "/api/transactions/{tx_id}",
            patch(patch_transaction).delete(delete_transaction),
        )
        .route(
            "/api/transactions/{tx_id}/share",
            put(set_transaction_share),
        )
        .route(
            "/api/transactions/{tx_id}/attachments",
            post(upload_attachment),
        )
        .route(
            "/api/attachments/{attachment_id}",
            get(download_attachment).delete(remove_attachment),
        )
        .route(
            "/api/categories",
            get(list_categories).post(create_category),
        )
        .route("/api/categories/{name}", put(rename_category))
        .route("/api/categories/{name}/merge", post(merge_category))
        .route("/api/categories/{name}/share", put(set_category_share))
        .route("/api/settings", get(get_settings).put(put_settings))
        .route("/api/guardianship/month", get(guardianship_month))
        .route("/api/guardianship/period", get(guardianship_period))
        .route("/api/rules", get(list_rules).post(create_rule))
        .route("/api/rules/{rule_id}", delete(delete_rule))
        .route("/api/budgets", get(list_budgets))
        .route("/api/budgets/{category}", put(put_budget))
        .route("/api/imports", get(list_imports))
        .route("/api/import", post(import_statement))
        .fallback(static_file)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

// --- päringud --------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ProfileQuery {
    profile: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MonthQuery {
    month: String,
}

#[derive(Debug, Deserialize)]
struct TransactionQuery {
    profile: Option<String>,
    month: Option<String>,
    category: Option<String>,
    review: Option<bool>,
    q: Option<String>,
}

async fn health(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({
        "ok": true,
        "data_dir": state.root.display().to_string(),
        "profiles": profiles::read_profiles(state.root.as_path())?.len(),
    })))
}

async fn list_profiles(
    State(state): State<AppState>,
) -> Result<Json<Vec<profiles::Profile>>, ApiError> {
    Ok(Json(profiles::read_profiles(state.root.as_path())?))
}

#[derive(Debug, Deserialize)]
struct ProfileCreate {
    name: String,
}

async fn create_profile(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    Json(body): Json<ProfileCreate>,
) -> Result<Json<profiles::Profile>, ApiError> {
    let root = state.root.as_path();
    let created = profiles::create_profile(root, &body.name)?;
    let source_slug = query
        .profile
        .unwrap_or_else(|| profiles::default_slug(root).unwrap_or_default());
    let _ = household::copy_categories(root, &source_slug, &created.slug);

    let conn = db::open(profiles::db_path(root, &created.slug))?;
    let settings = household::read_settings(root)?;
    db::rules::set_family_names(&conn, &settings.family_names)?;
    Ok(Json(created))
}

async fn delete_profile(
    State(state): State<AppState>,
    AxumPath(slug): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    profiles::delete_profile(state.root.as_path(), &slug)?;
    Ok(Json(json!({"deleted": slug})))
}

async fn months(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    Ok(Json(json!(db::reports::list_months(&conn)?)))
}

async fn month_detail(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    AxumPath(month): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    check_month(&month)?;
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    Ok(Json(db::reports::month_detail(&conn, &month)?))
}

async fn export_month(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    AxumPath(month): AxumPath<String>,
) -> Result<Response, ApiError> {
    check_month(&month)?;
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    let csv = db::transactions::export_month_csv(&conn, &month)?;
    let mut response = Response::new(Body::from(csv));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"kuluraamat-{month}.csv\""))
            .unwrap_or(HeaderValue::from_static("attachment")),
    );
    Ok(response)
}

async fn list_transactions(
    State(state): State<AppState>,
    Query(query): Query<TransactionQuery>,
) -> Result<Json<Value>, ApiError> {
    if let Some(month) = query.month.as_deref() {
        check_month(month)?;
    }
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    let filter = db::transactions::TransactionFilter {
        month: query.month.as_deref(),
        category: query.category.as_deref(),
        review: query.review,
        search: query.q.as_deref(),
        limit: 500,
    };
    Ok(Json(json!(db::transactions::list_transactions(
        &conn, &filter
    )?)))
}

#[derive(Debug, Deserialize)]
struct CategoryUpdate {
    category: String,
}

async fn patch_transaction(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    AxumPath(tx_id): AxumPath<i64>,
    Json(body): Json<CategoryUpdate>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    Ok(Json(db::transactions::update_category(
        &conn,
        tx_id,
        &body.category,
    )?))
}

#[derive(Debug, Deserialize)]
struct ManualBody {
    date: String,
    direction: String,
    amount: String,
    category: String,
    #[serde(default)]
    counterparty: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    receipt: String,
    #[serde(default = "default_share_mode")]
    share_mode: String,
}

fn default_share_mode() -> String {
    "inherit".to_string()
}

async fn create_transaction(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    Json(body): Json<ManualBody>,
) -> Result<Json<Value>, ApiError> {
    let day = NaiveDate::parse_from_str(&body.date, "%Y-%m-%d")
        .map_err(|_| ApiError::bad("Kuupäev peab olema kujul AAAA-KK-PP"))?;
    let amount = parse_amount(&body.amount)?;
    let direction = Direction::parse(&body.direction)
        .ok_or_else(|| ApiError::bad("Suund peab olema D või K"))?;
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    let entry = db::transactions::ManualTransaction {
        day,
        direction,
        amount,
        category: &body.category,
        counterparty: &body.counterparty,
        description: &body.description,
        share_mode: Some(&body.share_mode),
        receipt: &body.receipt,
    };
    Ok(Json(db::transactions::add_manual_transaction(
        &conn, &entry,
    )?))
}

async fn delete_transaction(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    AxumPath(tx_id): AxumPath<i64>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    let mut stored_names = Vec::new();
    for attachment in db::attachments::attachments_for(&conn, tx_id)? {
        if let Some(id) = attachment["id"].as_i64() {
            if let Ok(value) = db::attachments::get_attachment(&conn, id) {
                if let Some(name) = value["stored_name"].as_str() {
                    stored_names.push(name.to_string());
                }
            }
        }
    }
    db::transactions::delete_manual_transaction(&conn, tx_id)?;
    for name in stored_names {
        let _ = std::fs::remove_file(state.root.join(ATTACHMENTS_DIR).join(name));
    }
    Ok(Json(json!({"deleted": tx_id})))
}

#[derive(Debug, Deserialize)]
struct ShareBody {
    mode: String,
}

async fn set_transaction_share(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    AxumPath(tx_id): AxumPath<i64>,
    Json(body): Json<ShareBody>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    Ok(Json(db::transactions::update_share_mode(
        &conn,
        tx_id,
        Some(&body.mode),
    )?))
}

// --- manused ---------------------------------------------------------------

async fn upload_attachment(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    AxumPath(tx_id): AxumPath<i64>,
    mut multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let mut uploaded: Option<(String, String, Vec<u8>)> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|error| ApiError::bad(error.to_string()))?
    {
        if field.name() != Some("file") {
            continue;
        }
        let filename = field.file_name().unwrap_or("tsekk").to_string();
        let content_type = field
            .content_type()
            .unwrap_or("application/octet-stream")
            .to_string();
        let bytes = field
            .bytes()
            .await
            .map_err(|error| ApiError::bad(error.to_string()))?;
        uploaded = Some((filename, content_type, bytes.to_vec()));
        break;
    }

    let Some((filename, content_type, raw)) = uploaded else {
        return Err(ApiError::bad("Fail puudub"));
    };
    if raw.is_empty() {
        return Err(ApiError::bad("Fail on tühi"));
    }
    if raw.len() > MAX_ATTACHMENT_SIZE {
        return Err(ApiError::bad("Fail on liiga suur (max 10 MB)"));
    }

    let extension = Path::new(&filename)
        .extension()
        .map(|value| format!(".{}", value.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    if !ALLOWED_EXTENSIONS.contains(&extension.as_str()) {
        return Err(ApiError::bad("Lubatud on pildid (jpg, png, webp) ja PDF"));
    }

    let folder = state.root.join(ATTACHMENTS_DIR);
    std::fs::create_dir_all(&folder).map_err(|error| ApiError::server(error.to_string()))?;
    let stored_name = format!("{}{extension}", uuid::Uuid::new_v4().simple());
    let path = folder.join(&stored_name);
    std::fs::write(&path, &raw).map_err(|error| ApiError::server(error.to_string()))?;

    let conn = open_profile(&state.root, query.profile.as_deref())?;
    match db::attachments::add_attachment(
        &conn,
        tx_id,
        &filename,
        &stored_name,
        &content_type,
        raw.len() as i64,
    ) {
        Ok(value) => Ok(Json(value)),
        Err(error) => {
            let _ = std::fs::remove_file(path);
            Err(ApiError::from(error))
        }
    }
}

async fn download_attachment(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    AxumPath(attachment_id): AxumPath<i64>,
) -> Result<Response, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    let attachment = db::attachments::get_attachment(&conn, attachment_id)?;
    let stored_name = attachment["stored_name"]
        .as_str()
        .ok_or_else(|| ApiError::server("Manuse nimi puudub"))?;
    let path = state.root.join(ATTACHMENTS_DIR).join(stored_name);
    let Ok(raw) = std::fs::read(&path) else {
        return Err(ApiError::not_found("Fail on kadunud"));
    };
    let content_type = attachment["content_type"]
        .as_str()
        .unwrap_or("application/octet-stream");
    let mut response = Response::new(Body::from(raw));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(content_type)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    Ok(response)
}

async fn remove_attachment(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    AxumPath(attachment_id): AxumPath<i64>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    let attachment = db::attachments::delete_attachment(&conn, attachment_id)?;
    if let Some(name) = attachment["stored_name"].as_str() {
        let _ = std::fs::remove_file(state.root.join(ATTACHMENTS_DIR).join(name));
    }
    Ok(Json(json!({"deleted": attachment_id})))
}

// --- kategooriad -----------------------------------------------------------

async fn list_categories(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    Ok(Json(json!(db::categories::categories(&conn)?)))
}

#[derive(Debug, Deserialize)]
struct CategoryCreateBody {
    name: String,
    kind: String,
}

async fn create_category(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    Json(body): Json<CategoryCreateBody>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    let created = db::categories::create_category(&conn, &body.name, &body.kind)?;
    let skip = query
        .profile
        .clone()
        .unwrap_or_else(|| profiles::default_slug(state.root.as_path()).unwrap_or_default());
    for profile in profiles::read_profiles(state.root.as_path())? {
        if profile.slug == skip {
            continue;
        }
        if let Ok(other) = db::open(profiles::db_path(state.root.as_path(), &profile.slug)) {
            let _ = db::categories::create_category(&other, &body.name, &body.kind);
        }
    }
    Ok(Json(json!(created)))
}

#[derive(Debug, Deserialize)]
struct RenameBody {
    name: String,
}

async fn rename_category(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    AxumPath(name): AxumPath<String>,
    Json(body): Json<RenameBody>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    let result = db::categories::rename_category(&conn, &name, &body.name)?;
    sync_category(&state, query.profile.as_deref(), |other| {
        db::categories::rename_category(other, &name, &body.name).map(|_| ())
    });
    Ok(Json(json!(result)))
}

#[derive(Debug, Deserialize)]
struct MergeBody {
    target: String,
}

async fn merge_category(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    AxumPath(name): AxumPath<String>,
    Json(body): Json<MergeBody>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    let result = db::categories::merge_category(&conn, &name, &body.target)?;
    sync_category(&state, query.profile.as_deref(), |other| {
        db::categories::merge_category(other, &name, &body.target).map(|_| ())
    });
    Ok(Json(json!(result)))
}

async fn set_category_share(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    AxumPath(name): AxumPath<String>,
    Json(body): Json<ShareBody>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    let result = db::transactions::set_category_share(&conn, &name, &body.mode)?;
    sync_category(&state, query.profile.as_deref(), |other| {
        db::transactions::set_category_share(other, &name, &body.mode).map(|_| ())
    });
    Ok(Json(result))
}

fn sync_category<F>(state: &AppState, skip: Option<&str>, action: F)
where
    F: Fn(&rusqlite::Connection) -> db::Result<()>,
{
    let skip = skip
        .map(ToOwned::to_owned)
        .or_else(|| profiles::default_slug(state.root.as_path()).ok())
        .unwrap_or_default();
    let Ok(profile_list) = profiles::read_profiles(state.root.as_path()) else {
        return;
    };
    for profile in profile_list {
        if profile.slug == skip {
            continue;
        }
        if let Ok(conn) = db::open(profiles::db_path(state.root.as_path(), &profile.slug)) {
            let _ = action(&conn);
        }
    }
}

// --- seaded ja eestkoste ---------------------------------------------------

async fn get_settings(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(household::read_settings(state.root.as_path())?)))
}

async fn put_settings(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let object: Map<String, Value> = body
        .as_object()
        .cloned()
        .ok_or_else(|| ApiError::bad("Seaded peavad olema objekt"))?;
    let has_family_names = object.contains_key("family_names");
    let settings = household::write_settings(state.root.as_path(), &object)?;
    household::sync_family_names(state.root.as_path(), has_family_names)?;
    Ok(Json(json!(settings)))
}

async fn guardianship_month(
    State(state): State<AppState>,
    Query(query): Query<MonthQuery>,
) -> Result<Json<Value>, ApiError> {
    check_month(&query.month)?;
    Ok(Json(household::month_summary(
        state.root.as_path(),
        &query.month,
    )?))
}

async fn guardianship_period(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(household::period_summary(state.root.as_path())?))
}

// --- reeglid ---------------------------------------------------------------

async fn list_rules(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    Ok(Json(json!(db::rules::list_rules(&conn)?)))
}

#[derive(Debug, Deserialize)]
struct RuleCreateBody {
    pattern: String,
    category: String,
    #[serde(default = "default_rule_field")]
    field: String,
    #[serde(default = "default_true")]
    apply_existing: bool,
}

fn default_rule_field() -> String {
    "both".to_string()
}

fn default_true() -> bool {
    true
}

async fn create_rule(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    Json(body): Json<RuleCreateBody>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    Ok(Json(json!(db::rules::create_rule(
        &conn,
        &body.pattern,
        &body.category,
        &body.field,
        body.apply_existing,
    )?)))
}

async fn delete_rule(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    AxumPath(rule_id): AxumPath<i64>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    db::rules::delete_rule(&conn, rule_id)?;
    Ok(Json(json!({"deleted": rule_id})))
}

// --- eelarved --------------------------------------------------------------

async fn list_budgets(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    Ok(Json(json!(db::budgets::list_budgets(&conn)?)))
}

#[derive(Debug, Deserialize)]
struct BudgetBody {
    #[serde(default)]
    amount: String,
}

async fn put_budget(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    AxumPath(category): AxumPath<String>,
    Json(body): Json<BudgetBody>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    let raw = body.amount.replace(',', ".");
    let amount = if raw.trim().is_empty() {
        Decimal::ZERO
    } else {
        raw.trim()
            .parse::<Decimal>()
            .map_err(|_| ApiError::bad("Summa ei ole number"))?
    };
    Ok(Json(db::budgets::set_budget(&conn, &category, amount)?))
}

// --- import ----------------------------------------------------------------

async fn list_imports(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
) -> Result<Json<Value>, ApiError> {
    let conn = open_profile(&state.root, query.profile.as_deref())?;
    Ok(Json(json!(db::imports::list_imports(&conn)?)))
}

async fn import_statement(
    State(state): State<AppState>,
    Query(query): Query<ProfileQuery>,
    mut multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let mut uploaded: Option<(String, Vec<u8>)> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|error| ApiError::bad(error.to_string()))?
    {
        if field.name() != Some("file") {
            continue;
        }
        let filename = field.file_name().unwrap_or("statement.csv").to_string();
        let bytes = field
            .bytes()
            .await
            .map_err(|error| ApiError::bad(error.to_string()))?;
        uploaded = Some((filename, bytes.to_vec()));
        break;
    }

    let Some((filename, raw)) = uploaded else {
        return Err(ApiError::bad("Fail puudub"));
    };
    if raw.is_empty() {
        return Err(ApiError::bad("Fail on tühi"));
    }

    let conn = open_profile(&state.root, query.profile.as_deref())?;
    let result = db::imports::import_bytes(&conn, &raw, &filename)?;
    let mut payload =
        serde_json::to_value(&result).map_err(|error| ApiError::server(error.to_string()))?;
    if let Some(month) = result.month.as_deref() {
        payload["month_label"] = json!(db::month_label(month));
    } else {
        payload["month_label"] = Value::Null;
    }
    Ok(Json(payload))
}

// --- staatiline veeb -------------------------------------------------------

async fn static_file(uri: Uri) -> Response {
    let requested = uri.path().trim_start_matches('/');
    let path = if requested.is_empty() {
        "index.html"
    } else {
        requested
    };
    match WEB.get_file(path) {
        Some(file) => {
            let mut response = Response::new(Body::from(file.contents().to_vec()));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(content_type(path)),
            );
            response
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "json" => "application/json",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}
