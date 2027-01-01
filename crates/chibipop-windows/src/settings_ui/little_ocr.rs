//! Model version selector for little-ocr.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const REPO: &str = "stellarie/little-ocr";
const RECOMMENDED_TAG: &str = "v1.3";
const V1_3_DET_SHA256: &str =
    "d9f748af5827ccfb35115694d72d94875f6375e18ce540934526f799e320c77f";
const USER_AGENT: &str = "chibipop";
const API_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const EXTRACT_EXTS: &[&str] = &["locr", "q8pack", "ldet", "bin"];
const REMOVE_EXTS: &[&str] = &["locr", "q8pack", "ldet", "bin", "lctc"];

static STAGE_SEQ: AtomicU64 = AtomicU64::new(0);

/// One downloadable little-ocr model release.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LittleOcrReleaseDto {
    pub tag: String,
    pub name: String,
    pub published_at: String,
    pub recommended: bool,
}

/// Detected state in `little-ocr/models/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledStatus {
    pub ready: bool,
    pub version: Option<String>,
}

pub(crate) struct StageCleanup(pub(crate) PathBuf);

impl Drop for StageCleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct HashingWriter<W> {
    inner: W,
    hasher: Sha256,
}

impl<W: Write> HashingWriter<W> {
    fn new(inner: W) -> Self {
        Self { inner, hasher: Sha256::new() }
    }

    fn finish_hex(mut self) -> Result<String> {
        self.inner.flush()?;
        Ok(hex_digest(&self.hasher.finalize()))
    }
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn hex_digest(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn sha256_reader<R: Read>(mut reader: R) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_digest(&hasher.finalize()))
}

pub(crate) fn sha256_file(path: &Path) -> Result<String> {
    let file = std::fs::File::open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    sha256_reader(file)
}

pub(crate) fn has_ext(path: &Path, exts: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| exts.iter().any(|want| ext.eq_ignore_ascii_case(want)))
}

fn is_model_zip_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("little-ocr-models") && lower.ends_with(".zip")
}

/// Detects installed model status and tag.
pub fn detect_installed(plugin_dir: &Path) -> InstalledStatus {
    detect_installed_with_det_hash(plugin_dir, V1_3_DET_SHA256)
}

fn detect_installed_with_det_hash(plugin_dir: &Path, v1_3_det_sha256: &str) -> InstalledStatus {
    let models_dir = plugin_dir.join("models");
    let mut has_locr = false;
    let mut has_q8pack = false;
    if let Ok(entries) = std::fs::read_dir(&models_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            if has_ext(&path, &["locr"]) {
                has_locr = true;
            } else if has_ext(&path, &["q8pack"]) {
                has_q8pack = true;
            }
        }
    }
    let ready = has_locr && has_q8pack;

    let version_file = models_dir.join(".version");
    if let Ok(raw) = std::fs::read_to_string(&version_file) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return InstalledStatus { ready, version: Some(trimmed.to_string()) };
        }
    }

    let version = if ready {
        let det = models_dir.join("det_q8.ldet");
        if det.is_file()
            && sha256_file(&det).is_ok_and(|h| h.eq_ignore_ascii_case(v1_3_det_sha256))
        {
            Some(RECOMMENDED_TAG.to_string())
        } else {
            Some("custom".to_string())
        }
    } else {
        None
    };

    InstalledStatus { ready, version }
}

/// Validates a GitHub release tag string.
pub fn validate_tag(tag: &str) -> Result<()> {
    if tag.is_empty() || tag.len() > 64 {
        bail!("invalid release tag: must be 1 to 64 characters");
    }
    if tag == "." || tag.contains("..") {
        bail!("invalid release tag: path traversal is not allowed");
    }
    if !tag
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        bail!("invalid release tag: unsupported characters");
    }
    Ok(())
}

/// Lists non-draft releases that ship model zips.
pub fn list_releases() -> Result<Vec<LittleOcrReleaseDto>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=20");
    let json = get_github_json(&url)?;
    parse_releases(&json)
}

pub(crate) fn get_github_json(url: &str) -> Result<serde_json::Value> {
    let mut resp = match ureq::get(url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .header("User-Agent", USER_AGENT)
        .config()
        .timeout_global(Some(API_TIMEOUT))
        .build()
        .call()
    {
        Ok(resp) => resp,
        Err(ureq::Error::StatusCode(403 | 429)) => {
            bail!("GitHub API rate limit exceeded; try again later");
        }
        Err(ureq::Error::StatusCode(404)) => {
            bail!("release not found on GitHub");
        }
        Err(e) => return Err(e).context("reaching GitHub"),
    };
    resp.body_mut()
        .read_json()
        .context("reading GitHub release JSON")
}

fn parse_releases(json: &serde_json::Value) -> Result<Vec<LittleOcrReleaseDto>> {
    let arr = json.as_array().context("expected releases array")?;
    let mut out = Vec::new();
    for item in arr {
        if item.get("draft").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        let Some(tag) = item.get("tag_name").and_then(|v| v.as_str()) else {
            continue;
        };
        if validate_tag(tag).is_err() {
            continue;
        }
        let has_models = item
            .get("assets")
            .and_then(|a| a.as_array())
            .is_some_and(|assets| {
                assets.iter().any(|a| {
                    a.get("name")
                        .and_then(|n| n.as_str())
                        .is_some_and(is_model_zip_name)
                        && a.get("browser_download_url")
                            .and_then(|u| u.as_str())
                            .is_some_and(|u| !u.is_empty())
                })
            });
        if !has_models {
            continue;
        }
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(tag)
            .to_string();
        let published_at = item
            .get("published_at")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        out.push(LittleOcrReleaseDto {
            tag: tag.to_string(),
            name,
            published_at,
            recommended: tag == RECOMMENDED_TAG,
        });
    }
    Ok(out)
}

/// Parses `SHA256SUMS.txt` into a map.
pub fn parse_sha256sums(text: &str) -> Result<HashMap<String, String>> {
    let clean = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut map = HashMap::new();
    for raw_line in clean.lines() {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (hash_raw, rest) = line
            .split_once(char::is_whitespace)
            .with_context(|| format!("malformed SHA256SUMS line: {line}"))?;
        if hash_raw.len() != 64 || !hash_raw.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("invalid SHA-256 digest in SHA256SUMS.txt: {hash_raw}");
        }
        let rest = rest.trim_start();
        let name_raw = rest.strip_prefix('*').unwrap_or(rest).trim();
        let normalized = normalize_sum_name(name_raw)?;
        let hash = hash_raw.to_ascii_lowercase();
        if let Some(prev) = map.insert(normalized.clone(), hash.clone()) {
            if prev != hash {
                bail!("conflicting checksum entries for {normalized}");
            }
        }
    }
    if map.is_empty() {
        bail!("SHA256SUMS.txt contained no checksum entries");
    }
    Ok(map)
}

fn normalize_sum_name(raw: &str) -> Result<String> {
    let mut s = raw.replace('\\', "/");
    while let Some(stripped) = s.strip_prefix("./") {
        s = stripped.to_string();
    }
    if s.is_empty() || s.starts_with('/') || s.contains(':') {
        bail!("unsafe filename in SHA256SUMS.txt: {raw}");
    }
    for seg in s.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            bail!("unsafe filename in SHA256SUMS.txt: {raw}");
        }
    }
    Ok(s)
}

fn parse_zip_components(raw: &str) -> Result<Vec<String>> {
    if raw.starts_with('/') || raw.starts_with('\\') {
        bail!("unsafe zip entry: {raw}");
    }
    let trimmed = raw.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let mut parts = Vec::new();
    for seg in trimmed.split(['/', '\\']) {
        if seg.is_empty() || seg == "." || seg == ".." || seg.contains(':') {
            bail!("unsafe zip entry: {raw}");
        }
        parts.push(seg.to_string());
    }
    let normalized = parts.join("/");
    for comp in Path::new(&normalized).components() {
        if !matches!(comp, Component::Normal(_)) {
            bail!("unsafe zip entry: {raw}");
        }
    }
    Ok(parts)
}

fn verify_and_extract_zip(
    zip_path: &Path,
    zip_asset_name: &str,
    sums: Option<&HashMap<String, String>>,
    extract_dir: &Path,
) -> Result<()> {
    if let Some(sums) = sums {
        let zip_entries: Vec<(&String, &String)> = sums
            .iter()
            .filter(|(k, _)| k.to_ascii_lowercase().ends_with(".zip"))
            .collect();
        if !zip_entries.is_empty() {
            let expected = sums
                .get(zip_asset_name)
                .with_context(|| {
                    format!("archive '{zip_asset_name}' not listed in SHA256SUMS.txt")
                })?;
            let actual = sha256_file(zip_path)?;
            if actual != *expected {
                bail!(
                    "SHA-256 mismatch for {zip_asset_name}: expected {expected}, got {actual}"
                );
            }
        }
    }

    let file = std::fs::File::open(zip_path).context("opening downloaded model zip")?;
    let mut archive = zip::ZipArchive::new(file).context("reading model zip")?;

    let mut entries = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let is_dir = entry.is_dir();
        let parts = parse_zip_components(entry.name())?;
        if !parts.is_empty() {
            entries.push((i, is_dir, parts));
        }
    }

    let strip_prefix = entries
        .first()
        .map(|(_, _, p)| p[0].as_str())
        .filter(|first| {
            entries.iter().all(|(_, _, p)| p[0] == *first)
                && entries.iter().any(|(_, is_dir, p)| !*is_dir && p.len() >= 2)
        })
        .is_some();

    std::fs::create_dir_all(extract_dir).context("creating staging extract dir")?;

    let mut hashes_by_rel: HashMap<String, String> = HashMap::new();
    let mut hashes_by_name: HashMap<String, String> = HashMap::new();
    let mut has_locr = false;
    let mut has_q8pack = false;

    for (idx, is_dir, parts) in &entries {
        if *is_dir {
            continue;
        }
        let slice = if strip_prefix { &parts[1..] } else { &parts[..] };
        if slice.is_empty() {
            continue;
        }
        let rel = slice.join("/");
        let full_rel = parts.join("/");
        let file_name = slice.last().expect("non-empty slice");
        let mut entry = archive.by_index(*idx)?;

        let hash = if has_ext(Path::new(file_name), EXTRACT_EXTS) {
            let dst = extract_dir.join(file_name);
            if dst.exists() {
                bail!("duplicate model file in archive: {file_name}");
            }
            let out = std::fs::File::create(&dst)
                .with_context(|| format!("creating staged {file_name}"))?;
            let mut writer = HashingWriter::new(out);
            std::io::copy(&mut entry, &mut writer)
                .with_context(|| format!("extracting {file_name}"))?;
            if has_ext(&dst, &["locr"]) {
                has_locr = true;
            } else if has_ext(&dst, &["q8pack"]) {
                has_q8pack = true;
            }
            writer.finish_hex()?
        } else if sums.is_some() {
            sha256_reader(&mut entry)
                .with_context(|| format!("hashing skipped archive entry {rel}"))?
        } else {
            continue;
        };

        hashes_by_rel.insert(rel, hash.clone());
        hashes_by_rel.insert(full_rel, hash.clone());
        hashes_by_name.entry(file_name.clone()).or_insert(hash);
    }

    if let Some(sums) = sums {
        for (name, expected) in sums {
            if name.to_ascii_lowercase().ends_with(".zip") {
                continue;
            }
            let actual = hashes_by_rel
                .get(name)
                .or_else(|| hashes_by_name.get(name))
                .with_context(|| {
                    format!("SHA256SUMS.txt entry '{name}' was not found in archive")
                })?;
            if actual != expected {
                bail!("SHA-256 mismatch for {name}: expected {expected}, got {actual}");
            }
        }
    }

    if !has_locr || !has_q8pack {
        bail!("archive is missing required .locr or .q8pack model files");
    }

    Ok(())
}

fn swap_models(extract_dir: &Path, models_dir: &Path, tag: &str) -> Result<()> {
    swap_models_with(extract_dir, models_dir, tag, |src, dst| {
        std::fs::rename(src, dst)
    })
}

fn swap_models_with<F>(
    extract_dir: &Path,
    models_dir: &Path,
    tag: &str,
    mut promote_next: F,
) -> Result<()>
where
    F: FnMut(&Path, &Path) -> std::io::Result<()>,
{
    let parent = models_dir
        .parent()
        .context("models dir has no parent directory")?;
    std::fs::create_dir_all(parent).context("creating little-ocr models parent dir")?;

    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    let next_dir = parent.join(format!(".models-next-{}-{seq}", std::process::id()));
    let backup_dir = parent.join(format!(".models-backup-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&next_dir);
    let _ = std::fs::remove_dir_all(&backup_dir);
    std::fs::create_dir_all(&next_dir).context("creating next models dir")?;
    let _next_cleanup = StageCleanup(next_dir.clone());

    // Preserve any unrelated non-model files currently in models_dir.
    if models_dir.is_dir() {
        for entry in std::fs::read_dir(models_dir).context("reading little-ocr models dir")? {
            let path = entry?.path();
            if !path.is_file() {
                continue;
            }
            let is_version = path.file_name().and_then(|n| n.to_str()) == Some(".version");
            if !is_version && !has_ext(&path, REMOVE_EXTS) {
                let name = path.file_name().context("existing file has no name")?;
                std::fs::copy(&path, next_dir.join(name))
                    .with_context(|| format!("preserving {}", path.display()))?;
            }
        }
    }

    // Populate the complete sibling directory before touching the live models dir.
    for entry in std::fs::read_dir(extract_dir).context("reading staged models dir")? {
        let src = entry?.path();
        if !src.is_file() {
            continue;
        }
        let name = src.file_name().context("staged file has no name")?;
        let dst = next_dir.join(name);
        if std::fs::rename(&src, &dst).is_err() {
            std::fs::copy(&src, &dst)
                .with_context(|| format!("staging {}", dst.display()))?;
        }
    }
    std::fs::write(next_dir.join(".version"), format!("{tag}\n"))
        .context("writing staged .version")?;

    let had_existing = models_dir.exists();
    if had_existing {
        std::fs::rename(models_dir, &backup_dir)
            .with_context(|| format!("backing up {}", models_dir.display()))?;
    }

    if let Err(e) = promote_next(&next_dir, models_dir) {
        let mut err = anyhow::Error::new(e)
            .context(format!("installing models into {}", models_dir.display()));
        if had_existing && backup_dir.exists() {
            if let Err(rb) = std::fs::rename(&backup_dir, models_dir) {
                err = err.context(format!("and restoring previous models failed: {rb}"));
            }
        }
        return Err(err);
    }

    if had_existing && backup_dir.exists() {
        std::fs::remove_dir_all(&backup_dir)
            .with_context(|| format!("removing backup {}", backup_dir.display()))?;
    }

    Ok(())
}

pub(crate) fn download_to_file(url: &str, dst: &Path) -> Result<()> {
    let resp = ureq::get(url)
        .header("User-Agent", USER_AGENT)
        .config()
        .timeout_global(Some(DOWNLOAD_TIMEOUT))
        .build()
        .call()
        .with_context(|| format!("downloading {url}"))?;
    let mut body = resp.into_body();
    let mut file = std::fs::File::create(dst)
        .with_context(|| format!("creating {}", dst.display()))?;
    std::io::copy(&mut body.as_reader(), &mut file)
        .with_context(|| format!("writing {}", dst.display()))?;
    Ok(())
}

pub(crate) fn download_text(url: &str) -> Result<String> {
    let mut resp = ureq::get(url)
        .header("User-Agent", USER_AGENT)
        .config()
        .timeout_global(Some(API_TIMEOUT))
        .build()
        .call()
        .with_context(|| format!("downloading {url}"))?;
    resp.body_mut()
        .read_to_string()
        .context("reading text response")
}

/// Downloads, checks, and installs a release.
pub fn install<F>(plugin_dir: &Path, tag: &str, mut on_step: F) -> Result<()>
where
    F: FnMut(&str),
{
    validate_tag(tag)?;
    if !plugin_dir.is_dir() {
        bail!("little-ocr plugin folder not found at {}", plugin_dir.display());
    }

    on_step(&format!("Fetching release {tag}..."));
    let api_url = format!("https://api.github.com/repos/{REPO}/releases/tags/{tag}");
    let json = get_github_json(&api_url)?;
    let assets = json
        .get("assets")
        .and_then(|a| a.as_array())
        .context("release has no assets")?;

    let (zip_name, zip_url) = assets
        .iter()
        .filter_map(|a| {
            let name = a.get("name")?.as_str()?;
            let url = a.get("browser_download_url")?.as_str()?;
            is_model_zip_name(name).then(|| (name.to_string(), url.to_string()))
        })
        .next()
        .with_context(|| format!("release {tag} has no little-ocr-models zip asset"))?;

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

    on_step(&format!("Downloading {zip_name}..."));
    let zip_path = stage_dir.join(&zip_name);
    download_to_file(&zip_url, &zip_path)?;

    let sums = if let Some(url) = sums_url {
        on_step("Verifying SHA-256 checksums...");
        let text = download_text(&url)?;
        Some(parse_sha256sums(&text)?)
    } else {
        None
    };

    on_step("Extracting model files...");
    let extract_dir = stage_dir.join("extracted");
    verify_and_extract_zip(&zip_path, &zip_name, sums.as_ref(), &extract_dir)?;

    on_step("Installing models...");
    swap_models(&extract_dir, &plugin_dir.join("models"), tag)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_temp_dir(label: &str) -> PathBuf {
        let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir()
            .join(format!("chibipop-little-ocr-test-{label}-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = std::fs::File::create(path).unwrap();
        let mut w = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        for (name, body) in entries {
            w.start_file(*name, opts).unwrap();
            w.write_all(body).unwrap();
        }
        w.finish().unwrap();
    }

    fn sha256_bytes(bytes: &[u8]) -> String {
        sha256_reader(bytes).unwrap()
    }

    #[test]
    fn validate_tag_accepts_safe_and_rejects_unsafe() {
        for ok in ["v1.3", "v1.5.1", "v2.0-rc1", "release_2026.01"] {
            assert!(validate_tag(ok).is_ok(), "should accept {ok}");
        }
        let too_long = "a".repeat(65);
        for bad in [
            "",
            ".",
            "..",
            "v1..3",
            "../v1.3",
            "v1/3",
            "v1\\3",
            "v1 3",
            "v1?x=1",
            &too_long,
        ] {
            assert!(validate_tag(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn parse_sha256sums_handles_crlf_and_rejects_bad_lines() {
        let h1 = "a".repeat(64);
        let h2 = "B".repeat(64);
        let text = format!(
            "\u{feff}# comment\r\n{h1}  little-ocr-models-v1.3.zip\r\n{h2} *./det_q8.ldet\r\n\r\n"
        );
        let map = parse_sha256sums(&text).unwrap();
        assert_eq!(map.get("little-ocr-models-v1.3.zip"), Some(&h1));
        assert_eq!(map.get("det_q8.ldet"), Some(&"b".repeat(64)));

        assert!(parse_sha256sums("").is_err());
        assert!(parse_sha256sums("not-a-hash  file.bin\n").is_err());
        assert!(parse_sha256sums(&format!("{h1}  ../evil.locr\n")).is_err());
    }

    #[test]
    fn verify_and_extract_zip_handles_zip_only_and_zip_plus_files() {
        let root = test_temp_dir("sums");
        let zip_path = root.join("little-ocr-models-v1.3.zip");
        let locr = b"locr-bytes";
        let q8 = b"q8pack-bytes";
        let det = b"det-bytes";
        let lctc = b"unused-lctc";
        write_zip(
            &zip_path,
            &[
                ("model.locr", locr),
                ("pan_cjk.q8pack", q8),
                ("det_q8.ldet", det),
                ("extra.lctc", lctc),
            ],
        );
        let zip_hash = sha256_file(&zip_path).unwrap();

        // Zip-only SHA256SUMS.txt with CRLF.
        let zip_only = parse_sha256sums(&format!(
            "{zip_hash}  little-ocr-models-v1.3.zip\r\n"
        ))
        .unwrap();
        let out1 = root.join("out1");
        verify_and_extract_zip(
            &zip_path,
            "little-ocr-models-v1.3.zip",
            Some(&zip_only),
            &out1,
        )
        .unwrap();
        assert!(out1.join("model.locr").is_file());
        assert!(out1.join("pan_cjk.q8pack").is_file());
        assert!(out1.join("det_q8.ldet").is_file());
        assert!(!out1.join("extra.lctc").exists());

        // Zip and files, including skipped .lctc.
        let combined = parse_sha256sums(&format!(
            "{zip_hash}  little-ocr-models-v1.3.zip\r\n\
             {}  model.locr\r\n\
             {}  pan_cjk.q8pack\r\n\
             {}  det_q8.ldet\r\n\
             {}  extra.lctc\r\n",
            sha256_bytes(locr),
            sha256_bytes(q8),
            sha256_bytes(det),
            sha256_bytes(lctc),
        ))
        .unwrap();
        let out2 = root.join("out2");
        verify_and_extract_zip(
            &zip_path,
            "little-ocr-models-v1.3.zip",
            Some(&combined),
            &out2,
        )
        .unwrap();
        assert!(!out2.join("extra.lctc").exists());

        // Zip hash mismatch fails closed.
        let bad_zip = parse_sha256sums(&format!(
            "{}  little-ocr-models-v1.3.zip\n",
            "0".repeat(64)
        ))
        .unwrap();
        let err = verify_and_extract_zip(
            &zip_path,
            "little-ocr-models-v1.3.zip",
            Some(&bad_zip),
            &root.join("out_bad_zip"),
        )
        .unwrap_err();
        assert!(err.to_string().contains("SHA-256 mismatch"), "{err}");

        // Extracted file hash mismatch fails closed.
        let bad_file = parse_sha256sums(&format!(
            "{zip_hash}  little-ocr-models-v1.3.zip\n\
             {}  det_q8.ldet\n",
            "f".repeat(64)
        ))
        .unwrap();
        let err = verify_and_extract_zip(
            &zip_path,
            "little-ocr-models-v1.3.zip",
            Some(&bad_file),
            &root.join("out_bad_file"),
        )
        .unwrap_err();
        assert!(err.to_string().contains("SHA-256 mismatch"), "{err}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn verify_and_extract_zip_rejects_zip_slip() {
        let root = test_temp_dir("zipslip");
        let zip_path = root.join("bad.zip");
        write_zip(
            &zip_path,
            &[
                ("model.locr", b"ok"),
                ("pan_cjk.q8pack", b"ok"),
                ("../escape.locr", b"evil"),
            ],
        );
        let err = verify_and_extract_zip(
            &zip_path,
            "bad.zip",
            None,
            &root.join("out"),
        )
        .unwrap_err();
        assert!(err.to_string().contains("unsafe zip entry"), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn detect_installed_checks_version_file_and_fallbacks() {
        let root = test_temp_dir("detect");
        let models = root.join("models");
        std::fs::create_dir_all(&models).unwrap();

        // Missing models -> not ready.
        assert_eq!(
            detect_installed(&root),
            InstalledStatus { ready: false, version: None }
        );

        // Models without .version or v1.3 det -> custom.
        std::fs::write(models.join("m.locr"), b"locr").unwrap();
        std::fs::write(models.join("p.q8pack"), b"q8").unwrap();
        let det_bytes = b"synthetic-v1.3-det";
        std::fs::write(models.join("det_q8.ldet"), det_bytes).unwrap();
        assert_eq!(
            detect_installed(&root),
            InstalledStatus { ready: true, version: Some("custom".to_string()) }
        );

        // Matching det_q8.ldet hash -> v1.3 fallback.
        let det_hash = sha256_bytes(det_bytes);
        assert_eq!(
            detect_installed_with_det_hash(&root, &det_hash),
            InstalledStatus { ready: true, version: Some("v1.3".to_string()) }
        );

        // Explicit .version file overrides fallback.
        std::fs::write(models.join(".version"), "  v1.6.0\r\n").unwrap();
        assert_eq!(
            detect_installed_with_det_hash(&root, &det_hash),
            InstalledStatus { ready: true, version: Some("v1.6.0".to_string()) }
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn swap_models_replaces_old_files_and_writes_version() {
        let root = test_temp_dir("swap");
        let models = root.join("models");
        let extract = root.join("extract");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&extract).unwrap();

        std::fs::write(models.join("old.locr"), b"old").unwrap();
        std::fs::write(models.join("old.lctc"), b"old-lctc").unwrap();
        std::fs::write(extract.join("new.locr"), b"new").unwrap();
        std::fs::write(extract.join("pan_cjk.q8pack"), b"q8").unwrap();

        swap_models(&extract, &models, "v1.4").unwrap();

        assert!(!models.join("old.locr").exists());
        assert!(!models.join("old.lctc").exists());
        assert_eq!(std::fs::read(models.join("new.locr")).unwrap(), b"new");
        assert_eq!(std::fs::read(models.join("pan_cjk.q8pack")).unwrap(), b"q8");
        assert_eq!(
            detect_installed(&root),
            InstalledStatus { ready: true, version: Some("v1.4".to_string()) }
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn swap_models_restores_previous_models_on_failure() {
        let root = test_temp_dir("swap-rollback");
        let models = root.join("models");
        let extract = root.join("extract");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&extract).unwrap();

        std::fs::write(models.join("old.locr"), b"old-locr").unwrap();
        std::fs::write(models.join("old.q8pack"), b"old-q8").unwrap();
        std::fs::write(models.join(".version"), "v1.3\n").unwrap();

        std::fs::write(extract.join("new.locr"), b"new-locr").unwrap();
        std::fs::write(extract.join("new.q8pack"), b"new-q8").unwrap();

        let err = swap_models_with(&extract, &models, "v1.4", |_src, _dst| {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "injected swap failure",
            ))
        })
        .unwrap_err();
        assert!(format!("{err:#}").contains("injected swap failure"));

        // Previous working models and version must be completely restored.
        assert_eq!(std::fs::read(models.join("old.locr")).unwrap(), b"old-locr");
        assert_eq!(std::fs::read(models.join("old.q8pack")).unwrap(), b"old-q8");
        assert!(!models.join("new.locr").exists());
        assert_eq!(
            detect_installed(&root),
            InstalledStatus { ready: true, version: Some("v1.3".to_string()) }
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
