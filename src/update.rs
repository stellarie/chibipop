//! The release check and the Windows self-update.
//!
//! Both platforms read `releases/latest` and use the same asset name contract.
//! Each platform has one suffix. This contract remains fixed
//! (`docs/RELEASING.md`).
//!
//! Only Windows writes files. The `.new`/`.old` executable swap uses
//! `#[cfg(windows)]`, so Linux never replaces the installed binary.
//! A pacman-owned `/usr/bin/chibipop` must not self-modify. The Linux settings
//! button reports a newer version and stops
//! (ARCHITECTURE.md#packaging-and-ci).
//!
//! This guarantee comes from compilation, not a runtime flag. Linux does not
//! build the swap, so no Linux path can reach or enable it.

use anyhow::{Context, Result};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);
const REPO: &str = "stellarie/chibipop";
const ASSET_PREFIX: &str = "chibipop-v";
const USER_AGENT: &str = concat!("chibipop/", env!("CARGO_PKG_VERSION"));

/// Identifies the platform asset that a release check seeks.
///
/// A release has one asset per platform. Names differ only by their tail, so
/// the tail determines the platform. The prefix and both suffixes are fixed.
/// Every shipped binary, even an installed binary, parses these names from
/// `releases/latest`. This matcher must accept both forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Linux,
}

impl Platform {
    /// The platform this binary was built for.
    pub const HOST: Platform = if cfg!(windows) { Platform::Windows } else { Platform::Linux };

    /// The release asset suffix for this platform.
    pub const fn asset_suffix(self) -> &'static str {
        match self {
            Platform::Windows => "-windows-x64.zip",
            Platform::Linux => "-linux-x64.tar.gz",
        }
    }

    /// True when `name` is this platform's release asset.
    pub fn owns_asset(self, name: &str) -> bool {
        name.starts_with(ASSET_PREFIX) && name.ends_with(self.asset_suffix())
    }
}

/// Release information that is newer than this build, as `releases/latest` describes it.
///
/// The asset is optional because version news helps even without an asset. A
/// release can lack this platform's asset because it predates the platform or
/// its upload failed. The user still needs the version report. Only a download
/// needs the asset, so the Windows swap uses [`Release`] instead of `News`.
#[derive(Debug)]
pub struct News {
    pub tag: String,
    pub body: String,
    pub html_url: Option<String>,
    pub asset: Option<Asset>,
}

/// One release asset: its download URL and its user-visible name.
#[derive(Debug)]
pub struct Asset {
    pub name: String,
    pub url: String,
}

/// A newer release with a downloadable asset. The Windows swap consumes this
/// input.
///
/// Linux does not define this type, so Linux code cannot hold a URL that it
/// must write to disk.
#[cfg(windows)]
#[derive(Debug)]
pub struct Release {
    pub tag: String,
    pub body: String,
    pub html_url: Option<String>,
    pub asset_url: String,
    pub asset_name: String,
}

/// The newer release for this platform when its asset is downloadable.
#[cfg(windows)]
pub fn check(current: &str) -> Result<Option<Release>> {
    match news(current)? {
        Some(news) => Ok(Some(downloadable(news)?)),
        None => Ok(None),
    }
}

/// Converts version news into the swap input.
///
/// Version news without an asset cannot provide a download, so the update
/// check returns an error instead of a report.
#[cfg(windows)]
fn downloadable(news: News) -> Result<Release> {
    let asset = news.asset.context("no matching asset in release")?;
    Ok(Release {
        tag: news.tag,
        body: news.body,
        html_url: news.html_url,
        asset_url: asset.url,
        asset_name: asset.name,
    })
}

/// The newer release for this build's platform, asset or not.
pub fn news(current: &str) -> Result<Option<News>> {
    news_at(&format!("https://api.github.com/repos/{REPO}/releases/latest"), current)
}

/// Calls [`news`] with a named endpoint.
///
/// The URL argument lets tests point the request, payload, and matcher at a
/// local server. Shipped call sites use the fixed repository.
pub fn news_at(api_url: &str, current: &str) -> Result<Option<News>> {
    let mut resp = match ureq::get(api_url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .header("User-Agent", USER_AGENT)
        .config()
        .timeout_global(Some(TIMEOUT))
        .build()
        .call()
    {
        Ok(resp) => resp,
        Err(ureq::Error::StatusCode(403 | 429)) => {
            anyhow::bail!("GitHub API rate limit exceeded; try again later");
        }
        Err(e) => return Err(e).context("reaching GitHub"),
    };
    let json: serde_json::Value = resp
        .body_mut()
        .read_json()
        .context("reading release JSON")?;

    latest(&json, current, Platform::HOST)
}

/// Returns the release that `releases/latest` describes when it is newer than
/// `current`. It includes `platform`'s asset when one exists.
fn latest(
    json: &serde_json::Value,
    current: &str,
    platform: Platform,
) -> Result<Option<News>> {
    let tag = json.get("tag_name")
        .and_then(|t| t.as_str())
        .context("no tag_name")?
        .to_string();
    let remote = tag.strip_prefix('v').unwrap_or(&tag);

    if !is_newer(remote, current) {
        return Ok(None);
    }

    let assets = json.get("assets")
        .and_then(|a| a.as_array())
        .context("no assets array")?;
    let matched = assets
        .iter()
        .filter_map(|a| Some((a.get("name")?.as_str()?, a)))
        .find(|(name, _)| platform.owns_asset(name));
    // A name that matches without a URL means a broken payload, not a release
    // without an asset. Return the error instead of a silent report.
    let asset = match matched {
        Some((name, a)) => Some(Asset {
            name: name.to_string(),
            url: a.get("browser_download_url")
                .and_then(|u| u.as_str())
                .context("no download URL")?
                .to_string(),
        }),
        None => None,
    };

    let body = json
        .get("body")
        .and_then(|b| b.as_str())
        .unwrap_or("")
        .to_string();
    let html_url = json
        .get("html_url")
        .and_then(|u| u.as_str())
        .map(ToString::to_string);

    Ok(Some(News { tag, body, html_url, asset }))
}

/// Downloads and replaces the release files. Windows only.
#[cfg(windows)]
pub fn download_and_replace(release: &Release) -> Result<()> {
    const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);

    let exe = std::env::current_exe().context("locating chibipop.exe")?;
    let dir = exe.parent().context("exe has no parent")?;
    let zip_path = dir.join("chibipop.update.zip");

    let resp = ureq::get(&release.asset_url)
        .header("User-Agent", USER_AGENT)
        .config()
        .timeout_global(Some(DOWNLOAD_TIMEOUT))
        .build()
        .call()
        .context("downloading release")?;

    let mut body = resp.into_body();
    let mut file = std::fs::File::create(&zip_path)
        .context("creating update zip")?;
    std::io::copy(&mut body.as_reader(), &mut file)
        .context("writing update zip")?;
    drop(file);

    let res = extract_release_zip(&zip_path, dir);
    let _ = std::fs::remove_file(&zip_path);
    res
}

/// Validates one archive path against traversal.
#[cfg(windows)]
fn parse_zip_components(raw: &str) -> Result<Vec<String>> {
    if raw.starts_with('/') || raw.starts_with('\\') {
        anyhow::bail!("unsafe zip entry: {raw}");
    }
    let trimmed = raw.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let mut parts = Vec::new();
    for seg in trimmed.split(['/', '\\']) {
        if seg.is_empty() || seg == "." || seg == ".." || seg.contains(':') {
            anyhow::bail!("unsafe zip entry: {raw}");
        }
        parts.push(seg.to_string());
    }
    let normalized = parts.join("/");
    for comp in std::path::Path::new(&normalized).components() {
        if !matches!(comp, std::path::Component::Normal(_)) {
            anyhow::bail!("unsafe zip entry: {raw}");
        }
    }
    Ok(parts)
}

/// True when `rel` is a user-owned path to preserve.
#[cfg(windows)]
fn is_preserved_user_path(rel: &std::path::Path) -> bool {
    let parts: Vec<String> = rel
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    match parts.as_slice() {
        [f] if matches!(f.as_str(), "config.toml" | "popup.css" | "search.css") => true,
        [first, ..] if matches!(first.as_str(), "dictionaries" | "screenshots") => true,
        [a, b, c, ..]
            if a == "plugins"
                && b == "meikiocr"
                && matches!(c.as_str(), ".venv" | "hf-cache") =>
        {
            true
        }
        [a, b, c] if a == "plugins" && b == "meikiocr" && c == "config.toml" => true,
        _ => false,
    }
}

/// Stages and commits a full release zip archive.
#[cfg(windows)]
pub fn extract_release_zip(
    zip_path: &std::path::Path,
    install_dir: &std::path::Path,
) -> Result<()> {
    let file = std::fs::File::open(zip_path)
        .context("opening update zip")?;
    let mut archive = zip::ZipArchive::new(file)
        .context("reading update zip")?;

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

    let new_exe = install_dir.join("chibipop.new.exe");
    let new_settings_exe = install_dir.join("chibipop-settings.new.exe");
    let stage_dir = install_dir.join("chibipop.update.stage");
    let _ = std::fs::remove_file(&new_exe);
    let _ = std::fs::remove_file(&new_settings_exe);
    let _ = std::fs::remove_dir_all(&stage_dir);

    let stage_result = (|| -> Result<(Vec<std::path::PathBuf>, bool)> {
        let mut found_exe = false;
        let mut found_settings_exe = false;
        let mut staged = Vec::new();
        for (idx, is_dir, parts) in &entries {
            if *is_dir {
                continue;
            }
            let slice = if strip_prefix { &parts[1..] } else { &parts[..] };
            if slice.is_empty() {
                continue;
            }
            let mut rel = std::path::PathBuf::new();
            for seg in slice {
                rel.push(seg);
            }
            let mut entry = archive.by_index(*idx)?;
            if slice.len() == 1 && slice[0].eq_ignore_ascii_case("chibipop.exe") {
                let mut out = std::fs::File::create(&new_exe)
                    .context("creating new exe")?;
                std::io::copy(&mut entry, &mut out)
                    .context("extracting exe")?;
                found_exe = true;
                continue;
            }
            if slice.len() == 1 && slice[0].eq_ignore_ascii_case("chibipop-settings.exe") {
                let mut out = std::fs::File::create(&new_settings_exe)
                    .context("creating new settings exe")?;
                std::io::copy(&mut entry, &mut out)
                    .context("extracting settings exe")?;
                found_settings_exe = true;
                continue;
            }
            if is_preserved_user_path(&rel) && install_dir.join(&rel).exists() {
                continue;
            }
            let dst = stage_dir.join(&rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("creating stage dir for {}", rel.display()))?;
            }
            let mut out = std::fs::File::create(&dst)
                .with_context(|| format!("staging {}", rel.display()))?;
            std::io::copy(&mut entry, &mut out)
                .with_context(|| format!("extracting {}", rel.display()))?;
            staged.push(rel);
        }
        if !found_exe {
            anyhow::bail!("no chibipop.exe found in the release zip");
        }
        Ok((staged, found_settings_exe))
    })();

    let (staged, found_settings_exe) = match stage_result {
        Ok(result) => result,
        Err(e) => {
            let _ = std::fs::remove_file(&new_exe);
            let _ = std::fs::remove_file(&new_settings_exe);
            let _ = std::fs::remove_dir_all(&stage_dir);
            return Err(e);
        }
    };

    let mut replaced: Vec<ReplacedFile> = Vec::new();
    let mut staged_backups: Vec<std::path::PathBuf> = Vec::new();

    let commit_res = (|| -> Result<()> {
        replaced.push(swap_exe(
            install_dir,
            "chibipop.exe",
            "chibipop.old",
            &new_exe,
        )?);

        if found_settings_exe {
            replaced.push(swap_exe(
                install_dir,
                "chibipop-settings.exe",
                "chibipop-settings.old",
                &new_settings_exe,
            )?);
        }

        for rel in &staged {
            let src = stage_dir.join(rel);
            let dst = install_dir.join(rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("creating dir for {}", rel.display()))?;
            }
            let backup = if dst.exists() {
                let aside = aside_path(&dst);
                let _ = std::fs::remove_file(&aside);
                std::fs::rename(&dst, &aside)
                    .with_context(|| format!("backing up old {}", rel.display()))?;
                Some(aside)
            } else {
                None
            };
            if let Err(e) = std::fs::rename(&src, &dst) {
                if let Some(aside) = &backup {
                    let _ = std::fs::rename(aside, &dst);
                }
                return Err(e).with_context(|| format!("installing {}", rel.display()));
            }
            if let Some(aside) = &backup {
                staged_backups.push(aside.clone());
            }
            replaced.push(ReplacedFile { dst, backup });
        }
        Ok(())
    })();

    if let Err(e) = commit_res {
        for entry in replaced.into_iter().rev() {
            let _ = std::fs::remove_file(&entry.dst);
            if let Some(backup) = entry.backup {
                let _ = std::fs::rename(&backup, &entry.dst);
            }
        }
        let _ = std::fs::remove_file(&new_exe);
        let _ = std::fs::remove_file(&new_settings_exe);
        let _ = std::fs::remove_dir_all(&stage_dir);
        return Err(e);
    }

    for aside in staged_backups {
        let _ = std::fs::remove_file(&aside);
    }
    let _ = std::fs::remove_dir_all(&stage_dir);
    Ok(())
}

#[cfg(windows)]
const ASIDE_EXT: &str = "chibipop-old";

#[cfg(windows)]
struct ReplacedFile {
    dst: std::path::PathBuf,
    backup: Option<std::path::PathBuf>,
}

#[cfg(windows)]
fn aside_path(dst: &std::path::Path) -> std::path::PathBuf {
    let mut name = dst.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(ASIDE_EXT);
    dst.with_file_name(name)
}

/// Replaces one running executable via a `.old` rename.
#[cfg(windows)]
fn swap_exe(
    install_dir: &std::path::Path,
    exe_name: &str,
    old_name: &str,
    new_exe: &std::path::Path,
) -> Result<ReplacedFile> {
    let exe = install_dir.join(exe_name);
    let old_exe = install_dir.join(old_name);
    if old_exe.exists() {
        let _ = std::fs::remove_file(&old_exe);
    }
    if exe.exists() {
        std::fs::rename(&exe, &old_exe)
            .with_context(|| format!("renaming {exe_name} to {old_name}"))?;
        if let Err(e) = std::fs::rename(new_exe, &exe) {
            let _ = std::fs::rename(&old_exe, &exe);
            return Err(e).with_context(|| format!("replacing {exe_name}"));
        }
        Ok(ReplacedFile { dst: exe, backup: Some(old_exe) })
    } else {
        std::fs::rename(new_exe, &exe)
            .with_context(|| format!("installing {exe_name}"))?;
        Ok(ReplacedFile { dst: exe, backup: None })
    }
}

/// Removes stale `.old` executables and plugin files.
#[cfg(windows)]
pub fn cleanup_old() {
    if let Ok(exe) = std::env::current_exe() {
        for name in ["chibipop.old", "chibipop-settings.old"] {
            let _ = std::fs::remove_file(exe.with_file_name(name));
        }
        let plugins = exe.with_file_name("plugins");
        for dir in std::fs::read_dir(plugins).into_iter().flatten().flatten() {
            for file in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
                if file.path().extension().is_some_and(|e| e == ASIDE_EXT) {
                    let _ = std::fs::remove_file(file.path());
                }
            }
        }
    }
}

/// Returns true when `remote > current`.
fn is_newer(remote: &str, current: &str) -> bool {
    let parse = |s: &str| -> Option<((u32, u32, u32), bool)> {
        let (core, is_stable) = match s.split_once('-') {
            Some((c, _)) => (c, false),
            None => (s, true),
        };
        let mut parts = core.split('.');
        let ma = parts.next()?.parse().ok()?;
        let mi = parts.next()?.parse().ok()?;
        let pa = parts.next()?.parse().ok()?;
        Some(((ma, mi, pa), is_stable))
    };
    match (parse(remote), parse(current)) {
        (Some((r, r_stable)), Some((c, c_stable))) => {
            r > c || (r == c && r_stable && !c_stable)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `releases/latest` payload that matches GitHub's shape. It has assets for
    /// both platforms and the extra files that real releases contain.
    fn payload(tag: &str) -> serde_json::Value {
        let asset = |name: String| {
            serde_json::json!({
                "name": name,
                "browser_download_url":
                    format!("https://example.invalid/{tag}/{name}"),
            })
        };
        serde_json::json!({
            "tag_name": tag,
            "body": format!("## Changes in {tag}\n- Faster OCR"),
            "html_url": format!("https://github.com/stellarie/chibipop/releases/tag/{tag}"),
            "assets": [
                asset(format!("chibipop-{tag}-linux-x64.tar.gz")),
                asset(format!("chibipop-{tag}-windows-x64.zip")),
                asset("SHA256SUMS.txt".to_string()),
            ],
        })
    }

    #[test]
    fn foreign_release_files_are_not_assets() {
        for name in [
            "SHA256SUMS.txt",
            // An unversioned file and a second architecture do not match the contract.
            "chibipop-latest-linux-x64.tar.gz",
            "chibipop-v0.9.0-linux-arm64.tar.gz",
            // A detached signature is not the asset it signs.
            "chibipop-v0.9.0-linux-x64.tar.gz.sig",
            "chibipop-v0.9.0-windows-x64.zip.sig",
            // GitHub attaches these source archives to every release.
            "v0.9.0.tar.gz",
        ] {
            assert!(!Platform::Linux.owns_asset(name), "{name}");
            assert!(!Platform::Windows.owns_asset(name), "{name}");
        }
    }

    #[test]
    fn one_release_answers_both_platforms() {
        let json = payload("v0.9.0");

        let win = latest(&json, "0.8.2", Platform::Windows).unwrap().unwrap();
        assert_eq!("## Changes in v0.9.0\n- Faster OCR", win.body);
        assert_eq!(
            Some("https://github.com/stellarie/chibipop/releases/tag/v0.9.0"),
            win.html_url.as_deref()
        );
        let win = win.asset.expect("the release carries the zip");
        assert_eq!("chibipop-v0.9.0-windows-x64.zip", win.name);
        assert!(win.url.ends_with("chibipop-v0.9.0-windows-x64.zip"), "{}", win.url);

        let lin = latest(&json, "0.8.2", Platform::Linux).unwrap().unwrap();
        assert_eq!("v0.9.0", lin.tag);
        assert_eq!("## Changes in v0.9.0\n- Faster OCR", lin.body);
        let lin = lin.asset.expect("the release carries the tarball");
        assert_eq!("chibipop-v0.9.0-linux-x64.tar.gz", lin.name);
        assert!(lin.url.ends_with("chibipop-v0.9.0-linux-x64.tar.gz"), "{}", lin.url);
    }

    #[test]
    fn latest_defaults_missing_release_notes_and_url() {
        let json = serde_json::json!({
            "tag_name": "v0.9.1",
            "assets": [
                {
                    "name": "chibipop-v0.9.1-windows-x64.zip",
                    "browser_download_url": "https://example.invalid/v0.9.1/chibipop-v0.9.1-windows-x64.zip",
                }
            ],
        });
        let news = latest(&json, "0.8.2", Platform::Windows).unwrap().unwrap();
        assert_eq!("", news.body);
        assert_eq!(None, news.html_url);

        #[cfg(windows)]
        {
            let release = downloadable(news).unwrap();
            assert_eq!("v0.9.1", release.tag);
            assert_eq!("", release.body);
            assert_eq!(None, release.html_url);
        }
    }

    #[cfg(windows)]
    fn write_test_zip(path: &std::path::Path, entries: &[(&str, &[u8])]) {
        use std::io::Write;
        let file = std::fs::File::create(path).unwrap();
        let mut w = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        for (name, body) in entries {
            w.start_file(*name, opts).unwrap();
            w.write_all(body).unwrap();
        }
        w.finish().unwrap();
    }

    #[cfg(windows)]
    fn test_temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("chibipop-update-test-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(windows)]
    #[test]
    fn extract_release_zip_updates_all_release_files() {
        let root = test_temp_dir("multifile");
        let install = root.join("install");
        std::fs::create_dir_all(install.join("data/ipadic")).unwrap();
        std::fs::create_dir_all(install.join("plugins/meikiocr")).unwrap();
        std::fs::write(install.join("chibipop.exe"), b"old-exe").unwrap();
        std::fs::write(install.join("chibipop-settings.exe"), b"old-settings").unwrap();
        std::fs::write(install.join("data/ipadic/NOTICE"), b"old-notice").unwrap();
        std::fs::write(install.join("plugins/meikiocr/adapter.py"), b"old-py").unwrap();
        // A running plugin program. `sort` waits for its input.
        let reader = install.join("plugins/reader/reader.exe");
        std::fs::create_dir_all(reader.parent().unwrap()).unwrap();
        let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        std::fs::copy(system.join("System32/sort.exe"), &reader).unwrap();
        let mut running = std::process::Command::new(&reader)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();

        let zip_path = root.join("release.zip");
        write_test_zip(
            &zip_path,
            &[
                ("chibipop-v0.9.9-windows-x64/chibipop.exe", b"new-exe"),
                ("chibipop-v0.9.9-windows-x64/chibipop-settings.exe", b"new-settings"),
                ("chibipop-v0.9.9-windows-x64/data/ipadic/NOTICE", b"new-notice"),
                ("chibipop-v0.9.9-windows-x64/plugins/meikiocr/adapter.py", b"new-py"),
                ("chibipop-v0.9.9-windows-x64/plugins/reader/reader.exe", b"new-reader"),
            ],
        );

        let updated = extract_release_zip(&zip_path, &install);
        let alive = running.try_wait().unwrap().is_none();
        let _ = running.kill();
        let _ = running.wait();
        updated.unwrap();
        assert!(alive);
        assert_eq!(std::fs::read(&reader).unwrap(), b"new-reader");
        assert!(reader.with_file_name("reader.exe.chibipop-old").exists());

        assert_eq!(std::fs::read(install.join("chibipop.exe")).unwrap(), b"new-exe");
        assert_eq!(std::fs::read(install.join("chibipop.old")).unwrap(), b"old-exe");
        assert_eq!(
            std::fs::read(install.join("chibipop-settings.exe")).unwrap(),
            b"new-settings"
        );
        assert_eq!(
            std::fs::read(install.join("chibipop-settings.old")).unwrap(),
            b"old-settings"
        );
        assert!(!install.join("chibipop-settings.new.exe").exists());
        assert_eq!(
            std::fs::read(install.join("data/ipadic/NOTICE")).unwrap(),
            b"new-notice"
        );
        assert_eq!(
            std::fs::read(install.join("plugins/meikiocr/adapter.py")).unwrap(),
            b"new-py"
        );
        assert!(!install.join("chibipop.update.stage").exists());
        assert!(!install.join("chibipop.new.exe").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn extract_release_zip_preserves_existing_user_files() {
        let root = test_temp_dir("preserve");
        let install = root.join("install");
        std::fs::create_dir_all(install.join("plugins/meikiocr")).unwrap();
        std::fs::write(install.join("chibipop.exe"), b"old-exe").unwrap();
        std::fs::write(install.join("config.toml"), b"user-config").unwrap();
        std::fs::write(install.join("plugins/meikiocr/config.toml"), b"user-plugin-cfg")
            .unwrap();

        let zip_path = root.join("release.zip");
        write_test_zip(
            &zip_path,
            &[
                ("chibipop-v0.9.9-windows-x64/chibipop.exe", b"new-exe"),
                ("chibipop-v0.9.9-windows-x64/config.toml", b"default-config"),
                ("chibipop-v0.9.9-windows-x64/popup.css", b"default-css"),
                (
                    "chibipop-v0.9.9-windows-x64/plugins/meikiocr/config.toml",
                    b"default-plugin-cfg",
                ),
            ],
        );

        extract_release_zip(&zip_path, &install).unwrap();

        assert_eq!(std::fs::read(install.join("config.toml")).unwrap(), b"user-config");
        assert_eq!(
            std::fs::read(install.join("plugins/meikiocr/config.toml")).unwrap(),
            b"user-plugin-cfg"
        );
        assert_eq!(std::fs::read(install.join("popup.css")).unwrap(), b"default-css");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn extract_release_zip_rejects_path_traversal() {
        let root = test_temp_dir("traversal");
        let install = root.join("install");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::write(install.join("chibipop.exe"), b"old-exe").unwrap();

        let zip_path = root.join("bad.zip");
        write_test_zip(
            &zip_path,
            &[
                ("chibipop-v0.9.9-windows-x64/chibipop.exe", b"new-exe"),
                ("chibipop-v0.9.9-windows-x64/../escaped.txt", b"evil"),
            ],
        );

        let err = extract_release_zip(&zip_path, &install).unwrap_err();
        assert!(err.to_string().contains("unsafe zip entry"), "{err}");
        assert_eq!(std::fs::read(install.join("chibipop.exe")).unwrap(), b"old-exe");
        assert!(!root.join("escaped.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn extract_release_zip_rolls_back_on_asset_replacement_failure() {
        let root = test_temp_dir("rollback");
        let install = root.join("install");
        std::fs::create_dir_all(install.join("data/ipadic")).unwrap();
        std::fs::write(install.join("chibipop.exe"), b"old-exe").unwrap();
        std::fs::write(install.join("chibipop-settings.exe"), b"old-settings").unwrap();
        std::fs::write(install.join("data/ipadic/NOTICE"), b"old-notice").unwrap();
        // Place a non-empty directory at the target asset path so replacing it fails.
        std::fs::create_dir_all(install.join("data/blocked/sub")).unwrap();
        // Also place an aside file with the same name as a directory so rename fails deterministically.
        std::fs::create_dir_all(install.join("data/blocked.chibipop-old/sub")).unwrap();

        let zip_path = root.join("fail.zip");
        write_test_zip(
            &zip_path,
            &[
                ("chibipop-v0.9.9-windows-x64/chibipop.exe", b"new-exe"),
                ("chibipop-v0.9.9-windows-x64/chibipop-settings.exe", b"new-settings"),
                ("chibipop-v0.9.9-windows-x64/data/ipadic/NOTICE", b"new-notice"),
                ("chibipop-v0.9.9-windows-x64/data/added.txt", b"new-added"),
                ("chibipop-v0.9.9-windows-x64/data/blocked", b"new-blocked"),
            ],
        );

        let err = extract_release_zip(&zip_path, &install).unwrap_err();
        assert!(err.to_string().contains("blocked"), "{err}");

        assert_eq!(std::fs::read(install.join("chibipop.exe")).unwrap(), b"old-exe");
        assert_eq!(
            std::fs::read(install.join("chibipop-settings.exe")).unwrap(),
            b"old-settings"
        );
        assert_eq!(
            std::fs::read(install.join("data/ipadic/NOTICE")).unwrap(),
            b"old-notice"
        );
        assert!(!install.join("data/added.txt").exists());
        assert!(!install.join("chibipop.update.stage").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
