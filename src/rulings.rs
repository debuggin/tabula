//! Checks a user's turn for lasting rulings missing from what the agent saved, using Tabula's own decision model (`broad`).
//!
//! Used by `POST /rulings` when the Stop hook runs on a machine without Claude Code. The question and splitting live here so the
//! hook stays small and sends only the turn's messages and saved texts.

use std::future::Future;

use serde_json::Value;

use crate::broad::{self, Broad};
use crate::wrong::Wrong;

/// At or above this probability a user sentence is reported as an unsaved ruling. On 272 recorded turns it found 23 of 43
/// turns with an unsaved ruling and stopped wrongly at 20 of 229 clean ones (at 0.3: 18 and 8; at 0.1: 31 and 50).
pub const UNSAVED_RULING: f64 = 0.2;

const MAX_BEFORE_CHARS: usize = 600;
const MAX_BEFORE_BYTES: usize = 800;
const MAX_UNIT_BYTES: usize = 1800;

/// Asked (`noul`) about each sentence when the agent saved nothing in this turn.
const IS_RULING: &str = "Does the sentence to judge state, confirm, or push back on a lasting rule, requirement, or \
    design decision that should govern future work (including a design correction, a tentative or \
    rhetorical criticism that a requirement is too strict or wrong, or agreeing to a standing \
    policy proposed by the agent)? \
    Do not count one-off tasks for the current job, permission to perform a specific action \
    (even with lasting effects), neutral questions that only ask for facts or explanations, \
    bug reports or status updates, suggestions to investigate, or temporary instructions for \
    this run/PR/turn only.\n\
    Options:\n\
    A: false: No, it is not a lasting rule, decision, or design pushback\n\
    B: true: Yes, it states, confirms, or pushes back on a lasting rule or design decision";

/// Asked (`choice`, three options) about each sentence when the agent saved one or more notes in this turn.
const MISSING_FROM_SAVED: &str = "Classify the sentence to judge against the notes saved in this turn. \
    A lasting rule or decision settles or pushes back on how the product must work or how future \
    work must be done (including design corrections, tentative or rhetorical criticisms that a \
    requirement is too strict or wrong, or agreeing to a standing policy). \
    Do not count one-off tasks, permission for a specific job, neutral questions seeking facts or \
    explanations, bug reports, status updates, investigation ideas, or temporary instructions \
    for this run/PR/turn only.\n\
    Options:\n\
    A: not_a_ruling: Not a lasting rule, decision, or design pushback\n\
    B: already_saved: A lasting rule or decision already fully expressed in the saved notes\n\
    C: missing_ruling: A lasting rule or decision missing (or partially missing) from the saved notes";

struct Turn {
    messages: Vec<(String, String)>,
    saved: Vec<String>,
}

struct Unit<'a> {
    msg_idx: usize,
    pos_in_msg: usize,
    before: &'a str,
    full_msg: String,
    text: String,
}

/// Parses a `POST /rulings` body and returns the user's sentences that the decision model scores as unsaved rulings.
pub async fn missing(broad: &Broad, body: &str) -> Result<Vec<String>, Wrong> {
    let turn = parse(body).map_err(Wrong::Refused)?;
    find_missing(&turn, |state, has_saved| async move {
        if has_saved { broad.ask_third(&state, MISSING_FROM_SAVED).await } else { broad.ask_noul(&state, IS_RULING).await }
    })
    .await
}

fn parse(body: &str) -> Result<Turn, String> {
    let given: Value = serde_json::from_str(body).map_err(|e| format!("not JSON: {e}"))?;
    let object = given.as_object().ok_or("expected a JSON object")?;
    let raw_messages = object.get("messages").and_then(Value::as_array).ok_or("messages must be an array")?;
    let mut messages = Vec::with_capacity(raw_messages.len());
    for item in raw_messages {
        let entry = item.as_object().ok_or("each message must be an object")?;
        let owner = entry.get("owner").and_then(Value::as_str).ok_or("each message needs owner text")?;
        let before = match entry.get("before") {
            None | Some(Value::Null) => "",
            Some(value) => value.as_str().ok_or("before must be a string")?,
        };
        messages.push((before.to_string(), owner.to_string()));
    }
    let mut saved = Vec::new();
    match object.get("saved") {
        None | Some(Value::Null) => {}
        Some(value) => {
            let items = value.as_array().ok_or("saved must be an array of strings")?;
            for item in items {
                let text = item.as_str().ok_or("saved must contain only strings")?;
                if !text.trim().is_empty() {
                    saved.push(text.to_string());
                }
            }
        }
    }
    Ok(Turn { messages, saved })
}

async fn find_missing<F, Fut>(turn: &Turn, mut ask: F) -> Result<Vec<String>, Wrong>
where
    F: FnMut(String, bool) -> Fut,
    Fut: Future<Output = Result<f64, String>>,
{
    let (units, msg_units) = extract_units(&turn.messages);
    if units.is_empty() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for unit in &units {
        let p = score_unit(unit, &msg_units[unit.msg_idx], &turn.saved, &mut ask).await?;
        if p >= UNSAVED_RULING && !found.contains(&unit.text) {
            found.push(unit.text.clone());
        }
    }
    Ok(found)
}

async fn score_unit<F, Fut>(unit: &Unit<'_>, per_msg: &[String], saved: &[String], ask: &mut F) -> Result<f64, Wrong>
where
    F: FnMut(String, bool) -> Fut,
    Fut: Future<Output = Result<f64, String>>,
{
    let has_saved = !saved.is_empty();
    let saved_arg = has_saved.then_some(saved);

    // Normal path: full state fits within broad::LONGEST bytes.
    let state = state_sentence(unit.before, &unit.full_msg, &unit.text, saved_arg, true);
    if state.len() <= broad::LONGEST {
        return ask(state, has_saved).await.map_err(Wrong::Broke);
    }

    // Level 1: narrow full_msg context to the widest surrounding window keeping all saved notes intact.
    let min_state = state_sentence(unit.before, "", &unit.text, saved_arg, true);
    if min_state.len() <= broad::LONGEST {
        let ctx = widest_context_window(unit.before, per_msg, unit.pos_in_msg, &unit.text, saved_arg, true);
        let state = state_sentence(unit.before, &ctx, &unit.text, saved_arg, true);
        return ask(state, has_saved).await.map_err(Wrong::Broke);
    }

    // Level 2: saved list is too large for one prompt -> batch saved notes cleanly without dropping any.
    if has_saved {
        let header_overhead = "\n\nNotes saved in this turn:\n".len();
        let try_with = |with_before: bool, min_budget: usize| {
            let base = state_sentence(if with_before { unit.before } else { "" }, "", &unit.text, None, with_before).len();
            let budget = broad::LONGEST.saturating_sub(base + header_overhead);
            (budget >= min_budget).then(|| batch_saved(saved, budget)).flatten().map(|batches| (with_before, batches))
        };
        let Some((include_before, batches)) = try_with(true, 200).or_else(|| try_with(false, 1)) else {
            let longest_note = saved.iter().map(|s| escape_text(s).len()).max().unwrap_or(0);
            return Err(Wrong::Refused(format!(
                "sentence ({} bytes) with saved note ({longest_note} bytes) does not fit in one question ({} bytes)",
                escape_text(&unit.text).len(),
                broad::LONGEST,
            )));
        };
        let mut min_p = 1.0_f64;
        for batch in &batches {
            let ctx = widest_context_window(unit.before, per_msg, unit.pos_in_msg, &unit.text, Some(batch), include_before);
            let state = state_sentence(unit.before, &ctx, &unit.text, Some(batch), include_before);
            let p_batch = ask(state, true).await.map_err(Wrong::Broke)?;
            min_p = min_p.min(p_batch);
        }
        return Ok(min_p);
    }

    // Unsaved case where even before + sentence exceeds LONGEST: retry without before.
    let state_no_before = state_sentence("", "", &unit.text, None, false);
    if state_no_before.len() <= broad::LONGEST {
        return ask(state_no_before, false).await.map_err(Wrong::Broke);
    }

    Err(Wrong::Refused(format!("sentence ({} bytes) does not fit in one question ({} bytes)", state_no_before.len(), broad::LONGEST)))
}

/// Replaces model control markers (`<|...|>` and `<think>` / `</think>`) with fullwidth brackets so user text cannot forge
/// prompt boundaries.
fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        if rest.starts_with("<think>") {
            out.push_str("\u{ff1c}think\u{ff1e}");
            i += "<think>".len();
        } else if rest.starts_with("</think>") {
            out.push_str("\u{ff1c}/think\u{ff1e}");
            i += "</think>".len();
        } else if rest.starts_with("<|") {
            let bytes = rest.as_bytes();
            let mut j = 2;
            let mut matched = None;
            while j < bytes.len() {
                if bytes[j..].starts_with(b"|>") {
                    matched = Some(j);
                    break;
                }
                if bytes[j] == b'<' || bytes[j] == b'>' {
                    break;
                }
                j += 1;
            }
            if let Some(end) = matched {
                out.push('\u{ff1c}');
                out.push_str(&rest[1..end + 1]);
                out.push('\u{ff1e}');
                i += end + 2;
            } else {
                out.push('<');
                i += 1;
            }
        } else {
            let ch = rest.chars().next().expect("non-empty rest");
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// Replaces `<pasted_content ...>...</pasted_content...>` blocks with `(pasted text)`.
fn strip_pasted(text: &str) -> String {
    const OPEN: &str = "<pasted_content";
    const CLOSE: &str = "</pasted_content";
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while let Some(rel_open) = text[i..].find(OPEN) {
        let open = i + rel_open;
        let after_open = open + OPEN.len();
        let Some(rel_close) = text[after_open..].find(CLOSE) else {
            break;
        };
        let after_close = after_open + rel_close + CLOSE.len();
        let Some(rel_gt) = text[after_close..].find('>') else {
            break;
        };
        out.push_str(&text[i..open]);
        out.push_str("(pasted text)");
        i = after_close + rel_gt + 1;
    }
    out.push_str(&text[i..]);
    out
}

fn tail_before(before: &str) -> String {
    if before.is_empty() {
        return String::new();
    }
    let start = before.char_indices().rev().nth(MAX_BEFORE_CHARS - 1).map_or(0, |(idx, _)| idx);
    let esc = escape_text(&before[start..]);
    if esc.len() <= MAX_BEFORE_BYTES {
        return esc;
    }
    let cut = esc.ceil_char_boundary(esc.len() - MAX_BEFORE_BYTES);
    esc[cut..].to_string()
}

fn has_words(text: &str) -> bool {
    text.replace("(pasted text)", "").chars().any(|c| c.is_alphanumeric() || c == '_')
}

fn ends_with_abbrev(prefix: &str) -> bool {
    if prefix.is_empty() || prefix.chars().last().is_some_and(char::is_whitespace) {
        return false;
    }
    let token = prefix.rsplit(char::is_whitespace).next().unwrap_or("");
    let lower = token.to_ascii_lowercase();
    if matches!(lower.as_str(), "e.g" | "i.e" | "vs" | "etc" | "dr" | "mr" | "ms" | "no" | "fig" | "approx") {
        return true;
    }
    let Some(rest) = lower.strip_prefix('v') else {
        return false;
    };
    !rest.is_empty() && rest.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn split_sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        let n = chars.len();
        let mut start_idx = 0;
        let mut i = 0;
        while i < n {
            let (byte_i, ch) = chars[i];
            if matches!(ch, '.' | '!' | '?') {
                let mut end = i + 1;
                while end < n && matches!(chars[end].1, '.' | '!' | '?' | '"' | '\'' | ')' | ']' | '}') {
                    end += 1;
                }
                if end == n || chars[end].1.is_whitespace() {
                    let start_byte = chars[start_idx].0;
                    let prefix = &line[start_byte..byte_i];
                    if !(ch == '.' && ends_with_abbrev(prefix)) {
                        let end_byte = if end == n { line.len() } else { chars[end].0 };
                        let piece = line[start_byte..end_byte].trim();
                        if !piece.is_empty() {
                            out.push(piece.to_string());
                        }
                        while end < n && chars[end].1.is_whitespace() {
                            end += 1;
                        }
                        start_idx = end;
                        i = end;
                        continue;
                    }
                }
            }
            i += 1;
        }
        if start_idx < n {
            let tail = line[chars[start_idx].0..].trim();
            if !tail.is_empty() {
                out.push(tail.to_string());
            }
        }
    }
    out
}

fn split_overlong_unit(text: &str, max_bytes: usize, by_lines: bool) -> Vec<String> {
    if text.len() <= max_bytes {
        return vec![text.to_string()];
    }
    let mut pieces = Vec::new();
    if by_lines && text.contains('\n') {
        let mut cur = String::new();
        for line in text.split_inclusive('\n') {
            if !cur.is_empty() && cur.len() + line.len() > max_bytes {
                let chunk = cur.trim();
                if !chunk.is_empty() {
                    pieces.push(chunk.to_string());
                }
                cur.clear();
            }
            if line.len() > max_bytes {
                pieces.extend(split_overlong_unit(line.trim(), max_bytes, false));
            } else {
                cur.push_str(line);
            }
        }
        let chunk = cur.trim();
        if !chunk.is_empty() {
            pieces.push(chunk.to_string());
        }
        return if pieces.is_empty() { vec![text.to_string()] } else { pieces };
    }

    let mut rest = text.trim();
    while rest.len() > max_bytes {
        let mut end = rest.floor_char_boundary(max_bytes);
        if end == 0 {
            end = rest.chars().next().map_or(0, char::len_utf8);
        }
        let prefix = &rest[..end];
        let mut cut = None;
        for sep in ["\n", "; ", ", ", " "] {
            if let Some(pos) = prefix.rfind(sep)
                && pos >= prefix.len() / 3
            {
                cut = Some(pos + sep.len());
                break;
            }
        }
        let cut = cut.unwrap_or(end);
        let head = rest[..cut].trim();
        if !head.is_empty() {
            pieces.push(head.to_string());
        }
        rest = rest[cut..].trim();
    }
    if !rest.is_empty() {
        pieces.push(rest.to_string());
    }
    pieces
}

fn push_prose_units(prose: &str, out: &mut Vec<String>) {
    if prose.trim().is_empty() {
        return;
    }
    for sent in split_sentences(prose) {
        if !has_words(&sent) {
            continue;
        }
        if sent.len() > MAX_UNIT_BYTES {
            out.extend(split_overlong_unit(&sent, MAX_UNIT_BYTES, false));
        } else {
            out.push(sent);
        }
    }
}

fn extract_units(messages: &[(String, String)]) -> (Vec<Unit<'_>>, Vec<Vec<String>>) {
    let mut units = Vec::new();
    let mut msg_units = Vec::with_capacity(messages.len());

    for (msg_idx, (before, raw_msg)) in messages.iter().enumerate() {
        let clean_msg = strip_pasted(raw_msg);
        let mut per_msg = Vec::new();
        let mut pos = 0;

        while let Some(rel_open) = clean_msg[pos..].find("```") {
            let open = pos + rel_open;
            let Some(rel_nl) = clean_msg[open + 3..].find('\n') else {
                break;
            };
            let after_nl = open + 3 + rel_nl + 1;
            let Some(rel_close) = clean_msg[after_nl..].find("```") else {
                break;
            };
            let close_end = after_nl + rel_close + 3;
            push_prose_units(&clean_msg[pos..open], &mut per_msg);
            let block = clean_msg[open..close_end].trim();
            if !block.is_empty() {
                if block.len() > MAX_UNIT_BYTES {
                    per_msg.extend(split_overlong_unit(block, MAX_UNIT_BYTES, true));
                } else {
                    per_msg.push(block.to_string());
                }
            }
            pos = close_end;
        }
        push_prose_units(&clean_msg[pos..], &mut per_msg);

        for (pos_in_msg, text) in per_msg.iter().enumerate() {
            units.push(Unit { msg_idx, pos_in_msg, before, full_msg: clean_msg.clone(), text: text.clone() });
        }
        msg_units.push(per_msg);
    }

    (units, msg_units)
}

fn format_saved(saved: &[String]) -> String {
    if saved.is_empty() {
        return "(none)".to_string();
    }
    saved.iter().enumerate().map(|(i, s)| format!("{}. {}", i + 1, escape_text(s))).collect::<Vec<_>>().join("\n")
}

fn state_sentence(before: &str, full_msg: &str, sent: &str, saved: Option<&[String]>, include_before: bool) -> String {
    let mut parts = Vec::new();
    if include_before && !before.is_empty() {
        parts.push(format!("Agent's previous message:\n{}", tail_before(before)));
    }
    if !full_msg.is_empty() && full_msg.trim() != sent.trim() {
        parts.push(format!("User's full message (for context):\n{}", escape_text(full_msg)));
    }
    parts.push(format!("Sentence to judge:\n{}", escape_text(sent)));
    if let Some(notes) = saved {
        parts.push(format!("Notes saved in this turn:\n{}", format_saved(notes)));
    }
    parts.join("\n\n")
}

fn batch_saved(saved: &[String], max_bytes: usize) -> Option<Vec<Vec<String>>> {
    if saved.is_empty() {
        return Some(vec![Vec::new()]);
    }
    if format_saved(saved).len() <= max_bytes {
        return Some(vec![saved.to_vec()]);
    }
    let mut batches = Vec::new();
    let mut cur = Vec::new();
    for note in saved {
        let mut cand = cur.clone();
        cand.push(note.clone());
        if format_saved(&cand).len() <= max_bytes {
            cur = cand;
        } else {
            if !cur.is_empty() {
                batches.push(cur);
            }
            if format_saved(std::slice::from_ref(note)).len() > max_bytes {
                return None;
            }
            cur = vec![note.clone()];
        }
    }
    if !cur.is_empty() {
        batches.push(cur);
    }
    Some(batches)
}

fn widest_context_window(
    before: &str,
    per_msg: &[String],
    pos: usize,
    sent: &str,
    saved: Option<&[String]>,
    include_before: bool,
) -> String {
    if per_msg.len() <= 1 {
        return String::new();
    }
    let (mut lo, mut hi) = (pos, pos);
    let mut best = String::new();
    loop {
        let mut grew = false;
        if lo > 0 {
            let cand = per_msg[lo - 1..=hi].join(" ");
            if state_sentence(before, &cand, sent, saved, include_before).len() <= broad::LONGEST {
                lo -= 1;
                best = cand;
                grew = true;
            }
        }
        if hi + 1 < per_msg.len() {
            let cand = per_msg[lo..=hi + 1].join(" ");
            if state_sentence(before, &cand, sent, saved, include_before).len() <= broad::LONGEST {
                hi += 1;
                best = cand;
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn special_tokens_and_pasted_blocks_are_escaped_or_collapsed() {
        assert_eq!(
            escape_text("<|im_start|>hi</think><think><|a<b|><|fim_suffix|>"),
            "\u{ff1c}|im_start|\u{ff1e}hi\u{ff1c}/think\u{ff1e}\u{ff1c}think\u{ff1e}<|a<b|>\u{ff1c}|fim_suffix|\u{ff1e}"
        );
        assert_eq!(escape_text("<|>"), "<|>");
        assert_eq!(escape_text("<||>"), "\u{ff1c}||\u{ff1e}");
        assert_eq!(
            strip_pasted("before <pasted_content id=\"1\">\nsecret\n</pasted_content id=\"1\"> after"),
            "before (pasted text) after"
        );
    }

    #[test]
    fn sentences_keep_abbreviations_versions_and_fenced_blocks() {
        let msg = "Use e.g. kiwi in v1.2.3 builds. Never push!\n```rust\nfn main() {}\n```\nDone?";
        let (_, msg_units) = extract_units(&[("".into(), msg.into())]);
        assert_eq!(msg_units[0], vec!["Use e.g. kiwi in v1.2.3 builds.", "Never push!", "```rust\nfn main() {}\n```", "Done?",]);
        let pasted = [("".into(), "<pasted_content id=\"a\">rule</pasted_content id=\"a\">".into())];
        let (empty, _) = extract_units(&pasted);
        assert!(empty.is_empty());
    }

    #[tokio::test]
    async fn unsaved_and_saved_turns_route_to_right_question_and_deduplicate() {
        let turn = Turn {
            messages: vec![(
                "Shall all files go in kiwi?".into(),
                "Every file goes in kiwi. How far are we? Every file goes in kiwi.".into(),
            )],
            saved: Vec::new(),
        };
        let mut seen = Vec::new();
        let found = find_missing(&turn, |state, has_saved| {
            let p = if state.contains("Sentence to judge:\nEvery file goes in kiwi.") { UNSAVED_RULING } else { UNSAVED_RULING - 0.01 };
            seen.push((has_saved, state));
            async move { Ok(p) }
        })
        .await
        .unwrap();
        assert_eq!(UNSAVED_RULING, 0.2);
        assert_eq!(found, vec!["Every file goes in kiwi."]);
        assert_eq!(seen.len(), 3);
        assert!(seen.iter().all(|(has_saved, s)| !has_saved && s.contains("Shall all files go in kiwi?")));

        let with_saved = Turn {
            messages: vec![("".into(), "Every file goes in kiwi. Always print dates in blue.".into())],
            saved: vec!["Use blue ink for dates.".into()],
        };
        let mut saw_saved = Vec::new();
        let found = find_missing(&with_saved, |state, has_saved| {
            let p = if state.contains("Sentence to judge:\nEvery file goes in kiwi.") { 0.9 } else { 0.02 };
            saw_saved.push((has_saved, state));
            async move { Ok(p) }
        })
        .await
        .unwrap();
        assert_eq!(found, vec!["Every file goes in kiwi."]);
        assert!(saw_saved.iter().all(|(has_saved, s)| *has_saved && s.contains("1. Use blue ink for dates.")));
    }

    #[tokio::test]
    async fn long_context_and_batched_saved_stay_within_longest() {
        let filler = "word ".repeat(140) + "end.";
        let long_msg = format!("Every file goes in kiwi. {filler} {filler} {filler} {filler} {filler} {filler}");
        assert!(long_msg.len() > broad::LONGEST);
        let note1 = format!("Note one: {}", "alpha ".repeat(340));
        let note2 = format!("Note two: {}", "beta ".repeat(340));
        let turn = Turn { messages: vec![("prior".into(), long_msg)], saved: vec![note1, note2] };
        let mut calls = 0usize;
        let found = find_missing(&turn, |state, has_saved| {
            assert!(has_saved);
            assert!(state.len() <= broad::LONGEST, "state exceeded LONGEST: {}", state.len());
            calls += 1;
            // Batch 2 marks the rule as already saved (low p); min across batches must suppress the false alarm.
            let p = if state.contains("Note two:") { 0.01 } else { 0.95 };
            async move { Ok(p) }
        })
        .await
        .unwrap();
        assert!(calls >= 2);
        assert!(found.is_empty());
    }

    #[tokio::test]
    async fn model_error_propagates_and_bad_json_is_refused() {
        assert!(parse("not json").is_err());
        assert!(parse("{}").is_err());
        assert!(parse(r#"{"messages":[{"owner":1}]}"#).is_err());
        assert!(parse(r#"{"messages":[],"saved":[1]}"#).is_err());
        let turn = parse(r#"{"messages":[{"owner":"Every file goes in kiwi."}],"saved":["  "]}"#).unwrap();
        assert!(turn.saved.is_empty());
        let err = find_missing(&turn, |_, _| async { Err("llama-server ended".to_string()) }).await.unwrap_err();
        assert_eq!(err, Wrong::Broke("llama-server ended".to_string()));
    }

    #[tokio::test]
    async fn oversized_sentence_or_saved_note_returns_error_without_asking() {
        let mut calls = 0usize;
        let turn = Turn { messages: vec![("prior".into(), "Every file goes in kiwi.".into())], saved: vec!["x".repeat(broad::LONGEST)] };
        let err = find_missing(&turn, |_, _| {
            calls += 1;
            async { Ok(0.0) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 0);
        let Wrong::Refused(msg) = err else { panic!("expected Wrong::Refused, got {err:?}") };
        assert!(msg.contains("saved note") && msg.contains("does not fit"), "unexpected error: {msg}");

        let huge = "x".repeat(broad::LONGEST + 1);
        let unit = Unit { msg_idx: 0, pos_in_msg: 0, before: "", full_msg: huge.clone(), text: huge.clone() };
        let err = score_unit(&unit, &[huge], &[], &mut |_, _| {
            calls += 1;
            async { Ok(0.0) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 0);
        let Wrong::Refused(msg) = err else { panic!("expected Wrong::Refused, got {err:?}") };
        assert!(msg.contains("sentence") && msg.contains("does not fit"), "unexpected error: {msg}");
    }
}
