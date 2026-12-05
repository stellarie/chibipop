//! Opt-in 1-click installer for the meikiocr plugin.

use anyhow::{bail, Context, Result};
use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

/// Returns true when the meikiocr venv and model cache are present.
pub fn is_ready(plugin_dir: &Path) -> bool {
    let venv_py = plugin_dir.join(".venv").join("Scripts").join("python.exe");
    let pkg_dir = plugin_dir
        .join(".venv")
        .join("Lib")
        .join("site-packages")
        .join("meikiocr");
    let hf_cache = plugin_dir.join("hf-cache");
    let cache_non_empty = hf_cache.is_dir()
        && std::fs::read_dir(&hf_cache).is_ok_and(|mut entries| entries.next().is_some());
    venv_py.is_file() && pkg_dir.is_dir() && cache_non_empty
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
        if use_uv {
            run_step(
                Path::new("uv"),
                &["venv", "--python", "3.12", "--seed", ".venv"],
                plugin_dir,
                &[],
                "venv creation",
            )?;
        } else {
            let (py_cmd, py_prefix) = find_python()?;
            let mut args: Vec<&str> = py_prefix;
            args.extend(["-m", "venv", ".venv"]);
            run_step(Path::new(&py_cmd), &args, plugin_dir, &[], "venv creation")?;
        }
    }

    on_step("Installing meikiocr packages...");
    let req = plugin_dir.join("requirements.txt");
    if use_uv {
        let venv_py_str = venv_py.to_string_lossy();
        if req.is_file() {
            run_step(
                Path::new("uv"),
                &[
                    "pip",
                    "install",
                    "--python",
                    &venv_py_str,
                    "--upgrade",
                    "-r",
                    "requirements.txt",
                ],
                plugin_dir,
                &[],
                "uv pip install",
            )?;
        } else {
            run_step(
                Path::new("uv"),
                &[
                    "pip",
                    "install",
                    "--python",
                    &venv_py_str,
                    "--upgrade",
                    "meikiocr",
                    "onnxruntime",
                    "opencv-python-headless",
                    "numpy",
                ],
                plugin_dir,
                &[],
                "uv pip install",
            )?;
        }
    } else if req.is_file() {
        run_step(
            &venv_py,
            &["-m", "pip", "install", "--upgrade", "-r", "requirements.txt"],
            plugin_dir,
            &[],
            "pip install",
        )?;
    } else {
        run_step(
            &venv_py,
            &[
                "-m",
                "pip",
                "install",
                "--upgrade",
                "meikiocr",
                "onnxruntime",
                "opencv-python-headless",
                "numpy",
            ],
            plugin_dir,
            &[],
            "pip install",
        )?;
    }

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
