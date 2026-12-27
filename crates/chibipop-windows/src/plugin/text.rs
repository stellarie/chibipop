//! Adapt plugin text providers to the core OCR seam.
//!
//! This module keeps plugin OCR on the same path as the built-in engine.
use crate::geom::PhysRect;
use crate::plugin::host::Host;
use crate::plugin::manifest::Manifest;
use crate::plugin::proto::{RecogniseParams, RecogniseResult, Rect};
use crate::plugin::strikes::Strikes;
use crate::text::layout::{OcrLine, OcrWord};
use anyhow::{bail, Context, Result};
use base64::Engine;
use std::cell::RefCell;
use std::time::Duration;

/// Keep an empty list. Return `None` for a list with
/// no valid alternative.
fn sanitize_candidates(text: &str, raw: Option<Vec<String>>) -> Option<Vec<String>> {
    let raw = raw?;
    if raw.is_empty() {
        return Some(raw);
    }
    let expected_chars = text.chars().count();
    let mut out = Vec::with_capacity(2);
    for alt in raw {
        if out.len() == 2 {
            break;
        }
        if alt.is_empty()
            || alt == text
            || alt.chars().any(|c| c.is_whitespace() || c.is_control())
            || alt.chars().count() != expected_chars
            || out.contains(&alt)
        {
            continue;
        }
        out.push(alt);
    }
    (!out.is_empty()).then_some(out)
}

/// Map wire rectangles to OCR words. Do not add an offset.
///
/// The wire rectangles already use image-local coordinates.
/// Geometry providers must supply positive word boxes for every non-empty line.
/// Text-only providers preserve `Line.text` with a zero-area rect so non-hit-test
/// consumers (such as clipboard OCR) retain the transcription without fabricating boxes.
fn to_ocr_lines(r: RecogniseResult, provides_geometry: bool) -> Result<Vec<OcrLine>> {
    let mut out = Vec::with_capacity(r.lines.len());
    for line in r.lines {
        let has_text = !line.text.trim().is_empty();
        if provides_geometry {
            let words = match line.words {
                Some(words) if !words.is_empty() => words,
                _ if !has_text => continue,
                _ => bail!("plugin claims geometry, but returned a non-empty line without words"),
            };
            let mut mapped = Vec::with_capacity(words.len());
            for word in words {
                if word.rect.w <= 0 || word.rect.h <= 0 {
                    bail!(
                        "plugin returned word {:?} with non-positive rect ({}x{})",
                        word.text,
                        word.rect.w,
                        word.rect.h
                    );
                }
                let candidates = sanitize_candidates(&word.text, word.candidates);
                mapped.push(OcrWord {
                    text: word.text,
                    rect: PhysRect {
                        x: word.rect.x,
                        y: word.rect.y,
                        w: word.rect.w,
                        h: word.rect.h,
                    },
                    candidates,
                });
            }
            out.push(OcrLine { words: mapped });
        } else {
            match line.words {
                Some(words) if !words.is_empty() => {
                    let mapped = words
                        .into_iter()
                        .map(|word| {
                            let candidates = sanitize_candidates(&word.text, word.candidates);
                            OcrWord {
                                text: word.text,
                                rect: PhysRect {
                                    x: word.rect.x,
                                    y: word.rect.y,
                                    w: word.rect.w,
                                    h: word.rect.h,
                                },
                                candidates,
                            }
                        })
                        .collect();
                    out.push(OcrLine { words: mapped });
                }
                _ if has_text => {
                    out.push(OcrLine {
                        words: vec![OcrWord {
                            text: line.text,
                            rect: PhysRect { x: 0, y: 0, w: 0, h: 0 },
                            candidates: None,
                        }],
                    });
                }
                _ => {}
            }
        }
    }
    Ok(out)
}

fn select_supported_language(supported: &[String], requested: &str) -> Option<String> {
    if let Some(exact) = supported.iter().find(|lang| lang.eq_ignore_ascii_case(requested)) {
        return Some(exact.clone());
    }
    supported
        .iter()
        .find(|lang| crate::text::ocr::tag_matches(lang, requested))
        .cloned()
}

pub fn estimate_offset(line: &str, cursor_x: i32, region: PhysRect) -> usize {
    let chars = line.chars().count();
    if chars == 0 || region.w <= 0 {
        return 0;
    }
    let dx = (cursor_x - region.x).clamp(0, region.w - 1) as i64;
    let idx = (dx * chars as i64 / region.w as i64) as usize;
    let idx = idx.min(chars - 1);
    line.char_indices().nth(idx).map_or(0, |(b, _)| b)
}

pub struct PluginText {
    pub(crate) host: RefCell<Host>,
    pub(crate) strikes: RefCell<Strikes>,
    pub(crate) name: String,
    pub(crate) geometry: bool,
    pub(crate) language: String,
    pub(crate) languages: Vec<String>,
    pub(crate) timeout: Duration,
    monitor: Option<crate::text::runtime::OcrMonitor>,
}

impl PluginText {
    pub fn new(host: Host, m: &Manifest) -> Self {
        let cfg = m.text_provider.as_ref().expect("checked in manifest::parse");
        let mut languages = cfg.languages.clone();
        if let Some(caps) = &host.ready().capabilities {
            for lang in &caps.languages {
                if !languages.iter().any(|existing| existing.eq_ignore_ascii_case(lang)) {
                    languages.push(lang.clone());
                }
            }
        }
        let language = languages.first().cloned().unwrap_or_default();
        PluginText {
            host: RefCell::new(host),
            strikes: RefCell::new(Strikes::new(3)),
            name: m.name.clone(),
            geometry: cfg.provides_geometry,
            language,
            languages,
            timeout: Duration::from_millis(cfg.timeout_ms),
            monitor: None,
        }
    }

    pub fn disabled(&self) -> bool {
        self.strikes.borrow().disabled()
    }

    pub fn with_monitor(mut self, monitor: crate::text::runtime::OcrMonitor) -> Self {
        self.monitor = Some(monitor);
        self
    }

    fn attempt(&self, buf: &[u8], w: i32, h: i32) -> Result<Vec<OcrLine>> {
        let png = crate::image::encode_bgra_to_png_fast(buf, w, h)?;
        let params = RecogniseParams {
            image_png: base64::engine::general_purpose::STANDARD.encode(&png),
            // The request image defines its own frame, so the region starts at the origin.
            region: Rect { x: 0, y: 0, w, h },
            scale: 1,
            language: self.language.clone(),
            deadline_ms: u64::try_from(self.timeout.as_millis()).unwrap_or(u64::MAX),
        };
        let params = serde_json::to_value(params).context("encoding the request")?;
        let v = self.host.borrow_mut().call("text/recognise", params, self.timeout)?;
        let parsed: RecogniseResult =
            serde_json::from_value(v).context("response did not match the contract")?;
        to_ocr_lines(parsed, self.geometry)
    }
}

/// `PluginText` supplies plugin OCR through the core `OcrEngine` seam.
///
/// The downstream handling applies the normal hover and strike rules.
impl chibipop::text::OcrEngine for PluginText {
    fn recognise(&self, buf: &[u8], w: i32, h: i32) -> Result<Vec<OcrLine>> {
        if self.disabled() {
            self.host.borrow_mut().shutdown();
            if let Some(monitor) = &self.monitor {
                monitor.publish(&self.name, &self.language, false);
            }
            let why = self.strikes.borrow().last_error().unwrap_or("no detail").to_string();
            bail!("plugin \"{}\" is disabled: {why}", self.name);
        }
        match self.attempt(buf, w, h) {
            Ok(lines) => {
                self.strikes.borrow_mut().record(true);
                if let Some(monitor) = &self.monitor {
                    monitor.publish(&self.name, &self.language, true);
                }
                Ok(lines)
            }
            Err(e) => {
                let mut strikes = self.strikes.borrow_mut();
                strikes.note(&format!("{e:#}"));
                if let Some(notice) = strikes.record(false) {
                    eprintln!("chibipop: {}: {notice}", self.name);
                }
                let disabled = strikes.disabled();
                drop(strikes);
                if disabled {
                    self.host.borrow_mut().shutdown();
                }
                if let Some(monitor) = &self.monitor {
                    monitor.publish(&self.name, &self.language, !disabled);
                }
                Err(e)
            }
        }
    }

    fn set_language(&mut self, tag: &str) {
        if !self.language.eq_ignore_ascii_case(tag) {
            if let Some(matched) = select_supported_language(&self.languages, tag) {
                self.language = matched;
            } else {
                eprintln!(
                    "chibipop: plugin \"{}\" does not advertise {tag}; keeping {}",
                    self.name, self.language
                );
            }
        }
        if let Some(monitor) = &self.monitor {
            monitor.publish(&self.name, &self.language, !self.disabled());
        }
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn provides_geometry(&self) -> bool {
        self.geometry
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::proto::{Line, RecogniseResult, Rect, Word};

    #[test]
    fn wire_lines_become_ocr_lines() {
        let legacy: RecogniseResult = serde_json::from_str(
            r#"{"lines":[{"text":"宿舎","words":[
                {"text":"宿","rect":{"x":0,"y":0,"w":28,"h":30}},
                {"text":"舎","rect":{"x":28,"y":0,"w":28,"h":30},
                 "candidates":["","舎"," ","\n","舎舎","合","合","食","余"]}
            ]}]}"#,
        )
        .unwrap();
        let lines = to_ocr_lines(legacy, true).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].words.len(), 2);
        assert_eq!(lines[0].words[1].rect.x, 28);
        assert_eq!(lines[0].words[0].candidates, None);
        assert_eq!(lines[0].words[1].candidates, Some(vec!["合".into(), "食".into()]));
        assert_eq!(sanitize_candidates("ゆ", Some(Vec::new())), Some(Vec::new()));
        assert_eq!(sanitize_candidates("ゆ", Some(vec!["ゆう".into()])), None);

        let r = RecogniseResult {
            lines: vec![Line {
                text: "宿".into(),
                words: Some(vec![Word {
                    text: "宿".into(),
                    rect: Rect { x: 0, y: 0, w: 28, h: 30 },
                    candidates: Some(vec!["縮".into()]),
                }]),
            }],
        };
        let lines = to_ocr_lines(r, true).unwrap();
        assert_eq!(lines[0].words[0].candidates, Some(vec!["縮".into()]));
    }

    #[test]
    fn text_only_response_preserves_line_text_without_fabricating_boxes() {
        let r = RecogniseResult {
            lines: vec![Line { text: "宿舎に".into(), words: None }],
        };
        let lines = to_ocr_lines(r, false).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].words.len(), 1);
        assert_eq!(lines[0].words[0].text, "宿舎に");
        assert_eq!(lines[0].words[0].rect, PhysRect { x: 0, y: 0, w: 0, h: 0 });
    }

    #[test]
    fn geometry_provider_rejects_missing_or_nonpositive_word_boxes() {
        let missing = RecogniseResult {
            lines: vec![Line { text: "宿舎".into(), words: None }],
        };
        assert!(to_ocr_lines(missing, true).is_err());

        let degenerate = RecogniseResult {
            lines: vec![Line {
                text: "宿".into(),
                words: Some(vec![Word {
                    text: "宿".into(),
                    rect: Rect { x: 0, y: 0, w: 0, h: 30 },
                    candidates: None,
                }]),
            }],
        };
        assert!(to_ocr_lines(degenerate, true).is_err());
    }

    #[test]
    fn supported_language_selection_matches_advertised_languages() {
        let langs = vec!["ja".to_string(), "en-US".to_string()];
        assert_eq!(select_supported_language(&langs, "en"), Some("en-US".to_string()));
        assert_eq!(select_supported_language(&langs, "JA"), Some("ja".to_string()));
        assert_eq!(select_supported_language(&langs, "ko"), None);
    }
}
