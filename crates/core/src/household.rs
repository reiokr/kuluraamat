//! Leibkonna tasand: ühised kategooriad, jagamise seaded ja eestkoste arvutus.
//!
//! Kategooriad on leibkonna ühised — need hoitakse iga profiili baasis, aga
//! luuakse/ümber nimetatakse kõikides korraga. Eestkoste aruanne käib
//! perioodi kohta (vaikimisi 11.11 – 10.11), mitte kalendriaasta kohta.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

use chrono::{Datelike, Local, NaiveDate};
use rusqlite::Connection;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use thiserror::Error;

use crate::db::{self, from_cents, month_label, DbError};
use crate::model::{Category, Kind};
use crate::profiles::{self, Profile, ProfileError};

pub const SETTINGS_FILE: &str = "settings.json";
pub const SHARE_MODES: [&str; 3] = ["shared", "direct", "excluded"];

#[derive(Debug, Error)]
pub enum HouseholdError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error(transparent)]
    Profile(#[from] ProfileError),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, HouseholdError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub household_size: i64,
    pub ward_profile: Option<String>,
    pub period_start: String,
    pub housing_value: f64,
    pub meals_value: f64,
    pub laundry_value: f64,
    pub vehicle_value: f64,
    pub court_note: String,
    pub family_names: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            household_size: 3,
            ward_profile: None,
            period_start: default_period_start(),
            housing_value: 0.0,
            meals_value: 0.0,
            laundry_value: 0.0,
            vehicle_value: 0.0,
            court_note: String::new(),
            family_names: Vec::new(),
        }
    }
}

/// Jooksev aruandeperiood algab 11.11 (kui see on juba möödas).
pub fn default_period_start() -> String {
    let today = Local::now().date_naive();
    let candidate = NaiveDate::from_ymd_opt(today.year(), 11, 11)
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap());
    if today < candidate {
        format!("{}-11-11", today.year() - 1)
    } else {
        format!("{}-11-11", today.year())
    }
}

fn read_json_value(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or(Value::Null)
}

pub fn read_settings(data_dir: impl AsRef<Path>) -> Result<Settings> {
    let mut settings = Settings::default();
    let payload = read_json_value(&data_dir.as_ref().join(SETTINGS_FILE));
    let Some(object) = payload.as_object() else {
        return Ok(settings);
    };

    if let Some(value) = object.get("household_size").and_then(Value::as_i64) {
        settings.household_size = value;
    }
    if let Some(value) = object.get("ward_profile") {
        settings.ward_profile = value
            .as_str()
            .filter(|v| !v.is_empty())
            .map(ToOwned::to_owned);
    }
    if let Some(value) = object.get("period_start").and_then(Value::as_str) {
        if !value.is_empty() {
            settings.period_start = value.to_string();
        }
    }
    for (key, target) in [
        ("housing_value", &mut settings.housing_value),
        ("meals_value", &mut settings.meals_value),
        ("laundry_value", &mut settings.laundry_value),
        ("vehicle_value", &mut settings.vehicle_value),
    ] {
        if let Some(value) = object.get(key).and_then(Value::as_f64) {
            *target = value;
        }
    }
    if let Some(value) = object.get("court_note").and_then(Value::as_str) {
        settings.court_note = value.to_string();
    }
    if let Some(items) = object.get("family_names").and_then(Value::as_array) {
        settings.family_names = items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(ToOwned::to_owned)
            .collect();
    }
    Ok(settings)
}

pub fn write_settings(
    data_dir: impl AsRef<Path>,
    changes: &Map<String, Value>,
) -> Result<Settings> {
    let root = data_dir.as_ref();
    let mut settings = read_settings(root)?;

    for (key, value) in changes {
        match key.as_str() {
            "household_size" => {
                let size = value
                    .as_i64()
                    .or_else(|| value.as_str().and_then(|v| v.parse().ok()))
                    .ok_or_else(|| {
                        HouseholdError::Invalid(
                            "Leibkonnaliikmete arv peab olema number".to_string(),
                        )
                    })?;
                if !(1..=20).contains(&size) {
                    return Err(HouseholdError::Invalid(
                        "Leibkonnaliikmete arv peab olema 1–20".to_string(),
                    ));
                }
                settings.household_size = size;
            }
            "ward_profile" => {
                settings.ward_profile = value
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .map(ToOwned::to_owned);
            }
            "period_start" => {
                let raw = value.as_str().unwrap_or("");
                NaiveDate::parse_from_str(raw, "%Y-%m-%d").map_err(|_| {
                    HouseholdError::Invalid(
                        "Perioodi algus peab olema kujul AAAA-KK-PP".to_string(),
                    )
                })?;
                settings.period_start = raw.to_string();
            }
            "housing_value" | "meals_value" | "laundry_value" | "vehicle_value" => {
                let number = value
                    .as_f64()
                    .or_else(|| value.as_str().and_then(|v| v.parse().ok()))
                    .unwrap_or(0.0);
                if !(0.0..=10_000.0).contains(&number) {
                    return Err(HouseholdError::Invalid(
                        "Pere panuse väärtus peab olema 0–10000".to_string(),
                    ));
                }
                let rounded = (number * 100.0).round() / 100.0;
                match key.as_str() {
                    "housing_value" => settings.housing_value = rounded,
                    "meals_value" => settings.meals_value = rounded,
                    "laundry_value" => settings.laundry_value = rounded,
                    _ => settings.vehicle_value = rounded,
                }
            }
            "court_note" => {
                settings.court_note = value.as_str().unwrap_or("").chars().take(2000).collect();
            }
            "family_names" => {
                let items = value.as_array().ok_or_else(|| {
                    HouseholdError::Invalid("Pereliikmete nimed peavad olema loend".to_string())
                })?;
                let mut cleaned: Vec<String> = Vec::new();
                for item in items {
                    let Some(name) = item.as_str() else {
                        continue;
                    };
                    let name = name.trim();
                    if name.is_empty() {
                        continue;
                    }
                    if name.chars().count() > 60 {
                        return Err(HouseholdError::Invalid(
                            "Pereliikme nimi on liiga pikk".to_string(),
                        ));
                    }
                    if !cleaned.iter().any(|existing| existing == name) {
                        cleaned.push(name.to_string());
                    }
                }
                if cleaned.len() > 30 {
                    return Err(HouseholdError::Invalid(
                        "Pereliikmete nimesid on liiga palju".to_string(),
                    ));
                }
                settings.family_names = cleaned;
            }
            _ => {}
        }
    }

    fs::create_dir_all(root)?;
    fs::write(
        root.join(SETTINGS_FILE),
        serde_json::to_string_pretty(&settings)?,
    )?;
    Ok(settings)
}

pub fn period_bounds(settings: &Settings) -> Result<(NaiveDate, NaiveDate)> {
    let start = NaiveDate::parse_from_str(&settings.period_start, "%Y-%m-%d")
        .map_err(|_| HouseholdError::Invalid("Perioodi algus on vigane".to_string()))?;
    let end = NaiveDate::from_ymd_opt(start.year() + 1, start.month(), start.day())
        .and_then(|date| date.pred_opt())
        .ok_or_else(|| HouseholdError::Invalid("Perioodi lõppu ei saa arvutada".to_string()))?;
    Ok((start, end))
}

#[derive(Debug, Clone, Copy)]
pub struct FamilyValues {
    pub housing: Decimal,
    pub meals: Decimal,
    pub laundry: Decimal,
    pub vehicle: Decimal,
}

impl FamilyValues {
    pub fn total(self) -> Decimal {
        self.housing + self.meals + self.laundry + self.vehicle
    }
}

pub fn family_values(settings: &Settings) -> FamilyValues {
    let value = |number: f64| {
        let mut decimal = Decimal::from_f64_retain(number).unwrap_or(Decimal::ZERO);
        decimal.rescale(2);
        decimal
    };
    FamilyValues {
        housing: value(settings.housing_value),
        meals: value(settings.meals_value),
        laundry: value(settings.laundry_value),
        vehicle: value(settings.vehicle_value),
    }
}

pub fn month_bounds(month: &str) -> Result<(NaiveDate, NaiveDate)> {
    let (year, index) = month.split_once('-').ok_or_else(|| {
        HouseholdError::Invalid(format!("Kuu formaat peab olema YYYY-MM: {month}"))
    })?;
    let year: i32 = year
        .parse()
        .map_err(|_| HouseholdError::Invalid(format!("Kuu formaat peab olema YYYY-MM: {month}")))?;
    let index: u32 = index
        .parse()
        .map_err(|_| HouseholdError::Invalid(format!("Kuu formaat peab olema YYYY-MM: {month}")))?;
    let start = NaiveDate::from_ymd_opt(year, index, 1)
        .ok_or_else(|| HouseholdError::Invalid(format!("Tundmatu kuu: {month}")))?;
    let (next_year, next_index) = if index == 12 {
        (year + 1, 1)
    } else {
        (year, index + 1)
    };
    let end = NaiveDate::from_ymd_opt(next_year, next_index, 1)
        .and_then(|date| date.pred_opt())
        .ok_or_else(|| HouseholdError::Invalid(format!("Tundmatu kuu: {month}")))?;
    Ok((start, end))
}

pub fn previous_month(month: &str) -> Result<String> {
    let (year, index) = month.split_once('-').ok_or_else(|| {
        HouseholdError::Invalid(format!("Kuu formaat peab olema YYYY-MM: {month}"))
    })?;
    let year: i32 = year
        .parse()
        .map_err(|_| HouseholdError::Invalid("Vigane kuu".to_string()))?;
    let index: u32 = index
        .parse()
        .map_err(|_| HouseholdError::Invalid("Vigane kuu".to_string()))?;
    Ok(if index == 1 {
        format!("{}-12", year - 1)
    } else {
        format!("{}-{:02}", year, index - 1)
    })
}

pub fn next_month(month: &str) -> Result<String> {
    let (year, index) = month.split_once('-').ok_or_else(|| {
        HouseholdError::Invalid(format!("Kuu formaat peab olema YYYY-MM: {month}"))
    })?;
    let year: i32 = year
        .parse()
        .map_err(|_| HouseholdError::Invalid("Vigane kuu".to_string()))?;
    let index: u32 = index
        .parse()
        .map_err(|_| HouseholdError::Invalid("Vigane kuu".to_string()))?;
    Ok(if index == 12 {
        format!("{}-01", year + 1)
    } else {
        format!("{}-{:02}", year, index + 1)
    })
}

// --- ühised kategooriad ----------------------------------------------------

fn open_profiles(root: &Path) -> Result<Vec<(Profile, Connection)>> {
    let mut result = Vec::new();
    for profile in profiles::read_profiles(root)? {
        let conn = db::open(profiles::db_path(root, &profile.slug))?;
        result.push((profile, conn));
    }
    Ok(result)
}

/// Ühenda kõigi profiilide kategooriad (ühekordne, märgitakse meta tabelis).
pub fn union_categories(root: impl AsRef<Path>) -> Result<usize> {
    let root = root.as_ref();
    let profile_list = profiles::read_profiles(root)?;
    if profile_list.len() < 2 {
        return Ok(0);
    }

    let mut connections = open_profiles(root)?;
    let mut pending = false;
    for (_, conn) in &connections {
        if db::meta_get(conn, "categories_union")?.is_none() {
            pending = true;
        }
    }
    if !pending {
        return Ok(0);
    }

    let mut union: HashMap<String, Category> = HashMap::new();
    for (_, conn) in &connections {
        for (name, category) in db::categories::category_map(conn)? {
            union.entry(name).or_insert(category);
        }
    }

    let mut added = 0;
    for (_, conn) in &mut connections {
        let existing: HashSet<String> = db::categories::category_map(conn)?.into_keys().collect();
        for (name, category) in &union {
            if existing.contains(name) {
                continue;
            }
            let sort: i32 = conn.query_row(
                "SELECT COALESCE(MAX(sort), 0) + 10 FROM categories WHERE kind = ?",
                [category.kind.as_str()],
                |row| row.get(0),
            )?;
            conn.execute(
                "INSERT INTO categories (name, kind, color, sort, share_mode) VALUES (?, ?, ?, ?, ?)",
                (
                    name,
                    category.kind.as_str(),
                    &category.color,
                    sort,
                    &category.share_mode,
                ),
            )?;
            added += 1;
        }
        db::meta_set(conn, "categories_union", "1")?;
    }
    Ok(added)
}

/// Kirjuta pereliikmete nimed kõikidesse profiilidesse.
pub fn sync_family_names(root: impl AsRef<Path>, reclassify: bool) -> Result<()> {
    let root = root.as_ref();
    let settings = read_settings(root)?;
    for (_, conn) in open_profiles(root)? {
        if db::rules::set_family_names(&conn, &settings.family_names)? && reclassify {
            db::rules::reclassify_rule_transactions(&conn)?;
        }
    }
    Ok(())
}

/// Anna uuele profiilile lähteprofiili kategooriad.
pub fn copy_categories(
    root: impl AsRef<Path>,
    source_slug: &str,
    target_slug: &str,
) -> Result<usize> {
    let root = root.as_ref();
    let source = db::open(profiles::db_path(root, source_slug))?;
    let target = db::open(profiles::db_path(root, target_slug))?;
    let mut added = 0;
    for category in db::categories::categories(&source)? {
        let changed = target.execute(
            "INSERT OR IGNORE INTO categories (name, kind, color, sort, share_mode) \
             VALUES (?, ?, ?, ?, ?)",
            (
                &category.name,
                category.kind.as_str(),
                &category.color,
                category.sort,
                &category.share_mode,
            ),
        )?;
        added += changed;
    }
    Ok(added)
}

// --- eestkoste arvutus -----------------------------------------------------

fn effective_share<'a>(share_mode: Option<&'a str>, category: Option<&'a Category>) -> &'a str {
    if let Some(mode) = share_mode.filter(|mode| SHARE_MODES.contains(mode)) {
        return mode;
    }
    if let Some(category) = category {
        return category.share_mode.as_str();
    }
    "excluded"
}

#[derive(Debug)]
struct CategoryAgg {
    name: String,
    kind: Option<Kind>,
    shared: Decimal,
    direct: Decimal,
    direct_ward: Decimal,
    direct_others: Decimal,
    excluded: Decimal,
    count: usize,
}

#[derive(Debug)]
struct ProfileRange {
    totals: [Decimal; 3],
    counts: [usize; 3],
    categories: HashMap<String, CategoryAgg>,
}

fn profile_range(
    conn: &Connection,
    start: NaiveDate,
    end: NaiveDate,
    registry: &HashMap<String, Category>,
    is_ward: bool,
) -> Result<ProfileRange> {
    let mut totals = [Decimal::ZERO; 3];
    let mut counts = [0usize; 3];
    let mut categories: HashMap<String, CategoryAgg> = HashMap::new();

    let mut statement = conn
        .prepare("SELECT * FROM transactions WHERE tx_date BETWEEN ? AND ? ORDER BY tx_date, id")?;
    let rows = statement.query_map((start.to_string(), end.to_string()), |row| {
        Ok((
            row.get::<_, Option<String>>("category")?,
            row.get::<_, String>("direction")?,
            row.get::<_, i64>("amount_cents")?,
            row.get::<_, Option<String>>("share_mode")?,
        ))
    })?;

    for row in rows {
        let (category_name, direction, cents, share_mode) = row?;
        let category = category_name.as_deref().and_then(|name| registry.get(name));

        if let Some(category) = category {
            if category.kind != Kind::Expense {
                continue;
            }
        } else if direction == "K" {
            continue;
        }

        let mode = if is_ward {
            "direct"
        } else {
            effective_share(share_mode.as_deref(), category)
        };
        let index = SHARE_MODES
            .iter()
            .position(|item| item == &mode)
            .unwrap_or(2);
        let mut amount = from_cents(cents);
        if direction == "K" {
            amount = -amount;
        }

        totals[index] += amount;
        counts[index] += 1;

        let name = category_name.unwrap_or_else(|| "Kategoriseerimata".to_string());
        let entry = categories
            .entry(name.clone())
            .or_insert_with(|| CategoryAgg {
                name,
                kind: category.map(|category| category.kind),
                shared: Decimal::ZERO,
                direct: Decimal::ZERO,
                direct_ward: Decimal::ZERO,
                direct_others: Decimal::ZERO,
                excluded: Decimal::ZERO,
                count: 0,
            });
        match mode {
            "shared" => entry.shared += amount,
            "direct" => {
                entry.direct += amount;
                if is_ward {
                    entry.direct_ward += amount;
                } else {
                    entry.direct_others += amount;
                }
            }
            _ => entry.excluded += amount,
        }
        entry.count += 1;
    }

    Ok(ProfileRange {
        totals,
        counts,
        categories,
    })
}

fn payments_for_month(
    conn: &Connection,
    month: &str,
    registry: &HashMap<String, Category>,
) -> Result<Vec<Value>> {
    let months = [
        previous_month(month)?,
        month.to_string(),
        next_month(month)?,
    ];
    let mut statement = conn.prepare(
        "SELECT tx_date, month, covers_month, counterparty, description, amount_cents, \
         category, direction FROM transactions WHERE month IN (?, ?, ?)",
    )?;
    let rows = statement.query_map((&months[0], &months[1], &months[2]), |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, Option<String>>(6)?,
            row.get::<_, String>(7)?,
        ))
    })?;

    let mut payments = Vec::new();
    for row in rows {
        let (date, tx_month, covers_month, counterparty, description, cents, category, direction) =
            row?;
        let Some(category) = category.as_deref().and_then(|name| registry.get(name)) else {
            continue;
        };
        if category.kind != Kind::Transfer || direction != "D" {
            continue;
        }
        let covered = covers_month.unwrap_or(previous_month(&tx_month)?);
        if covered != month {
            continue;
        }
        payments.push(json!({
            "date": date,
            "month": tx_month,
            "covers": covered,
            "counterparty": counterparty,
            "description": description,
            "amount": from_cents(cents).to_string(),
        }));
    }
    Ok(payments)
}

fn payments_made(
    conn: &Connection,
    month: &str,
    registry: &HashMap<String, Category>,
) -> Result<Vec<Value>> {
    let mut statement = conn.prepare(
        "SELECT tx_date, month, covers_month, counterparty, description, amount_cents, \
         category, direction FROM transactions WHERE month = ?",
    )?;
    let rows = statement.query_map([month], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, Option<String>>(6)?,
            row.get::<_, String>(7)?,
        ))
    })?;

    let mut payments = Vec::new();
    for row in rows {
        let (date, tx_month, covers_month, counterparty, description, cents, category, direction) =
            row?;
        let Some(category) = category.as_deref().and_then(|name| registry.get(name)) else {
            continue;
        };
        if category.kind != Kind::Transfer || direction != "D" {
            continue;
        }
        let covered = covers_month.unwrap_or(previous_month(&tx_month)?);
        payments.push(json!({
            "date": date,
            "month": tx_month,
            "covers": covered,
            "counterparty": counterparty,
            "description": description,
            "amount": from_cents(cents).to_string(),
        }));
    }
    Ok(payments)
}

pub fn month_summary(root: impl AsRef<Path>, month: &str) -> Result<Value> {
    let root = root.as_ref();
    let settings = read_settings(root)?;
    let size = settings.household_size;
    let ward_slug = settings.ward_profile.as_deref();
    let (start, end) = month_bounds(month)?;
    let (period_start, period_end) = period_bounds(&settings)?;

    let mut shared = Decimal::ZERO;
    let mut direct = Decimal::ZERO;
    let mut direct_ward = Decimal::ZERO;
    let mut direct_others = Decimal::ZERO;
    let mut excluded = Decimal::ZERO;
    let mut counts = [0usize; 3];
    let mut by_category: HashMap<String, CategoryAgg> = HashMap::new();
    let mut by_profile = Vec::new();
    let mut payments = Vec::new();
    let mut made_payments = Vec::new();
    let mut ward_income = Decimal::ZERO;

    for (profile, conn) in open_profiles(root)? {
        let registry = db::categories::category_map(&conn)?;
        let is_ward = ward_slug == Some(profile.slug.as_str());
        let data = profile_range(&conn, start, end, &registry, is_ward)?;

        shared += data.totals[0];
        direct += data.totals[1];
        if is_ward {
            direct_ward += data.totals[1];
        } else {
            direct_others += data.totals[1];
        }
        excluded += data.totals[2];
        for (index, count) in data.counts.iter().enumerate() {
            counts[index] += count;
        }

        if is_ward {
            payments.extend(payments_for_month(&conn, month, &registry)?);
            made_payments.extend(payments_made(&conn, month, &registry)?);

            let mut statement = conn.prepare(
                "SELECT category, amount_cents FROM transactions \
                 WHERE month = ? AND direction = 'K'",
            )?;
            let rows = statement.query_map([month], |row| {
                Ok((row.get::<_, Option<String>>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (category, cents) = row?;
                if let Some(category) = category.as_deref().and_then(|name| registry.get(name)) {
                    if category.kind == Kind::Income {
                        ward_income += from_cents(cents);
                    }
                }
            }
        }

        by_profile.push(json!({
            "slug": profile.slug,
            "name": profile.name,
            "shared": data.totals[0].to_string(),
            "direct": data.totals[1].to_string(),
            "excluded": data.totals[2].to_string(),
        }));

        for (name, entry) in data.categories {
            let target = by_category
                .entry(name.clone())
                .or_insert_with(|| CategoryAgg {
                    name,
                    kind: entry.kind,
                    shared: Decimal::ZERO,
                    direct: Decimal::ZERO,
                    direct_ward: Decimal::ZERO,
                    direct_others: Decimal::ZERO,
                    excluded: Decimal::ZERO,
                    count: 0,
                });
            target.shared += entry.shared;
            target.direct += entry.direct;
            target.direct_ward += entry.direct_ward;
            target.direct_others += entry.direct_others;
            target.excluded += entry.excluded;
            target.count += entry.count;
        }
    }

    let ward_share = if size > 0 {
        (shared / Decimal::from(size)).round_dp(2)
    } else {
        Decimal::ZERO
    };
    let ward_total = ward_share + direct;
    let transfer_total = ward_share + direct_others;
    let paid_total: Decimal = payments
        .iter()
        .filter_map(|payment| payment["amount"].as_str())
        .filter_map(|amount| amount.parse::<Decimal>().ok())
        .sum();

    let family = family_values(&settings);
    let in_kind_total = family.total();
    let cash_gap = if ward_total > ward_income {
        ward_total - ward_income
    } else {
        Decimal::ZERO
    };
    let family_total = cash_gap + in_kind_total;
    let surplus = if ward_income > ward_total {
        ward_income - ward_total
    } else {
        Decimal::ZERO
    };

    let mut category_values: Vec<&CategoryAgg> = by_category.values().collect();
    category_values.sort_by(|a, b| {
        let left = a.shared + a.direct;
        let right = b.shared + b.direct;
        right.cmp(&left).then_with(|| a.name.cmp(&b.name))
    });

    Ok(json!({
        "month": month,
        "label": month_label(month),
        "household_size": size,
        "period_start": period_start.to_string(),
        "period_end": period_end.to_string(),
        "court_note": settings.court_note,
        "shared_total": shared.to_string(),
        "shared_count": counts[0],
        "ward_share": ward_share.to_string(),
        "direct_total": direct.to_string(),
        "direct_ward": direct_ward.to_string(),
        "direct_others": direct_others.to_string(),
        "direct_count": counts[1],
        "ward_total": ward_total.to_string(),
        "transfer_total": transfer_total.to_string(),
        "income_total": ward_income.to_string(),
        "family": {
            "housing": family.housing.to_string(),
            "meals": family.meals.to_string(),
            "laundry": family.laundry.to_string(),
            "vehicle": family.vehicle.to_string(),
            "in_kind_total": in_kind_total.to_string(),
            "cash_gap": cash_gap.to_string(),
            "total": family_total.to_string(),
            "surplus": surplus.to_string(),
        },
        "paid_total": paid_total.to_string(),
        "difference": (paid_total - transfer_total).to_string(),
        "payments": payments,
        "made_payments": made_payments,
        "excluded_total": excluded.to_string(),
        "excluded_count": counts[2],
        "profiles": by_profile,
        "categories": category_values.iter().map(|entry| json!({
            "name": entry.name,
            "kind": entry.kind.map(Kind::as_str),
            "shared": entry.shared.to_string(),
            "direct": entry.direct.to_string(),
            "direct_ward": entry.direct_ward.to_string(),
            "direct_others": entry.direct_others.to_string(),
            "excluded": entry.excluded.to_string(),
            "count": entry.count,
        })).collect::<Vec<_>>(),
    }))
}

pub fn period_summary(root: impl AsRef<Path>) -> Result<Value> {
    let root = root.as_ref();
    let settings = read_settings(root)?;
    let size = settings.household_size;
    let ward_slug = settings.ward_profile.as_deref();
    let (start, end) = period_bounds(&settings)?;
    let first_month = start.format("%Y-%m").to_string();
    let end_month = end.format("%Y-%m").to_string();
    let (_, end_month_end) = month_bounds(&end_month)?;
    let last_month = if end >= end_month_end {
        end_month.clone()
    } else {
        previous_month(&end_month)?
    };

    let mut months_list = Vec::new();
    let mut cursor = first_month.clone();
    while cursor <= last_month {
        months_list.push(cursor.clone());
        cursor = next_month(&cursor)?;
    }
    if months_list.is_empty() {
        months_list.push(first_month);
    }
    let month_set: HashSet<String> = months_list.iter().cloned().collect();
    let placeholders = vec!["?"; months_list.len()].join(",");

    let mut months: BTreeMap<String, (Decimal, Decimal, Decimal)> = BTreeMap::new();
    let mut income: HashMap<String, (Decimal, usize)> = HashMap::new();
    let mut income_total = Decimal::ZERO;
    let mut transfers = Vec::new();
    let mut paid_total = Decimal::ZERO;

    for (profile, conn) in open_profiles(root)? {
        let registry = db::categories::category_map(&conn)?;
        let is_ward = ward_slug == Some(profile.slug.as_str());

        let query = format!("SELECT * FROM transactions WHERE month IN ({placeholders})");
        let mut statement = conn.prepare(&query)?;
        let rows = statement.query_map(rusqlite::params_from_iter(months_list.iter()), |row| {
            Ok((
                row.get::<_, String>("month")?,
                row.get::<_, Option<String>>("category")?,
                row.get::<_, String>("direction")?,
                row.get::<_, i64>("amount_cents")?,
                row.get::<_, Option<String>>("share_mode")?,
            ))
        })?;

        for row in rows {
            let (month, category_name, direction, cents, share_mode) = row?;
            let category = category_name.as_deref().and_then(|name| registry.get(name));

            if let Some(category) = category {
                if category.kind != Kind::Expense {
                    if is_ward
                        && matches!(category.kind, Kind::Income | Kind::Transfer)
                        && direction == "K"
                    {
                        let name = category_name.clone().unwrap_or_default();
                        let entry = income.entry(name).or_insert((Decimal::ZERO, 0));
                        entry.0 += from_cents(cents);
                        entry.1 += 1;
                    }
                    continue;
                }
            } else if direction == "K" {
                continue;
            }

            let mode = if is_ward {
                "direct"
            } else {
                effective_share(share_mode.as_deref(), category)
            };
            let mut amount = from_cents(cents);
            if direction == "K" {
                amount = -amount;
            }

            let entry =
                months
                    .entry(month)
                    .or_insert((Decimal::ZERO, Decimal::ZERO, Decimal::ZERO));
            if mode == "shared" {
                entry.0 += amount;
            } else if mode == "direct" {
                if is_ward {
                    entry.1 += amount;
                } else {
                    entry.2 += amount;
                }
            }
        }

        if is_ward {
            let mut payment_months = months_list.clone();
            payment_months.push(next_month(&last_month)?);
            let payment_placeholders = vec!["?"; payment_months.len()].join(",");
            let query =
                format!("SELECT * FROM transactions WHERE month IN ({payment_placeholders})");
            let mut statement = conn.prepare(&query)?;
            let rows =
                statement.query_map(rusqlite::params_from_iter(payment_months.iter()), |row| {
                    Ok((
                        row.get::<_, String>("tx_date")?,
                        row.get::<_, String>("month")?,
                        row.get::<_, Option<String>>("covers_month")?,
                        row.get::<_, String>("counterparty")?,
                        row.get::<_, String>("description")?,
                        row.get::<_, i64>("amount_cents")?,
                        row.get::<_, Option<String>>("category")?,
                        row.get::<_, String>("direction")?,
                    ))
                })?;
            for row in rows {
                let (
                    date,
                    month,
                    covers_month,
                    counterparty,
                    description,
                    cents,
                    category,
                    direction,
                ) = row?;
                let Some(category) = category.as_deref().and_then(|name| registry.get(name)) else {
                    continue;
                };
                if category.kind != Kind::Transfer || direction != "D" {
                    continue;
                }
                let covered = covers_month.unwrap_or(previous_month(&month)?);
                if !month_set.contains(&covered) {
                    continue;
                }
                let amount = from_cents(cents);
                paid_total += amount;
                transfers.push(json!({
                    "date": date,
                    "month": month,
                    "covers": covered,
                    "counterparty": counterparty,
                    "description": description,
                    "amount": amount.to_string(),
                }));
            }
        }
    }

    let mut month_rows = Vec::new();
    let mut expense_total = Decimal::ZERO;
    let mut transfer_grand_total = Decimal::ZERO;
    let mut shared_total = Decimal::ZERO;
    let mut direct_total = Decimal::ZERO;
    let mut direct_ward_total = Decimal::ZERO;
    for (key, (shared, direct_ward, direct_others)) in &months {
        let share = if size > 0 {
            (*shared / Decimal::from(size)).round_dp(2)
        } else {
            Decimal::ZERO
        };
        let direct = *direct_ward + *direct_others;
        let total = share + direct;
        let transfer = share + *direct_others;
        month_rows.push(json!({
            "month": key,
            "label": month_label(key),
            "shared_total": shared.to_string(),
            "ward_share": share.to_string(),
            "direct": direct.to_string(),
            "direct_ward": direct_ward.to_string(),
            "direct_others": direct_others.to_string(),
            "transfer": transfer.to_string(),
            "ward_total": total.to_string(),
        }));
        shared_total += *shared;
        direct_total += direct;
        direct_ward_total += *direct_ward;
        expense_total += total;
        transfer_grand_total += transfer;
    }

    for (total, _) in income.values() {
        income_total += *total;
    }

    let family = family_values(&settings);
    let in_kind_month = family.total();
    let in_kind_total = in_kind_month * Decimal::from(month_rows.len());
    let cash_gap = if expense_total > income_total {
        expense_total - income_total
    } else {
        Decimal::ZERO
    };
    let family_total = cash_gap + in_kind_total;
    let surplus = if income_total > expense_total {
        income_total - expense_total
    } else {
        Decimal::ZERO
    };
    let count = if month_rows.is_empty() {
        1
    } else {
        month_rows.len()
    };
    let expense_average = (expense_total / Decimal::from(count)).round_dp(2);

    let ward = profiles::read_profiles(root)?
        .into_iter()
        .find(|profile| Some(profile.slug.as_str()) == ward_slug)
        .map(|profile| json!({"slug": profile.slug, "name": profile.name}));

    let mut income_values: Vec<(String, Decimal, usize)> = income
        .into_iter()
        .map(|(name, (total, count))| (name, total, count))
        .collect();
    income_values.sort_by_key(|item| std::cmp::Reverse(item.1));

    transfers.sort_by(|a, b| {
        a["date"]
            .as_str()
            .unwrap_or("")
            .cmp(b["date"].as_str().unwrap_or(""))
    });

    Ok(json!({
        "period_start": start.to_string(),
        "period_end": end.to_string(),
        "court_note": settings.court_note,
        "household_size": size,
        "ward": ward,
        "income": income_values.iter().map(|(name, total, count)| json!({
            "name": name,
            "total": total.to_string(),
            "count": count,
        })).collect::<Vec<_>>(),
        "income_total": income_total.to_string(),
        "months": month_rows,
        "months_count": month_rows.len(),
        "shared_total": shared_total.to_string(),
        "direct_total": direct_total.to_string(),
        "expense_total": expense_total.to_string(),
        "expense_average": expense_average.to_string(),
        "direct_ward_total": direct_ward_total.to_string(),
        "transfer_total": transfer_grand_total.to_string(),
        "family": {
            "housing": family.housing.to_string(),
            "meals": family.meals.to_string(),
            "laundry": family.laundry.to_string(),
            "vehicle": family.vehicle.to_string(),
            "in_kind_month": in_kind_month.to_string(),
            "in_kind_total": in_kind_total.to_string(),
            "cash_gap": cash_gap.to_string(),
            "total": family_total.to_string(),
            "surplus": surplus.to_string(),
        },
        "paid_total": paid_total.to_string(),
        "difference": (paid_total - transfer_grand_total).to_string(),
        "transfers": transfers,
    }))
}
