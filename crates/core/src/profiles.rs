//! Profiilid: iga profiil on oma andmebaas samas kaustas.
//!
//! Profiilid hoitakse `profiles.json` failis, andmed `<slug>.sqlite3`
//! failides. Nii ei saa ühe profiili päringud teise andmeid näha.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

pub const PROFILES_FILE: &str = "profiles.json";
pub const LEGACY_DB: &str = "kuluraamat.sqlite3";
pub const DEFAULT_NAME: &str = "Mina";

#[derive(Debug, Error)]
pub enum ProfileError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, ProfileError>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Profile {
    pub slug: String,
    pub name: String,
    pub created_at: String,
}

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn slugify(name: &str) -> String {
    let decomposed: String = name.nfkd().filter(|ch| !is_combining_mark(*ch)).collect();
    let mut slug = String::new();
    let mut pending_dash = false;
    for ch in decomposed.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            pending_dash = false;
            slug.push(ch.to_ascii_lowercase());
        } else {
            pending_dash = true;
        }
    }
    let slug = slug.trim_matches('-').to_string();
    let slug: String = slug.chars().take(40).collect();
    if slug.is_empty() {
        "profiil".to_string()
    } else {
        slug
    }
}

fn registry(data_dir: &Path) -> PathBuf {
    data_dir.join(PROFILES_FILE)
}

pub fn read_profiles(data_dir: impl AsRef<Path>) -> Result<Vec<Profile>> {
    let path = registry(data_dir.as_ref());
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(path)?;
    let payload: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(payload) => payload,
        Err(_) => return Ok(Vec::new()),
    };
    let Some(items) = payload.as_array() else {
        return Ok(Vec::new());
    };

    let mut profiles = Vec::new();
    for item in items {
        let (Some(slug), Some(name)) = (
            item.get("slug").and_then(|value| value.as_str()),
            item.get("name").and_then(|value| value.as_str()),
        ) else {
            continue;
        };
        let created_at = item
            .get("created_at")
            .and_then(|value| value.as_str())
            .map(ToOwned::to_owned)
            .unwrap_or_else(now_iso);
        profiles.push(Profile {
            slug: slug.to_string(),
            name: name.to_string(),
            created_at,
        });
    }
    Ok(profiles)
}

fn write_profiles(data_dir: &Path, profiles: &[Profile]) -> Result<()> {
    fs::create_dir_all(data_dir)?;
    let raw = serde_json::to_string_pretty(profiles)?;
    fs::write(registry(data_dir), raw)?;
    Ok(())
}

pub fn db_path(data_dir: impl AsRef<Path>, slug: &str) -> PathBuf {
    data_dir.as_ref().join(format!("{slug}.sqlite3"))
}

pub fn get_profile(data_dir: impl AsRef<Path>, slug: &str) -> Result<Option<Profile>> {
    Ok(read_profiles(data_dir)?
        .into_iter()
        .find(|profile| profile.slug == slug))
}

pub fn create_profile(data_dir: impl AsRef<Path>, name: &str) -> Result<Profile> {
    let data_dir = data_dir.as_ref();
    let name = name.trim();
    if name.is_empty() {
        return Err(ProfileError::Invalid(
            "Profiili nimi ei tohi olla tühi".to_string(),
        ));
    }

    let mut profiles = read_profiles(data_dir)?;
    let base = slugify(name);
    let mut slug = base.clone();
    let mut index = 2;
    while profiles.iter().any(|profile| profile.slug == slug) {
        slug = format!("{base}-{index}");
        index += 1;
    }

    let profile = Profile {
        slug,
        name: name.to_string(),
        created_at: now_iso(),
    };
    profiles.push(profile.clone());
    write_profiles(data_dir, &profiles)?;
    Ok(profile)
}

pub fn delete_profile(data_dir: impl AsRef<Path>, slug: &str) -> Result<()> {
    let data_dir = data_dir.as_ref();
    let profiles = read_profiles(data_dir)?;
    if !profiles.iter().any(|profile| profile.slug == slug) {
        return Err(ProfileError::NotFound(format!("Profiili {slug} ei ole")));
    }
    if profiles.len() == 1 {
        return Err(ProfileError::Invalid(
            "Viimast profiili ei saa kustutada".to_string(),
        ));
    }

    let remaining: Vec<Profile> = profiles
        .into_iter()
        .filter(|profile| profile.slug != slug)
        .collect();
    write_profiles(data_dir, &remaining)?;

    let target = db_path(data_dir, slug);
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", target.display()));
    }
    Ok(())
}

pub fn default_slug(data_dir: impl AsRef<Path>) -> Result<String> {
    let profiles = read_profiles(data_dir.as_ref())?;
    if let Some(profile) = profiles.first() {
        return Ok(profile.slug.clone());
    }
    Ok(ensure_default(data_dir)?.slug)
}

/// Tagab, et vähemalt üks profiil on olemas.
///
/// Kui vana ühe failiga andmebaas on juba olemas, teisaldatakse see esimese
/// profiili alla — kasutaja imporditud kuud ei lähe kaduma.
pub fn ensure_default(data_dir: impl AsRef<Path>) -> Result<Profile> {
    let data_dir = data_dir.as_ref();
    let profiles = read_profiles(data_dir)?;
    if let Some(profile) = profiles.first() {
        return Ok(profile.clone());
    }

    let profile = create_profile(data_dir, DEFAULT_NAME)?;
    let legacy = data_dir.join(LEGACY_DB);
    if legacy.exists() {
        let _ = fs::rename(legacy, db_path(data_dir, &profile.slug));
    }
    Ok(profile)
}
