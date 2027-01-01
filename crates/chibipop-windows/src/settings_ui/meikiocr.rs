//! Opt-in 1-click installer for the meikiocr plugin.

use anyhow::{bail, Context, Result};
use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

const READY_MARKER: &str = ".models-ready";

/// Returns true when the meikiocr venv and warmed model cache are present.
pub fn is_ready(plugin_dir: &Path) -> bool {
    let venv_py = plugin_dir.join(".venv").join("Scripts").join("python.exe");
    let pkg_dir = plugin_dir
        .join(".venv")
        .join("Lib")
        .join("site-packages")
        .join("meikiocr");
    let hf_cache = plugin_dir.join("hf-cache");
    venv_py.is_file() && pkg_dir.is_dir() && has_ready_models(&hf_cache)
}

/// Returns true when `hf_cache` has the warm-up completion marker or an actual `.onnx` artifact.
fn has_ready_models(hf_cache: &Path) -> bool {
    if !hf_cache.is_dir() {
        return false;
    }
    if hf_cache.join(READY_MARKER).is_file() {
        return true;
    }
    contains_onnx_artifact(hf_cache)
}

fn contains_onnx_artifact(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.filter_map(std::result::Result::ok) {
        let path = entry.path();
        if path.is_file() {
            if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("onnx"))
            {
                return true;
            }
        } else if path.is_dir() && contains_onnx_artifact(&path) {
            return true;
        }
    }
    false
}

/// Returns true for 64-bit Python 3.10 to 3.13.
fn is_compatible_python(cmd: &Path, prefix: &[&str]) -> bool {
    Command::new(cmd)
        .args(prefix)
        .args([
            "-c",
            "import sys, struct; raise SystemExit(0 if (3,10) <= sys.version_info[:2] <= (3,13) and struct.calcsize('P') == 8 else 1)",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .status()
        .is_ok_and(|s| s.success())
}

/// Returns true when `uv` is available on PATH.
fn has_uv() -> bool {
    Command::new("uv")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .status()
        .is_ok_and(|s| s.success())
}

/// Finds a compatible 64-bit Python on PATH.
fn find_python() -> Result<(String, Vec<&'static str>)> {
    let candidates: &[(&str, &[&str])] = &[
        ("py", &["-3.12-64"]),
        ("py", &["-3.11-64"]),
        ("py", &["-3.13-64"]),
        ("py", &["-3.10-64"]),
        ("python", &[]),
        ("python3", &[]),
        ("py", &["-3"]),
    ];
    for &(cmd, prefix) in candidates {
        if is_compatible_python(Path::new(cmd), prefix) {
            return Ok((cmd.to_string(), prefix.to_vec()));
        }
    }
    bail!(
        "64-bit Python 3.10–3.13 was not found on PATH \
         (onnxruntime requires 64-bit Python 3.10–3.13)."
    );
}

/// Runs one hidden command and returns an error on non-zero exit.
fn run_step(
    program: &Path,
    args: &[&str],
    cwd: &Path,
    envs: &[(&str, &OsStr)],
    label: &str,
) -> Result<()> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW.0);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd
        .output()
        .with_context(|| format!("failed to run {label}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let tail = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("unknown error");
        bail!("{label} failed: {tail}");
    }
    Ok(())
}

/// Builds the venv creation command for `uv` or a discovered Python interpreter.
fn venv_command(use_uv: bool, py_cmd: &str, py_prefix: &[&str]) -> (PathBuf, Vec<String>) {
    if use_uv {
        (
            PathBuf::from("uv"),
            vec![
                "venv".to_string(),
                "--python".to_string(),
                "3.12".to_string(),
                "--seed".to_string(),
                ".venv".to_string(),
            ],
        )
    } else {
        let mut args: Vec<String> = py_prefix.iter().map(|s| (*s).to_string()).collect();
        args.extend(["-m".to_string(), "venv".to_string(), ".venv".to_string()]);
        (PathBuf::from(py_cmd), args)
    }
}

/// Builds the package installation command for `uv` or `pip`.
fn pip_command(
    use_uv: bool,
    venv_py: &Path,
    has_requirements: bool,
) -> (PathBuf, Vec<String>, &'static str) {
    let pkg_args: &[&str] = if has_requirements {
        &["-r", "requirements.txt"]
    } else {
        &["meikiocr", "onnxruntime", "opencv-python-headless", "numpy"]
    };
    let venv_py_str = venv_py.to_string_lossy().into_owned();
    let (program, mut args, label) = if use_uv {
        (
            PathBuf::from("uv"),
            vec![
                "pip".to_string(),
                "install".to_string(),
                "--python".to_string(),
                venv_py_str,
                "--upgrade".to_string(),
            ],
            "uv pip install",
        )
    } else {
        (
            venv_py.to_path_buf(),
            vec![
                "-m".to_string(),
                "pip".to_string(),
                "install".to_string(),
                "--upgrade".to_string(),
            ],
            "pip install",
        )
    };
    args.extend(pkg_args.iter().map(|s| (*s).to_string()));
    (program, args, label)
}

/// Installs meikiocr into `plugin_dir/.venv` and warms up `hf-cache`.
pub fn install<F>(plugin_dir: &Path, mut on_step: F) -> Result<()>
where
    F: FnMut(&str),
{
    if !plugin_dir.is_dir() {
        bail!("meikiocr plugin folder not found at {}", plugin_dir.display());
    }

    on_step("Checking Python environment...");
    let use_uv = has_uv();
    let venv_dir = plugin_dir.join(".venv");
    let venv_py = venv_dir.join("Scripts").join("python.exe");
    if venv_py.is_file() && !is_compatible_python(&venv_py, &[]) {
        std::fs::remove_dir_all(&venv_dir).context("removing incompatible .venv")?;
    }

    if !venv_py.is_file() {
        on_step("Creating virtual environment...");
        let (program, args) = if use_uv {
            venv_command(true, "", &[])
        } else {
            let (py_cmd, py_prefix) = find_python()?;
            venv_command(false, &py_cmd, &py_prefix)
        };
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        run_step(&program, &arg_refs, plugin_dir, &[], "venv creation")?;
    }

    on_step("Installing meikiocr packages...");
    let has_requirements = plugin_dir.join("requirements.txt").is_file();
    let (program, args, label) = pip_command(use_uv, &venv_py, has_requirements);
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_step(&program, &arg_refs, plugin_dir, &[], label)?;

    on_step("Downloading meikiocr models...");
    let hf_cache = plugin_dir.join("hf-cache");
    let hf_hub_cache = hf_cache.join("hub");
    std::fs::create_dir_all(&hf_hub_cache).context("creating hf-cache")?;
    run_step(
        &venv_py,
        &[
            "-c",
            "from meikiocr import MeikiOCR; MeikiOCR(provider='CPUExecutionProvider')",
        ],
        plugin_dir,
        &[
            ("HF_HOME", hf_cache.as_os_str()),
            ("HUGGINGFACE_HUB_CACHE", hf_hub_cache.as_os_str()),
            ("HF_HUB_OFFLINE", OsStr::new("0")),
        ],
        "model warm-up",
    )?;
    std::fs::write(hf_cache.join(READY_MARKER), "ok\n")
        .context("writing meikiocr ready marker")?;

    on_step("Updating meikiocr configuration...");
    write_plugin_config(plugin_dir)?;
    Ok(())
}

/// Formats a path as a single-quoted TOML literal when possible.
fn format_toml_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if !raw.contains('\'') {
        format!("'{raw}'")
    } else {
        format!("\"{raw}\"")
    }
}

/// Updates `meikiocr_path` in `plugins/meikiocr/config.toml` while preserving comments.
fn write_plugin_config(plugin_dir: &Path) -> Result<()> {
    let cfg_path = plugin_dir.join("config.toml");
    let existing = std::fs::read_to_string(&cfg_path).unwrap_or_default();
    let site_packages = plugin_dir.join(".venv").join("Lib").join("site-packages");
    let entry = format!("meikiocr_path = {}", format_toml_path(&site_packages));
    let mut replaced = false;
    let mut lines: Vec<String> = Vec::new();
    for line in existing.lines() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with('#')
            && trimmed
                .strip_prefix("meikiocr_path")
                .is_some_and(|rest| rest.trim_start().starts_with('='))
        {
            if !replaced {
                lines.push(entry.clone());
                replaced = true;
            }
        } else {
            lines.push(line.to_string());
        }
    }
    if !replaced {
        if !lines.is_empty() && !lines.last().is_some_and(|l| l.is_empty()) {
            lines.push(String::new());
        }
        lines.push(entry);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    std::fs::write(&cfg_path, out).context("writing meikiocr config.toml")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_SEQ: AtomicUsize = AtomicUsize::new(0);

    fn temp_plugin_dir(label: &str) -> PathBuf {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "chibipop-meikiocr-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".venv").join("Scripts")).unwrap();
        std::fs::create_dir_all(
            dir.join(".venv").join("Lib").join("site-packages").join("meikiocr"),
        )
        .unwrap();
        std::fs::write(dir.join(".venv").join("Scripts").join("python.exe"), b"").unwrap();
        dir
    }

    #[test]
    fn is_ready_rejects_empty_hf_cache_and_empty_hub_dir() {
        let dir = temp_plugin_dir("ready-empty");
        assert!(!is_ready(&dir));

        let hf_cache = dir.join("hf-cache");
        std::fs::create_dir_all(hf_cache.join("hub")).unwrap();
        assert!(!is_ready(&dir), "empty hf-cache/hub must not count as ready");

        // Writing the completion marker makes it ready.
        std::fs::write(hf_cache.join(READY_MARKER), "ok\n").unwrap();
        assert!(is_ready(&dir));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn is_ready_accepts_existing_onnx_artifact_without_marker() {
        let dir = temp_plugin_dir("ready-onnx");
        let snapshot = dir.join("hf-cache").join("hub").join("models--meiki").join("snapshots");
        std::fs::create_dir_all(&snapshot).unwrap();
        std::fs::write(snapshot.join("det.onnx"), b"onnx").unwrap();
        assert!(is_ready(&dir));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn production_venv_and_pip_commands_match_expected_flags() {
        let (prog, args) = venv_command(true, "", &[]);
        assert_eq!(prog, PathBuf::from("uv"));
        assert_eq!(args, vec!["venv", "--python", "3.12", "--seed", ".venv"]);

        let (prog, args) = venv_command(false, "py", &["-3.12-64"]);
        assert_eq!(prog, PathBuf::from("py"));
        assert_eq!(args, vec!["-3.12-64", "-m", "venv", ".venv"]);

        let venv_py = Path::new(r"C:\plugins\meikiocr\.venv\Scripts\python.exe");
        let (prog, args, label) = pip_command(true, venv_py, true);
        assert_eq!(prog, PathBuf::from("uv"));
        assert_eq!(label, "uv pip install");
        assert_eq!(
            args,
            vec![
                "pip",
                "install",
                "--python",
                r"C:\plugins\meikiocr\.venv\Scripts\python.exe",
                "--upgrade",
                "-r",
                "requirements.txt",
            ]
        );

        let (prog, args, label) = pip_command(false, venv_py, false);
        assert_eq!(prog, venv_py);
        assert_eq!(label, "pip install");
        assert_eq!(
            args,
            vec![
                "-m",
                "pip",
                "install",
                "--upgrade",
                "meikiocr",
                "onnxruntime",
                "opencv-python-headless",
                "numpy",
            ]
        );
    }

    #[test]
    fn write_plugin_config_updates_or_appends_meikiocr_path_preserving_comments() {
        let dir = temp_plugin_dir("toml");
        let cfg_path = dir.join("config.toml");
        std::fs::write(
            &cfg_path,
            "# keep this comment\nmeikiocr_path = 'old'\nother = 1\n",
        )
        .unwrap();

        write_plugin_config(&dir).unwrap();
        let updated = std::fs::read_to_string(&cfg_path).unwrap();
        let expected_site = dir.join(".venv").join("Lib").join("site-packages");
        let expected_line = format!("meikiocr_path = {}", format_toml_path(&expected_site));
        assert!(updated.contains("# keep this comment"));
        assert!(updated.contains(&expected_line));
        assert!(updated.contains("other = 1"));
        assert!(!updated.contains("meikiocr_path = 'old'"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
