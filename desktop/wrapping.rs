//! The viewport scrolls through visual rows. Commands, hits, copy and export
//! still address whole logical records. Ranges point into the original UTF-8.
use luma_ui::{Color, Painter, Rect};
use std::{
    collections::{HashMap, VecDeque},
    ops::Range,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

// A real byte offset is always smaller than this dedicated anchor.
pub const LABEL_OFFSET: usize = usize::MAX;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub index: usize,
    pub start: usize,
    pub end: usize,
}

impl Piece {
    pub fn label(index: usize) -> Self {
        Self {
            index,
            start: LABEL_OFFSET,
            end: LABEL_OFFSET,
        }
    }
    pub fn is_label(self) -> bool {
        self.start == LABEL_OFFSET
    }
    pub fn range(self) -> Range<usize> {
        self.start..self.end
    }

    pub fn mark(self, p: &mut Painter, rect: Rect, len: usize, color: Color) {
        if self.start == 0 && self.end == len {
            return;
        }
        let above = if self.start == 0 { 4. } else { 0. };
        let below = if self.end == len { 4. } else { 0. };
        p.rounded(
            Rect::new(rect.x - 7., rect.y + above, 2., rect.h - above - below),
            0.,
            color,
        );
    }
}

// Grapheme boundaries for long non-ASCII lines are expensive to calculate
// on every incoming packet. Key by immutable line id and evict with the log.
#[derive(Default)]
pub struct Breaks {
    columns: usize,
    ranges: HashMap<u64, Box<[Range<usize>]>>,
}
impl Breaks {
    pub fn evict(&mut self, id: u64) {
        self.ranges.remove(&id);
    }
}
#[derive(Default)]
pub struct Layout {
    columns: usize,
    pub parts: Vec<Piece>,
}

impl Layout {
    /// A layout belongs to one immutable result set. Only the column count
    /// can change until the next query or new output.
    pub fn update<'a>(&mut self, columns: usize, lines: impl Iterator<Item = (usize, &'a str)>) {
        let columns = columns.max(1);
        if self.columns == columns {
            return;
        }
        self.columns = columns;
        self.parts.clear();
        self.parts.reserve(lines.size_hint().0);
        for (index, text) in lines {
            split(text, columns, |r| self.add(index, r));
        }
    }

    fn add(&mut self, index: usize, range: Range<usize>) {
        self.parts.push(Piece {
            index,
            start: range.start,
            end: range.end,
        });
    }

    pub fn live(
        &mut self,
        columns: usize,
        visible: &[usize],
        rows: &VecDeque<crate::terminal::Line>,
        cache: &mut Breaks,
        folded: &std::collections::HashSet<u64>,
    ) {
        let columns = columns.max(1);
        if self.columns == columns {
            return;
        }
        if columns != cache.columns {
            cache.columns = columns;
            cache.ranges.clear();
        }
        self.columns = columns;
        self.parts.clear();
        self.parts.reserve(visible.len());
        for &index in visible {
            let row = &rows[index];
            if row.starts_group() && !row.heading {
                self.parts.push(Piece::label(index));
                if folded.contains(&row.unit) {
                    continue;
                }
            }
            if row.text.len() > columns && !row.text.is_ascii() {
                let parts = cache
                    .ranges
                    .entry(row.id)
                    .or_insert_with(|| ranges(&row.text, columns).into_boxed_slice());
                for part in parts.iter() {
                    self.add(index, part.clone());
                }
            } else {
                split(&row.text, columns, |r| self.add(index, r));
            }
        }
    }

    pub fn position(&self, index: usize, offset: usize) -> usize {
        self.parts
            .partition_point(|part| {
                part.index < index || (part.index == index && part.start <= offset)
            })
            .saturating_sub(1)
    }
}

pub fn ranges(text: &str, columns: usize) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    split(text, columns.max(1), |range| lines.push(range));
    lines
}

fn split(text: &str, columns: usize, mut emit: impl FnMut(Range<usize>)) {
    // Most records are short and have no control characters. UTF-8 byte
    // length is an upper bound on their display width.
    if !text.as_bytes().contains(&b'\n') && !text.as_bytes().contains(&b'\t') {
        if text.len() <= columns {
            emit(0..text.len());
            return;
        }
        if text.is_ascii() {
            let mut start = 0;
            while start < text.len() {
                let mut end = (start + columns).min(text.len());
                if end < text.len()
                    && columns >= 16
                    && text.as_bytes()[end].is_ascii_alphanumeric()
                    && let Some(pos) = text[end - columns / 4..end].rfind([' ', ',', '/'])
                {
                    end = end - columns / 4 + pos + 1;
                }
                emit(start..end);
                start = end;
            }
            return;
        }
    }
    let mut base = 0;
    for line in text.split('\n') {
        let mut start = base;
        let mut used = 0;
        for (i, grapheme) in line.grapheme_indices(true) {
            let width = if grapheme == "\t" {
                4
            } else {
                grapheme.width()
            };
            if used > 0 && used + width > columns {
                emit(start..base + i);
                start = base + i;
                used = 0;
            }
            used += width;
        }
        emit(start..base + line.len());
        base += line.len() + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lines(s: &str, cols: usize) -> Vec<&str> {
        ranges(s, cols).into_iter().map(|r| &s[r]).collect()
    }

    #[test]
    fn no_phantom_rows_or_broken_graphemes() {
        assert_eq!(lines("123456", 3), ["123", "456"]);
        assert_eq!(lines("考试abc", 4), ["考试", "abc"]);
        assert_eq!(lines("e\u{301}👨‍💻考试", 3), ["e\u{301}👨‍💻", "考", "试"]);
        assert_eq!(lines("考", 1), ["考"]);
        assert_eq!(lines("12\t考", 4), ["12", "\t", "考"]);
        assert_eq!(lines("A\n\nB", 3), ["A", "", "B"]);
        assert_eq!(lines("", 3), [""]);
    }

    #[test]
    fn resize_keeps_original_record_and_byte() {
        let mut view = Layout::default();
        let data = [(1, "abc"), (7, "abcd考试efgh")];
        view.update(4, data.into_iter());
        assert_eq!(view.parts.len(), 4);
        let part = view.parts[2];
        assert_eq!(&data[1].1[part.range()], "考试");
        view.update(6, data.into_iter());
        assert_eq!(view.position(part.index, part.start), 1);
        assert_eq!(&data[1].1[view.parts[1].range()], "abcd考");
    }
}
