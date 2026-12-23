//! Document-wide Find & Replace for text frames and table cells (v1.5).
//!
//! Search operates on the raw stored text: page/serial/CSV tokens such as `{#page}` are ordinary
//! characters here and are preserved by replacements (they are never expanded or rescanned). All
//! offsets in [`FindHit`] are **byte offsets into the original field string**, so `&text[start..end]`
//! is always the matched text on a character boundary.
//!
//! Tokens are protected: a match that overlaps a `{#...}` token span is skipped unless the match
//! covers that whole token. Searching/replacing `PAGE` never corrupts `{#page}` (or `{#PAGE}`),
//! while `{#page}` itself can still be found and replaced deliberately; partial token text and
//! queries spanning a token plus surrounding text never match.
//!
//! Matching is Unicode-safe:
//! * case-insensitive matching lowercases whole characters (`char::to_lowercase`) and requires
//!   matches to align with whole original characters (it never starts or ends inside a character,
//!   even when a character lowercases to multiple chars);
//! * a "whole word" is delimited on both sides by characters that are not alphanumeric and not `_`
//!   (word boundaries are evaluated on the original text around the match);
//! * matches are non-overlapping, left to right.
//!
//! Scopes:
//! * default: every page in order, then the master page once (`is_master = true`,
//!   `page_index = 0`), searching text frames and every table cell (row-major);
//! * `include_master = false`: pages only;
//! * `current_page_only = true`: only `doc.pages[doc.active_page_idx]` (no master, regardless of
//!   `include_master`).
//!
//! Replacement is literal: `replacement` is inserted verbatim, is never rescanned, and has no
//! capture-group syntax. `replace_all_in_document` rewrites each field in one pass;
//! `replace_hit_in_document` first checks that the current slice still equals the query under the
//! same case/whole-word options (so stale hits are rejected without changing anything).

use crate::model::{
    adjust_text_runs_for_edit, DocumentPage, ElementId, ElementPayload, PublisherDocument,
    TextStyleRun,
};

/// Context characters shown before a match in [`preview_around`] / [`FindHit::preview`].
pub const PREVIEW_BEFORE_CHARS: usize = 24;
/// Context characters shown after a match in [`preview_around`] / [`FindHit::preview`].
pub const PREVIEW_AFTER_CHARS: usize = 32;

/// Search options. [`Default`] = case-insensitive, substring search across all pages and master.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindOptions {
    /// Match letter case exactly (default `false`: case-insensitive via char lowercasing).
    pub case_sensitive: bool,
    /// Only match when the match is not adjacent to an alphanumeric/`_` character (default `false`).
    pub whole_word: bool,
    /// Search only `doc.pages[doc.active_page_idx]` and never the master page (default `false`).
    pub current_page_only: bool,
    /// Search the master page once after the pages (default `true`).
    pub include_master: bool,
}

impl Default for FindOptions {
    fn default() -> Self {
        Self {
            case_sensitive: false,
            whole_word: false,
            current_page_only: false,
            include_master: true,
        }
    }
}

/// Where a hit lives inside its element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FindTarget {
    /// The text of a `ElementPayload::TextFrame`.
    TextFrame,
    /// A zero-based cell of an `ElementPayload::Table` (`row`, `col` index into the actual
    /// `cells` grid).
    TableCell { row: usize, col: usize },
}

/// One search hit. `start`/`end` are byte offsets into the field string (the text frame's text or
/// the table cell's string); `preview` is a one-line context snippet produced by
/// [`preview_around`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindHit {
    /// Zero-based page index. Master hits are reported with `page_index = 0` and `is_master = true`.
    pub page_index: usize,
    /// `true` when the hit is on `PublisherDocument::master_page`.
    pub is_master: bool,
    /// Element ID (the BTreeMap key in the page/master element map).
    pub element_id: ElementId,
    pub target: FindTarget,
    /// Byte offset of the first byte of the match in the original field text.
    pub start: usize,
    /// Byte offset one past the last byte of the match in the original field text.
    pub end: usize,
    /// Context around the match (see [`preview_around`]).
    pub preview: String,
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// True when the match `start..end` is not adjacent to a word character on either side.
fn is_whole_word_boundary(text: &str, start: usize, end: usize) -> bool {
    let before_is_word = text[..start].chars().next_back().is_some_and(is_word_char);
    let after_is_word = text[end..].chars().next().is_some_and(is_word_char);
    !before_is_word && !after_is_word
}

/// Byte spans `(start, end)` of `{#...}` tokens in `text`.
///
/// A token opens with `{#` and ends at the next `}`; an unterminated `{#` is not a token. Spans
/// protect page/serial/CSV tokens from partial matches while still letting a caller find or replace
/// a whole token deliberately.
fn token_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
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

/// Token protection rule: a match that overlaps any `{#...}` token is allowed only when it covers
/// exactly that whole token. Matches outside tokens are unaffected; matches spanning a token plus
/// other text, or only part of a token, are rejected.
fn token_rule_allows_match(tokens: &[(usize, usize)], start: usize, end: usize) -> bool {
    let mut overlaps = false;
    for &(token_start, token_end) in tokens {
        if start < token_end && end > token_start {
            if start == token_start && end == token_end {
                return true;
            }
            overlaps = true;
        }
    }
    !overlaps
}

/// A lowercased character of the text together with the original character's byte span.
struct FoldedChar {
    lower: char,
    start: usize,
    end: usize,
    first_of_char: bool,
    last_of_char: bool,
}

/// Fold `text` into lowercase chars, keeping each original character's byte span and whether the
/// folded char is the first/last of its original character (a char may lowercase to several chars).
fn fold_text(text: &str, case_sensitive: bool) -> Vec<FoldedChar> {
    let mut folded: Vec<FoldedChar> = Vec::with_capacity(text.len());
    let mut offset = 0usize;
    for ch in text.chars() {
        let start = offset;
        let end = offset + ch.len_utf8();
        offset = end;
        let lowered: Vec<char> = if case_sensitive {
            vec![ch]
        } else {
            ch.to_lowercase().collect()
        };
        let count = lowered.len();
        for (idx, lower) in lowered.into_iter().enumerate() {
            folded.push(FoldedChar {
                lower,
                start,
                end,
                first_of_char: idx == 0,
                last_of_char: idx + 1 == count,
            });
        }
    }
    folded
}

/// Fold the query the same way as [`fold_text`] (case-sensitive: identity).
fn fold_query(query: &str, case_sensitive: bool) -> Vec<char> {
    if case_sensitive {
        query.chars().collect()
    } else {
        query.chars().flat_map(|ch| ch.to_lowercase()).collect()
    }
}

/// Find non-overlapping matches of `query` in `text`, returning byte ranges in `text`.
///
/// Case-insensitive matching lowercases whole characters and only accepts matches that start and
/// end on original character boundaries. When `whole_word` is set, both sides of the match must be
/// non-word characters (or the start/end of the text). Matches overlapping a `{#...}` token are
/// skipped unless they cover that whole token (see [`token_rule_allows_match`]). An empty query (or
/// a query that folds to nothing) matches nothing.
fn find_matches(
    text: &str,
    query: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    let needle = fold_query(query, case_sensitive);
    if needle.is_empty() {
        return Vec::new();
    }
    let folded = fold_text(text, case_sensitive);
    let tokens = token_spans(text);
    let mut matches: Vec<(usize, usize)> = Vec::new();
    let mut at = 0usize;
    while at + needle.len() <= folded.len() {
        let mut matched = true;
        for (offset, want) in needle.iter().enumerate() {
            if folded[at + offset].lower != *want {
                matched = false;
                break;
            }
        }
        if !matched {
            at += 1;
            continue;
        }
        let end_at = at + needle.len();
        // Never start/end in the middle of an original character (e.g. a char that lowercases to
        // a base letter plus a combining mark).
        if !(folded[at].first_of_char && folded[end_at - 1].last_of_char) {
            at += 1;
            continue;
        }
        let start = folded[at].start;
        let end = folded[end_at - 1].end;
        if !token_rule_allows_match(&tokens, start, end) {
            at += 1;
            continue;
        }
        if whole_word && !is_whole_word_boundary(text, start, end) {
            at += 1;
            continue;
        }
        matches.push((start, end));
        at = end_at;
    }
    matches
}

/// True when `text[start..end]` is exactly one match of `query` under the case options (byte range
/// must be in bounds and on character boundaries). Whole-word boundaries are checked separately by
/// the caller because they depend on the surrounding text.
fn slice_matches_query(
    text: &str,
    start: usize,
    end: usize,
    query: &str,
    case_sensitive: bool,
) -> bool {
    if query.is_empty() {
        return false;
    }
    let Some(slice) = text.get(start..end) else {
        return false;
    };
    if slice.is_empty() {
        return false;
    }
    if case_sensitive {
        slice == query
    } else {
        let needle = fold_query(query, false);
        let hay: Vec<char> = slice.chars().flat_map(|ch| ch.to_lowercase()).collect();
        needle == hay
    }
}

fn char_boundary_at_or_before(text: &str, index: usize) -> usize {
    let mut idx = index.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Build a one-line preview around `text[start..end]`: up to [`PREVIEW_BEFORE_CHARS`] characters
/// before the match and [`PREVIEW_AFTER_CHARS`] after it, with `…` where the text was truncated on
/// that side. Runs of whitespace/control characters are flattened to single spaces. Out-of-range
/// or mid-character byte offsets are clamped to the nearest character boundary and never panic.
pub fn preview_around(text: &str, start: usize, end: usize) -> String {
    let start = char_boundary_at_or_before(text, start);
    let end = char_boundary_at_or_before(text, end).max(start);

    let mut before: Vec<char> = text[..start]
        .chars()
        .rev()
        .take(PREVIEW_BEFORE_CHARS + 1)
        .collect();
    let truncated_before = before.len() > PREVIEW_BEFORE_CHARS;
    if truncated_before {
        before.truncate(PREVIEW_BEFORE_CHARS);
    }
    before.reverse();

    let mut after: Vec<char> = text[end..].chars().take(PREVIEW_AFTER_CHARS + 1).collect();
    let truncated_after = after.len() > PREVIEW_AFTER_CHARS;
    if truncated_after {
        after.truncate(PREVIEW_AFTER_CHARS);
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

/// Search one page (or the master page) in element-ID order; text frames first per element, tables
/// row-major per element.
fn search_page(
    page: &DocumentPage,
    is_master: bool,
    page_index: usize,
    query: &str,
    options: &FindOptions,
    out: &mut Vec<FindHit>,
) {
    for (&element_id, elem) in &page.elements {
        match &elem.payload {
            ElementPayload::TextFrame { text, .. } => {
                for (start, end) in
                    find_matches(text, query, options.case_sensitive, options.whole_word)
                {
                    out.push(FindHit {
                        page_index,
                        is_master,
                        element_id,
                        target: FindTarget::TextFrame,
                        start,
                        end,
                        preview: preview_around(text, start, end),
                    });
                }
            }
            ElementPayload::Table { cells, .. } => {
                for (row, row_cells) in cells.iter().enumerate() {
                    for (col, cell) in row_cells.iter().enumerate() {
                        for (start, end) in
                            find_matches(cell, query, options.case_sensitive, options.whole_word)
                        {
                            out.push(FindHit {
                                page_index,
                                is_master,
                                element_id,
                                target: FindTarget::TableCell { row, col },
                                start,
                                end,
                                preview: preview_around(cell, start, end),
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Find every match of `query` in text frames and table cells across the selected scope.
///
/// Hits are ordered by page (0-based page order), then by element ID order within each page, then
/// by target (text frames before table cells, table cells row-major), then by byte offset; master
/// hits (when searched) come after all page hits with `is_master = true` and `page_index = 0`.
/// An empty query returns no hits.
pub fn find_all(doc: &PublisherDocument, query: &str, options: &FindOptions) -> Vec<FindHit> {
    let mut hits: Vec<FindHit> = Vec::new();
    if query.is_empty() {
        return hits;
    }
    if options.current_page_only {
        if let Some(page) = doc.pages.get(doc.active_page_idx) {
            search_page(page, false, doc.active_page_idx, query, options, &mut hits);
        }
        return hits;
    }
    for (page_index, page) in doc.pages.iter().enumerate() {
        search_page(page, false, page_index, query, options, &mut hits);
    }
    if options.include_master {
        search_page(&doc.master_page, true, 0, query, options, &mut hits);
    }
    hits
}

/// Replace every non-overlapping match in one string, rebuilding the string in a single pass.
/// Inserted replacements are never rescanned. Returns the number of replacements made.
fn replace_matches_in_text(
    text: &mut String,
    query: &str,
    replacement: &str,
    options: &FindOptions,
) -> usize {
    let matches = find_matches(text, query, options.case_sensitive, options.whole_word);
    if matches.is_empty() {
        return 0;
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    for (start, end) in &matches {
        out.push_str(&text[last..*start]);
        out.push_str(replacement);
        last = *end;
    }
    out.push_str(&text[last..]);
    *text = out;
    matches.len()
}

/// Replace all matches in a page's text frames and table cells. `is_overset` derived flags on
/// modified text frames are reset so preflight/canvas recompute them, and inline character-style
/// runs are adjusted to follow the new text (`adjust_text_runs_for_edit`).
fn replace_in_page(
    page: &mut DocumentPage,
    query: &str,
    replacement: &str,
    options: &FindOptions,
) -> usize {
    let mut count = 0usize;
    for elem in page.elements.values_mut() {
        match &mut elem.payload {
            ElementPayload::TextFrame {
                text,
                runs,
                is_overset,
                ..
            } => {
                let old_text = text.clone();
                let replaced = replace_matches_in_text(text, query, replacement, options);
                if replaced > 0 {
                    adjust_text_runs_for_edit(runs, &old_text, text);
                    *is_overset = false;
                    count += replaced;
                }
            }
            ElementPayload::Table { cells, .. } => {
                for row in cells.iter_mut() {
                    for cell in row.iter_mut() {
                        count += replace_matches_in_text(cell, query, replacement, options);
                    }
                }
            }
            _ => {}
        }
        // Auto-mode tables keep their rows sized to the replaced content; legacy tables (auto
        // off) are a no-op, preserving their stored heights exactly.
        crate::table_ops::refresh_auto_fit_row_heights(elem);
    }
    count
}

/// Replace all matches of `query` within the selected scope, in a single pass per field.
///
/// Scope follows `find_all`: with `current_page_only` only the active page is modified (the master
/// page is never touched); otherwise every page is modified, plus the master page when
/// `include_master` is set. Replacement text is inserted literally and is never rescanned.
/// Returns the number of replacements made. An empty query replaces nothing.
pub fn replace_all_in_document(
    doc: &mut PublisherDocument,
    query: &str,
    replacement: &str,
    options: &FindOptions,
) -> usize {
    if query.is_empty() {
        return 0;
    }
    if options.current_page_only {
        let active = doc.active_page_idx;
        return doc
            .pages
            .get_mut(active)
            .map(|page| replace_in_page(page, query, replacement, options))
            .unwrap_or(0);
    }
    let mut count = 0usize;
    for page in &mut doc.pages {
        count += replace_in_page(page, query, replacement, options);
    }
    if options.include_master {
        count += replace_in_page(&mut doc.master_page, query, replacement, options);
    }
    count
}

/// Validate an existing hit against the current text and replace its exact span. When `runs` is
/// supplied (text frames), inline character-style ranges are adjusted to follow the edit.
fn validated_replace_in_text(
    text: &mut String,
    runs: Option<&mut Vec<TextStyleRun>>,
    start: usize,
    end: usize,
    query: &str,
    replacement: &str,
    options: &FindOptions,
) -> bool {
    if !slice_matches_query(text, start, end, query, options.case_sensitive) {
        return false;
    }
    let tokens = token_spans(text);
    if !token_rule_allows_match(&tokens, start, end) {
        return false;
    }
    if options.whole_word && !is_whole_word_boundary(text, start, end) {
        return false;
    }
    match runs {
        Some(runs) => {
            let old_text = text.clone();
            text.replace_range(start..end, replacement);
            adjust_text_runs_for_edit(runs, &old_text, text);
        }
        None => text.replace_range(start..end, replacement),
    }
    true
}

/// Replace one previously-found hit, after validating that the current slice still matches `query`
/// under `options` (case sensitivity, whole-word boundaries and token protection are re-checked,
/// and the byte range must still be in bounds on character boundaries in the element/text target).
/// Token protection means a hit that overlaps a `{#...}` token is only accepted when it covers that
/// whole token; a hit purely inside or spanning a token plus other text is rejected.
///
/// Returns `false` without modifying anything when the element/page/target no longer exists, the
/// hit targets a different payload kind, the slice no longer matches (for example after an earlier
/// edit shifted the offsets), the whole-word boundary was broken by surrounding edits, or the token
/// rule fails. Hit scope flags (`current_page_only`/`include_master`) are not re-checked: the hit
/// itself identifies the page/master target. A replaced text frame's derived `is_overset` flag is
/// reset and its inline character-style runs are adjusted to follow the replacement.
pub fn replace_hit_in_document(
    doc: &mut PublisherDocument,
    hit: &FindHit,
    query: &str,
    replacement: &str,
    options: &FindOptions,
) -> bool {
    if query.is_empty() {
        return false;
    }
    let element = if hit.is_master {
        doc.master_page.elements.get_mut(&hit.element_id)
    } else {
        doc.pages
            .get_mut(hit.page_index)
            .and_then(|page| page.elements.get_mut(&hit.element_id))
    };
    let Some(element) = element else {
        return false;
    };
    let replaced = match (&hit.target, &mut element.payload) {
        (
            FindTarget::TextFrame,
            ElementPayload::TextFrame {
                text,
                runs,
                is_overset,
                ..
            },
        ) => {
            if !validated_replace_in_text(
                text,
                Some(runs),
                hit.start,
                hit.end,
                query,
                replacement,
                options,
            ) {
                return false;
            }
            *is_overset = false;
            true
        }
        (FindTarget::TableCell { row, col }, ElementPayload::Table { cells, .. }) => {
            let Some(cell) = cells
                .get_mut(*row)
                .and_then(|row_cells| row_cells.get_mut(*col))
            else {
                return false;
            };
            validated_replace_in_text(cell, None, hit.start, hit.end, query, replacement, options)
        }
        _ => false,
    };
    if replaced {
        // A table-cell hit in an auto-mode table refreshes the row heights/frame height in the
        // same replacement (the caller's single undo snapshot covers it).
        crate::table_ops::refresh_auto_fit_row_heights(element);
    }
    replaced
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        CharacterStyleOverrides, DocumentCharacterStyle, DocumentPage, ElementId, ElementPayload,
        LayoutElement, PageFormat, PublisherDocument, TextStyle, TextStyleRun, VerticalAlign,
    };

    fn text_frame(id: ElementId, text: &str) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Text {id}"),
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 60.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: text.to_string(),
                style: TextStyle::default(),
                columns: 1,
                column_gutter_pt: 0.0,
                padding_pt: [0.0; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: crate::model::TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        }
    }

    fn table_frame(id: ElementId, rows: &[&[&str]]) -> LayoutElement {
        let cell_rows: Vec<Vec<String>> = rows
            .iter()
            .map(|row| row.iter().map(|cell| (*cell).to_string()).collect())
            .collect();
        let row_count = cell_rows.len();
        let col_count = cell_rows.first().map(|row| row.len()).unwrap_or(0);
        LayoutElement {
            id,
            name: format!("Table {id}"),
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 100.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Table {
                rows: row_count,
                cols: col_count,
                cells: cell_rows,
                col_widths: vec![100.0; col_count],
                row_heights: vec![20.0; row_count],
                auto_row_heights: false,
                header_rows: 0,
                cell_padding_pt: 4.0,
                border_color: [0, 0, 0, 255],
                border_width: 1.0,
                header_fill: None,
                alt_row_fill: None,
                merged_cells: Vec::new(),
                cell_formats: Vec::new(),
            },
            smart_connector: None,

            vector_path: None,
        }
    }

    fn blank_doc() -> PublisherDocument {
        PublisherDocument::create_blank_document(PageFormat::LetterPortrait)
    }

    /// Doc with one text frame per entry: pages[page][frame] = text (element IDs 1.. per page).
    fn doc_with_pages(page_texts: &[&[&str]]) -> PublisherDocument {
        let mut doc = blank_doc();
        doc.pages.clear();
        for (page_index, texts) in page_texts.iter().enumerate() {
            let mut page =
                DocumentPage::new(page_index as u64 + 1, format!("Page {}", page_index + 1));
            for (frame_index, text) in texts.iter().enumerate() {
                let id = frame_index as ElementId + 1;
                page.elements.insert(id, text_frame(id, text));
            }
            doc.pages.push(page);
        }
        doc
    }

    fn text_at(doc: &PublisherDocument, page_index: usize, element_id: ElementId) -> &str {
        match &doc.pages[page_index].elements[&element_id].payload {
            ElementPayload::TextFrame { text, .. } => text,
            _ => panic!("expected text frame"),
        }
    }

    fn master_text_at(doc: &PublisherDocument, element_id: ElementId) -> &str {
        match &doc.master_page.elements[&element_id].payload {
            ElementPayload::TextFrame { text, .. } => text,
            _ => panic!("expected text frame"),
        }
    }

    fn cell_at(
        doc: &PublisherDocument,
        page_index: usize,
        element_id: ElementId,
        row: usize,
        col: usize,
    ) -> &str {
        match &doc.pages[page_index].elements[&element_id].payload {
            ElementPayload::Table { cells, .. } => &cells[row][col],
            _ => panic!("expected table"),
        }
    }

    fn slices<'a>(text: &'a str, hits: &[FindHit]) -> Vec<&'a str> {
        hits.iter().map(|hit| &text[hit.start..hit.end]).collect()
    }

    #[test]
    fn default_options_and_empty_query() {
        let options = FindOptions::default();
        assert!(!options.case_sensitive);
        assert!(!options.whole_word);
        assert!(!options.current_page_only);
        assert!(options.include_master);

        let mut doc = doc_with_pages(&[&["alpha alpha"]]);
        assert!(find_all(&doc, "", &options).is_empty());
        assert_eq!(replace_all_in_document(&mut doc, "", "X", &options), 0);
        assert_eq!(text_at(&doc, 0, 1), "alpha alpha");
        let hit = FindHit {
            page_index: 0,
            is_master: false,
            element_id: 1,
            target: FindTarget::TextFrame,
            start: 0,
            end: 5,
            preview: String::new(),
        };
        assert!(!replace_hit_in_document(&mut doc, &hit, "", "X", &options));
        assert_eq!(text_at(&doc, 0, 1), "alpha alpha");

        // No match at all.
        assert!(find_all(&doc, "zzz", &options).is_empty());
        assert_eq!(replace_all_in_document(&mut doc, "zzz", "X", &options), 0);
    }

    #[test]
    fn case_sensitive_and_unicode_case_folding() {
        // "Café café CAFÉ": bytes 0..5, 6..11, 12..17 (é is two bytes).
        let text = "Café café CAFÉ";
        let mut doc = doc_with_pages(&[&[text]]);
        let insensitive = find_all(&doc, "café", &FindOptions::default());
        assert_eq!(
            insensitive
                .iter()
                .map(|hit| (hit.start, hit.end))
                .collect::<Vec<_>>(),
            vec![(0, 5), (6, 11), (12, 17)]
        );
        assert_eq!(slices(text, &insensitive), vec!["Café", "café", "CAFÉ"]);
        assert!(insensitive.iter().all(|hit| hit.preview.contains("CAFÉ")
            || hit.preview.contains("café")
            || hit.preview.contains("Café")));

        let sensitive = FindOptions {
            case_sensitive: true,
            ..FindOptions::default()
        };
        let hits = find_all(&doc, "café", &sensitive);
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].start, hits[0].end), (6, 11));
        let hits = find_all(&doc, "CAFÉ", &sensitive);
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].start, hits[0].end), (12, 17));

        // Replace all case-insensitively, then check exact result.
        let replaced = replace_all_in_document(&mut doc, "café", "Tea", &FindOptions::default());
        assert_eq!(replaced, 3);
        assert_eq!(text_at(&doc, 0, 1), "Tea Tea Tea");

        // Greek and Cyrillic case folding with multi-byte characters.
        let greek = "ΣΟΦΙΑ σοφια";
        let cyrillic = "ПРИВЕТ привет";
        let mut doc = doc_with_pages(&[&[greek, cyrillic]]);
        let hits = find_all(&doc, "σοφια", &FindOptions::default());
        assert_eq!(hits.len(), 2);
        assert_eq!(
            hits.iter()
                .map(|hit| (hit.start, hit.end))
                .collect::<Vec<_>>(),
            vec![(0, 10), (11, 21)]
        );
        assert_eq!(slices(greek, &hits[..1]), vec!["ΣΟΦΙΑ"]);
        let hits = find_all(&doc, "привет", &FindOptions::default());
        assert_eq!(hits.len(), 2);
        assert_eq!(
            hits.iter()
                .map(|hit| (hit.start, hit.end))
                .collect::<Vec<_>>(),
            vec![(0, 12), (13, 25)]
        );
        assert_eq!(slices(cyrillic, &hits[..1]), vec!["ПРИВЕТ"]);

        // Case-insensitive replace keeps the replacement literal and preserves non-matches.
        let replaced =
            replace_all_in_document(&mut doc, "σοφια", "φιλοσοφια", &FindOptions::default());
        assert_eq!(replaced, 2);
        assert_eq!(text_at(&doc, 0, 1), "φιλοσοφια φιλοσοφια");
        assert_eq!(text_at(&doc, 0, 2), cyrillic);
    }

    #[test]
    fn whole_word_boundaries() {
        let text = "cat scatter cat cats cat's cat_1";
        let mut doc = doc_with_pages(&[&[text]]);
        let all = find_all(&doc, "cat", &FindOptions::default());
        // Occurrences: 0, 5 ("scatter"), 12, 16 ("cats"), 21 ("cat's"), 27 ("cat_1").
        assert_eq!(
            all.iter().map(|hit| hit.start).collect::<Vec<_>>(),
            vec![0, 5, 12, 16, 21, 27]
        );
        let whole = FindOptions {
            whole_word: true,
            ..FindOptions::default()
        };
        let hits = find_all(&doc, "cat", &whole);
        // Only 0 ("cat"), 12 ("cat") and 21 ("cat's": apostrophe is a non-word char).
        assert_eq!(
            hits.iter()
                .map(|hit| (hit.start, hit.end))
                .collect::<Vec<_>>(),
            vec![(0, 3), (12, 15), (21, 24)]
        );
        assert_eq!(slices(text, &hits), vec!["cat", "cat", "cat"]);

        // Whole-word replace leaves substrings inside other words untouched.
        let replaced = replace_all_in_document(&mut doc, "cat", "dog", &whole);
        assert_eq!(replaced, 3);
        assert_eq!(text_at(&doc, 0, 1), "dog scatter dog cats dog's cat_1");

        // Case-insensitive whole word.
        let mut doc = doc_with_pages(&[&["Cat catalog CAT"]]);
        let hits = find_all(&doc, "cat", &whole);
        assert_eq!(
            hits.iter()
                .map(|hit| (hit.start, hit.end))
                .collect::<Vec<_>>(),
            vec![(0, 3), (12, 15)]
        );
        let replaced = replace_all_in_document(&mut doc, "cat", "dog", &whole);
        assert_eq!(replaced, 2);
        assert_eq!(text_at(&doc, 0, 1), "dog catalog dog");
    }

    #[test]
    fn unicode_byte_offsets_non_overlap_and_emoji() {
        let text = "αβγ DEF αβγ";
        let mut doc = doc_with_pages(&[&[text]]);
        let hits = find_all(&doc, "αβγ", &FindOptions::default());
        assert_eq!(
            hits.iter()
                .map(|hit| (hit.start, hit.end))
                .collect::<Vec<_>>(),
            vec![(0, 6), (11, 17)]
        );
        assert_eq!(slices(text, &hits), vec!["αβγ", "αβγ"]);
        assert_eq!(
            replace_all_in_document(&mut doc, "αβγ", "X", &FindOptions::default()),
            2
        );
        assert_eq!(text_at(&doc, 0, 1), "X DEF X");

        // Emoji (4-byte chars) and multi-char lowercase expansions stay on char boundaries.
        let emoji = "a😀b😀c";
        let mut doc = doc_with_pages(&[&[emoji]]);
        let hits = find_all(&doc, "😀", &FindOptions::default());
        assert_eq!(
            hits.iter()
                .map(|hit| (hit.start, hit.end))
                .collect::<Vec<_>>(),
            vec![(1, 5), (6, 10)]
        );
        assert_eq!(slices(emoji, &hits), vec!["😀", "😀"]);
        assert_eq!(
            replace_all_in_document(&mut doc, "😀", "★", &FindOptions::default()),
            2
        );
        assert_eq!(text_at(&doc, 0, 1), "a★b★c");

        // Non-overlapping matches: "aaaa" / "aa" -> two matches, inserted text is not rescanned.
        let mut doc = doc_with_pages(&[&["aaaa"]]);
        let hits = find_all(&doc, "aa", &FindOptions::default());
        assert_eq!(
            hits.iter()
                .map(|hit| (hit.start, hit.end))
                .collect::<Vec<_>>(),
            vec![(0, 2), (2, 4)]
        );
        assert_eq!(
            replace_all_in_document(&mut doc, "aa", "aaa", &FindOptions::default()),
            2
        );
        assert_eq!(text_at(&doc, 0, 1), "aaaaaa");

        // "İ" (U+0130) lowercases to two chars ("i" + combining dot). A bare "i" query must not
        // match inside the character or split it, while the matching lowercase form does.
        let dotted = "İx";
        let mut doc = doc_with_pages(&[&[dotted]]);
        assert!(find_all(&doc, "i", &FindOptions::default()).is_empty());
        let hits = find_all(&doc, "İ", &FindOptions::default());
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].start, hits[0].end), (0, 2));
        let hits = find_all(&doc, "i\u{307}", &FindOptions::default());
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].start, hits[0].end), (0, 2));
        let replaced = replace_all_in_document(&mut doc, "İ", "I", &FindOptions::default());
        assert_eq!(replaced, 1);
        assert_eq!(text_at(&doc, 0, 1), "Ix");
    }

    #[test]
    fn table_cells_are_searched_and_replaced_by_target() {
        let mut doc = blank_doc();
        doc.pages[0].elements.insert(
            10,
            table_frame(
                10,
                &[
                    &["Name", "Role"],
                    &["Alice", "Cat"],
                    &["Bob", "cat"],
                    &["cat cat", "dog"],
                ],
            ),
        );
        let hits = find_all(&doc, "cat", &FindOptions::default());
        // Case-insensitive: "Cat", "cat" and two occurrences in "cat cat" → 4 hits.
        assert_eq!(hits.len(), 4);
        assert!(hits
            .iter()
            .all(|hit| hit.element_id == 10 && !hit.is_master));
        assert_eq!(hits[0].target, FindTarget::TableCell { row: 1, col: 1 });
        assert_eq!((hits[0].start, hits[0].end), (0, 3));
        assert_eq!(hits[1].target, FindTarget::TableCell { row: 2, col: 1 });
        assert_eq!(hits[2].target, FindTarget::TableCell { row: 3, col: 0 });
        assert_eq!((hits[2].start, hits[2].end), (0, 3));
        // Row-major order puts both matches of "cat cat" before the next cell.
        assert_eq!(hits[3].target, FindTarget::TableCell { row: 3, col: 0 });
        assert_eq!((hits[3].start, hits[3].end), (4, 7));

        // Replace all: matching cells only, other cells untouched.
        let replaced = replace_all_in_document(&mut doc, "cat", "Dog", &FindOptions::default());
        assert_eq!(replaced, 4);
        assert_eq!(cell_at(&doc, 0, 10, 0, 0), "Name");
        assert_eq!(cell_at(&doc, 0, 10, 1, 1), "Dog");
        assert_eq!(cell_at(&doc, 0, 10, 2, 1), "Dog");
        assert_eq!(cell_at(&doc, 0, 10, 3, 0), "Dog Dog");
        assert_eq!(cell_at(&doc, 0, 10, 3, 1), "dog");
        assert_eq!(cell_at(&doc, 0, 10, 1, 0), "Alice");

        // replace_hit on a table cell validates the target and slice.
        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(11, table_frame(11, &[&["cat cat", "cat"]]));
        let hits = find_all(&doc, "cat", &FindOptions::default());
        assert_eq!(hits.len(), 3);
        let second_in_cell = hits[1].clone();
        assert_eq!(
            second_in_cell.target,
            FindTarget::TableCell { row: 0, col: 0 }
        );
        assert_eq!((second_in_cell.start, second_in_cell.end), (4, 7));
        assert!(replace_hit_in_document(
            &mut doc,
            &second_in_cell,
            "cat",
            "fox",
            &FindOptions::default()
        ));
        assert_eq!(cell_at(&doc, 0, 11, 0, 0), "cat fox");
        assert_eq!(cell_at(&doc, 0, 11, 0, 1), "cat");
        // The old hit is stale now: offsets 4..7 contain "fox".
        assert!(!replace_hit_in_document(
            &mut doc,
            &second_in_cell,
            "cat",
            "fox",
            &FindOptions::default()
        ));
        assert_eq!(cell_at(&doc, 0, 11, 0, 0), "cat fox");
        // Out-of-range cell in a hand-built hit is rejected without panicking.
        let bad_cell = FindHit {
            page_index: 0,
            is_master: false,
            element_id: 11,
            target: FindTarget::TableCell { row: 9, col: 9 },
            start: 0,
            end: 3,
            preview: String::new(),
        };
        assert!(!replace_hit_in_document(
            &mut doc,
            &bad_cell,
            "cat",
            "fox",
            &FindOptions::default()
        ));
    }

    #[test]
    fn page_master_scope_options_and_hit_order() {
        let mut doc = doc_with_pages(&[&["alpha"], &["alpha alpha"]]);
        doc.master_page
            .elements
            .insert(50, text_frame(50, "alpha master"));
        doc.active_page_idx = 1;

        // Default: pages in order, then master once (page_index 0, is_master true).
        let hits = find_all(&doc, "alpha", &FindOptions::default());
        let summary: Vec<(usize, bool, ElementId, usize)> = hits
            .iter()
            .map(|hit| (hit.page_index, hit.is_master, hit.element_id, hit.start))
            .collect();
        assert_eq!(
            summary,
            vec![
                (0, false, 1, 0),
                (1, false, 1, 0),
                (1, false, 1, 6),
                (0, true, 50, 0),
            ]
        );
        assert!(hits[3].preview.contains("alpha master"));

        // include_master = false: pages only.
        let no_master = FindOptions {
            include_master: false,
            ..FindOptions::default()
        };
        let hits = find_all(&doc, "alpha", &no_master);
        assert_eq!(hits.len(), 3);
        assert!(hits.iter().all(|hit| !hit.is_master));

        // current_page_only: active page only, master excluded even when include_master is true.
        let page_only = FindOptions {
            current_page_only: true,
            ..FindOptions::default()
        };
        let hits = find_all(&doc, "alpha", &page_only);
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().all(|hit| !hit.is_master && hit.page_index == 1));

        // current_page_only with an out-of-range active page finds nothing.
        let mut bad_active = doc.clone();
        bad_active.active_page_idx = 99;
        assert!(find_all(&bad_active, "alpha", &page_only).is_empty());
        assert_eq!(
            replace_all_in_document(&mut bad_active, "alpha", "X", &page_only),
            0
        );

        // replace_all with current_page_only only changes the active page.
        let replaced = replace_all_in_document(&mut doc, "alpha", "beta", &page_only);
        assert_eq!(replaced, 2);
        assert_eq!(text_at(&doc, 0, 1), "alpha");
        assert_eq!(text_at(&doc, 1, 1), "beta beta");
        assert_eq!(master_text_at(&doc, 50), "alpha master");

        // include_master = false leaves master alone; default replaces both pages and master.
        let replaced = replace_all_in_document(&mut doc, "alpha", "gamma", &no_master);
        assert_eq!(replaced, 1);
        assert_eq!(text_at(&doc, 0, 1), "gamma");
        assert_eq!(master_text_at(&doc, 50), "alpha master");
        let replaced = replace_all_in_document(&mut doc, "gamma", "delta", &FindOptions::default());
        assert_eq!(replaced, 1);
        let replaced = replace_all_in_document(&mut doc, "alpha", "omega", &FindOptions::default());
        assert_eq!(replaced, 1);
        assert_eq!(master_text_at(&doc, 50), "omega master");

        // replace_hit on a master hit edits the master page only.
        let mut doc = doc_with_pages(&[&["alpha"]]);
        doc.master_page
            .elements
            .insert(50, text_frame(50, "alpha master"));
        let hits = find_all(&doc, "alpha", &FindOptions::default());
        let master_hit = hits.iter().find(|hit| hit.is_master).unwrap().clone();
        assert!(replace_hit_in_document(
            &mut doc,
            &master_hit,
            "alpha",
            "omega",
            &FindOptions::default()
        ));
        assert_eq!(master_text_at(&doc, 50), "omega master");
        assert_eq!(text_at(&doc, 0, 1), "alpha");
        // Re-applying the same master hit fails: the slice no longer matches.
        assert!(!replace_hit_in_document(
            &mut doc,
            &master_hit,
            "alpha",
            "omega",
            &FindOptions::default()
        ));
    }

    #[test]
    fn replace_hit_validates_stale_slices_and_options() {
        let mut doc = doc_with_pages(&[&["Hello world"]]);
        let hits = find_all(&doc, "world", &FindOptions::default());
        assert_eq!(hits.len(), 1);
        let hit = hits[0].clone();
        assert_eq!((hit.start, hit.end), (6, 11));
        assert!(replace_hit_in_document(
            &mut doc,
            &hit,
            "world",
            "there",
            &FindOptions::default()
        ));
        assert_eq!(text_at(&doc, 0, 1), "Hello there");
        // Stale offset: the slice is now "there".
        assert!(!replace_hit_in_document(
            &mut doc,
            &hit,
            "world",
            "there",
            &FindOptions::default()
        ));
        assert_eq!(text_at(&doc, 0, 1), "Hello there");

        // Case sensitivity is re-validated: a hit found case-insensitively fails under a
        // case-sensitive replace_hit when the slice's casing differs from the query.
        let mut doc = doc_with_pages(&[&["Café"]]);
        let hits = find_all(&doc, "café", &FindOptions::default());
        assert_eq!(hits.len(), 1);
        let hit = hits[0].clone();
        let sensitive = FindOptions {
            case_sensitive: true,
            ..FindOptions::default()
        };
        assert!(!replace_hit_in_document(
            &mut doc, &hit, "café", "Tea", &sensitive
        ));
        assert_eq!(text_at(&doc, 0, 1), "Café");
        assert!(replace_hit_in_document(
            &mut doc,
            &hit,
            "café",
            "Tea",
            &FindOptions::default()
        ));
        assert_eq!(text_at(&doc, 0, 1), "Tea");

        // Whole-word boundaries are re-validated against the current surrounding text.
        let mut doc = doc_with_pages(&[&["cat"]]);
        let whole = FindOptions {
            whole_word: true,
            ..FindOptions::default()
        };
        let hit = find_all(&doc, "cat", &whole)[0].clone();
        // Surrounding edit turns "cat" into "cats" without moving the match bytes.
        if let ElementPayload::TextFrame { text, .. } =
            &mut doc.pages[0].elements.get_mut(&1).unwrap().payload
        {
            *text = "cats".to_string();
        }
        assert!(!replace_hit_in_document(
            &mut doc, &hit, "cat", "dog", &whole
        ));
        assert_eq!(text_at(&doc, 0, 1), "cats");
        // Under non-whole-word options the same slice is still a valid match.
        assert!(replace_hit_in_document(
            &mut doc,
            &hit,
            "cat",
            "dog",
            &FindOptions::default()
        ));
        assert_eq!(text_at(&doc, 0, 1), "dogs");

        // Missing element, wrong page, wrong payload kind, reversed and mid-character offsets.
        let mut doc = doc_with_pages(&[&["alpha"]]);
        doc.pages[0]
            .elements
            .insert(10, table_frame(10, &[&["alpha"]]));
        let text_hit = find_all(&doc, "alpha", &FindOptions::default())
            .into_iter()
            .find(|hit| hit.target == FindTarget::TextFrame)
            .unwrap();
        let missing_element = FindHit {
            element_id: 999,
            ..text_hit.clone()
        };
        assert!(!replace_hit_in_document(
            &mut doc,
            &missing_element,
            "alpha",
            "X",
            &FindOptions::default()
        ));
        let wrong_page = FindHit {
            page_index: 7,
            ..text_hit.clone()
        };
        assert!(!replace_hit_in_document(
            &mut doc,
            &wrong_page,
            "alpha",
            "X",
            &FindOptions::default()
        ));
        let wrong_kind = FindHit {
            element_id: 10,
            target: FindTarget::TextFrame,
            ..text_hit.clone()
        };
        assert!(!replace_hit_in_document(
            &mut doc,
            &wrong_kind,
            "alpha",
            "X",
            &FindOptions::default()
        ));
        let reversed = FindHit {
            start: 5,
            end: 0,
            ..text_hit.clone()
        };
        assert!(!replace_hit_in_document(
            &mut doc,
            &reversed,
            "alpha",
            "X",
            &FindOptions::default()
        ));
        let out_of_range = FindHit {
            start: 0,
            end: 99,
            ..text_hit.clone()
        };
        assert!(!replace_hit_in_document(
            &mut doc,
            &out_of_range,
            "alpha",
            "X",
            &FindOptions::default()
        ));
        assert_eq!(text_at(&doc, 0, 1), "alpha");

        let mut doc = doc_with_pages(&[&["αβ"]]);
        let mid_char = FindHit {
            page_index: 0,
            is_master: false,
            element_id: 1,
            target: FindTarget::TextFrame,
            start: 1,
            end: 3,
            preview: String::new(),
        };
        assert!(!replace_hit_in_document(
            &mut doc,
            &mid_char,
            "β",
            "X",
            &FindOptions::default()
        ));
        assert_eq!(text_at(&doc, 0, 1), "αβ");
    }

    #[test]
    fn tokens_are_preserved_and_replacements_are_never_rescanned() {
        // Replacing ordinary words keeps page tokens intact ("PAGE" does not match the "page"
        // inside "{#page}"), and a whole token can be found/replaced literally.
        let mut doc = doc_with_pages(&[&["PAGE {#page} of {#total} — PAGE"]]);
        let replaced = replace_all_in_document(&mut doc, "PAGE", "Page", &FindOptions::default());
        assert_eq!(replaced, 2);
        assert_eq!(text_at(&doc, 0, 1), "Page {#page} of {#total} — Page");
        let replaced =
            replace_all_in_document(&mut doc, "{#page}", "{#serial}", &FindOptions::default());
        assert_eq!(replaced, 1);
        assert_eq!(text_at(&doc, 0, 1), "Page {#serial} of {#total} — Page");

        // Replacement text containing the query is not rescanned: exactly two replacements.
        let mut doc = doc_with_pages(&[&["foo foo {#page}"]]);
        let replaced =
            replace_all_in_document(&mut doc, "foo", "foo {#page}", &FindOptions::default());
        assert_eq!(replaced, 2);
        assert_eq!(text_at(&doc, 0, 1), "foo {#page} foo {#page} {#page}");

        // Empty replacement deletes the match; surrounding whitespace/tokens remain.
        let mut doc = doc_with_pages(&[&["Hello world {#page}"]]);
        let replaced = replace_all_in_document(&mut doc, "world ", "", &FindOptions::default());
        assert_eq!(replaced, 1);
        assert_eq!(text_at(&doc, 0, 1), "Hello {#page}");

        // Replacing a token-bearing text frame resets the derived is_overset flag.
        let mut doc = doc_with_pages(&[&["long text {#page}"]]);
        if let ElementPayload::TextFrame { is_overset, .. } =
            &mut doc.pages[0].elements.get_mut(&1).unwrap().payload
        {
            *is_overset = true;
        }
        let hit = find_all(&doc, "long", &FindOptions::default())[0].clone();
        assert!(replace_hit_in_document(
            &mut doc,
            &hit,
            "long",
            "short",
            &FindOptions::default()
        ));
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::TextFrame {
                text, is_overset, ..
            } => {
                assert_eq!(text, "short text {#page}");
                assert!(!*is_overset);
            }
            _ => panic!("expected text frame"),
        }
    }

    #[test]
    fn tokens_are_protected_unless_the_query_is_the_whole_token() {
        let text = "PAGE {#page} of {#total} PAGE";
        // Byte layout: PAGE 0..4, {#page} 5..12, of 13..15, {#total} 16..24, PAGE 25..29.
        let mut doc = doc_with_pages(&[&[text]]);

        // "PAGE" matches the standalone words, never the "page" inside {#page}.
        let hits = find_all(&doc, "PAGE", &FindOptions::default());
        assert_eq!(hits.len(), 2, "hits: {hits:?}");
        assert_eq!(
            hits.iter()
                .map(|hit| (hit.start, hit.end))
                .collect::<Vec<_>>(),
            vec![(0, 4), (25, 29)]
        );
        let replaced = replace_all_in_document(&mut doc, "PAGE", "Page", &FindOptions::default());
        assert_eq!(replaced, 2);
        assert_eq!(text_at(&doc, 0, 1), "Page {#page} of {#total} Page");

        // Case-insensitive lowercase query behaves the same: standalone words match, token text
        // does not.
        let mut doc = doc_with_pages(&[&[text]]);
        let hits = find_all(&doc, "page", &FindOptions::default());
        assert_eq!(hits.len(), 2, "hits: {hits:?}");
        let replaced = replace_all_in_document(&mut doc, "page", "x", &FindOptions::default());
        assert_eq!(replaced, 2);
        assert_eq!(text_at(&doc, 0, 1), "x {#page} of {#total} x");

        // The whole-word option never bypasses token protection.
        let whole = FindOptions {
            whole_word: true,
            ..FindOptions::default()
        };
        let fresh = doc_with_pages(&[&[text]]);
        assert_eq!(find_all(&fresh, "page", &whole).len(), 2);

        // The full token can be matched and replaced deliberately, case-insensitively too.
        let mut doc = doc_with_pages(&[&[text]]);
        let hits = find_all(&doc, "{#page}", &FindOptions::default());
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].start, hits[0].end), (5, 12));
        assert!(hits[0].preview.contains("{#page}"));
        assert_eq!(
            replace_all_in_document(&mut doc, "{#page}", "{#serial}", &FindOptions::default()),
            1
        );
        let after_edit = "PAGE {#serial} of {#total} PAGE";
        assert_eq!(text_at(&doc, 0, 1), after_edit);
        let serial_start = after_edit.find("{#serial}").unwrap();
        let hits = find_all(&doc, "{#SERIAL}", &FindOptions::default());
        assert_eq!(hits.len(), 1);
        assert_eq!(
            (hits[0].start, hits[0].end),
            (serial_start, serial_start + "{#serial}".len())
        );
        let total_start = after_edit.find("{#total}").unwrap();
        let hits = find_all(&doc, "{#total}", &FindOptions::default());
        assert_eq!(hits.len(), 1);
        assert_eq!(
            (hits[0].start, hits[0].end),
            (total_start, total_start + "{#total}".len()),
            "second token after the edit"
        );

        // Partial token text and queries spanning a token plus surrounding text never match.
        for query in [
            "{#pa",
            "page}",
            "PAGE {#page}",
            "{#page} of",
            "{#page} of {#total}",
            "{#tot",
        ] {
            let mut doc = doc_with_pages(&[&[text]]);
            assert!(
                find_all(&doc, query, &FindOptions::default()).is_empty(),
                "query {query:?} must not match partial/spanned tokens"
            );
            assert_eq!(
                replace_all_in_document(&mut doc, query, "X", &FindOptions::default()),
                0,
                "query {query:?} must not replace"
            );
            assert_eq!(text_at(&doc, 0, 1), text);
        }

        // Token protection applies to the same rules in replace_hit: a hit inside a token or a hit
        // spanning a token plus text is rejected; a whole-token hit is accepted.
        let mut doc = doc_with_pages(&[&["x {#page} y"]]);
        let token_start = 2usize; // "x " precedes the token
        let token_end = token_start + "{#page}".len();
        let partial_inside = FindHit {
            page_index: 0,
            is_master: false,
            element_id: 1,
            target: FindTarget::TextFrame,
            start: token_start + 2, // "page" inside the token
            end: token_start + 6,
            preview: String::new(),
        };
        assert!(!replace_hit_in_document(
            &mut doc,
            &partial_inside,
            "page",
            "x",
            &FindOptions::default()
        ));
        assert_eq!(text_at(&doc, 0, 1), "x {#page} y");
        let spanning = FindHit {
            start: 0,
            end: token_end,
            ..partial_inside.clone()
        };
        assert!(!replace_hit_in_document(
            &mut doc,
            &spanning,
            "x {#page}",
            "z",
            &FindOptions::default()
        ));
        assert_eq!(text_at(&doc, 0, 1), "x {#page} y");
        let token_hit = FindHit {
            start: token_start,
            end: token_end,
            ..partial_inside
        };
        assert!(replace_hit_in_document(
            &mut doc,
            &token_hit,
            "{#page}",
            "{#serial}",
            &FindOptions::default()
        ));
        assert_eq!(text_at(&doc, 0, 1), "x {#serial} y");

        // Tokens in table cells are protected from the same partial matches.
        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(1, table_frame(1, &[&["val {#csv:Name}", "CSV"]]));
        let hits = find_all(&doc, "csv", &FindOptions::default());
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].target, FindTarget::TableCell { row: 0, col: 1 });
        assert_eq!(
            replace_all_in_document(&mut doc, "csv", "X", &FindOptions::default()),
            1
        );
        assert_eq!(cell_at(&doc, 0, 1, 0, 0), "val {#csv:Name}");
        assert_eq!(cell_at(&doc, 0, 1, 0, 1), "X");
        let hits = find_all(&doc, "{#csv:Name}", &FindOptions::default());
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].target, FindTarget::TableCell { row: 0, col: 0 });
    }

    #[test]
    fn table_replacements_refresh_auto_mode_rows_and_leave_legacy_heights() {
        let long = "word ".repeat(40);
        // Auto mode: replacing a short cell with wrapped content grows the row/frame height, and
        // replacing it back shrinks them again.
        let mut doc = blank_doc();
        let mut table = table_frame(1, &[&["cat", "x"]]);
        if let ElementPayload::Table {
            auto_row_heights, ..
        } = &mut table.payload
        {
            *auto_row_heights = true;
        }
        doc.pages[0].elements.insert(1, table);
        assert_eq!(
            replace_all_in_document(&mut doc, "cat", &long, &FindOptions::default()),
            1
        );
        let grown = match &doc.pages[0].elements[&1].payload {
            ElementPayload::Table { row_heights, .. } => row_heights.clone(),
            _ => panic!("expected table"),
        };
        assert!(grown[0] > 20.0, "{grown:?}");
        assert!(
            (doc.pages[0].elements[&1].height - grown[0]).abs() < 0.01,
            "frame height must follow the auto row height"
        );
        assert_eq!(
            replace_all_in_document(&mut doc, &long, "cat", &FindOptions::default()),
            1
        );
        let shrunk = match &doc.pages[0].elements[&1].payload {
            ElementPayload::Table { row_heights, .. } => row_heights.clone(),
            _ => panic!("expected table"),
        };
        assert!(shrunk[0] < grown[0], "{shrunk:?} vs {grown:?}");

        // Single-hit replacement (used by the Find dialog) refreshes the same way.
        let mut doc = blank_doc();
        let mut table = table_frame(1, &[&["dog", "x"]]);
        if let ElementPayload::Table {
            auto_row_heights, ..
        } = &mut table.payload
        {
            *auto_row_heights = true;
        }
        doc.pages[0].elements.insert(1, table);
        let hit = find_all(&doc, "dog", &FindOptions::default())
            .into_iter()
            .next()
            .expect("dog hit");
        assert!(replace_hit_in_document(
            &mut doc,
            &hit,
            "dog",
            &long,
            &FindOptions::default()
        ));
        let hit_heights = match &doc.pages[0].elements[&1].payload {
            ElementPayload::Table { row_heights, .. } => row_heights.clone(),
            _ => panic!("expected table"),
        };
        assert!(hit_heights[0] > 20.0, "{hit_heights:?}");

        // Legacy tables keep their stored row heights even when the replaced text is much taller.
        let mut legacy_doc = blank_doc();
        legacy_doc.pages[0]
            .elements
            .insert(1, table_frame(1, &[&["cat", "x"]]));
        assert_eq!(
            replace_all_in_document(&mut legacy_doc, "cat", &long, &FindOptions::default()),
            1
        );
        match &legacy_doc.pages[0].elements[&1].payload {
            ElementPayload::Table { row_heights, .. } => {
                assert_eq!(row_heights, &vec![20.0]);
            }
            _ => panic!("expected table"),
        }
    }

    #[test]
    fn preview_around_windows_unicode_and_bad_offsets() {
        // Short text: whole field, no ellipsis.
        assert_eq!(preview_around("Hello world", 6, 11), "Hello world");
        assert_eq!(preview_around("Hello world", 0, 5), "Hello world");
        assert_eq!(preview_around("", 0, 0), "");
        assert_eq!(preview_around("abc", 0, 0), "abc");

        // Long text: truncated on both sides with ellipses and only window context.
        let text = format!("{}MATCH{}", "x".repeat(100), "y".repeat(100));
        let start = 100;
        let end = start + 5;
        let preview = preview_around(&text, start, end);
        assert!(preview.starts_with('…'), "preview: {preview}");
        assert!(preview.ends_with('…'), "preview: {preview}");
        assert!(preview.contains("MATCH"), "preview: {preview}");
        let x_count = preview.chars().filter(|ch| *ch == 'x').count();
        let y_count = preview.chars().filter(|ch| *ch == 'y').count();
        assert_eq!(x_count, PREVIEW_BEFORE_CHARS);
        assert_eq!(y_count, PREVIEW_AFTER_CHARS);

        // Match at the start/end is only truncated on the overflowing side.
        let preview = preview_around(&text, 100, 105);
        assert!(preview.starts_with('…') && preview.ends_with('…'));
        let head = "HEAD".to_string() + &"z".repeat(80);
        let preview = preview_around(&head, 0, 4);
        assert!(!preview.starts_with('…'), "preview: {preview}");
        assert!(preview.ends_with('…'), "preview: {preview}");
        assert!(preview.starts_with("HEAD"));

        // Unicode: offsets on multi-byte chars are honoured and the preview stays valid UTF-8.
        let greek = format!("{}ΝΕΟ{}", "α".repeat(60), "ω".repeat(60));
        let start = "α".repeat(60).len();
        let end = start + "ΝΕΟ".len();
        let preview = preview_around(&greek, start, end);
        assert!(preview.contains("ΝΕΟ"));
        assert!(preview.starts_with('…') && preview.ends_with('…'));

        // Whitespace/control characters are flattened to single spaces.
        assert_eq!(
            preview_around("line one\n\tmatch here", 10, 15),
            "line one match here"
        );
        assert_eq!(preview_around("a\r\n\r\nb", 0, 1), "a b");

        // Bad offsets never panic: mid-character offsets clamp down to a char boundary, reversed
        // ranges collapse, and out-of-range offsets clamp to the text length.
        let text = "αβγ";
        let _ = preview_around(text, 1, 3);
        let _ = preview_around(text, 3, 1);
        let _ = preview_around(text, 999, 1000);
        let _ = preview_around(text, usize::MAX, usize::MAX);
        let preview = preview_around(text, 1, 3);
        assert!(
            preview.contains('α'),
            "mid-char start clamps to the char: {preview}"
        );
        assert_eq!(preview_around("abc", 2, 100), "abc");
    }

    #[test]
    fn document_order_across_elements_and_kinds() {
        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(5, text_frame(5, "match one match"));
        doc.pages[0]
            .elements
            .insert(6, table_frame(6, &[&["match"], &["no", "match"]]));
        doc.pages[0].elements.insert(7, text_frame(7, "match"));
        doc.pages.push(DocumentPage::new(2, "Page 2".into()));
        doc.pages[1].elements.insert(1, text_frame(1, "match"));
        let hits = find_all(&doc, "match", &FindOptions::default());
        let summary: Vec<(usize, ElementId, FindTarget, usize)> = hits
            .iter()
            .map(|hit| (hit.page_index, hit.element_id, hit.target, hit.start))
            .collect();
        assert_eq!(
            summary,
            vec![
                (0, 5, FindTarget::TextFrame, 0),
                (0, 5, FindTarget::TextFrame, 10),
                (0, 6, FindTarget::TableCell { row: 0, col: 0 }, 0),
                (0, 6, FindTarget::TableCell { row: 1, col: 1 }, 0),
                (0, 7, FindTarget::TextFrame, 0),
                (1, 1, FindTarget::TextFrame, 0),
            ]
        );
    }

    #[test]
    fn rich_text_runs_follow_replace_all_and_replace_hit() {
        fn text_frame_with_runs(
            id: ElementId,
            text: &str,
            runs: Vec<TextStyleRun>,
        ) -> LayoutElement {
            let mut elem = text_frame(id, text);
            if let ElementPayload::TextFrame {
                runs: target_runs, ..
            } = &mut elem.payload
            {
                *target_runs = runs;
            }
            elem
        }
        let runs_of = |doc: &PublisherDocument, id: ElementId| -> Vec<(usize, usize, u64)> {
            match &doc.pages[0].elements[&id].payload {
                ElementPayload::TextFrame { runs, .. } => runs
                    .iter()
                    .map(|run| (run.start, run.end, run.style_id))
                    .collect(),
                _ => panic!("expected text frame"),
            }
        };
        let make_doc = || {
            let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
            doc.character_styles = vec![
                DocumentCharacterStyle {
                    id: 1,
                    name: "First".to_string(),
                    overrides: CharacterStyleOverrides {
                        bold: Some(true),
                        ..Default::default()
                    },
                },
                DocumentCharacterStyle {
                    id: 2,
                    name: "Second".to_string(),
                    overrides: CharacterStyleOverrides {
                        italic: Some(true),
                        ..Default::default()
                    },
                },
            ];
            let elem = text_frame_with_runs(
                1,
                "Hello world",
                vec![
                    TextStyleRun {
                        start: 0,
                        end: 5,
                        style_id: 1,
                    },
                    TextStyleRun {
                        start: 6,
                        end: 11,
                        style_id: 2,
                    },
                ],
            );
            doc.pages[0].elements.insert(1, elem);
            doc.next_element_id = 2;
            doc
        };

        // Replace All: run over "world" expands to cover the longer replacement.
        let mut doc = make_doc();
        let replaced =
            replace_all_in_document(&mut doc, "world", "big world", &FindOptions::default());
        assert_eq!(replaced, 1);
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::TextFrame { text, .. } => assert_eq!(text, "Hello big world"),
            _ => panic!("expected text frame"),
        }
        assert_eq!(runs_of(&doc, 1), vec![(0, 5, 1), (6, 15, 2)]);
        assert!(doc.validate_for_save().is_ok());

        // Replace Hit: replacing "Hello" with "Hi" shrinks the first run and shifts the second.
        let mut doc = make_doc();
        let hits = find_all(&doc, "Hello", &FindOptions::default());
        assert_eq!(hits.len(), 1);
        assert!(replace_hit_in_document(
            &mut doc,
            &hits[0],
            "Hello",
            "Hi",
            &FindOptions::default()
        ));
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::TextFrame { text, .. } => assert_eq!(text, "Hi world"),
            _ => panic!("expected text frame"),
        }
        assert_eq!(runs_of(&doc, 1), vec![(0, 2, 1), (3, 8, 2)]);
        assert!(doc.validate_for_save().is_ok());

        // Replace Hit inside a run with the same-length replacement keeps the run in place; a
        // stale hit after an edit fails without touching the runs.
        let mut doc = make_doc();
        let hits = find_all(&doc, "world", &FindOptions::default());
        assert_eq!(hits.len(), 1);
        let world_hit = hits[0].clone();
        assert!(replace_hit_in_document(
            &mut doc,
            &world_hit,
            "world",
            "there",
            &FindOptions::default()
        ));
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::TextFrame { text, .. } => assert_eq!(text, "Hello there"),
            _ => panic!("expected text frame"),
        }
        assert_eq!(runs_of(&doc, 1), vec![(0, 5, 1), (6, 11, 2)]);
        assert!(!replace_hit_in_document(
            &mut doc,
            &world_hit,
            "world",
            "there",
            &FindOptions::default()
        ));
        assert_eq!(runs_of(&doc, 1), vec![(0, 5, 1), (6, 11, 2)]);
        assert!(doc.validate_for_save().is_ok());
    }
}
