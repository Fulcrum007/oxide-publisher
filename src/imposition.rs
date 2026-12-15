//! Saddle-stitch booklet and facing-page spread helpers (v1.3).
//!
//! ## Conventions
//!
//! * All page indices are **zero-based** document page indices; `None` means a blank page.
//! * A **side** is one printed output page of a booklet (a left half and a right half). For
//!   `PrintLayoutMode::Booklet`, a "sheet" in the print-setup UI / page-range sense is one output
//!   side: `calculate_grid(...).total_sheets == booklet_sides(page_count).len()`.
//! * [`booklet_sides`] returns sides ordered by **output-side index**: front of physical sheet 0,
//!   back of physical sheet 0, front of sheet 1, back of sheet 1, ... Entry `i` is output side
//!   `i`, so `booklet_sides(pages)[side_index]` maps a print-preview/range index directly to its
//!   two pages. `BookletSide::sheet` is the 0-based *physical* sheet index (`i / 2`) and
//!   `BookletSide::front` is `true` for even indices (front side) and `false` for odd indices
//!   (back side); equivalently `index == sheet * 2 + if front { 0 } else { 1 }`.
//! * Creep: [`booklet_creep_offset`] takes a **physical** sheet index and physical sheet count;
//!   [`booklet_creep_for_side`] is the side-index wrapper for renderers iterating output sides.
//!   The returned `(left_x_shift, right_x_shift)` moves the left page right (`+`) and the right
//!   page left (`-`) toward the spine; the outermost sheet has no shift and the innermost sheet
//!   is shifted by `±creep_pt`.

/// Upper bound for booklet/spread helpers (the document model caps pages at 10,000). Larger
/// values are clamped so a hostile call can never allocate an unbounded side list.
pub const MAX_BOOKLET_PAGES: usize = 10_000;

/// One printed side of a saddle-stitch booklet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookletSide {
    /// Zero-based physical sheet index (two sides per physical sheet: front and back).
    pub sheet: usize,
    /// `true` for the front side of the physical sheet, `false` for the back side.
    pub front: bool,
    /// Zero-based page index on the left half, or `None` for a blank.
    pub left: Option<usize>,
    /// Zero-based page index on the right half, or `None` for a blank.
    pub right: Option<usize>,
}

fn effective_pages(page_count: usize) -> usize {
    page_count.min(MAX_BOOKLET_PAGES)
}

/// Number of pages rounded up to a multiple of four (saddle-stitch signatures are 4 pages).
pub fn padded_page_count(page_count: usize) -> usize {
    let pages = effective_pages(page_count);
    pages.div_ceil(4).saturating_mul(4)
}

/// Number of physical sheets in the booklet (each physical sheet has a front and a back side).
pub fn booklet_sheet_count(page_count: usize) -> usize {
    padded_page_count(page_count) / 4
}

/// Number of printed sides (two per physical sheet). This matches
/// `CalculatedTiledGrid::total_sheets` for `PrintLayoutMode::Booklet`.
pub fn booklet_side_count(page_count: usize) -> usize {
    padded_page_count(page_count) / 2
}

/// Build the saddle-stitch side order for `page_count` pages (padded with blanks to a multiple of
/// four). The returned vector is indexed by output-side index.
///
/// For 8 pages (0-based indices, `None` = blank):
/// `[sheet 0 front: 7|0, sheet 0 back: 1|6, sheet 1 front: 5|2, sheet 1 back: 3|4]`,
/// i.e. pages `8|1`, `2|7`, `6|3`, `4|5`.
pub fn booklet_sides(page_count: usize) -> Vec<BookletSide> {
    let padded = padded_page_count(page_count);
    let sheets = padded / 4;
    let mut sides: Vec<BookletSide> = Vec::with_capacity(sheets.saturating_mul(2));
    let page = |index: usize| -> Option<usize> {
        if index < page_count {
            Some(index)
        } else {
            None
        }
    };
    for sheet in 0..sheets {
        // Front side of this physical sheet: outermost pages on the outside.
        let front_left = padded - 1 - 2 * sheet;
        let front_right = 2 * sheet;
        sides.push(BookletSide {
            sheet,
            front: true,
            left: page(front_left),
            right: page(front_right),
        });
        // Back side of this physical sheet: facing inner pages.
        let back_left = 2 * sheet + 1;
        let back_right = padded - 2 - 2 * sheet;
        sides.push(BookletSide {
            sheet,
            front: false,
            left: page(back_left),
            right: page(back_right),
        });
    }
    sides
}

/// Creep compensation for a **physical** sheet of a booklet.
///
/// `sheet` is clamped to `total_sheets - 1` (the innermost physical sheet) and `total_sheets` is
/// the number of **physical** sheets (`padded_pages / 4`). Returns `(left_x_shift, right_x_shift)`
/// with `left +`, `right -` (toward the spine): the outermost sheet (`sheet == 0`) is not shifted
/// and the innermost sheet is shifted by `±creep_pt`, linearly in between. Fewer than two physical
/// sheets, a zero/negative/non-finite `creep_pt`, or a non-finite input yields `(0.0, 0.0)`.
pub fn booklet_creep_offset(sheet: usize, total_sheets: usize, creep_pt: f32) -> (f32, f32) {
    if total_sheets <= 1 || !creep_pt.is_finite() || creep_pt == 0.0 {
        return (0.0, 0.0);
    }
    let last = total_sheets - 1;
    let index = sheet.min(last);
    if index == 0 {
        return (0.0, 0.0);
    }
    let factor = index as f32 / last as f32;
    let shift = creep_pt * factor;
    (shift, -shift)
}

/// Creep compensation for an **output side** (convenience wrapper for renderers that iterate
/// `side_index in 0..total_sides`).
///
/// Front and back of the same physical sheet receive the same shift: `side_index / 2` is the
/// physical sheet and `total_sides.div_ceil(2)` the physical sheet count.
pub fn booklet_creep_for_side(side_index: usize, total_sides: usize, creep_pt: f32) -> (f32, f32) {
    if total_sides == 0 || !creep_pt.is_finite() || creep_pt == 0.0 {
        return (0.0, 0.0);
    }
    let physical_total = total_sides.div_ceil(2);
    let physical_sheet = side_index.min(total_sides.saturating_sub(1)) / 2;
    booklet_creep_offset(physical_sheet, physical_total, creep_pt)
}

/// Facing-page pairs for the spread preview: `(left_page, right_page)`, where `right_page` is
/// `None` when the document has an odd number of pages and the final spread is a left-only page.
/// Pair 0 is pages 1 & 2 (indices `0` and `1`), so pair index == `active_page_idx / 2`.
/// An empty document has no pairs; a one-page document has `[(0, None)]`.
pub fn spread_pairs(page_count: usize) -> Vec<(usize, Option<usize>)> {
    let pages = effective_pages(page_count);
    let mut pairs: Vec<(usize, Option<usize>)> = Vec::with_capacity(pages.div_ceil(2));
    let mut left = 0usize;
    while left < pages {
        let right = if left + 1 < pages {
            Some(left + 1)
        } else {
            None
        };
        pairs.push((left, right));
        left += 2;
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    type SideTuple = (usize, bool, Option<usize>, Option<usize>);

    fn side_tuples(page_count: usize) -> Vec<SideTuple> {
        booklet_sides(page_count)
            .into_iter()
            .map(|side| (side.sheet, side.front, side.left, side.right))
            .collect()
    }

    #[test]
    fn pads_page_counts_to_multiples_of_four() {
        assert_eq!(padded_page_count(0), 0);
        assert_eq!(padded_page_count(1), 4);
        assert_eq!(padded_page_count(3), 4);
        assert_eq!(padded_page_count(4), 4);
        assert_eq!(padded_page_count(5), 8);
        assert_eq!(padded_page_count(8), 8);
        assert_eq!(padded_page_count(9), 12);
        assert_eq!(padded_page_count(12), 12);
        assert_eq!(
            padded_page_count(usize::MAX),
            MAX_BOOKLET_PAGES.div_ceil(4) * 4
        );
        assert_eq!(booklet_sheet_count(8), 2);
        assert_eq!(booklet_side_count(8), 4);
        assert_eq!(booklet_side_count(0), 0);
        assert_eq!(booklet_sides(0).len(), 0);
    }

    #[test]
    fn booklet_sides_orders_four_eight_and_twelve_pages() {
        assert_eq!(
            side_tuples(4),
            vec![
                (0, true, Some(3), Some(0)),  // 4 | 1
                (0, false, Some(1), Some(2)), // 2 | 3
            ]
        );
        assert_eq!(
            side_tuples(8),
            vec![
                (0, true, Some(7), Some(0)),  // 8 | 1
                (0, false, Some(1), Some(6)), // 2 | 7
                (1, true, Some(5), Some(2)),  // 6 | 3
                (1, false, Some(3), Some(4)), // 4 | 5
            ]
        );
        assert_eq!(
            side_tuples(12),
            vec![
                (0, true, Some(11), Some(0)),  // 12 | 1
                (0, false, Some(1), Some(10)), // 2 | 11
                (1, true, Some(9), Some(2)),   // 10 | 3
                (1, false, Some(3), Some(8)),  // 4 | 9
                (2, true, Some(7), Some(4)),   // 8 | 5
                (2, false, Some(5), Some(6)),  // 6 | 7
            ]
        );
    }

    #[test]
    fn booklet_sides_pads_short_documents_with_blanks() {
        // 1 page: cover on the right of side 0; everything else blank.
        assert_eq!(
            side_tuples(1),
            vec![(0, true, None, Some(0)), (0, false, None, None),]
        );
        // 5 pages -> padded to 8: pages 6-8 are blank.
        assert_eq!(
            side_tuples(5),
            vec![
                (0, true, None, Some(0)),
                (0, false, Some(1), None),
                (1, true, None, Some(2)),
                (1, false, Some(3), Some(4)),
            ]
        );
        // 7 pages -> padded to 8: only the outer-left back side is blank.
        assert_eq!(
            side_tuples(7),
            vec![
                (0, true, None, Some(0)),
                (0, false, Some(1), Some(6)),
                (1, true, Some(5), Some(2)),
                (1, false, Some(3), Some(4)),
            ]
        );
        // 3 pages -> padded to 4: page 4 is blank.
        assert_eq!(
            side_tuples(3),
            vec![(0, true, None, Some(0)), (0, false, Some(1), Some(2)),]
        );
    }

    #[test]
    fn every_page_appears_exactly_once_and_side_index_matches_sheet_and_front() {
        for page_count in [4usize, 5, 6, 7, 8, 9, 12, 13, 16] {
            let sides = booklet_sides(page_count);
            assert_eq!(
                sides.len(),
                booklet_side_count(page_count),
                "side count for {}",
                page_count
            );
            let mut seen: Vec<usize> = sides
                .iter()
                .flat_map(|side| [side.left, side.right])
                .flatten()
                .collect();
            seen.sort_unstable();
            let expected: Vec<usize> = (0..page_count).collect();
            assert_eq!(seen, expected, "page coverage for {}", page_count);
            for (index, side) in sides.iter().enumerate() {
                assert_eq!(side.sheet, index / 2, "physical sheet for side {}", index);
                assert_eq!(side.front, index % 2 == 0, "front flag for side {}", index);
                assert_eq!(index, side.sheet * 2 + if side.front { 0 } else { 1 });
            }
        }
    }

    #[test]
    fn creep_grows_linearly_from_outermost_to_innermost_sheet() {
        // One physical sheet: no creep.
        assert_eq!(booklet_creep_offset(0, 0, 2.0), (0.0, 0.0));
        assert_eq!(booklet_creep_offset(0, 1, 2.0), (0.0, 0.0));
        // Two physical sheets: outer 0, inner full creep.
        assert_eq!(booklet_creep_offset(0, 2, 1.0), (0.0, 0.0));
        assert_eq!(booklet_creep_offset(1, 2, 1.0), (1.0, -1.0));
        // Three physical sheets: 0, half, full creep; values are clamped for out-of-range sheets.
        let (l0, r0) = booklet_creep_offset(0, 3, 0.6);
        let (l1, r1) = booklet_creep_offset(1, 3, 0.6);
        let (l2, r2) = booklet_creep_offset(2, 3, 0.6);
        assert_eq!((l0, r0), (0.0, 0.0));
        assert!((l1 - 0.3).abs() < 1e-6 && (r1 + 0.3).abs() < 1e-6);
        assert!((l2 - 0.6).abs() < 1e-6 && (r2 + 0.6).abs() < 1e-6);
        // Left shifts right (+), right shifts left (-); the pair always sums to zero.
        assert!(l1 > 0.0 && r1 < 0.0 && (l1 + r1).abs() < 1e-6);
        assert_eq!(booklet_creep_offset(99, 3, 0.6), (l2, r2));
        // Zero / non-finite creep settings are no-ops.
        assert_eq!(booklet_creep_offset(2, 3, 0.0), (0.0, 0.0));
        assert_eq!(booklet_creep_offset(2, 3, f32::NAN), (0.0, 0.0));
        assert_eq!(booklet_creep_offset(2, 3, f32::INFINITY), (0.0, 0.0));
    }

    #[test]
    fn creep_for_side_matches_physical_sheet_and_front_back_agree() {
        // 8 pages -> 4 sides / 2 physical sheets: sides 0,1 are the outer sheet; 2,3 the inner.
        for side in 0..4usize {
            let by_side = booklet_creep_for_side(side, 4, 1.0);
            let by_sheet = booklet_creep_offset(side / 2, 2, 1.0);
            assert_eq!(by_side, by_sheet, "side {}", side);
        }
        assert_eq!(booklet_creep_for_side(0, 4, 1.0), (0.0, 0.0));
        assert_eq!(booklet_creep_for_side(1, 4, 1.0), (0.0, 0.0));
        assert_eq!(booklet_creep_for_side(2, 4, 1.0), (1.0, -1.0));
        assert_eq!(booklet_creep_for_side(3, 4, 1.0), (1.0, -1.0));

        // 12 pages -> 6 sides / 3 physical sheets.
        assert_eq!(booklet_creep_for_side(0, 6, 0.9), (0.0, 0.0));
        assert_eq!(booklet_creep_for_side(1, 6, 0.9), (0.0, 0.0));
        assert!((booklet_creep_for_side(2, 6, 0.9).0 - 0.45).abs() < 1e-6);
        assert!((booklet_creep_for_side(3, 6, 0.9).0 - 0.45).abs() < 1e-6);
        assert_eq!(booklet_creep_for_side(4, 6, 0.9), (0.9, -0.9));
        assert_eq!(booklet_creep_for_side(5, 6, 0.9), (0.9, -0.9));
        // Degenerate inputs are no-ops.
        assert_eq!(booklet_creep_for_side(0, 0, 1.0), (0.0, 0.0));
        assert_eq!(booklet_creep_for_side(5, 2, 1.0), (0.0, 0.0));
    }

    #[test]
    fn spread_pairs_are_consecutive_with_optional_trailing_blank() {
        assert!(spread_pairs(0).is_empty());
        assert_eq!(spread_pairs(1), vec![(0, None)]);
        assert_eq!(spread_pairs(2), vec![(0, Some(1))]);
        assert_eq!(spread_pairs(3), vec![(0, Some(1)), (2, None)]);
        assert_eq!(spread_pairs(4), vec![(0, Some(1)), (2, Some(3))]);
        assert_eq!(spread_pairs(5), vec![(0, Some(1)), (2, Some(3)), (4, None)]);
        assert_eq!(
            spread_pairs(8),
            vec![(0, Some(1)), (2, Some(3)), (4, Some(5)), (6, Some(7))]
        );
        // Pair index p corresponds to active_page_idx / 2; every page appears once.
        for page_count in [1usize, 2, 3, 4, 5, 8, 9, 12] {
            let pairs = spread_pairs(page_count);
            let mut seen: Vec<usize> = pairs
                .iter()
                .flat_map(|&(left, right)| std::iter::once(left).chain(right))
                .collect();
            seen.sort_unstable();
            assert_eq!(seen, (0..page_count).collect::<Vec<_>>());
            for (pair_index, &(left, _)) in pairs.iter().enumerate() {
                assert_eq!(left, pair_index * 2);
                assert_eq!(left / 2, pair_index);
            }
        }
    }
}
