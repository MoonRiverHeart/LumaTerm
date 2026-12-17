//! The viewport scrolls through visual rows. Commands, hits, copy and export
//! still address whole logical records. Ranges point into the original UTF-8.
pub use luma_ui::rich::ranges;
use luma_ui::rich::split;
use luma_ui::{Color, Painter, Rect};
use std::{
    collections::{HashMap, VecDeque},
    ops::Range,
};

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
            let text = crate::command::display(&row.text, row.heading);
            if text.len() > columns && !text.is_ascii() {
                let parts = cache
                    .ranges
                    .entry(row.id)
                    .or_insert_with(|| ranges(text, columns).into_boxed_slice());
                for part in parts.iter() {
                    self.add(index, part.clone());
                }
            } else {
                split(text, columns, |r| self.add(index, r));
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

#[cfg(test)]
mod tests {
    use super::*;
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
