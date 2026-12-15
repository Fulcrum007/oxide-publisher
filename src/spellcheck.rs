//! Offline spellchecking for Oxide Studio Publisher (v1.6).
//!
//! The backend is the Windows Spell Checking API (`ISpellChecker`, offline; no network or
//! bundled dictionary) through `win-spellcheck-rs`. On non-Windows systems, or when no English
//! spellchecking service is installed, [`available`] returns `false` and [`check_text`] /
//! [`check_document`] return an empty list instead of failing.
//!
//! # What is checked
//!
//! Tokenization, filtering and byte-offset mapping are implemented here; the backend is only
//! asked whether one word at a time is correct and for its suggestions. Backend offsets are
//! **never** used: `ISpellChecker` reports UTF-16 indices, while [`SpellIssue::start`] /
//! [`SpellIssue::end`] are UTF-8 byte offsets into the original field text, so
//! `&text[issue.start..issue.end] == issue.word`.
//!
//! A candidate is an alphanumeric run that may contain internal apostrophes (`'`, `’`),
//! e.g. `don't` or `rock'n'roll`. Hyphens, underscores, dots and other punctuation split runs.
//! Candidates are skipped when they:
//! * overlap a `{#...}` page/serial/CSV token;
//! * are inside a URL, e-mail address or path (whitespace-delimited run);
//! * contain a digit (`2025`, `15th`, `3D`, `abc123`), which also keeps numeric dates/times out;
//! * are shorter than three characters (`I`, `is`, `OK`);
//! * match an ignored word case-insensitively.
//!
//! Non-ASCII words are tokenized and mapped like any other word, but the English backend is not
//! asked to check them. `win-spellcheck-rs` 1.0.1 slices the checked string with the backend's
//! UTF-16 indices, which can be an invalid UTF-8 boundary for a non-ASCII word; skipping them
//! also avoids flagging non-English text with an English dictionary. ASCII words (including
//! ASCII contractions such as `don't`) are safe to submit.
//!
//! # Suggestions and context
//!
//! For each misspelled unique word, the first backend error is used: its suggestion list, its
//! single replacement, a deletion (no suggestions) or an unknown action (no suggestions).
//! Suggestions are trimmed, emptied entries dropped, deduplicated (preserving order) and capped
//! at eight. Each issue carries a one-line context window of 24 characters before and 32 after
//! the word, flattening whitespace/control characters and adding `…` where truncated (the same
//! convention as the Find & Replace preview).
//!
//! # Document order and lifetime
//!
//! [`check_document`] scans every page in order, then the master page once (`page_index = 0`,
//! `is_master = true`) — matching Find & Replace. Within a page, elements are visited in
//! element-ID order; text frames yield [`SpellTarget::TextFrame`] and table cells are visited
//! row-major as [`SpellTarget::TableCell`]. Threaded frames are handled by scanning each
//! element's stored text: only the story head stores text, so continuation frames contribute
//! nothing.
//!
//! The checker is created inside the scan function, used synchronously on the calling thread,
//! and dropped before returning. It is deliberately not stored in a global (COM interfaces are
//! apartment-bound). `win-spellcheck-rs` initializes COM only once per process (on whichever
//! thread first creates a checker), so this module additionally initializes COM on the calling
//! thread for the lifetime of each checker and balances only its own initialization. That keeps
//! UI-thread calls, worker-thread calls and tests independent of which thread ran first. Do not
//! hold a checker across threads; prefer the UI thread (as the app does). [`available`] caches
//! the one-time availability probe as a `bool`; no checker/COM interface is cached.
//!
//! # Tests
//!
//! Pure tokenization, protection, offset, context, suggestion and document-order tests run on
//! every platform through a mock word-check predicate. A Windows-only smoke test checks the
//! real service if available and skips gracefully when it is not.

use crate::model::{DocumentPage, ElementId, ElementPayload, PublisherDocument};
use std::collections::{BTreeSet, HashMap};

/// Where a spelling issue was found inside a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpellTarget {
    /// The text of an `ElementPayload::TextFrame`.
    TextFrame,
    /// A zero-based table cell (`row`, `col` into the table's actual cells grid).
    TableCell { row: usize, col: usize },
}

/// One misspelled word occurrence.
///
/// `start`/`end` are UTF-8 byte offsets into the field string (the text frame's text or the
/// table cell's text string), so `&text[start..end] == word`. Master-page issues use
/// `page_index = 0` and `is_master = true`.
#[derive(Clone, Debug, PartialEq)]
pub struct SpellIssue {
    /// Zero-based page index. Master-page issues use 0 with `is_master = true`.
    pub page_index: usize,
    /// `true` when the issue is on `PublisherDocument::master_page`.
    pub is_master: bool,
    /// Element ID (the `BTreeMap` key in the page/master element map).
    pub element_id: ElementId,
    /// Text frame or table cell containing the word.
    pub target: SpellTarget,
    /// Byte offset of the first byte of the word in the original field text.
    pub start: usize,
    /// Byte offset one past the last byte of the word in the original field text.
    pub end: usize,
    /// The misspelled word exactly as stored in the text.
    pub word: String,
    /// One-line context around the word (24 chars before / 32 after, ellipses if truncated).
    pub context: String,
    /// Normalized replacement suggestions: trimmed, non-empty, deduplicated, at most 8.
    pub suggestions: Vec<String>,
}

/// Maximum number of suggestions retained for one issue.
const MAX_SUGGESTIONS: usize = 8;
/// Context characters kept before/after the word (matching Find & Replace preview).
const CONTEXT_BEFORE_CHARS: usize = 24;
const CONTEXT_AFTER_CHARS: usize = 32;

/// Result of asking the backend about one unique word.
///
/// On non-Windows builds only `Unavailable` is constructed outside tests; the other variants are
/// still matched by the shared pipeline and are allowed to be dead there.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
enum WordCheck {
    /// No spelling error (or intentionally skipped).
    Correct,
    /// Flagged; contains suggestions as reported by the backend before normalization.
    Misspelled(Vec<String>),
    /// The backend call itself failed; treat the word as correct rather than reporting noise.
    Unavailable,
}

/// Returns whether the Windows Spell Checking service can create an English checker.
///
/// The probe runs once per process and is cached as a `bool` (no COM interface is cached); the
/// app calls this while rendering the spellcheck dialog, and creating a checker every frame would
/// be wasteful. Restart the app after installing an English language/spellchecking component.
/// Never panics when creation fails: unsupported locales/COM failures return `false`. On
/// non-Windows platforms this is always `false`.
#[cfg(target_os = "windows")]
pub fn available() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| create_checker().is_some())
}

/// Returns whether the Windows Spell Checking service can create an English checker.
#[cfg(not(target_os = "windows"))]
pub fn available() -> bool {
    false
}

/// Checks free text (no document context) with the offline Windows backend.
///
/// The returned issues use `page_index = 0`, `is_master = false`, `element_id = 0` and
/// [`SpellTarget::TextFrame`]. Returns no issues on non-Windows platforms or when the service is
/// unavailable. See the module docs for tokenization/protection rules.
#[cfg(target_os = "windows")]
pub fn check_text(text: &str, ignored: &BTreeSet<String>) -> Vec<SpellIssue> {
    let Some(checker) = create_checker() else {
        return Vec::new();
    };
    check_text_with(text, ignored, |word| backend_word_check(&checker, word))
}

/// Checks free text (no document context) with the offline Windows backend.
///
/// Non-Windows fallback: runs the same tokenizer/filter pipeline with an unavailable backend, so
/// no issues are reported and no platform-specific service is required.
#[cfg(not(target_os = "windows"))]
pub fn check_text(text: &str, ignored: &BTreeSet<String>) -> Vec<SpellIssue> {
    check_text_with(text, ignored, |_| WordCheck::Unavailable)
}

/// Checks every text frame and table cell in all pages and on the master page.
///
/// Issues are ordered by page (0-based page order, then the master page once with
/// `page_index = 0`, `is_master = true`), then element ID, then table cell row/column, then byte
/// offset. Returns no issues on non-Windows platforms or when the service is unavailable.
#[cfg(target_os = "windows")]
pub fn check_document(doc: &PublisherDocument, ignored: &BTreeSet<String>) -> Vec<SpellIssue> {
    let Some(checker) = create_checker() else {
        return Vec::new();
    };
    check_document_with(doc, ignored, |word| backend_word_check(&checker, word))
}

/// Checks every text frame and table cell in all pages and on the master page.
///
/// Non-Windows fallback: scans the same fields with an unavailable backend, so no issues are
/// reported and no platform-specific service is required.
#[cfg(not(target_os = "windows"))]
pub fn check_document(doc: &PublisherDocument, ignored: &BTreeSet<String>) -> Vec<SpellIssue> {
    check_document_with(doc, ignored, |_| WordCheck::Unavailable)
}

// ============================================================================
// Windows backend adapter
// ============================================================================

#[cfg(target_os = "windows")]
use win_spellcheck_rs::{Correction, Spellchecker, SpellingError};

#[cfg(target_os = "windows")]
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut std::ffi::c_void, co_init: u32) -> i32;
    fn CoUninitialize();
}

/// COM apartment initialization takes effect per thread. `win-spellcheck-rs` initializes COM only
/// once per process (on whichever thread creates the first checker), so another thread — a UI
/// thread after a worker, a second test thread, etc. — may not have COM initialized when it calls
/// `CreateSpellChecker`. This guard initializes COM for the calling thread for exactly as long as
/// the checker is alive, then balances only the initialization it performed itself.
#[cfg(target_os = "windows")]
struct ComGuard {
    uninit: bool,
}

#[cfg(target_os = "windows")]
impl ComGuard {
    fn ensure() -> Self {
        // S_OK (0) / S_FALSE (1): COM is (now) initialized for this thread and needs one matching
        // CoUninitialize. RPC_E_CHANGED_MODE (0x80010106) or any error: already initialized in
        // another apartment or unavailable; never uninitialize someone else's initialization.
        let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
        Self {
            uninit: hr == 0 || hr == 1,
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninit {
            unsafe { CoUninitialize() };
        }
    }
}

/// A checker plus the per-thread COM lifetime guard. Drop order is `inner` then `_com`, so the
/// COM interfaces are released before COM is uninitialized.
#[cfg(target_os = "windows")]
struct Checker {
    inner: Spellchecker,
    _com: ComGuard,
}

/// Creates an English checker, preferring en-US and falling back to en-GB when en-US is not
/// installed. Ensures COM is initialized on the calling thread; failure is `None`, never a panic.
#[cfg(target_os = "windows")]
fn create_checker() -> Option<Checker> {
    let com = ComGuard::ensure();
    let inner = Spellchecker::new_en().or_else(|| Spellchecker::new("en-GB"))?;
    Some(Checker { inner, _com: com })
}

/// The wrapper derives the substring passed to `Suggest` by slicing the checked text with the
/// backend's UTF-16 `start`/`length`. That is only safe when the word is ASCII, so non-ASCII
/// words are not submitted. All issue offsets still come from our own tokenizer.
#[cfg(target_os = "windows")]
fn backend_can_check_word(word: &str) -> bool {
    word.is_ascii()
}

/// Maps the backend's first spelling error to a verdict. Only the first error is used:
/// suggestions, a single replacement, deletion (no suggestions) or unknown/other (no suggestions).
/// An empty error list means the word is correct.
#[cfg(target_os = "windows")]
fn verdict_from_errors(errors: &[SpellingError]) -> WordCheck {
    let Some(first) = errors.first() else {
        return WordCheck::Correct;
    };
    let suggestions = match &first.correction {
        Correction::Suggestions(items) => items.clone(),
        Correction::Replacement(replacement) => vec![replacement.clone()],
        Correction::Delete | Correction::None => Vec::new(),
    };
    WordCheck::Misspelled(suggestions)
}

/// Asks the checker about one word. A backend failure is reported as [`WordCheck::Unavailable`]
/// (treated as correct) rather than surfacing an error per occurrence.
#[cfg(target_os = "windows")]
fn backend_word_check(checker: &Checker, word: &str) -> WordCheck {
    if !backend_can_check_word(word) {
        return WordCheck::Correct;
    }
    match checker.inner.check(word) {
        Some(errors) => verdict_from_errors(&errors),
        None => WordCheck::Unavailable,
    }
}

// ============================================================================
// Pure tokenization, protection, filtering and context (all platforms)
// ============================================================================

fn is_word_apostrophe(ch: char) -> bool {
    matches!(ch, '\'' | '\u{2019}' | '\u{02BC}')
}

/// Byte spans of word candidates: alphanumeric runs with internal apostrophes. Hyphens,
/// underscores, dots and other punctuation split runs; a trailing or leading apostrophe is not
/// part of a candidate.
fn word_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        if !ch.is_alphanumeric() {
            continue;
        }
        let mut end = start + ch.len_utf8();
        while let Some(&(next_index, next_ch)) = chars.peek() {
            if next_ch.is_alphanumeric() {
                chars.next();
                end = next_index + next_ch.len_utf8();
            } else if is_word_apostrophe(next_ch) {
                let mut lookahead = chars.clone();
                lookahead.next(); // the apostrophe itself
                match lookahead.peek() {
                    Some(&(_, after)) if after.is_alphanumeric() => {
                        chars.next(); // apostrophe; the following character is consumed next loop
                    }
                    _ => break,
                }
            } else {
                break;
            }
        }
        spans.push((start, end));
    }
    spans
}

/// Byte spans of `{#...}` tokens. A token opens with `{#` and ends at the next `}`; an
/// unterminated `{#` is not a token (same rule as Find & Replace).
fn token_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut search = 0usize;
    while let Some(found) = text[search..].find("{#") {
        let open = search + found;
        let Some(close_offset) = text[open + 2..].find('}') else {
            break;
        };
        let close = open + 2 + close_offset;
        spans.push((open, close + 1));
        search = close + 1;
    }
    spans
}

/// Strips decorative wrapping punctuation for URL/e-mail/path detection. Path separators, dots
/// and colons are intentionally preserved (`./x`, `C:\x`, `example.com.`).
fn trim_wrapping_punctuation(run: &str) -> &str {
    run.trim_matches(|ch: char| {
        matches!(
            ch,
            '(' | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
                | '"'
                | '\''
                | '“'
                | '”'
                | '‘'
                | '’'
                | ','
                | ';'
                | '!'
                | '?'
                | '…'
        )
    })
}

/// Conservative bare-domain check (`example.com`, `oxide.studio`, `file.txt`). Requires at least
/// one preceding label with a letter and an alphabetic TLD of length >= 2, so abbreviations like
/// `e.g` and version/date numbers like `1.2.3` are not treated as URLs.
fn looks_like_bare_domain(run: &str) -> bool {
    let run = run.strip_suffix('.').unwrap_or(run);
    if run.contains('@') || run.contains(' ') {
        return false;
    }
    let mut parts = run.split('.');
    let Some(last) = parts.next_back() else {
        return false;
    };
    if last.len() < 2 || !last.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    let mut preceding = 0usize;
    for label in parts {
        if label.is_empty()
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || !label.bytes().any(|b| b.is_ascii_alphabetic())
        {
            return false;
        }
        preceding += 1;
    }
    preceding > 0
}

/// Heuristic for one whitespace-delimited run: URL (scheme/`www.`/`mailto:`), e-mail, Windows or
/// POSIX path (`\`, `/`, drive prefix), or a bare domain.
fn looks_like_protected_run(run: &str) -> bool {
    let trimmed = trim_wrapping_punctuation(run);
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("://")
        || lower.starts_with("www.")
        || lower.starts_with("mailto:")
        || lower.starts_with("http:")
        || lower.starts_with("https:")
        || lower.starts_with("ftp:")
        || lower.starts_with("file:")
    {
        return true;
    }
    if let Some((local, domain)) = trimmed.split_once('@') {
        if !local.is_empty() && !domain.is_empty() && !domain.contains('@') {
            return true;
        }
    }
    if trimmed.contains('\\') || trimmed.contains('/') {
        return true;
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return true;
    }
    looks_like_bare_domain(trimmed)
}

fn merge_spans(mut spans: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
    for (start, end) in spans {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    merged
}

/// All protected byte spans in `text`: `{#...}` tokens plus URL/e-mail/path runs, merged and
/// sorted. Any candidate overlapping a span is skipped.
fn protected_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = token_spans(text);
    let mut run_start: Option<usize> = None;
    let mut run_end = 0usize;
    for (index, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if let Some(start) = run_start.take() {
                if looks_like_protected_run(&text[start..run_end]) {
                    spans.push((start, run_end));
                }
            }
        } else {
            if run_start.is_none() {
                run_start = Some(index);
            }
            run_end = index + ch.len_utf8();
        }
    }
    if let Some(start) = run_start {
        if looks_like_protected_run(&text[start..run_end]) {
            spans.push((start, run_end));
        }
    }
    merge_spans(spans)
}

fn overlaps_protected(protected: &[(usize, usize)], start: usize, end: usize) -> bool {
    protected
        .iter()
        .any(|&(span_start, span_end)| start < span_end && end > span_start)
}

fn normalize_ignored(ignored: &BTreeSet<String>) -> BTreeSet<String> {
    ignored
        .iter()
        .map(|word| word.trim().to_lowercase())
        .filter(|word| !word.is_empty())
        .collect()
}

/// Trims, drops empty entries, deduplicates exact strings (preserving order) and caps at 8.
fn normalize_suggestions(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for item in raw {
        let suggestion = item.trim();
        if suggestion.is_empty() || !seen.insert(suggestion.to_string()) {
            continue;
        }
        out.push(suggestion.to_string());
        if out.len() >= MAX_SUGGESTIONS {
            break;
        }
    }
    out
}

fn clamp_char_boundary(text: &str, mut index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// One-line context window around `start..end`: up to 24 chars before and 32 after, whitespace
/// and control characters flattened to single spaces, with `…` where either side is truncated
/// (same style as Find & Replace previews).
fn context_around(text: &str, start: usize, end: usize) -> String {
    let start = clamp_char_boundary(text, start);
    let end = clamp_char_boundary(text, end.max(start));
    let mut before: Vec<char> = text[..start]
        .chars()
        .rev()
        .take(CONTEXT_BEFORE_CHARS + 1)
        .collect();
    let truncated_before = before.len() > CONTEXT_BEFORE_CHARS;
    if truncated_before {
        before.truncate(CONTEXT_BEFORE_CHARS);
    }
    before.reverse();
    let mut after: Vec<char> = text[end..].chars().take(CONTEXT_AFTER_CHARS + 1).collect();
    let truncated_after = after.len() > CONTEXT_AFTER_CHARS;
    if truncated_after {
        after.truncate(CONTEXT_AFTER_CHARS);
    }

    let mut raw = String::new();
    raw.extend(before);
    raw.push_str(&text[start..end]);
    raw.extend(after);

    let mut flat = String::with_capacity(raw.len());
    let mut pending_space = false;
    for ch in raw.chars() {
        if ch.is_whitespace() || ch.is_control() {
            pending_space = !flat.is_empty();
        } else {
            if pending_space {
                flat.push(' ');
                pending_space = false;
            }
            flat.push(ch);
        }
    }

    let mut preview = String::with_capacity(flat.len() + 2);
    if truncated_before {
        preview.push('…');
    }
    preview.push_str(&flat);
    if truncated_after {
        preview.push('…');
    }
    preview
}

fn make_issue(
    text: &str,
    start: usize,
    end: usize,
    word: &str,
    suggestions: &[String],
) -> SpellIssue {
    SpellIssue {
        page_index: 0,
        is_master: false,
        element_id: 0,
        target: SpellTarget::TextFrame,
        start,
        end,
        word: word.to_string(),
        context: context_around(text, start, end),
        suggestions: normalize_suggestions(suggestions),
    }
}

/// Core text scan parameterized by a word-check predicate, so tests can supply a mock backend.
/// The cache keeps one backend call per unique exact word; repeated occurrences reuse the verdict.
fn check_text_cached<F>(
    text: &str,
    ignored: &BTreeSet<String>,
    cache: &mut HashMap<String, WordCheck>,
    lookup: &mut F,
) -> Vec<SpellIssue>
where
    F: FnMut(&str) -> WordCheck,
{
    let mut issues = Vec::new();
    if text.is_empty() {
        return issues;
    }
    let protected = protected_spans(text);
    for (start, end) in word_spans(text) {
        let word = &text[start..end];
        if overlaps_protected(&protected, start, end)
            || word.chars().any(char::is_numeric)
            || word.chars().count() <= 2
        {
            continue;
        }
        if ignored.contains(&word.to_lowercase()) {
            continue;
        }
        let verdict = cache
            .entry(word.to_string())
            .or_insert_with(|| lookup(word))
            .clone();
        if let WordCheck::Misspelled(raw_suggestions) = verdict {
            issues.push(make_issue(text, start, end, word, &raw_suggestions));
        }
    }
    issues
}

/// Testable text scan: `lookup` replaces the Windows backend.
fn check_text_with<F>(text: &str, ignored: &BTreeSet<String>, mut lookup: F) -> Vec<SpellIssue>
where
    F: FnMut(&str) -> WordCheck,
{
    let ignored = normalize_ignored(ignored);
    let mut cache = HashMap::new();
    check_text_cached(text, &ignored, &mut cache, &mut lookup)
}

/// Scanning state shared by all fields of one document so the unique-word cache and the ignored
/// set are reused across text frames and table cells.
struct DocScan<'a, F>
where
    F: FnMut(&str) -> WordCheck,
{
    ignored: &'a BTreeSet<String>,
    cache: HashMap<String, WordCheck>,
    lookup: F,
}

impl<'a, F> DocScan<'a, F>
where
    F: FnMut(&str) -> WordCheck,
{
    fn new(ignored: &'a BTreeSet<String>, lookup: F) -> Self {
        Self {
            ignored,
            cache: HashMap::new(),
            lookup,
        }
    }

    fn check_field(
        &mut self,
        text: &str,
        page_index: usize,
        is_master: bool,
        element_id: ElementId,
        target: &SpellTarget,
        out: &mut Vec<SpellIssue>,
    ) {
        let found = check_text_cached(text, self.ignored, &mut self.cache, &mut self.lookup);
        for mut issue in found {
            issue.page_index = page_index;
            issue.is_master = is_master;
            issue.element_id = element_id;
            issue.target = target.clone();
            out.push(issue);
        }
    }
}

fn scan_page<F>(
    page: &DocumentPage,
    page_index: usize,
    is_master: bool,
    scan: &mut DocScan<'_, F>,
    out: &mut Vec<SpellIssue>,
) where
    F: FnMut(&str) -> WordCheck,
{
    for (&element_id, element) in &page.elements {
        match &element.payload {
            ElementPayload::TextFrame { text, .. } => scan.check_field(
                text,
                page_index,
                is_master,
                element_id,
                &SpellTarget::TextFrame,
                out,
            ),
            ElementPayload::Table { cells, .. } => {
                for (row, row_cells) in cells.iter().enumerate() {
                    for (col, cell) in row_cells.iter().enumerate() {
                        scan.check_field(
                            cell,
                            page_index,
                            is_master,
                            element_id,
                            &SpellTarget::TableCell { row, col },
                            out,
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

fn target_sort_key(target: &SpellTarget) -> (u8, usize, usize) {
    match target {
        SpellTarget::TextFrame => (0, 0, 0),
        SpellTarget::TableCell { row, col } => (1, *row, *col),
    }
}

/// Stable document order: pages in order, then the master page once; element-ID order; table
/// cells row-major; then byte offset.
fn sort_issues(issues: &mut [SpellIssue]) {
    issues.sort_by_key(|issue| {
        (
            issue.is_master,
            issue.page_index,
            issue.element_id,
            target_sort_key(&issue.target),
            issue.start,
            issue.end,
        )
    });
}

/// Testable document scan: `lookup` replaces the Windows backend.
fn check_document_with<F>(
    doc: &PublisherDocument,
    ignored: &BTreeSet<String>,
    lookup: F,
) -> Vec<SpellIssue>
where
    F: FnMut(&str) -> WordCheck,
{
    let ignored = normalize_ignored(ignored);
    let mut scan = DocScan::new(&ignored, lookup);
    let mut issues = Vec::new();
    for (page_index, page) in doc.pages.iter().enumerate() {
        scan_page(page, page_index, false, &mut scan, &mut issues);
    }
    scan_page(&doc.master_page, 0, true, &mut scan, &mut issues);
    sort_issues(&mut issues);
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_ignored() -> BTreeSet<String> {
        BTreeSet::new()
    }

    fn ignored(words: &[&str]) -> BTreeSet<String> {
        words.iter().map(|word| (*word).to_string()).collect()
    }

    fn flagged<'a>(words: &'a [&'a str]) -> impl FnMut(&str) -> WordCheck + 'a {
        move |word| {
            if words.contains(&word) {
                WordCheck::Misspelled(vec!["suggestion".to_string()])
            } else {
                WordCheck::Correct
            }
        }
    }

    fn fixture_doc() -> PublisherDocument {
        // serde(default) keeps this resilient to new text/table/flow fields added by the model.
        serde_json::from_value(serde_json::json!({
            "pages": [
                {
                    "elements": {
                        "5": {"id": 5, "payload": {"Table": {
                            "rows": 2, "cols": 2,
                            "cells": [["teh", "clean"], ["fine", "recieve"]]
                        }}},
                        "10": {"id": 10, "payload": {"TextFrame": {"text": "teh page"}}}
                    }
                },
                {
                    "elements": {
                        "2": {"id": 2, "payload": {"TextFrame": {"text": "teh again"}}}
                    }
                }
            ],
            "master_page": {
                "elements": {
                    "40": {"id": 40, "payload": {"Table": {
                        "rows": 1, "cols": 1, "cells": [["teh"]]
                    }}},
                    "50": {"id": 50, "payload": {"TextFrame": {"text": "teh master"}}}
                }
            }
        }))
        .expect("spellcheck fixture document")
    }

    #[test]
    fn tokenizer_keeps_internal_apostrophes_and_splits_hyphens() {
        let seen = std::cell::RefCell::new(Vec::new());
        let text = "don't well-known rock'n'roll l’avion dogs' teh alpha_beta";
        let issues = check_text_with(text, &no_ignored(), |word| {
            seen.borrow_mut().push(word.to_string());
            WordCheck::Correct
        });
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert_eq!(
            seen.into_inner(),
            vec![
                "don't",
                "well",
                "known",
                "rock'n'roll",
                "l’avion",
                "dogs",
                "teh",
                "alpha",
                "beta"
            ]
        );
    }

    #[test]
    fn protected_tokens_urls_emails_paths_and_domains_are_skipped() {
        let text = r"Start {#page} {#csv:teh column} teh (https://example.com/teh), mail <teh@example.com> path C:\users\teh\file.txt rel ./teh/file.txt site (www.teh.example) domain teh.example.com end teh.";
        let bad = [
            "teh", "page", "csv", "column", "https", "example", "com", "users", "file", "txt",
            "www",
        ];
        let issues = check_text_with(text, &no_ignored(), flagged(&bad));
        assert_eq!(issues.len(), 2, "issues: {issues:?}");
        assert_eq!(issues[0].word, "teh");
        let first_unprotected = text.find("} teh").expect("first unprotected teh") + 2;
        assert_eq!(issues[0].start, first_unprotected);
        assert_eq!(issues[0].end, issues[0].start + 3);
        assert_eq!(&text[issues[0].start..issues[0].end], "teh");
        let last_teh = text.rfind("teh.").expect("trailing teh.");
        assert_eq!(issues[1].word, "teh");
        assert_eq!(issues[1].start, last_teh);
        assert_eq!(issues[1].end, last_teh + 3);
        // Protected spans cover the token words, URL path, e-mail, paths, and bare domains.
        let protected = protected_spans(text);
        for fragment in [
            "{#page}",
            "{#csv:teh column}",
            "(https://example.com/teh),",
            "<teh@example.com>",
            r"C:\users\teh\file.txt",
            "./teh/file.txt",
            "(www.teh.example)",
            "teh.example.com",
        ] {
            let offset = text.find(fragment).expect("fragment present");
            assert!(
                overlaps_protected(&protected, offset, offset + fragment.len()),
                "fragment should be protected: {fragment}"
            );
        }
    }

    #[test]
    fn numeric_dates_times_and_digit_words_are_skipped() {
        let text = "2025-01-15 01/15/2025 15th 3D COVID19 v2 12:30 1.2.3 abc123 abc123def";
        let mut calls = 0usize;
        let issues = check_text_with(text, &no_ignored(), |_word| {
            calls += 1;
            WordCheck::Misspelled(vec!["x".to_string()])
        });
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert_eq!(
            calls, 0,
            "no protected/digit/short candidate should reach the backend"
        );
    }

    #[test]
    fn short_words_and_ignored_words_are_case_insensitive() {
        let text = "I a an is OK Teh teh TEH other The";
        let issues = check_text_with(text, &ignored(&["  TEH ", "the"]), |word| {
            if word == "other" {
                WordCheck::Misspelled(vec!["other".to_string()])
            } else {
                WordCheck::Misspelled(vec!["wrong".to_string()])
            }
        });
        assert_eq!(issues.len(), 1, "issues: {issues:?}");
        assert_eq!(issues[0].word, "other");
        assert_eq!(issues[0].start, text.find("other").unwrap());
        assert_eq!(issues[0].end, issues[0].start + "other".len());
    }

    #[test]
    fn suggestions_are_trimmed_deduped_and_capped() {
        let raw: Vec<String> = vec![
            " the ", "the", "", "  ", "then", "there", "they", "them", "these", "theirs", "thé",
            "extra",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let normalized = normalize_suggestions(&raw);
        assert_eq!(
            normalized,
            vec!["the", "then", "there", "they", "them", "these", "theirs", "thé"]
        );
        assert_eq!(normalized.len(), MAX_SUGGESTIONS);

        let issues = check_text_with("teh", &no_ignored(), |_word| {
            WordCheck::Misspelled(raw.clone())
        });
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].suggestions, normalized);

        // A flagged word with no suggestions (Deletion / unknown action) is still an issue.
        let issues = check_text_with("teh", &no_ignored(), |_word| {
            WordCheck::Misspelled(Vec::new())
        });
        assert_eq!(issues.len(), 1);
        assert!(issues[0].suggestions.is_empty());
    }

    #[test]
    fn unavailable_backend_is_treated_as_correct() {
        let issues = check_text_with("teh recieve", &no_ignored(), |_word| WordCheck::Unavailable);
        assert!(issues.is_empty(), "issues: {issues:?}");
    }

    #[test]
    fn multiple_occurrences_share_one_backend_call_per_unique_word() {
        let text = "teh and teh and Teh.";
        let calls = std::cell::RefCell::new(Vec::new());
        let issues = check_text_with(text, &no_ignored(), |word| {
            calls.borrow_mut().push(word.to_string());
            match word {
                "teh" => WordCheck::Misspelled(vec!["the".to_string()]),
                "Teh" => WordCheck::Misspelled(vec!["The".to_string()]),
                _ => WordCheck::Correct,
            }
        });
        assert_eq!(issues.len(), 3, "issues: {issues:?}");
        assert_eq!(issues[0].word, "teh");
        assert_eq!(issues[1].word, "teh");
        assert_eq!(issues[2].word, "Teh");
        assert_eq!(issues[0].start, 0);
        assert_eq!(
            issues[1].start,
            text.find("teh and").unwrap() + "teh and ".len()
        );
        assert_eq!(issues[2].start, text.find("Teh").unwrap());
        assert_eq!(issues[0].suggestions, vec!["the"]);
        assert_eq!(issues[2].suggestions, vec!["The"]);
        let calls = calls.into_inner();
        assert_eq!(calls.iter().filter(|word| *word == "teh").count(), 1);
        assert_eq!(calls.iter().filter(|word| *word == "Teh").count(), 1);
        assert_eq!(calls.iter().filter(|word| *word == "and").count(), 1);
    }

    #[test]
    fn unicode_byte_offsets_and_short_context() {
        let text = "αβγ Café naïve teh ω";
        let expected_start = "αβγ Café naïve ".len();
        let issues = check_text_with(text, &no_ignored(), flagged(&["teh"]));
        assert_eq!(issues.len(), 1);
        let issue = &issues[0];
        assert_eq!(issue.start, expected_start);
        assert_eq!(issue.end, expected_start + 3);
        assert_eq!(&text[issue.start..issue.end], "teh");
        assert_eq!(issue.start, text.find("teh").unwrap());
        // Short field: whole (flattened) text, no ellipses.
        assert_eq!(issue.context, text);
        assert!(issue.start > text[..issue.start].chars().count());
    }

    #[test]
    fn context_has_ellipses_and_flattens_whitespace() {
        // Middle word: truncated on both sides, keeping 24 chars before and 32 after.
        let before = "a".repeat(80);
        let after = "b".repeat(80);
        let text = format!("{before} teh {after}");
        let issues = check_text_with(&text, &no_ignored(), flagged(&["teh"]));
        let context = &issues[0].context;
        assert!(context.starts_with('…'), "context: {context}");
        assert!(context.ends_with('…'), "context: {context}");
        assert!(context.contains("teh"), "context: {context}");
        // The separating spaces count toward the 24/32-character context windows.
        assert_eq!(
            context.chars().filter(|ch| *ch == 'a').count(),
            CONTEXT_BEFORE_CHARS - 1
        );
        assert_eq!(
            context.chars().filter(|ch| *ch == 'b').count(),
            CONTEXT_AFTER_CHARS - 1
        );
        // Start word: only trailing ellipsis; end word: only leading ellipsis.
        let at_start = format!("teh {after}");
        let start_context =
            &check_text_with(&at_start, &no_ignored(), flagged(&["teh"]))[0].context;
        assert!(start_context.starts_with("teh"), "context: {start_context}");
        assert!(!start_context.starts_with('…'));
        assert!(start_context.ends_with('…'));
        let at_end = format!("{before} teh");
        let end_context = &check_text_with(&at_end, &no_ignored(), flagged(&["teh"]))[0].context;
        assert!(end_context.ends_with("teh"), "context: {end_context}");
        assert!(end_context.starts_with('…'));
        assert!(!end_context.ends_with('…'));
        // Newlines/tabs/control characters become single spaces; no line breaks remain.
        let multiline = "line one\n\tteh\r\nline two";
        let context = &check_text_with(multiline, &no_ignored(), flagged(&["teh"]))[0].context;
        assert_eq!(context, "line one teh line two");
        assert!(!context.contains('\n') && !context.contains('\t') && !context.contains('\r'));
        assert_eq!(
            context_around("Hello world", 6, 11),
            "Hello world",
            "short context keeps the full field"
        );
    }

    #[test]
    fn document_scan_preserves_targets_order_and_master_page() {
        let doc = fixture_doc();
        let calls = std::cell::RefCell::new(Vec::new());
        let issues = check_document_with(&doc, &no_ignored(), |word| {
            calls.borrow_mut().push(word.to_string());
            if word == "teh" || word == "recieve" {
                WordCheck::Misspelled(vec![
                    if word == "teh" { "the" } else { "receive" }.to_string()
                ])
            } else {
                WordCheck::Correct
            }
        });
        let summary: Vec<(usize, bool, ElementId, SpellTarget, usize, &str)> = issues
            .iter()
            .map(|issue| {
                (
                    issue.page_index,
                    issue.is_master,
                    issue.element_id,
                    issue.target.clone(),
                    issue.start,
                    issue.word.as_str(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (
                    0,
                    false,
                    5,
                    SpellTarget::TableCell { row: 0, col: 0 },
                    0,
                    "teh"
                ),
                (
                    0,
                    false,
                    5,
                    SpellTarget::TableCell { row: 1, col: 1 },
                    0,
                    "recieve"
                ),
                (0, false, 10, SpellTarget::TextFrame, 0, "teh"),
                (1, false, 2, SpellTarget::TextFrame, 0, "teh"),
                (
                    0,
                    true,
                    40,
                    SpellTarget::TableCell { row: 0, col: 0 },
                    0,
                    "teh"
                ),
                (0, true, 50, SpellTarget::TextFrame, 0, "teh"),
            ]
        );
        assert_eq!(issues[0].suggestions, vec!["the"]);
        assert_eq!(issues[1].suggestions, vec!["receive"]);
        assert!(issues[2].context.contains("page"));
        assert!(issues[5].context.contains("master"));
        // "teh" occurs in six fields but reaches the backend exactly once (shared cache).
        let calls = calls.into_inner();
        assert_eq!(calls.iter().filter(|word| *word == "teh").count(), 1);
        assert_eq!(calls.iter().filter(|word| *word == "recieve").count(), 1);
    }

    #[test]
    fn empty_text_and_empty_document_return_no_issues() {
        let mut calls = 0usize;
        let issues = check_text_with("", &no_ignored(), |_| {
            calls += 1;
            WordCheck::Correct
        });
        assert!(issues.is_empty());
        assert_eq!(calls, 0);

        let doc: PublisherDocument = serde_json::from_value(serde_json::json!({})).unwrap();
        let mut calls = 0usize;
        let issues = check_document_with(&doc, &no_ignored(), |_| {
            calls += 1;
            WordCheck::Correct
        });
        assert!(issues.is_empty());
        assert_eq!(calls, 0);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn backend_error_mapping_uses_first_error_and_action() {
        assert_eq!(verdict_from_errors(&[]), WordCheck::Correct);

        let suggestions = SpellingError {
            start: 0,
            length: 3,
            correction: Correction::Suggestions(vec!["the".into(), "tea".into()]),
        };
        let second = SpellingError {
            start: 0,
            length: 3,
            correction: Correction::Replacement("ignored".into()),
        };
        assert_eq!(
            verdict_from_errors(&[suggestions.clone(), second]),
            WordCheck::Misspelled(vec!["the".to_string(), "tea".to_string()])
        );
        assert_eq!(
            verdict_from_errors(&[SpellingError {
                start: 0,
                length: 3,
                correction: Correction::Replacement("the".into()),
            }]),
            WordCheck::Misspelled(vec!["the".to_string()])
        );
        assert_eq!(
            verdict_from_errors(&[SpellingError {
                start: 0,
                length: 3,
                correction: Correction::Delete,
            }]),
            WordCheck::Misspelled(Vec::new())
        );
        assert_eq!(
            verdict_from_errors(&[SpellingError {
                start: 0,
                length: 3,
                correction: Correction::None,
            }]),
            WordCheck::Misspelled(Vec::new())
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn backend_only_submits_ascii_words() {
        assert!(backend_can_check_word("teh"));
        assert!(backend_can_check_word("don't"));
        assert!(!backend_can_check_word("café"));
        assert!(!backend_can_check_word("l’avion"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_service_flags_known_misspelling_or_skips() {
        if !available() {
            eprintln!("Windows Spell Checking (en-US/en-GB) unavailable; skipping live smoke test");
            return;
        }
        let text = "This is teh test.";
        let issues = check_text(text, &no_ignored());
        let issue = issues
            .iter()
            .find(|issue| issue.word == "teh")
            .unwrap_or_else(|| panic!("expected 'teh' to be flagged, got {issues:?}"));
        assert_eq!(issue.start, "This is ".len());
        assert_eq!(issue.end, issue.start + 3);
        assert_eq!(&text[issue.start..issue.end], "teh");
        assert!(issue.context.contains("teh"));
        assert!(
            !issue.suggestions.is_empty(),
            "expected at least one suggestion for 'teh', got none"
        );
        assert_eq!(
            check_text("This is the test.", &no_ignored()),
            Vec::new(),
            "correct text should produce no issues"
        );
    }

    /// The wrapper initializes COM only on the first thread that creates a checker. Our per-thread
    /// COM guard must make a scan work on another thread (as UI-after-worker or parallel tests do).
    #[cfg(target_os = "windows")]
    #[test]
    fn windows_service_works_from_another_thread() {
        if !available() {
            eprintln!(
                "Windows Spell Checking (en-US/en-GB) unavailable; skipping worker-thread test"
            );
            return;
        }
        let handle = std::thread::spawn(|| {
            let issues = check_text("This is teh test.", &no_ignored());
            issues.iter().any(|issue| {
                issue.word == "teh" && issue.start == 8 && !issue.suggestions.is_empty()
            })
        });
        assert!(
            handle.join().expect("spellcheck worker thread panicked"),
            "worker-thread check should flag 'teh' with suggestions"
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn non_windows_fallback_is_empty_and_available_is_false() {
        assert!(!available());
        assert!(check_text("This is teh test.", &no_ignored()).is_empty());
        let doc = fixture_doc();
        assert!(check_document(&doc, &no_ignored()).is_empty());
    }
}
