//! The lookup engine resolves input against Dictionary terms.

use crate::lookup::deconj::Deconjugator;
use crate::lookup::model::{Dictionary, Entry, Hit, TermRow};
use anyhow::Result;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

pub const MAX_LOOKUP_CHARS: usize = 25;
pub const MAX_RESULTS: usize = 10;
const MAX_OCR_EDITS: usize = 2;
const MAX_OCR_BEAM: usize = 8;
const DEFAULT_FREQ: f64 = 999_999.0;
const SEPARATORS: &[char] = &['、', '。', '「', '」', '！', '？', '…', '\n'];
const CONFUSION_PAIRS: &[(char, char)] = &[
    ('未', '末'),
    ('土', '士'),
    ('日', '曰'),
    ('人', '入'),
    ('口', 'ロ'),
    ('力', 'カ'),
    ('夕', 'タ'),
    ('工', 'エ'),
    ('二', 'ニ'),
];

/// Trim input, cut it at a separator, and truncate it by character count.
pub fn clean_input(text: &str) -> String {
    let trimmed = text.trim();
    let cut = match trimmed.find(SEPARATORS) {
        Some(i) => &trimmed[..i],
        None => trimmed,
    };
    cut.chars().take(MAX_LOOKUP_CHARS).collect()
}

/// Return true when `clean_input` keeps the text and the character cap has room.
///
/// Text without a separator and shorter than `MAX_LOOKUP_CHARS` passes.
/// The tail of such a line can hold part of a word that continues below.
/// The wrap probe asks this question (`text::layout::wrap_probe`).
pub fn runs_out(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.contains(SEPARATORS) && trimmed.chars().count() < MAX_LOOKUP_CHARS
}

fn is_kana(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{309F}' | '\u{30A0}'..='\u{30FF}')
}

fn small_kana_for(c: char) -> Option<char> {
    match c {
        'つ' => Some('っ'),
        'や' => Some('ゃ'),
        'ゆ' => Some('ゅ'),
        'よ' => Some('ょ'),
        'ツ' => Some('ッ'),
        'ヤ' => Some('ャ'),
        'ユ' => Some('ュ'),
        'ヨ' => Some('ョ'),
        'あ' => Some('ぁ'),
        'い' => Some('ぃ'),
        'う' => Some('ぅ'),
        'え' => Some('ぇ'),
        'お' => Some('ぉ'),
        'ア' => Some('ァ'),
        'イ' => Some('ィ'),
        'ウ' => Some('ゥ'),
        'エ' => Some('ェ'),
        'オ' => Some('ォ'),
        _ => None,
    }
}

/// Return true for small kana that need no OCR list.
/// A small vowel needs one.
fn small_kana_by_default(small: char) -> bool {
    !matches!(small, 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ')
}

/// Return true when the OCR list at `pos` offers
/// `small`. Without a list, use the default.
fn ocr_allows(candidates: &[crate::text::OcrCandidates], pos: usize, small: char) -> bool {
    match candidates.iter().find(|c| (c.start..c.start + c.char_count).contains(&pos)) {
        Some(c) => c.alternatives.iter().any(|alt| alt.chars().nth(pos - c.start) == Some(small)),
        None => small_kana_by_default(small),
    }
}

/// Build 1- and 2-edit small-kana variants.
fn small_kana_variants(
    chars: &[char],
    allow: &dyn Fn(usize, char) -> bool,
) -> Vec<(String, usize)> {
    let subs: Vec<(usize, char)> = chars
        .iter()
        .enumerate()
        .filter_map(|(i, &c)| small_kana_for(c).map(|s| (i, s)))
        .filter(|&(i, small)| allow(i, small))
        .collect();
    if subs.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut buf = chars.to_vec();
    for &(i, small) in &subs {
        let orig = buf[i];
        buf[i] = small;
        out.push((buf.iter().collect(), 1));
        buf[i] = orig;
    }
    if subs.len() <= 8 {
        for a in 0..subs.len() {
            let (ia, sa) = subs[a];
            let orig_a = buf[ia];
            buf[ia] = sa;
            for &(ib, sb) in &subs[a + 1..] {
                let orig_b = buf[ib];
                buf[ib] = sb;
                out.push((buf.iter().collect(), 2));
                buf[ib] = orig_b;
            }
            buf[ia] = orig_a;
        }
    }
    out
}

/// This score ports weikipop's priority formula.
/// It omits `steps`. `run` ranks `steps` after it.
fn score(match_len: usize, freq: Option<i64>, kana_bonus: bool) -> f64 {
    let f = freq.map(|v| v as f64).unwrap_or(DEFAULT_FREQ).max(1.0);
    let mut s = match_len as f64;
    s += 10.0 * (1.0 - f.ln() / DEFAULT_FREQ.ln());
    if kana_bonus {
        s += 3.0;
    }
    s
}

/// Map a `dec_tag` to a POS. Mapped means terminal.
/// An unknown tag returns `None` (fail-open).
fn dict_pos_for(dec_tag: &str) -> Option<Option<&'static str>> {
    match dec_tag {
        "v5aru" | "v5b" | "v5g" | "v5k" | "v5k-s" | "v5m" | "v5n" | "v5r"
        | "v5r-i" | "v5s" | "v5t" | "v5u" | "v5u-s" => Some(Some("v5")),
        "vs-i" => Some(Some("vs")),
        "adj-i" => Some(Some("adj-i")),
        "v1" => Some(Some("v1")),
        "vk" => Some(Some("vk")),
        // These tags have no POS signal.
        "exp" | "topic-condition" | "uninflectable" => Some(None),
        // Unrecognized tags use the fail-open path.
        _ => None,
    }
}

struct Candidate {
    row: TermRow,
    match_len: usize,
    steps: usize,
    /// `true` for no tag or a terminal tag.
    /// `false` for a tag `dict_pos_for` lacks.
    whole: bool,
    edits: usize,
    score: f64,
    process: Vec<String>,
}

/// Return `true` only for an unconjugated row with kana in every character.
fn kana_bonus(steps: usize, surface: &str) -> bool {
    steps == 0 && surface.chars().all(is_kana)
}

fn insert_candidate(best: &mut HashMap<GroupKey, Candidate>, candidate: Candidate) {
    let key: GroupKey = (
        candidate.row.written.clone(),
        candidate.row.reading.clone(),
        candidate.row.entry_id,
    );
    match best.entry(key) {
        std::collections::hash_map::Entry::Vacant(slot) => {
            slot.insert(candidate);
        }
        std::collections::hash_map::Entry::Occupied(mut slot) => {
            if is_better(&candidate, slot.get()) {
                slot.insert(candidate);
            }
        }
    }
}

/// `GroupKey` identifies a term-bank row for a headword form. It uses the written
/// form, the reading, and `entry_id`.
///
/// The key does not use one slot per (headword, Dictionary). If a Dictionary
/// matches a headword with several term-bank rows, the engine keeps every row.
/// A census found 6 220 大辞林 headwords with more than one row. The worst
/// case had eleven rows. A key based on `dict_id` made ten rows unreachable
/// from the panel, regardless of renderer behavior. The rows share the ten
/// `MAX_RESULTS` slots in the sort order below. The engine applies the cap
/// before it calls `entries`. Therefore, one hover parses at most ten glossaries
/// (docs/research/hover-parse-cost.md).
///
/// Use `entry_id`, not `dict_id`. `entry.dict_id` identifies the Dictionary, so
/// the third key component still separates Dictionaries. One Jitendex Entry
/// can use two surfaces, つま and 妻. Both surfaces still map to one row.
type GroupKey = (Option<String>, Option<String>, i64);

/// Return `true` when `new` ranks above `existing`.
/// Keys: `match_len`, `whole`, `edits`, `steps`.
fn is_better(new: &Candidate, existing: &Candidate) -> bool {
    fn rank(
        c: &Candidate,
    ) -> (usize, bool, Reverse<usize>, Reverse<usize>, Reverse<&Vec<String>>) {
        (c.match_len, c.whole, Reverse(c.edits), Reverse(c.steps), Reverse(&c.process))
    }
    rank(new) > rank(existing)
}

/// Return `true` for a bare verb or adjective stem.
fn bare_stem(c: &Candidate) -> bool {
    matches!(c.process.as_slice(), [step] if step == "(infinitive)" || step == "(stem)")
}

/// Return `true` for a copula, not kana 出す or 出る.
fn copula_follows(rest: &[char]) -> bool {
    match rest {
        ['だ', 'す' | 'さ' | 'せ' | 'そ', ..]
        | ['だ', 'し', 'た' | 'て' | 'ま', ..]
        | ['で', 'る' | 'た' | 'て' | 'よ' | 'れ', ..]
        | ['で', 'ま', ..] => false,
        ['で' | 'だ' | 'な', ..] | ['じ', 'ゃ', ..] => true,
        _ => false,
    }
}

pub struct LookupEngine {
    deconjugator: Deconjugator,
}

impl LookupEngine {
    pub fn new(deconjugator: Deconjugator) -> Self {
        LookupEngine { deconjugator }
    }

    pub fn run<D: Dictionary + ?Sized>(&self, dict: &D, text: &str) -> Result<Vec<Hit>> {
        self.run_with_small_kana(dict, text, &|_, small| small_kana_by_default(small))
    }

    pub fn run_ocr<D: Dictionary + ?Sized>(
        &self,
        dict: &D,
        span: &crate::text::TextSpan,
    ) -> Result<Vec<Hit>> {
        let mut cursor_byte = span.cursor_byte_offset.min(span.text.len());
        while cursor_byte > 0 && !span.text.is_char_boundary(cursor_byte) {
            cursor_byte -= 1;
        }
        // Normalize only for lookup while keeping `span.text` intact for sentences/exports.
        // `normalise` is 1-to-1 in characters, so character offsets match across both strings.
        let cursor_char = span.text[..cursor_byte].chars().count();
        let norm_full = crate::text::layout::normalise(&span.text);
        let norm_cursor_byte = norm_full
            .char_indices()
            .nth(cursor_char)
            .map_or(norm_full.len(), |(b, _)| b);
        let suffix = &norm_full[norm_cursor_byte..];
        let trimmed_start = suffix.trim_start();
        let leading_trimmed = suffix.chars().count() - trimmed_start.chars().count();
        let base_char_offset = cursor_char + leading_trimmed;
        let hits = self.run_with_small_kana(dict, suffix, &|i, small| {
            ocr_allows(&span.candidates, base_char_offset + i, small)
        })?;
        let top1_max_matched = hits.iter().map(|h| h.match_len).max().unwrap_or(0);
        if top1_max_matched >= 2 {
            return Ok(hits);
        }

        let cleaned = clean_input(suffix);
        if cleaned.is_empty() {
            return Ok(hits);
        }
        let chars: Vec<char> = cleaned.chars().collect();

        let variants = ocr_candidate_variants(&chars, base_char_offset, &span.candidates);
        let mut seen = HashSet::with_capacity(variants.len() + 1);
        seen.insert(cleaned);
        let mut best_hits = hits;
        let mut best_len = top1_max_matched;
        for variant in variants {
            if !seen.insert(variant.clone()) {
                continue;
            }
            let cand_hits = self.run_with_small_kana(dict, &variant, &|_, _| false)?;
            let cand_max = cand_hits.iter().map(|h| h.match_len).max().unwrap_or(0);
            if cand_max > best_len {
                best_len = cand_max;
                best_hits = cand_hits;
                if best_len >= chars.len() {
                    break;
                }
            }
        }
        Ok(best_hits)
    }

    fn run_with_small_kana<D: Dictionary + ?Sized>(
        &self,
        dict: &D,
        text: &str,
        allow_small_kana: &dyn Fn(usize, char) -> bool,
    ) -> Result<Vec<Hit>> {
        let cleaned = clean_input(text);
        if cleaned.is_empty() {
            return Ok(Vec::new());
        }

        let chars: Vec<char> = cleaned.chars().collect();
        let char_ends: Vec<usize> = cleaned
            .char_indices()
            .map(|(i, c)| i + c.len_utf8())
            .collect();
        let mut best: HashMap<GroupKey, Candidate> = HashMap::new();

        // Do not exit early. Each prefix has different forms.
        for prefix_len in (1..=chars.len()).rev() {
            let prefix = &cleaned[..char_ends[prefix_len - 1]];

            // This call also adds the plain form.
            for form in self.deconjugator.deconjugate(prefix) {
                // A chain that ends on a stem is not a word.
                if form.tags.last().is_some_and(|tag| tag.starts_with("stem-")) {
                    continue;
                }
                // A suru noun has two or more characters.
                if form.tags.last().is_some_and(|tag| tag == "vs-noun")
                    && form.text.chars().count() < 2
                {
                    continue;
                }
                // Get the POS that the chain requires. Mark a form as whole only when it has
                // no tag or a terminal tag.
                let (whole, required_pos) = match form.tags.last() {
                    None => (true, None),
                    Some(tag) => match dict_pos_for(tag) {
                        Some(pos) => (true, pos),
                        None => (false, None),
                    },
                };
                let steps = form.process.len();
                for row in dict.terms_for(&form.text)? {
                    if let Some(need) = required_pos {
                        if !row.pos.is_empty()
                            && !row.pos.split_whitespace().any(|p| p == need)
                        {
                            continue;
                        }
                    }
                    let s = score(prefix_len, row.freq, kana_bonus(steps, &row.surface));
                    insert_candidate(
                        &mut best,
                        Candidate {
                            row,
                            match_len: prefix_len,
                            steps,
                            whole,
                            edits: 0,
                            score: s,
                            process: form.process.clone(),
                        },
                    );
                }
            }

            for (variant, edits) in small_kana_variants(&chars[..prefix_len], allow_small_kana) {
                for row in dict.terms_for(&variant)? {
                    let s = score(prefix_len, row.freq, kana_bonus(0, &row.surface));
                    insert_candidate(
                        &mut best,
                        Candidate {
                            row,
                            match_len: prefix_len,
                            steps: 0,
                            whole: true,
                            edits,
                            score: s,
                            process: Vec::new(),
                        },
                    );
                }
            }
        }

        let mut ranked: Vec<Candidate> = best.into_values().collect();

        let exact_plain_spans: HashSet<usize> = ranked
            .iter()
            .filter(|c| c.steps == 0 && c.edits == 0)
            .map(|c| c.match_len)
            .collect();
        let fuzzy_after_exact = |c: &Candidate| {
            c.edits > 0 && exact_plain_spans.contains(&c.match_len)
        };
        // A plain row leads a bare stem of its span
        // before a copula.
        let stem_spans: HashSet<usize> =
            ranked.iter().filter(|c| bare_stem(c)).map(|c| c.match_len).collect();
        let leads = |c: &Candidate| {
            c.steps == 0
                && c.edits == 0
                && copula_follows(&chars[c.match_len..])
                && stem_spans.contains(&c.match_len)
        };
        ranked.sort_by(|a, b| {
            b.match_len
                .cmp(&a.match_len)
                // For equal spans, a known word class wins.
                // Then a leading plain row ranks first.
                .then(b.whole.cmp(&a.whole))
                .then(fuzzy_after_exact(a).cmp(&fuzzy_after_exact(b)))
                .then(leads(b).cmp(&leads(a)))
                .then(b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal))
                // After all higher keys tie, use `steps` as a nudge, not as the main
                // factor in the decision.
                .then(a.steps.cmp(&b.steps))
                .then(a.edits.cmp(&b.edits))
                // Use raw `dict_id` only as a deterministic tie-break.
                .then(a.row.dict_id.cmp(&b.row.dict_id))
                .then(a.row.entry_id.cmp(&b.row.entry_id))
        });
        ranked.truncate(MAX_RESULTS);

        let ids: Vec<i64> = ranked.iter().map(|c| c.row.entry_id).collect();
        let entries: HashMap<i64, Entry> = dict
            .entries(&ids)?
            .into_iter()
            .map(|e| (e.entry_id, e))
            .collect();

        Ok(ranked
            .into_iter()
            .filter_map(|c| {
                let entry = entries.get(&c.row.entry_id)?.clone();
                Some(Hit {
                    score: c.score,
                    written: c.row.written,
                    reading: c.row.reading,
                    match_len: c.match_len,
                    freq: c.row.freq,
                    process: c.process,
                    entry,
                })
            })
            .collect())
    }
}

struct BeamPath {
    cost: usize,
    subs: usize,
    positions: Vec<usize>,
    replacements: String,
    text: String,
    next_pos: usize,
}

fn static_confusion_for(c: char) -> Option<char> {
    for &(a, b) in CONFUSION_PAIRS {
        if c == a {
            return Some(b);
        }
        if c == b {
            return Some(a);
        }
    }
    None
}

/// Build up to `MAX_OCR_BEAM` edited variants.
fn ocr_candidate_variants(
    chars: &[char],
    base_char_offset: usize,
    candidates: &[crate::text::OcrCandidates],
) -> Vec<String> {
    let mut edits_by_pos: Vec<Vec<(usize, String, usize)>> = vec![Vec::new(); chars.len()];
    let mut has_engine_pos = vec![false; chars.len()];

    for cand in candidates {
        let cand_end = cand.start + cand.char_count;
        if cand_end <= base_char_offset {
            continue;
        }
        let skip = base_char_offset.saturating_sub(cand.start);
        let rel = cand.start.saturating_sub(base_char_offset);
        if rel >= chars.len() {
            continue;
        }
        let end = (cand_end - base_char_offset).min(chars.len());
        has_engine_pos[rel..end].fill(true);
        for (idx, alt) in cand.alternatives.iter().take(2).enumerate() {
            let alt_chars: Vec<char> = alt.chars().collect();
            let sliced = if skip > 0 {
                if alt_chars.len() != cand.char_count {
                    continue;
                }
                let take_end = alt_chars.len().min(skip + (chars.len() - rel));
                &alt_chars[skip..take_end]
            } else if alt_chars.len() > chars.len() - rel {
                if alt_chars.len() != cand.char_count {
                    continue;
                }
                &alt_chars[..chars.len() - rel]
            } else {
                &alt_chars[..]
            };
            let alt_len = sliced.len();
            if alt_len == 0 || rel + alt_len > chars.len() {
                continue;
            }
            if chars[rel..rel + alt_len].iter().copied().eq(sliced.iter().copied()) {
                continue;
            }
            let rep: String = sliced.iter().collect();
            edits_by_pos[rel].push((alt_len, rep, idx + 1));
        }
    }

    for (pos, &c) in chars.iter().enumerate() {
        if has_engine_pos[pos] {
            continue;
        }
        if let Some(alt) = static_confusion_for(c) {
            edits_by_pos[pos].push((1, alt.to_string(), 3));
        }
    }

    let mut beam: Vec<BeamPath> = Vec::new();
    for (pos, edits) in edits_by_pos.iter().enumerate() {
        if edits.is_empty() {
            continue;
        }
        let mut next_beam: Vec<BeamPath> = Vec::new();
        for (len, rep, cost) in edits {
            let mut text: String = chars[..pos].iter().collect();
            text.push_str(rep);
            next_beam.push(BeamPath {
                cost: *cost,
                subs: 1,
                positions: vec![pos],
                replacements: rep.clone(),
                text,
                next_pos: pos + *len,
            });
            for prev in &beam {
                if prev.subs >= MAX_OCR_EDITS || prev.next_pos > pos {
                    continue;
                }
                let mut text = prev.text.clone();
                text.extend(&chars[prev.next_pos..pos]);
                text.push_str(rep);
                let mut positions = prev.positions.clone();
                positions.push(pos);
                let mut replacements = prev.replacements.clone();
                replacements.push_str(rep);
                next_beam.push(BeamPath {
                    cost: prev.cost + *cost,
                    subs: prev.subs + 1,
                    positions,
                    replacements,
                    text,
                    next_pos: pos + *len,
                });
            }
        }
        beam.extend(next_beam);
        beam.sort_by(|a, b| {
            a.cost
                .cmp(&b.cost)
                .then(a.subs.cmp(&b.subs))
                .then(a.positions.cmp(&b.positions))
                .then(a.replacements.cmp(&b.replacements))
        });
        beam.truncate(MAX_OCR_BEAM);
    }

    beam.into_iter()
        .map(|mut b| {
            b.text.extend(&chars[b.next_pos..]);
            b.text
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lookup::model::FakeDictionary;
    use crate::lookup::rules::load_rules;
    

    fn engine() -> LookupEngine {
        LookupEngine::new(Deconjugator::new(load_rules(None).unwrap()))
    }

    /// A glossary payload in the record format. It has one part-of-speech pill and
    /// one gloss block.
    fn glossary(gloss: &str, pos: &str) -> String {
        serde_json::json!([{"type": "structured-content", "content": [
            {"tag": "span", "data": {"content": "part-of-speech-info"}, "content": pos},
            {"tag": "div", "content": gloss}
        ]}])
        .to_string()
    }

    fn taberu_dict() -> FakeDictionary {
        let mut d = FakeDictionary::new();
        d.add_term("食べる", Some("食べる"), Some("たべる"), "v1", Some(500), 1, 1);
        d.add_entry(1, 1, &glossary("to eat", "v1"));
        d
    }

    #[test]
    fn exact_match_found() {
        let hits = engine().run(&taberu_dict(), "食べる").unwrap();
        assert_eq!(1, hits.len());
        assert_eq!(vec!["to eat".to_string()], hits[0].entry.glosses());
    }

    #[test]
    fn conjugated_form_deconjugates_to_headword() {
        let hits = engine().run(&taberu_dict(), "食べさせられた").unwrap();
        assert_eq!(1, hits.len());
        assert_eq!(Some("食べる".to_string()), hits[0].written);
        // The group keeps the shortest derivation, outermost step first. The Card's
        // Inflection chain reverses this order, so the order is a contract.
        assert_eq!(
            hits[0].process,
            ["past", "(unstressed infinitive)", "passive/potential", "causative"]
        );
        let hits = engine().run(&taberu_dict(), "食べないで").unwrap();
        assert_eq!((hits[0].written.as_deref(), hits[0].match_len), (Some("食べる"), 5));
    }

    #[test]
    fn v5k_tagged_form_matches_v5_row() {
        // The form has tag `v5k`, and the row has POS `v5`.
        let mut d = FakeDictionary::new();
        d.add_term("行く", Some("行く"), Some("いく"), "v5", Some(50), 1, 1);
        d.add_entry(1, 1, &glossary("to go", "v5"));
        let hits = engine().run(&d, "行かなかった").unwrap();
        assert!(
            hits.iter().any(|h| h.written.as_deref() == Some("行く")),
            "expected 行く among hits, got {:?}",
            hits.iter().map(|h| h.written.clone()).collect::<Vec<_>>()
        );
    }

    /// A crowd of fail-open forms fills the window.
    /// The whole verb of the same span still leads.
    #[test]
    fn whole_parse_survives_a_crowd_of_fail_open_forms() {
        let mut d = FakeDictionary::new();
        for id in 1..=14 {
            let written = format!("勉強{id}");
            d.add_term("勉強", Some(&written), Some("べんきょう"), "", Some(100), id, 1);
            d.add_entry(id, 1, &glossary("a noun read べんきょう", ""));
        }
        d.add_term("勉強する", Some("勉強する"), Some("べんきょうする"), "vs", None, 90, 1);
        d.add_entry(90, 1, &glossary("to study", "vs"));

        let hits = engine().run(&d, "勉強する").unwrap();
        let shown: Vec<Option<String>> = hits.iter().map(|h| h.written.clone()).collect();
        assert_eq!(MAX_RESULTS, hits.len(), "expected a full window, got {shown:?}");
        assert_eq!(
            Some(&Some("勉強する".to_string())),
            shown.first(),
            "the whole verb must lead its fail-open noun forms, got {shown:?}"
        );
    }

    #[test]
    fn more_common_word_ranks_first() {
        // The Dictionary has two Entries and two term-bank rows.
        let mut d = FakeDictionary::new();
        d.add_term("はし", None, Some("はし"), "", Some(50), 1, 1);
        d.add_entry(1, 1, &glossary("chopsticks", ""));
        d.add_term("はし", None, Some("はし"), "", Some(9000), 2, 2);
        d.add_entry(2, 2, &glossary("bridge", ""));
        let hits = engine().run(&d, "はし").unwrap();
        assert_eq!(vec!["chopsticks".to_string()], hits[0].entry.glosses());
    }

    #[test]
    fn longer_match_outranks_shorter() {
        let mut d = FakeDictionary::new();
        d.add_term("日本", Some("日本"), Some("にほん"), "", Some(100), 1, 1);
        d.add_entry(1, 1, &glossary("Japan", ""));
        d.add_term("日本語", Some("日本語"), Some("にほんご"), "", Some(900), 2, 1);
        d.add_entry(2, 1, &glossary("Japanese language", ""));
        let hits = engine().run(&d, "日本語").unwrap();
        assert_eq!(Some("日本語".to_string()), hits[0].written);
    }

    #[test]
    fn bundled_rules_match_inflected_verb_before_common_kanji() {
        let mut dict = FakeDictionary::new();
        dict.add_term("治", Some("治"), Some("ち"), "", Some(1367), 1, 1);
        dict.add_entry(1, 1, &glossary("government", ""));
        dict.add_term("治る", Some("治る"), Some("なおる"), "v5", Some(1737), 2, 1);
        dict.add_entry(2, 1, &glossary("to recover", "v5"));

        let hits = engine().run(&dict, "治って病院を出ること。").unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("治る"));
        assert_eq!(hits[0].reading.as_deref(), Some("なおる"));
        assert_eq!(hits[0].match_len, 3);
        assert_eq!(crate::present::inflection_chain(&hits[0].process), ["(te form)"]);
        let hits = engine().run(&dict, "治").unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("治"));
        assert_eq!(hits[0].match_len, 1);
    }

    #[test]
    fn plain_row_leads_a_bare_stem_before_a_copula() {
        let mut d = FakeDictionary::new();
        d.add_term("好く", Some("好く"), Some("すく"), "v5", Some(100), 1, 1);
        d.add_entry(1, 1, &glossary("to like", "v5"));
        d.add_term("好き", Some("好き"), Some("すき"), "", Some(5000), 2, 1);
        d.add_entry(2, 1, &glossary("liking", ""));
        for text in ["好きです", "好きだ"] {
            let hits = engine().run(&d, text).unwrap();
            let shown: Vec<_> = hits.iter().map(|h| h.written.as_deref()).collect();
            assert_eq!(shown.first(), Some(&Some("好き")), "{text}: got {shown:?}");
            assert!(shown.contains(&Some("好く")), "{text}: got {shown:?}");
        }
        let hits = engine().run(&d, "好き").unwrap();
        let shown: Vec<_> = hits.iter().map(|h| h.written.as_deref()).collect();
        assert_eq!(shown.first(), Some(&Some("好く")), "got {shown:?}");

        let hits = engine().run(&taberu_dict(), "食べ").unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("食べる"), "got {hits:?}");

        let mut d = FakeDictionary::new();
        d.add_term("休む", Some("休む"), Some("やすむ"), "v5", Some(100), 1, 1);
        d.add_entry(1, 1, &glossary("to rest", "v5"));
        d.add_term("休み", Some("休み"), Some("やすみ"), "", Some(5000), 2, 1);
        d.add_entry(2, 1, &glossary("rest", ""));
        let hits = engine().run(&d, "休みます").unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("休む"), "got {hits:?}");
        assert_eq!(hits[0].match_len, 4);

        let mut d = FakeDictionary::new();
        d.add_term("上手い", Some("上手い"), Some("うまい"), "adj-i", Some(100), 1, 1);
        d.add_entry(1, 1, &glossary("skillful", "adj-i"));
        d.add_term("上手", Some("上手"), Some("じょうず"), "", Some(5000), 2, 1);
        d.add_entry(2, 1, &glossary("skill", ""));
        let hits = engine().run(&d, "上手な").unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("上手"), "got {hits:?}");

        let mut d = FakeDictionary::new();
        d.add_term("持つ", Some("持つ"), Some("もつ"), "v5", Some(100), 1, 1);
        d.add_entry(1, 1, &glossary("to hold", "v5"));
        d.add_term("持ち", Some("持ち"), Some("もち"), "", Some(5000), 2, 1);
        d.add_entry(2, 1, &glossary("durability", ""));
        for (text, first) in [
            ("持ちだす", "持つ"),
            ("持ちだした", "持つ"),
            ("持ちでる", "持つ"),
            ("持ちです", "持ち"),
            ("持ちだし", "持ち"),
            ("持ちでない", "持ち"),
        ] {
            let hits = engine().run(&d, text).unwrap();
            let shown: Vec<_> = hits.iter().map(|h| h.written.as_deref()).collect();
            assert_eq!(shown.first(), Some(&Some(first)), "{text}: got {shown:?}");
        }
    }

    #[test]
    fn stem_only_chain_makes_no_hit() {
        let mut d = FakeDictionary::new();
        d.add_term("日本人", Some("日本人"), Some("にほんじん"), "", Some(3965), 1, 1);
        d.add_entry(1, 1, &glossary("Japanese person", ""));
        d.add_term("ぺ", None, Some("ぺ"), "", Some(7796), 2, 1);
        d.add_entry(2, 1, &glossary("pe", ""));
        d.add_term("ぺん", None, Some("ぺん"), "", Some(9000), 3, 1);
        d.add_entry(3, 1, &glossary("pen", ""));

        let hits = engine().run(&d, "日本人で").unwrap();
        assert_eq!(hits[0].match_len, 3);
        assert!(hits[0].process.is_empty(), "got {:?}", hits[0].process);
        let hits = engine().run(&d, "ぺんです").unwrap();
        assert_eq!(hits[0].reading.as_deref(), Some("ぺん"));
    }

    #[test]
    fn suru_verb_matches_its_noun() {
        let mut d = FakeDictionary::new();
        d.add_term("勉強", Some("勉強"), Some("べんきょう"), "", None, 1, 1);
        d.add_entry(1, 1, &glossary("study", ""));
        d.add_term("を", None, Some("を"), "", None, 2, 1);
        d.add_entry(2, 1, &glossary("object marker", ""));

        let hits = engine().run(&d, "勉強している").unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("勉強"), "got {:?}", hits[0]);
        assert_eq!(hits[0].match_len, 6);
        assert_eq!(hits[0].process.last().map(String::as_str), Some("suru"));
        let hits = engine().run(&d, "をした").unwrap();
        assert!(!hits.iter().any(|h| h.match_len == 3), "got {hits:?}");

        d.add_term("そう", None, Some("そう"), "", None, 4, 1);
        d.add_entry(4, 1, &glossary("so", ""));
        d.add_term("そうした", None, Some("そうした"), "", None, 5, 1);
        d.add_entry(5, 1, &glossary("such", ""));
        let hits = engine().run(&d, "そうした").unwrap();
        assert_eq!(hits[0].reading.as_deref(), Some("そうした"));

        d.add_term("損", Some("損"), Some("そん"), "", Some(3085), 6, 1);
        d.add_entry(6, 1, &glossary("loss", ""));
        d.add_term("損する", Some("損する"), Some("そんする"), "vs", Some(12259), 7, 1);
        d.add_entry(7, 1, &glossary("to lose", "vs"));
        let hits = engine().run(&d, "損した").unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("損する"), "got {hits:?}");

        d.add_term("説明", Some("説明"), Some("せつめい"), "", None, 8, 1);
        d.add_entry(8, 1, &glossary("explanation", ""));
        let hits = engine().run(&d, "説明された").unwrap();
        assert_eq!((hits[0].written.as_deref(), hits[0].match_len), (Some("説明"), 5));
        d.add_term("びっくり", None, Some("びっくり"), "", None, 9, 1);
        d.add_entry(9, 1, &glossary("surprise", ""));
        let hits = engine().run(&d, "びっくりして").unwrap();
        assert_eq!((hits[0].reading.as_deref(), hits[0].match_len), (Some("びっくり"), 6));

        d.add_term("準備", Some("準備"), Some("じゅんび"), "", None, 10, 1);
        d.add_entry(10, 1, &glossary("preparation", ""));
        let hits = engine().run(&d, "準備させて").unwrap();
        assert_eq!((hits[0].written.as_deref(), hits[0].match_len), (Some("準備"), 5));
        assert!(hits[0].process.iter().any(|s| s == "suru causative"), "got {hits:?}");
        let hits = engine().run(&d, "勉強せず").unwrap();
        assert_eq!((hits[0].written.as_deref(), hits[0].match_len), (Some("勉強"), 4));
        assert!(hits[0].process.iter().any(|s| s == "suru negative"), "got {hits:?}");
        let hits = engine().run(&d, "勉強せずに").unwrap();
        assert_eq!((hits[0].written.as_deref(), hits[0].match_len), (Some("勉強"), 5));

        let mut e = FakeDictionary::new();
        e.add_term("勉強", Some("勉強"), Some("べんきょう"), "", Some(100), 1, 1);
        e.add_entry(1, 1, &glossary("study", ""));
        e.add_term("勉強する", Some("勉強する"), Some("べんきょうする"), "vs", Some(9000), 2, 1);
        e.add_entry(2, 1, &glossary("to study", "vs"));
        let hits = engine().run(&e, "勉強する").unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("勉強する"), "got {hits:?}");
    }

    #[test]
    fn small_kana_fallback_respects_the_ocr_list() {
        let mut d = FakeDictionary::new();
        d.add_term("しゅき", Some("手記"), Some("しゅき"), "", Some(4000), 1, 1);
        d.add_entry(1, 1, &glossary("memoir", ""));
        d.add_term("し", Some("死"), Some("し"), "", Some(500), 2, 1);
        d.add_entry(2, 1, &glossary("death", ""));
        d.add_term("デイ", None, Some("デイ"), "", Some(500), 3, 1);
        d.add_entry(3, 1, &glossary("day", ""));
        d.add_term("ディープ", None, Some("ディープ"), "", Some(9000), 4, 1);
        d.add_entry(4, 1, &glossary("deep", ""));
        let top = |alternatives: Option<&[&str]>, start: usize, text: &str| {
            let candidates = alternatives
                .map(|a| crate::text::OcrCandidates {
                    start,
                    char_count: 1,
                    alternatives: a.iter().map(|s| s.to_string()).collect(),
                })
                .into_iter()
                .collect();
            let span = crate::text::TextSpan {
                text: text.to_string(),
                cursor_byte_offset: text.find(['し', 'デ']).unwrap(),
                anchor: crate::geom::PhysRect { x: 0, y: 0, w: 10, h: 10 },
                geom: Vec::new(),
                candidates,
            };
            engine().run_ocr(&d, &span).unwrap()[0].match_len
        };
        // No list, a doubtful list, then no doubt.
        assert_eq!(top(None, 0, "しゆき"), 3);
        assert_eq!(top(Some(&["ゅ"]), 1, "しゆき"), 3);
        assert_eq!(top(Some(&[]), 1, "しゆき"), 1);
        assert_eq!(top(Some(&["ゎ"]), 1, "しゆき"), 1);
        // Offsets before the cursor count too.
        assert_eq!(top(Some(&[]), 2, "あしゆき"), 1);
        assert_eq!(top(Some(&[]), 1, "あしゆき"), 3);
        // A small vowel needs an OCR list.
        assert_eq!(top(None, 0, "デイープ"), 2);
        assert_eq!(top(Some(&["ィ"]), 1, "デイープ"), 4);
        assert_eq!(top(Some(&[]), 1, "デイープ"), 2);
    }

    #[test]
    fn small_kana_ocr_fallback() {
        let mut d = FakeDictionary::new();
        d.add_term("てんじょう", Some("天井"), Some("てんじょう"), "", Some(4000), 1, 1);
        d.add_entry(1, 1, &glossary("ceiling", ""));
        d.add_term("てんじる", Some("転じる"), Some("てんじる"), "v1", Some(4000), 2, 1);
        d.add_entry(2, 1, &glossary("to turn", "v1"));
        let hits = engine().run(&d, "てんじよう").unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("天井"), "got {hits:?}");
        assert!(hits[0].process.is_empty());

        let mut k = FakeDictionary::new();
        k.add_term("きって", Some("切手"), Some("きって"), "", Some(2000), 1, 1);
        k.add_entry(1, 1, &glossary("stamp", ""));
        k.add_term("シャット", None, Some("シャット"), "", Some(3000), 2, 1);
        k.add_entry(2, 1, &glossary("shut", ""));
        let hits = engine().run(&k, "きつて").unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("切手"), "got {hits:?}");
        let hits = engine().run(&k, "シヤツト").unwrap();
        assert_eq!(hits[0].reading.as_deref(), Some("シャット"), "got {hits:?}");

        let mut e = FakeDictionary::new();
        e.add_term("きよう", Some("器用"), Some("きよう"), "", Some(5000), 1, 1);
        e.add_entry(1, 1, &glossary("skillful", ""));
        e.add_term("きょう", Some("今日"), Some("きょう"), "", Some(10), 2, 1);
        e.add_entry(2, 1, &glossary("today", ""));
        let hits = engine().run(&e, "きよう").unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("器用"), "got {hits:?}");

        let anchor = crate::geom::PhysRect { x: 0, y: 0, w: 10, h: 10 };
        let span = |text: &str, cursor_byte_offset: usize, candidates| crate::text::TextSpan {
            text: text.to_string(),
            cursor_byte_offset,
            anchor,
            geom: Vec::new(),
            candidates,
        };

        // Valid top-1 hit is never overridden.
        let mut r = FakeDictionary::new();
        r.add_term("未", Some("未"), Some("み"), "", Some(500), 1, 1);
        r.add_entry(1, 1, &glossary("not yet", ""));
        r.add_term("末", Some("末"), Some("すえ"), "", Some(10), 2, 1);
        r.add_entry(2, 1, &glossary("end", ""));
        let hits = engine()
            .run_ocr(
                &r,
                &span(
                    "未",
                    0,
                    vec![crate::text::OcrCandidates {
                        start: 0,
                        char_count: 1,
                        alternatives: vec!["末".to_string()],
                    }],
                ),
            )
            .unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("未"), "got {hits:?}");

        // Engine rank-2 recovery (未 -> 末) with cursor offset.
        let mut r2 = FakeDictionary::new();
        r2.add_term("末", Some("末"), Some("すえ"), "", Some(100), 1, 1);
        r2.add_entry(1, 1, &glossary("end", ""));
        let prefix_bytes = "あ".len();
        let hits = engine()
            .run_ocr(
                &r2,
                &span(
                    "あ未",
                    prefix_bytes,
                    vec![crate::text::OcrCandidates {
                        start: 1,
                        char_count: 1,
                        alternatives: vec!["末".to_string()],
                    }],
                ),
            )
            .unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("末"), "got {hits:?}");

        // Static confusion recovery without candidates.
        let mut s = FakeDictionary::new();
        s.add_term("カ", None, Some("カ"), "", Some(100), 1, 1);
        s.add_entry(1, 1, &glossary("ka", ""));
        let hits = engine().run_ocr(&s, &span("力", 0, Vec::new())).unwrap();
        assert_eq!(hits[0].reading.as_deref(), Some("カ"), "got {hits:?}");

        // Two-edit bound works; >2 edits miss.
        let mut b = FakeDictionary::new();
        b.add_term("末士", Some("末士"), Some("まっし"), "", Some(100), 1, 1);
        b.add_entry(1, 1, &glossary("two edits", ""));
        b.add_term("末士曰", Some("末士曰"), Some("まっしえつ"), "", Some(100), 2, 1);
        b.add_entry(2, 1, &glossary("three edits", ""));
        let hits = engine().run_ocr(&b, &span("未土", 0, Vec::new())).unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("末士"), "got {hits:?}");
        let hits = engine().run_ocr(&b, &span("未土日", 0, Vec::new())).unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("末士"), "got {hits:?}");
        let mut b3 = FakeDictionary::new();
        b3.add_term("末士曰", Some("末士曰"), Some("まっしえつ"), "", Some(100), 1, 1);
        b3.add_entry(1, 1, &glossary("three edits", ""));
        let hits = engine().run_ocr(&b3, &span("未土日", 0, Vec::new())).unwrap();
        assert!(hits.is_empty(), "expected >2 edits to miss, got {hits:?}");

        // No recursive small-kana fallback on beam passes.
        let mut nk = FakeDictionary::new();
        nk.add_term("末っ", Some("末っ"), Some("まっ"), "", Some(100), 1, 1);
        nk.add_entry(1, 1, &glossary("no small kana on beam", ""));
        let hits = engine().run_ocr(&nk, &span("未つ", 0, Vec::new())).unwrap();
        assert!(hits.is_empty(), "beam must not run small-kana fallback, got {hits:?}");

        // 1-char top-1 hit upgrades to strictly longer candidate match.
        let mut u = FakeDictionary::new();
        u.add_term("真", Some("真"), Some("しん"), "", Some(500), 1, 1);
        u.add_entry(1, 1, &glossary("truth", ""));
        u.add_term("責める", Some("責める"), Some("せめる"), "v1", Some(1000), 2, 1);
        u.add_entry(2, 1, &glossary("to blame", "v1"));
        u.add_term("白", Some("白"), Some("しろ"), "", Some(400), 3, 1);
        u.add_entry(3, 1, &glossary("white", ""));
        u.add_term("自分", Some("自分"), Some("じぶん"), "", Some(50), 4, 1);
        u.add_entry(4, 1, &glossary("oneself", ""));
        let hits = engine()
            .run_ocr(
                &u,
                &span(
                    "真め",
                    0,
                    vec![crate::text::OcrCandidates {
                        start: 0,
                        char_count: 1,
                        alternatives: vec!["責".to_string()],
                    }],
                ),
            )
            .unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("責める"), "got {hits:?}");
        assert_eq!(hits[0].match_len, 2);
        let hits = engine()
            .run_ocr(
                &u,
                &span(
                    "白分",
                    0,
                    vec![crate::text::OcrCandidates {
                        start: 0,
                        char_count: 1,
                        alternatives: vec!["自".to_string()],
                    }],
                ),
            )
            .unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("自分"), "got {hits:?}");
        assert_eq!(hits[0].match_len, 2);

        // Multi-char top-1 hit stays on the fast path.
        u.add_term("自分達", Some("自分達"), Some("じぶんたち"), "", Some(200), 5, 1);
        u.add_entry(5, 1, &glossary("ourselves", ""));
        let hits = engine()
            .run_ocr(
                &u,
                &span(
                    "自分未",
                    0,
                    vec![crate::text::OcrCandidates {
                        start: 2,
                        char_count: 1,
                        alternatives: vec!["達".to_string()],
                    }],
                ),
            )
            .unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("自分"), "got {hits:?}");
        assert_eq!(hits[0].match_len, 2);
    }

    #[test]
    fn run_ocr_normalises_for_lookup_while_span_keeps_original() {
        let mut d = FakeDictionary::new();
        d.add_term("カード", Some("カード"), Some("かーど"), "", Some(100), 1, 1);
        d.add_entry(1, 1, &glossary("card", ""));
        let s = crate::text::TextSpan {
            text: "カ-ド".to_string(),
            cursor_byte_offset: 0,
            anchor: crate::geom::PhysRect { x: 0, y: 0, w: 0, h: 0 },
            geom: Vec::new(),
            candidates: Vec::new(),
        };
        let hits = engine().run_ocr(&d, &s).unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("カード"), "got {hits:?}");
        assert_eq!(hits[0].match_len, 3);
        assert_eq!(s.text, "カ-ド");
    }

    #[test]
    fn ocr_candidate_variants_slices_overlapping_candidate_at_mid_word_cursor() {
        let mut d = FakeDictionary::new();
        d.add_term("生徒", Some("生徒"), Some("せいと"), "", Some(100), 1, 1);
        d.add_entry(1, 1, &glossary("pupil", ""));
        // Word "学土" spans chars 0..2 with alternative "学生".
        // Cursor starts at char 1 ('土', byte offset 3), followed by '徒'.
        let s = crate::text::TextSpan {
            text: "学土徒".to_string(),
            cursor_byte_offset: "学".len(),
            anchor: crate::geom::PhysRect { x: 0, y: 0, w: 0, h: 0 },
            geom: Vec::new(),
            candidates: vec![crate::text::OcrCandidates {
                start: 0,
                char_count: 2,
                alternatives: vec!["学生".to_string()],
            }],
        };
        let hits = engine().run_ocr(&d, &s).unwrap();
        assert_eq!(hits[0].written.as_deref(), Some("生徒"), "got {hits:?}");
        assert_eq!(hits[0].match_len, 2);
    }
}
