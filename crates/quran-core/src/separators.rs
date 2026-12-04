//! Where a mushaf page gets its dashed separators: after every fifth printed line.

use crate::mushaf_layout::{Item, PageBlock};

/// Lines of the same surah in a row on a page before a separator may split them.
const MIN_RUN: usize = 6;
/// The opening pages (Al-Fatiha, Al-Baqarah's start) are centred and short: none there.
const FIRST_PAGES: u16 = 2;
/// Al-Layl to An-Nas: short surahs, none there.
const LAST_SURAHS: u16 = 92;

/// The items of `block` after which a separator goes: a line whose printed number is a multiple of five,
/// followed by the next printed line of the same surah, in a run of at least [`MIN_RUN`] such lines (so never
/// beside a banner or Bismillah, nor at a surah's end); none on the first two pages nor from Al-Layl on.
pub fn gaps(block: &PageBlock) -> Vec<usize> {
    if block.page.is_some_and(|p| p <= FIRST_PAGES) {
        return Vec::new();
    }
    let line = |i: usize| match block.items.get(i)? {
        Item::Line { line, cells, .. } => {
            let surah = |c: Option<&crate::mushaf_layout::WordCell>| c?.location.split(':').next()?.parse::<u16>().ok();
            Some((*line, surah(cells.first())?, surah(cells.last())?)).filter(|&(_, s, _)| s < LAST_SURAHS)
        }
        _ => None,
    };
    let follows = |i: usize| matches!((line(i), line(i + 1)), (Some((a, _, s)), Some((b, t, _))) if b == a + 1 && s == t);
    let mut out = Vec::new();
    let mut i = 0;
    while i < block.items.len() {
        let start = i;
        while follows(i) {
            i += 1;
        }
        if line(start).is_some() && i + 1 - start >= MIN_RUN {
            out.extend((start..i).filter(|&k| line(k).is_some_and(|(n, ..)| n % 5 == 0)));
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mushaf_layout::{LineAlign, WordCell};

    enum Row {
        L(u16, u16),
        H(u16),
        B(u16),
    }
    use Row::*;

    fn page(rows: &[Row]) -> PageBlock {
        page_at(3, rows)
    }

    fn page_at(number: u16, rows: &[Row]) -> PageBlock {
        let cell = |s: u16| WordCell { location: format!("{s}:1:1"), ..Default::default() };
        let items = rows
            .iter()
            .map(|r| match *r {
                L(line, s) => Item::Line { line, cells: vec![cell(s), cell(s)], align: LineAlign::Justify },
                H(chapter) => Item::SurahHeader { chapter },
                B(chapter) => Item::Bismillah { chapter },
            })
            .collect();
        PageBlock { page: Some(number), items, verse_keys: Vec::new() }
    }

    fn lines(s: u16, range: std::ops::RangeInclusive<u16>) -> Vec<Row> {
        range.map(|n| L(n, s)).collect()
    }

    /// Printed line numbers after which a separator goes.
    fn after(rows: Vec<Row>) -> Vec<u16> {
        let block = page(&rows);
        gaps(&block)
            .into_iter()
            .map(|i| match block.items[i] {
                Item::Line { line, .. } => line,
                _ => panic!("a separator beside a non-line"),
            })
            .collect()
    }

    fn concat(parts: Vec<Vec<Row>>) -> Vec<Row> {
        parts.into_iter().flatten().collect()
    }

    #[test]
    fn a_full_page_has_two() {
        assert_eq!(after(lines(2, 1..=15)), [5, 10]);
    }

    #[test]
    fn none_on_the_first_two_pages() {
        // Al-Fatiha on lines 2-8, Al-Baqarah's start on lines 3-8: long enough runs, but the opening pages have none.
        assert!(gaps(&page_at(1, &concat(vec![vec![H(1)], lines(1, 2..=8)]))).is_empty());
        assert!(gaps(&page_at(2, &concat(vec![vec![H(2), B(2)], lines(2, 3..=8)]))).is_empty());
        assert_eq!(after(concat(vec![vec![H(2), B(2)], lines(2, 3..=8)])), [5]);
    }

    #[test]
    fn none_from_al_layl_on() {
        assert_eq!(after(concat(vec![lines(91, 1..=10), vec![H(92), B(92)], lines(92, 13..=15)])), [5]);
        assert_eq!(after(lines(92, 1..=15)), Vec::<u16>::new());
        assert_eq!(after(lines(114, 1..=15)), Vec::<u16>::new());
    }

    #[test]
    fn a_surah_starting_mid_page() {
        // Banner on line 5, Bismillah on 6: nothing beside them; the short run before has none.
        assert_eq!(after(concat(vec![lines(3, 1..=4), vec![H(4), B(4)], lines(4, 7..=15)])), [10]);
        // Banner on 10, Bismillah on 11: the gap after 10 is theirs.
        assert_eq!(after(concat(vec![lines(3, 1..=9), vec![H(4), B(4)], lines(4, 12..=15)])), [5]);
    }

    #[test]
    fn none_at_a_surahs_end() {
        assert_eq!(after(concat(vec![lines(3, 1..=5), vec![H(4), B(4)], lines(4, 8..=15)])), [10]);
        assert_eq!(after(concat(vec![lines(3, 1..=10), vec![H(4), B(4)], lines(4, 13..=15)])), [5]);
        // Two surahs on lines in a row (no banner between): not split either.
        assert_eq!(after(concat(vec![lines(8, 1..=10), lines(9, 11..=15)])), [5]);
    }

    #[test]
    fn a_page_of_fourteen_lines_counts_the_printed_numbers() {
        // The banner of line 15 went to the next page.
        assert_eq!(after(lines(5, 1..=14)), [5, 10]);
        // The banner of line 1 stayed on the page before: lines 2-15.
        assert_eq!(after(lines(5, 2..=15)), [5, 10]);
    }

    #[test]
    fn a_run_of_fewer_than_six_lines_has_none() {
        let rows = concat(vec![vec![H(80), B(80)], lines(80, 3..=7), vec![H(81)], lines(81, 9..=9), vec![H(82), B(82)], lines(82, 12..=15)]);
        assert_eq!(after(rows), Vec::<u16>::new());
        assert_eq!(after(concat(vec![vec![H(80), B(80)], lines(80, 3..=7), vec![H(81), B(81)], lines(81, 10..=15)])), [10]);
        // A gap in the numbering (a verse-range view) ends a run.
        assert_eq!(after(concat(vec![lines(2, 1..=5), lines(2, 7..=12)])), [10]);
    }
}
