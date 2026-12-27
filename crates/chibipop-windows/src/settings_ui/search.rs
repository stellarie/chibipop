//! Dictionary and sentence search for the settings window.

use chibipop::config::ResolvedConfig;
use chibipop::dict::gloss::{render_html, RoleFilter, Selection};
use chibipop::dict::pitch::{marked_morae, Position};
use chibipop::lookup::deconj::Deconjugator;
use chibipop::lookup::enabled::EnabledDictionary;
use chibipop::lookup::engine::LookupEngine;
use chibipop::lookup::model::Dictionary;
use chibipop::lookup::rules::load_rules;
use chibipop::lookup::sqlite::SqliteDictionary;
use chibipop::present::{self, Card, DictInfo, PresentConfig};
use serde::Serialize;
use std::path::Path;
use std::sync::OnceLock;

const NO_DICT_ERROR: &str = "No dictionary database built yet. Add dictionaries first.";

#[derive(Debug, Clone, Serialize)]
pub struct SearchDefinitionDto {
    pub dict_name: String,
    pub glosses: Vec<String>,
    pub glosses_html: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchCardDto {
    pub expression: String,
    pub reading: Option<String>,
    pub pitch: Vec<u8>,
    pub pitch_html: Option<String>,
    pub frequency: Option<String>,
    pub tags: Vec<String>,
    pub definitions: Vec<SearchDefinitionDto>,
    pub inflections: Vec<String>,
    pub match_len: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchResultDto {
    pub query: String,
    pub cards: Vec<SearchCardDto>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SentenceTokenDto {
    pub surface: String,
    pub start: usize,
    pub end: usize,
    pub has_hits: bool,
    pub reading: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SentenceSearchDto {
    pub text: String,
    pub tokens: Vec<SentenceTokenDto>,
    pub selected_index: Option<usize>,
    pub cards: Vec<SearchCardDto>,
    pub error: Option<String>,
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn pitch_html(card: &Card) -> Option<String> {
    let reading = card
        .reading
        .as_deref()
        .filter(|r| !r.is_empty())
        .or_else(|| card.written.as_deref().filter(|w| !w.is_empty()))?;
    if card.pitch.is_empty() {
        return None;
    }
    let items: String = card
        .pitch
        .iter()
        .map(|row| {
            let marked: String = marked_morae(reading, &row.accent.position)
                .into_iter()
                .map(|mora| {
                    let style = match (mora.high, mora.fall) {
                        (true, true) => Some("border-top:1px solid currentColor;border-right:1px solid currentColor"),
                        (true, false) => Some("border-top:1px solid currentColor"),
                        (false, true) => Some("border-right:1px solid currentColor"),
                        (false, false) => None,
                    };
                    let text = escape_html(mora.mora.text);
                    match style {
                        Some(s) => format!("<span style=\"{s}\">{text}</span>"),
                        None => text,
                    }
                })
                .collect();
            let sources = row
                .dicts
                .iter()
                .map(|d| escape_html(d))
                .collect::<Vec<_>>()
                .join(" \u{b7} ");
            format!(
                "<li><span style=\"display:inline-block;white-space:nowrap\">{marked}</span> \
                 <span style=\"opacity:0.6\">{sources}</span></li>"
            )
        })
        .collect();
    Some(format!("<ol style=\"margin:2px 0 2px 20px;padding:0\">{items}</ol>"))
}

fn card_to_dto(card: &Card) -> SearchCardDto {
    let (expression, reading) = match (&card.written, &card.reading) {
        (Some(w), r) => (w.clone(), r.clone()),
        (None, Some(r)) => (r.clone(), None),
        (None, None) => (String::new(), None),
    };
    let pitch = card
        .pitch
        .iter()
        .filter_map(|row| match row.accent.position {
            Position::Downstep(n) => u8::try_from(n).ok(),
            Position::Pattern(_) => None,
        })
        .collect();
    let pitch_html = pitch_html(card);
    let frequency = card.freq.map(|n| n.to_string());
    let definitions = card
        .blocks
        .iter()
        .map(|block| SearchDefinitionDto {
            dict_name: block.dict_name.clone(),
            glosses: block.glosses().map(ToOwned::to_owned).collect(),
            glosses_html: block
                .entries
                .iter()
                .flat_map(|entry| render_html(&entry.doc, Selection::Whole, RoleFilter::CARD))
                .collect(),
        })
        .collect();
    SearchCardDto {
        expression,
        reading,
        pitch,
        pitch_html,
        frequency,
        tags: card.pos.clone(),
        definitions,
        inflections: card.inflections.clone(),
        match_len: card.match_len,
    }
}

fn is_separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '、' | '。' | '「' | '」' | '『' | '』' | '！' | '？' | '…' | '（' | '）' | '・'
        )
}

fn advance_chars(s: &str, count: usize) -> usize {
    s.char_indices()
        .nth(count)
        .map_or(s.len(), |(idx, _)| idx)
}

fn cached_engine() -> Result<&'static LookupEngine, String> {
    static ENGINE: OnceLock<Result<LookupEngine, String>> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let rules = load_rules(None).map_err(|e| format!("{e:#}"))?;
            Ok(LookupEngine::new(Deconjugator::new(rules)))
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn run_enabled_search(
    dictionary: &dyn Dictionary,
    engine: &LookupEngine,
    all_dicts: &[DictInfo],
    present_cfg: &PresentConfig,
    query: &str,
) -> Result<present::Presentation, String> {
    let enabled = EnabledDictionary::new(dictionary, all_dicts, present_cfg);
    let hits = engine.run(&enabled, query).map_err(|e| format!("{e:#}"))?;
    Ok(present::build(&hits, all_dicts, present_cfg, dictionary))
}

/// Runs a dictionary lookup for `query`.
pub fn search_dictionary(
    dict_path: &Path,
    cfg: &ResolvedConfig,
    query: String,
) -> Result<SearchResultDto, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(SearchResultDto {
            query,
            cards: Vec::new(),
            error: None,
        });
    }
    if !dict_path.is_file() {
        return Ok(SearchResultDto {
            query,
            cards: Vec::new(),
            error: Some(NO_DICT_ERROR.to_string()),
        });
    }

    let dictionary = SqliteDictionary::open(dict_path).map_err(|e| format!("{e:#}"))?;
    let engine = cached_engine()?;
    let all_dicts = dictionary.dicts().map_err(|e| format!("{e:#}"))?;
    let present_cfg = cfg.present_config();
    let presentation = run_enabled_search(&dictionary, engine, &all_dicts, &present_cfg, trimmed)?;
    let cards = presentation.all_cards.iter().map(card_to_dto).collect();
    Ok(SearchResultDto {
        query,
        cards,
        error: None,
    })
}

/// Segments `text` and returns cards for `token_index`.
pub fn search_sentence(
    dict_path: &Path,
    cfg: &ResolvedConfig,
    text: String,
    token_index: Option<usize>,
) -> Result<SentenceSearchDto, String> {
    if text.trim().is_empty() {
        return Ok(SentenceSearchDto {
            text,
            tokens: Vec::new(),
            selected_index: None,
            cards: Vec::new(),
            error: None,
        });
    }
    if !dict_path.is_file() {
        return Ok(SentenceSearchDto {
            text,
            tokens: Vec::new(),
            selected_index: None,
            cards: Vec::new(),
            error: Some(NO_DICT_ERROR.to_string()),
        });
    }

    let dictionary = SqliteDictionary::open(dict_path).map_err(|e| format!("{e:#}"))?;
    let engine = cached_engine()?;
    let all_dicts = dictionary.dicts().map_err(|e| format!("{e:#}"))?;
    let present_cfg = cfg.present_config();

    let mut tokens = Vec::new();
    let mut selected_index: Option<usize> = None;
    let mut cards: Vec<SearchCardDto> = Vec::new();
    let mut pos = 0;

    while pos < text.len() {
        let rest = &text[pos..];
        let Some(first_ch) = rest.chars().next() else {
            break;
        };
        let idx = tokens.len();
        if is_separator(first_ch) {
            let end = pos + first_ch.len_utf8();
            tokens.push(SentenceTokenDto {
                surface: text[pos..end].to_string(),
                start: pos,
                end,
                has_hits: false,
                reading: None,
            });
            pos = end;
            continue;
        }

        let presentation = run_enabled_search(&dictionary, engine, &all_dicts, &present_cfg, rest)?;
        if let Some(top) = presentation.top.as_ref().or_else(|| presentation.all_cards.first()) {
            let match_chars = top.match_len.max(1);
            let span_len = advance_chars(rest, match_chars);
            let end = pos + span_len;
            tokens.push(SentenceTokenDto {
                surface: text[pos..end].to_string(),
                start: pos,
                end,
                has_hits: true,
                reading: top.reading.clone(),
            });
            let want_cards = match token_index {
                Some(target) => idx == target,
                None => selected_index.is_none(),
            };
            if want_cards {
                selected_index = Some(idx);
                cards = presentation.all_cards.iter().map(card_to_dto).collect();
            }
            pos = end;
        } else {
            let end = pos + first_ch.len_utf8();
            tokens.push(SentenceTokenDto {
                surface: text[pos..end].to_string(),
                start: pos,
                end,
                has_hits: false,
                reading: None,
            });
            pos = end;
        }
    }

    if let Some(idx) = token_index {
        if idx < tokens.len() {
            selected_index = Some(idx);
        }
    }

    Ok(SentenceSearchDto {
        text,
        tokens,
        selected_index,
        cards,
        error: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chibipop::lookup::model::FakeDictionary;

    #[test]
    fn enabled_dictionary_filtering_precedes_top_ten_truncation() {
        let mut dict = FakeDictionary::new();
        dict.add_dict(1, "DisabledDict");
        dict.add_dict(2, "EnabledDict");

        for i in 0..12_i64 {
            let entry_id = 100 + i;
            let written = format!("猫{i}");
            dict.add_term("猫", Some(&written), Some("ねこ"), "", Some(i + 1), entry_id, 1);
            dict.add_entry(entry_id, 1, r#"["disabled gloss"]"#);
        }

        dict.add_term("猫", Some("猫"), Some("ねこ"), "", Some(500), 999, 2);
        dict.add_entry(999, 2, r#"["cat"]"#);

        let all_dicts = dict.dicts().expect("dicts");
        let present_cfg = PresentConfig {
            terms: vec!["EnabledDict".to_string()],
            pitch: Vec::new(),
            summary_chars: 80,
        };

        let engine = cached_engine().expect("cached engine");
        let presentation =
            run_enabled_search(&dict, engine, &all_dicts, &present_cfg, "猫").expect("search");
        let cards: Vec<SearchCardDto> = presentation.all_cards.iter().map(card_to_dto).collect();

        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].expression, "猫");
        assert_eq!(cards[0].definitions[0].dict_name, "EnabledDict");
    }

    #[test]
    fn card_dto_exposes_inflected_match_len() {
        let mut dict = FakeDictionary::new();
        dict.add_dict(1, "JMdict");
        dict.add_term("食べる", Some("食べる"), Some("たべる"), "v1", Some(100), 1, 1);
        dict.add_entry(1, 1, r#"["to eat"]"#);

        let all_dicts = dict.dicts().expect("dicts");
        let present_cfg = PresentConfig {
            terms: vec!["JMdict".to_string()],
            pitch: Vec::new(),
            summary_chars: 80,
        };
        let engine = cached_engine().expect("cached engine");
        let presentation =
            run_enabled_search(&dict, engine, &all_dicts, &present_cfg, "食べました")
                .expect("search");
        let cards: Vec<SearchCardDto> = presentation.all_cards.iter().map(card_to_dto).collect();

        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].expression, "食べる");
        assert_eq!(cards[0].match_len, 5);
    }
}
