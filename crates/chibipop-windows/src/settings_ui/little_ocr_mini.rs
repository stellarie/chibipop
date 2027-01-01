//! Model version selector for little-ocr-mini.

use super::little_ocr::{
    download_text, download_to_file, get_github_json, has_ext, parse_sha256sums, sha256_file,
    validate_tag, InstalledStatus, LittleOcrReleaseDto, StageCleanup,
};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const REPO: &str = "stellarie/little-ocr-mini";
const RECOMMENDED_ID: &str = "v0.1.0/v6-ctc-sub300.lmin";
const V0_1_0_SUB300_SHA256: &str =
    "24b4032fa1da64017c780cbdfadf87dea3fb95553954e9ff9b0efa262018d6e8";

static STAGE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Formats a display label with version appended.
pub fn format_label(release_tag: &str, asset_name: &str) -> String {
    let stem = strip_lmin_ext(asset_name);
    format!("{stem} ({release_tag})")
}

fn strip_lmin_ext(asset_name: &str) -> &str {
    if asset_name.len() > 5 && asset_name[asset_name.len() - 5..].eq_ignore_ascii_case(".lmin") {
        &asset_name[..asset_name.len() - 5]
    } else {
        asset_name
    }
}

fn validate_asset_name(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > 128 {
        bail!("invalid model asset name: must be 1 to 128 characters");
    }
    if name == "." || name.contains("..") {
        bail!("invalid model asset name: path traversal is not allowed");
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        bail!("invalid model asset name: unsupported characters");
    }
    if !has_ext(Path::new(name), &["lmin"]) || strip_lmin_ext(name).is_empty() {
        bail!("invalid model asset name: must end with .lmin");
    }
    Ok(())
}

/// Splits and validates a `{tag}/{asset}` install ID.
pub fn parse_id(id: &str) -> Result<(&str, &str)> {
    let Some((release_tag, asset_name)) = id.split_once('/') else {
        bail!("invalid model id: expected <tag>/<asset.lmin>");
    };
    if asset_name.contains('/') {
        bail!("invalid model id: unexpected path separator");
    }
    validate_tag(release_tag)?;
    validate_asset_name(asset_name)?;
    Ok((release_tag, asset_name))
}

fn asset_rank(name: &str) -> usize {
    match name {
        "v6-ctc-sub300.lmin" => 0,
        "v6-ctc-sub300-compact.lmin" => 1,
        "v7-mini-pq220.lmin" => 2,
        "v8-mini-pq118.lmin" => 3,
        _ => 4,
    }
}

/// Detects installed `.lmin` status and version.
pub fn detect_installed(plugin_dir: &Path) -> InstalledStatus {
    detect_installed_with_hash(plugin_dir, V0_1_0_SUB300_SHA256)
}

fn detect_installed_with_hash(plugin_dir: &Path, sub300_sha256: &str) -> InstalledStatus {
    let models_dir = plugin_dir.join("models");
    let mut lmin_files: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&models_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && has_ext(&path, &["lmin"]) {
                lmin_files.push(path);
            }
        }
    }
    lmin_files.sort();
    let ready = !lmin_files.is_empty();

    let version_file = models_dir.join(".version");
    if let Ok(raw) = std::fs::read_to_string(&version_file) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let display = match parse_id(trimmed) {
                Ok((tag, asset)) => format_label(tag, asset),
                Err(_) => trimmed.to_string(),
            };
            return InstalledStatus { ready, version: Some(display) };
        }
    }

    let version = if ready {
        let is_sub300 = lmin_files.iter().any(|p| {
            sha256_file(p).is_ok_and(|h| h.eq_ignore_ascii_case(sub300_sha256))
        });
        if is_sub300 {
            Some(format_label("v0.1.0", "v6-ctc-sub300.lmin"))
        } else {
            let stem = lmin_files[0]
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("custom");
            Some(stem.to_string())
        }
    } else {
        None
    };

    InstalledStatus { ready, version }
}

/// Lists non-draft releases that ship `.lmin` assets.
pub fn list_releases() -> Result<Vec<LittleOcrReleaseDto>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=20");
    let json = get_github_json(&url)?;
    parse_releases(&json)
}

fn parse_releases(json: &serde_json::Value) -> Result<Vec<LittleOcrReleaseDto>> {
    let arr = json.as_array().context("expected releases array")?;
    let mut out = Vec::new();
    for item in arr {
        if item.get("draft").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        let Some(release_tag) = item.get("tag_name").and_then(|v| v.as_str()) else {
            continue;
        };
        if validate_tag(release_tag).is_err() {
            continue;
        }
        let published_at = item
            .get("published_at")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let mut asset_names: Vec<&str> = item
            .get("assets")
            .and_then(|a| a.as_array())
            .into_iter()
            .flatten()
            .filter_map(|a| {
                let name = a.get("name")?.as_str()?;
                let url = a.get("browser_download_url")?.as_str()?;
                (!url.is_empty() && validate_asset_name(name).is_ok()).then_some(name)
            })
            .collect();
        asset_names.sort_by(|a, b| asset_rank(a).cmp(&asset_rank(b)).then_with(|| a.cmp(b)));

        for asset_name in asset_names {
            let id = format!("{release_tag}/{asset_name}");
            out.push(LittleOcrReleaseDto {
                recommended: id == RECOMMENDED_ID,
                tag: id,
                name: format_label(release_tag, asset_name),
                published_at: published_at.clone(),
            });
        }
    }
    Ok(out)
}

fn swap_model(
    staged_model: &Path,
    asset_name: &str,
    models_dir: &Path,
    id: &str,
    stage_dir: &Path,
) -> Result<()> {
    let version_stage = stage_dir.join(".version");
    std::fs::write(&version_stage, format!("{id}\n")).context("writing staged .version")?;

    std::fs::create_dir_all(models_dir).context("creating little-ocr-mini models dir")?;
    let backup_dir = stage_dir.join("backup");
    std::fs::create_dir_all(&backup_dir).context("creating backup dir")?;

    let mut backed_up: Vec<std::ffi::OsString> = Vec::new();
    for entry in std::fs::read_dir(models_dir).context("reading little-ocr-mini models dir")? {
        let path = entry?.path();
        if !path.is_file() {
            continue;
        }
        let is_version = path.file_name().and_then(|n| n.to_str()) == Some(".version");
        if is_version || has_ext(&path, &["lmin"]) {
            let name = path.file_name().context("model file has no name")?.to_os_string();
            let dst = backup_dir.join(&name);
            if let Err(e) = std::fs::rename(&path, &dst) {
                restore_backup(&backup_dir, models_dir, &backed_up);
                return Err(e).with_context(|| format!("backing up {}", path.display()));
            }
            backed_up.push(name);
        }
    }

    let model_dst = models_dir.join(asset_name);
    let version_dst = models_dir.join(".version");
    if let Err(e) = std::fs::rename(staged_model, &model_dst)
        .with_context(|| format!("installing {}", model_dst.display()))
        .and_then(|()| {
            std::fs::rename(&version_stage, &version_dst)
                .with_context(|| format!("installing {}", version_dst.display()))
        })
    {
        let _ = std::fs::remove_file(&model_dst);
        let _ = std::fs::remove_file(&version_dst);
        restore_backup(&backup_dir, models_dir, &backed_up);
        return Err(e);
    }

    Ok(())
}

fn restore_backup(backup_dir: &Path, models_dir: &Path, names: &[std::ffi::OsString]) {
    for name in names {
        let _ = std::fs::rename(backup_dir.join(name), models_dir.join(name));
    }
}

/// Downloads, checks, and installs a `.lmin` asset.
pub fn install<F>(plugin_dir: &Path, id: &str, mut on_step: F) -> Result<()>
where
    F: FnMut(&str),
{
    let (release_tag, asset_name) = parse_id(id)?;
    if !plugin_dir.is_dir() {
        bail!(
            "little-ocr-mini plugin folder not found at {}",
            plugin_dir.display()
        );
    }

    on_step(&format!("Fetching release {release_tag}..."));
    let api_url = format!("https://api.github.com/repos/{REPO}/releases/tags/{release_tag}");
    let json = get_github_json(&api_url)?;
    let assets = json
        .get("assets")
        .and_then(|a| a.as_array())
        .context("release has no assets")?;

    let model_url = assets
        .iter()
        .filter_map(|a| {
            let name = a.get("name")?.as_str()?;
            let url = a.get("browser_download_url")?.as_str()?;
            (name == asset_name && !url.is_empty()).then(|| url.to_string())
        })
        .next()
        .with_context(|| format!("release {release_tag} has no asset '{asset_name}'"))?;

    let sums_url = assets
        .iter()
        .filter_map(|a| {
            let name = a.get("name")?.as_str()?;
            let url = a.get("browser_download_url")?.as_str()?;
            name.eq_ignore_ascii_case("SHA256SUMS.txt")
                .then(|| url.to_string())
        })
        .next();

    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    let stage_dir = plugin_dir.join(format!(".models-stage-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&stage_dir);
    std::fs::create_dir_all(&stage_dir).context("creating model staging dir")?;
    let _cleanup = StageCleanup(stage_dir.clone());

    on_step(&format!("Downloading {asset_name}..."));
    let staged_model = stage_dir.join(asset_name);
    download_to_file(&model_url, &staged_model)?;

    if let Some(url) = sums_url {
        on_step("Verifying SHA-256 checksum...");
        let text = download_text(&url)?;
        let sums = parse_sha256sums(&text)?;
        let expected = sums
            .get(asset_name)
            .with_context(|| format!("'{asset_name}' not listed in SHA256SUMS.txt"))?;
        let actual = sha256_file(&staged_model)?;
        if actual != *expected {
            bail!("SHA-256 mismatch for {asset_name}: expected {expected}, got {actual}");
        }
    }

    on_step("Installing model...");
    swap_model(
        &staged_model,
        asset_name,
        &plugin_dir.join("models"),
        id,
        &stage_dir,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_temp_dir(label: &str) -> PathBuf {
        let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "chibipop-little-ocr-mini-test-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn format_label_appends_version() {
        assert_eq!(
            format_label("v0.1.0", "v6-ctc-sub300.lmin"),
            "v6-ctc-sub300 (v0.1.0)"
        );
        assert_eq!(
            format_label("v0.1.0", "v6-ctc-sub300-compact.lmin"),
            "v6-ctc-sub300-compact (v0.1.0)"
        );
        assert_eq!(
            format_label("v0.1.0-small", "v8-mini-pq118.lmin"),
            "v8-mini-pq118 (v0.1.0-small)"
        );
    }

    #[test]
    fn parse_id_accepts_valid_and_rejects_traversal() {
        assert_eq!(
            parse_id("v0.1.0/v6-ctc-sub300.lmin").unwrap(),
            ("v0.1.0", "v6-ctc-sub300.lmin")
        );
        assert_eq!(
            parse_id("v0.1.0-small/v8-mini-pq118.lmin").unwrap(),
            ("v0.1.0-small", "v8-mini-pq118.lmin")
        );
        for bad in [
            "",
            "v0.1.0",
            "v0.1.0/",
            "/v6.lmin",
            "../v0.1.0/v6.lmin",
            "v0.1.0/../v6.lmin",
            "v0.1.0/sub/v6.lmin",
            "v0.1.0/..lmin",
            "v0.1.0/.lmin",
            "v0.1.0/model.zip",
            "v0.1.0/bad name.lmin",
        ] {
            assert!(parse_id(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn parse_releases_expands_and_sorts_lmin_assets() {
        let json = serde_json::json!([
            {
                "tag_name": "v0.1.0",
                "draft": false,
                "published_at": "2026-04-01T00:00:00Z",
                "assets": [
                    { "name": "SHA256SUMS.txt", "browser_download_url": "https://example/sums" },
                    { "name": "v6-ctc-sub300-compact.lmin", "browser_download_url": "https://example/c" },
                    { "name": "v6-ctc-sub300.lmin", "browser_download_url": "https://example/s" }
                ]
            },
            {
                "tag_name": "v0.1.0-draft",
                "draft": true,
                "published_at": "2026-04-02T00:00:00Z",
                "assets": [
                    { "name": "v9.lmin", "browser_download_url": "https://example/d" }
                ]
            }
        ]);
        let list = parse_releases(&json).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].tag, "v0.1.0/v6-ctc-sub300.lmin");
        assert_eq!(list[0].name, "v6-ctc-sub300 (v0.1.0)");
        assert!(list[0].recommended);
        assert_eq!(list[1].tag, "v0.1.0/v6-ctc-sub300-compact.lmin");
        assert_eq!(list[1].name, "v6-ctc-sub300-compact (v0.1.0)");
        assert!(!list[1].recommended);
    }

    #[test]
    fn detect_installed_checks_version_hash_and_stem() {
        let root = test_temp_dir("detect");
        let models = root.join("models");
        std::fs::create_dir_all(&models).unwrap();

        assert_eq!(
            detect_installed(&root),
            InstalledStatus { ready: false, version: None }
        );

        let model_path = models.join("custom-model.lmin");
        std::fs::write(&model_path, b"synthetic-lmin-bytes").unwrap();
        assert_eq!(
            detect_installed(&root),
            InstalledStatus {
                ready: true,
                version: Some("custom-model".to_string()),
            }
        );

        let hash = sha256_file(&model_path).unwrap();
        assert_eq!(
            detect_installed_with_hash(&root, &hash),
            InstalledStatus {
                ready: true,
                version: Some("v6-ctc-sub300 (v0.1.0)".to_string()),
            }
        );

        std::fs::write(models.join(".version"), "v0.1.0-small/v8-mini-pq118.lmin\r\n").unwrap();
        assert_eq!(
            detect_installed_with_hash(&root, &hash),
            InstalledStatus {
                ready: true,
                version: Some("v8-mini-pq118 (v0.1.0-small)".to_string()),
            }
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn swap_model_replaces_old_lmin_and_writes_version() {
        let root = test_temp_dir("swap");
        let models = root.join("models");
        let stage = root.join("stage");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&stage).unwrap();

        std::fs::write(models.join("old.lmin"), b"old-bytes").unwrap();
        let staged = stage.join("v6-ctc-sub300.lmin");
        std::fs::write(&staged, b"new-bytes").unwrap();

        swap_model(
            &staged,
            "v6-ctc-sub300.lmin",
            &models,
            "v0.1.0/v6-ctc-sub300.lmin",
            &stage,
        )
        .unwrap();

        assert!(!models.join("old.lmin").exists());
        assert_eq!(
            std::fs::read(models.join("v6-ctc-sub300.lmin")).unwrap(),
            b"new-bytes"
        );
        assert_eq!(
            detect_installed(&root),
            InstalledStatus {
                ready: true,
                version: Some("v6-ctc-sub300 (v0.1.0)".to_string()),
            }
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
