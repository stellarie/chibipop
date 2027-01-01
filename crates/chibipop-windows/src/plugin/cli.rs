//! Commands to list plugins or test one plugin.

use crate::plugin::manifest::Role;
use crate::plugin::{discover, host, proto};
use base64::Engine;
use std::path::Path;
use std::time::{Duration, Instant};

pub fn list(root: &Path) -> i32 {
    let found = discover::discover(root);
    if found.is_empty() {
        println!("no plugins in {}", root.display());
        return 0;
    }
    let mut bad = 0;
    for (dir, parsed) in &found {
        match parsed {
            Ok(m) => println!(
                "{:<20} {:<8} protocol {}  roles {:?}",
                m.name, m.version, m.protocol, m.roles
            ),
            Err(e) => {
                bad += 1;
                println!("{:<20} REFUSED  {e:#}", dir.file_name().unwrap_or_default().to_string_lossy());
            }
        }
    }
    if bad > 0 { 1 } else { 0 }
}

pub fn test_one(root: &Path, name: &str, image: &Path) -> i32 {
    let found = discover::discover(root);
    let Some((dir, parsed)) = found.iter().find(|(d, p)| {
        p.as_ref().map(|m| m.name == name).unwrap_or(false)
            || d.file_name().map(|f| f == name).unwrap_or(false)
    }) else {
        eprintln!("no plugin named \"{name}\" under {}", root.display());
        return 2;
    };
    let m = match parsed {
        Ok(m) => m,
        Err(e) => {
            eprintln!("plugin \"{name}\": {e:#}");
            return 1;
        }
    };
    if !m.roles.contains(&Role::TextProvider) {
        eprintln!("plugin \"{name}\" is not a text-provider");
        return 2;
    }
    let bytes = match std::fs::read(image) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("reading {}: {e}", image.display());
            return 2;
        }
    };

    let (w, h) = match png_dimensions(&bytes) {
        Some(dims) => dims,
        None => {
            eprintln!("{}: not a valid PNG image", image.display());
            return 2;
        }
    };

    let t = Instant::now();
    let mut h_host = match host::spawn(m, dir) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("handshake failed: {e:#}");
            return 1;
        }
    };
    println!("handshake ok in {:?}: {}", t.elapsed(), h_host.ready().name);

    let cfg = m.text_provider.as_ref().expect("checked at parse");
    let params = proto::RecogniseParams {
        image_png: base64::engine::general_purpose::STANDARD.encode(&bytes),
        region: proto::Rect { x: 0, y: 0, w, h },
        scale: 1,
        language: cfg.languages.first().cloned().unwrap_or_default(),
        deadline_ms: cfg.timeout_ms,
    };
    let params = match serde_json::to_value(&params) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("encoding the request: {e}");
            return 1;
        }
    };

    let t = Instant::now();
    let v = match h_host.call(
        "text/recognise",
        params,
        Duration::from_millis(cfg.timeout_ms),
    ) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("text/recognise failed: {e:#}");
            return 1;
        }
    };
    let took = t.elapsed();

    let parsed: proto::RecogniseResult = match serde_json::from_value(v) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("response did not match the contract: {e}");
            return 1;
        }
    };
    println!("recognise ok in {took:?}, {} line(s)", parsed.lines.len());
    for (i, line) in parsed.lines.iter().enumerate() {
        let n = line.words.as_ref().map(|w| w.len()).unwrap_or(0);
        println!("  line {i}: {:?}  words {n}", line.text);
    }

    if violates_geometry(cfg.provides_geometry, &parsed) {
        eprintln!("VIOLATION: manifest claims geometry, the response carries none");
        return 1;
    }
    0
}

fn png_dimensions(bytes: &[u8]) -> Option<(i32, i32)> {
    const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 24 || &bytes[0..8] != PNG_SIG || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = i32::try_from(u32::from_be_bytes(bytes[16..20].try_into().ok()?)).ok()?;
    let h = i32::try_from(u32::from_be_bytes(bytes[20..24].try_into().ok()?)).ok()?;
    (w > 0 && h > 0).then_some((w, h))
}

fn violates_geometry(claimed: bool, r: &proto::RecogniseResult) -> bool {
    if !claimed {
        return false;
    }
    for line in &r.lines {
        if line.text.trim().is_empty() {
            continue;
        }
        let Some(words) = &line.words else {
            return true;
        };
        if words.is_empty() || words.iter().any(|w| w.rect.w <= 0 || w.rect.h <= 0) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::proto::{Line, RecogniseResult, Rect, Word};

    #[test]
    fn png_dimensions_reads_ihdr_width_and_height() {
        let mut header = Vec::from(*b"\x89PNG\r\n\x1a\n");
        header.extend_from_slice(&13u32.to_be_bytes());
        header.extend_from_slice(b"IHDR");
        header.extend_from_slice(&320u32.to_be_bytes());
        header.extend_from_slice(&180u32.to_be_bytes());
        assert_eq!(png_dimensions(&header), Some((320, 180)));
        assert_eq!(png_dimensions(b"not a png"), None);
    }

    #[test]
    fn violates_geometry_checks_every_nonempty_line_and_word_rect() {
        let valid_word = Word {
            text: "宿".into(),
            rect: Rect { x: 0, y: 0, w: 10, h: 12 },
            candidates: None,
        };
        let missing_second = RecogniseResult {
            lines: vec![
                Line { text: "宿".into(), words: Some(vec![valid_word.clone()]) },
                Line { text: "舎".into(), words: Some(vec![]) },
            ],
        };
        assert!(violates_geometry(true, &missing_second));
        assert!(!violates_geometry(false, &missing_second));

        let nonpositive = RecogniseResult {
            lines: vec![Line {
                text: "宿".into(),
                words: Some(vec![Word {
                    text: "宿".into(),
                    rect: Rect { x: 0, y: 0, w: 0, h: 12 },
                    candidates: None,
                }]),
            }],
        };
        assert!(violates_geometry(true, &nonpositive));

        let ok = RecogniseResult {
            lines: vec![Line { text: "宿".into(), words: Some(vec![valid_word]) }],
        };
        assert!(!violates_geometry(true, &ok));
    }
}
