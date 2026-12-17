// Live output, folding, filtering and eviction all change the row count.
// Keep a stable line ID at the top while reading instead of a distance from
// the tail. Only explicit navigation should move a paused viewport.
use crate::{
    terminal::{Journal, Line},
    wrapping::{Layout, Piece},
};
use regex::{Regex, RegexBuilder};
use std::cell::RefCell;
use std::{
    collections::{HashSet, VecDeque},
    rc::Rc,
};

#[derive(Default)]
pub struct Reading {
    pub top: Option<u64>,
    pub offset: usize,
    pub breaks: crate::wrapping::Breaks,
    context: usize,
    pub hit: Option<u64>,
    pub step: i32,
    pub page: i32,
    pub resume_filter: Option<(String, usize)>,
    cache: Option<Search>,
    snapshot: Option<Snapshot>,
    pub paused: Option<u64>,
    pub issue: Option<u64>,
}
struct Snapshot {
    last: Option<u64>,
    query: String,
    regex: bool,
    filter: usize,
    only: bool,
    folded: usize,
    result: Rc<Results>,
}
struct Search {
    query: String,
    regex: bool,
    filter: usize,
    pattern: Result<Option<Regex>, regex::Error>,
    hits: VecDeque<u64>,
    scanned: u64,
}
pub struct Results {
    pub layout: RefCell<Layout>,
    pub rows: Vec<usize>,
    pub pattern: Option<Regex>,
    pub hits: Vec<u64>,
}
impl Search {
    fn new(query: &str, regex: bool, filter: usize) -> Self {
        let pattern = if query.is_empty() {
            Ok(None)
        } else {
            let source = if regex {
                query.to_owned()
            } else {
                regex::escape(query)
            };
            RegexBuilder::new(&source)
                .size_limit(1024 * 1024)
                .case_insensitive(true)
                .build()
                .map(Some)
        };
        Self {
            query: query.into(),
            regex,
            filter,
            pattern,
            hits: VecDeque::new(),
            scanned: 0,
        }
    }
    fn update(&mut self, rows: &VecDeque<Line>) -> Result<(), regex::Error> {
        let pattern = self.pattern.as_ref().map_err(Clone::clone)?;
        let Some(first) = rows.front() else {
            return Ok(());
        };
        while self.hits.front().is_some_and(|id| *id < first.id) {
            self.hits.pop_front();
        }
        // The first row may be a retained heading with evicted output.
        if let Some(second) = rows.get(1) {
            let keep = usize::from(self.hits.front() == Some(&first.id));
            while self.hits.get(keep).is_some_and(|id| *id < second.id) {
                self.hits.remove(keep);
            }
        }
        let start = rows.partition_point(|r| r.id <= self.scanned);
        for row in rows.iter().skip(start) {
            if (self.filter == 0 || (!row.heading && self.filter & (1 << row.level) != 0))
                && pattern.as_ref().is_none_or(|re| re.is_match(&row.text))
            {
                self.hits.push_back(row.id);
            }
            self.scanned = row.id;
        }
        Ok(())
    }
}
impl Journal {
    pub fn all_folded(&self) -> bool {
        !self.headings.is_empty() && self.folded.len() == self.headings.len()
    }
    pub fn toggle_groups(&mut self) {
        if self.all_folded() {
            self.folded.clear();
        } else {
            self.folded = self.headings.iter().copied().collect();
        }
        self.read.snapshot = None;
        self.read.hit = None;
        self.read.issue = None;
        self.read.context = 0;
        if let Some(id) = self.read.top
            && let Ok(i) = self.rows.binary_search_by_key(&id, |r| r.id)
        {
            self.read.top = Some(self.rows[i].unit);
            self.read.offset = crate::wrapping::LABEL_OFFSET;
        }
    }
    pub fn follow(&mut self) {
        self.read.top = None;
        self.read.offset = 0;
        self.read.context = 0;
        self.read.paused = None;
        self.read.issue = None;
        self.read.hit = None;
        self.read.step = 0;
        self.read.page = 0;
    }
    pub fn change_filter(&mut self) {
        self.follow();
        self.read.resume_filter = None;
    }
    pub fn toggle_follow(&mut self) {
        if self.read.paused.is_some() || self.read.top.is_some() {
            self.follow();
            self.selected = None;
            self.reveal = true;
        } else {
            self.read.paused = Some(self.rows.back().map_or(0, |r| r.id));
        }
    }
    pub fn visible_while_paused<'a>(&self, visible: &'a [usize]) -> &'a [usize] {
        if let Some(last) = self.read.paused {
            &visible[..visible.partition_point(|&i| self.rows[i].id <= last)]
        } else {
            visible
        }
    }
    pub fn paused_count(&self) -> u64 {
        let end = self.rows.back().map_or(0, |r| r.id);
        end.saturating_sub(self.read.paused.unwrap_or(end))
    }
    /// Navigate problems in either direction, independent of active search.
    pub fn problem(&mut self, reverse: bool) -> bool {
        let anchor = self.read.issue.or(self.read.hit);
        let mut rows = self
            .rows
            .iter()
            .filter(|r| !r.heading && matches!(r.level, 1 | 2));
        let found = if reverse {
            rows.clone()
                .rfind(|r| anchor.is_none_or(|id| r.id < id))
                .or_else(|| rows.next_back())
        } else {
            rows.clone()
                .find(|r| anchor.is_none_or(|id| r.id > id))
                .or_else(|| rows.next())
        };
        let Some((id, unit)) = found.map(|r| (r.id, r.unit)) else {
            return false;
        };
        if !self.query.is_empty() || self.filter != 0 {
            self.read.resume_filter = Some((
                std::mem::take(&mut self.query),
                std::mem::take(&mut self.filter),
            ));
        }
        self.follow();
        self.read.issue = Some(id);
        self.read.top = Some(id);
        self.folded.remove(&unit);
        self.selected = Some(unit);
        self.peek = None;
        self.reveal = true;
        true
    }
    pub fn results(&mut self, only: bool) -> Result<Rc<Results>, regex::Error> {
        let last = self.rows.back().map(|r| r.id);
        if let Some(c) = &self.read.snapshot
            && c.last == last
            && c.only == only
            && c.filter == self.filter
            && c.query == self.query
            && c.regex == self.regex
            && c.folded == self.folded.len()
        {
            return Ok(c.result.clone());
        }
        let result = Rc::new(self.compute_results(only)?);
        self.read.snapshot = Some(Snapshot {
            last,
            query: self.query.clone(),
            regex: self.regex,
            filter: self.filter,
            only,
            folded: self.folded.len(),
            result: result.clone(),
        });
        Ok(result)
    }
    fn compute_results(&mut self, only: bool) -> Result<Results, regex::Error> {
        if self.query.is_empty() && self.filter == 0 {
            self.read.cache = None;
            let rows = if self.folded.is_empty() {
                (0..self.rows.len()).collect()
            } else {
                self.rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.starts_group() || !self.folded.contains(&r.unit))
                    .map(|(i, _)| i)
                    .collect()
            };
            return Ok(Results {
                layout: Default::default(),
                rows,
                pattern: None,
                hits: Vec::new(),
            });
        }
        if self.read.cache.as_ref().is_none_or(|s| {
            s.query != self.query || s.regex != self.regex || s.filter != self.filter
        }) {
            self.read.cache = Some(Search::new(&self.query, self.regex, self.filter));
        }
        let cache = self.read.cache.as_mut().unwrap();
        cache.update(&self.rows)?;
        let hits: Vec<_> = cache.hits.iter().copied().collect();
        let first = self.rows.front().map_or(0, |r| r.id);
        let last = self.rows.back().map_or(0, |r| r.id);
        let positions = hits.iter().map(|&id| {
            if id == first {
                0
            } else {
                self.rows.len() - 1 - (last - id) as usize
            }
        });
        let rows = if only && self.folded.is_empty() {
            positions.collect()
        } else {
            let units: HashSet<_> = positions.map(|i| self.rows[i].unit).collect();
            self.rows
                .iter()
                .enumerate()
                .filter(|(_, r)| {
                    if !units.contains(&r.unit) {
                        return false;
                    }
                    if self.folded.contains(&r.unit) {
                        return r.starts_group();
                    }
                    if only {
                        return hits.binary_search(&r.id).is_ok();
                    }
                    r.heading || self.filter == 0 || self.filter & (1 << r.level) != 0
                })
                .map(|(i, _)| i)
                .collect()
        };
        Ok(Results {
            layout: Default::default(),
            rows,
            hits,
            pattern: cache.pattern.clone()?,
        })
    }
    pub fn find_next(&mut self, reverse: bool) {
        if !self.query.is_empty() || self.filter > 0 {
            self.read.issue = None;
            self.read.paused = None;
            self.read.step += if reverse { -1 } else { 1 };
        }
    }
    pub fn seek_hit(&mut self, res: &Results, cap: usize) {
        let step = std::mem::take(&mut self.read.step);
        if step == 0 || res.hits.is_empty() {
            return;
        }
        let n = res.hits.len() as i64;
        let origin = self
            .read
            .hit
            .and_then(|id| res.hits.binary_search(&id).ok())
            .map_or(if step > 0 { -1 } else { 0 }, |i| i as i64);
        let hit = res.hits[(origin + step as i64).rem_euclid(n) as usize];
        if let Ok(idx) = self.rows.binary_search_by_key(&hit, |r| r.id) {
            self.folded.remove(&self.rows[idx].unit);
            self.selected = Some(self.rows[idx].unit);
            self.peek = None;
            self.reveal = true;
            self.read.hit = Some(hit);
            self.read.top = Some(hit);
            self.read.offset = res
                .pattern
                .as_ref()
                .and_then(|re| re.find(&self.rows[idx].text))
                .map_or(0, |m| m.start());
            self.read.context = cap / 3;
        }
    }
    #[cfg(test)]
    pub fn first_row(&mut self, visible: &[usize], cap: usize, delta: isize) -> usize {
        let mut layout = Layout::default();
        layout.update(80, visible.iter().map(|&i| (i, self.rows[i].text.as_str())));
        self.first_piece(&layout.parts, cap, delta)
    }
    pub fn first_piece(&mut self, visible: &[Piece], cap: usize, delta: isize) -> usize {
        let max = visible.len().saturating_sub(cap);
        let context = std::mem::take(&mut self.read.context);
        let top = self.read.top.map_or(max, |id| {
            let pos = visible.partition_point(|part| {
                let current = self.rows[part.index].id;
                current < id
                    || (current == id
                        && (part.is_label()
                            || (part.start <= self.read.offset
                                && self.read.offset != crate::wrapping::LABEL_OFFSET)))
            });
            let matched = pos > 0 && self.rows[visible[pos - 1].index].id == id;
            (pos - usize::from(matched))
                .saturating_sub(context)
                .min(max)
        });
        let page = std::mem::take(&mut self.read.page);
        let step = delta
            .saturating_add((page as isize).saturating_mul(cap.saturating_sub(1).max(1) as isize));
        let first = top.saturating_add_signed(step).min(max);
        if first == max && step > 0 && self.read.paused.is_none() {
            self.follow();
        } else if let Some(part) = visible.get(first)
            && (self.read.top.is_some() || first < max)
        {
            self.read.top = Some(self.rows[part.index].id);
            self.read.offset = part.start;
        }
        first
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scrolling_and_search_anchor_continuations_by_byte() {
        let mut log = Journal::default();
        log.record("abcdefg考试xyz".into());
        log.record("end".into());
        log.query = "考试".into();
        let results = log.results(false).unwrap();
        let mut layout = Layout::default();
        layout.update(
            4,
            results.rows.iter().map(|&i| (i, log.rows[i].text.as_str())),
        );
        log.find_next(false);
        log.seek_hit(&results, 2);
        assert_eq!(log.first_piece(&layout.parts, 2, 0), 2);
        assert_eq!(log.read.offset, 7);
        assert_eq!(log.first_piece(&layout.parts, 2, -1), 1);
        assert_eq!(log.read.offset, 4);
        log.record("a考试".into());
        layout.update(
            3,
            log.rows
                .iter()
                .enumerate()
                .map(|(i, r)| (i, r.text.as_str())),
        );
        assert_eq!(log.first_piece(&layout.parts, 2, 0), 1);
        assert_eq!(log.read.offset, 3);
        log.navigate("\x1b[H");
        assert_eq!(log.first_piece(&layout.parts, 2, 0), 0);
    }
    #[test]
    fn filtered_new_output_keeps_the_top_line_until_follow() {
        let mut j = Journal::default();
        j.query = "match".into();
        for i in 0..10 {
            j.record(format!("match {i}"));
        }
        let visible = j.results(true).unwrap().rows.clone();
        assert_eq!(j.first_row(&visible, 3, -2), 5);
        j.record("unrelated".into());
        j.record("match 10".into());
        let visible = j.results(true).unwrap().rows.clone();
        assert_eq!(j.first_row(&visible, 3, 0), 5);
        j.follow();
        assert_eq!(j.first_row(&visible, 3, 0), 8);
    }
    #[test]
    fn hit_navigation_wraps_and_survives_eviction() {
        let mut j = Journal::default();
        j.query = "needle".into();
        j.command("a");
        j.record("needle 1".into());
        j.command("b");
        j.record("NEEDLE 2".into());
        let r = j.results(false).unwrap();
        for (back, id) in [(false, 2), (true, 4), (false, 2)] {
            j.find_next(back);
            j.seek_hit(&r, 3);
            assert_eq!(j.read.hit, Some(id));
        }
        for _ in 0..4999 {
            j.record("noise".into());
        }
        j.record("needle 3".into());
        let r = j.results(true).unwrap();
        assert_eq!(r.hits, [5004]);
        assert_eq!(r.rows, [4999]);
        j.find_next(false);
        j.seek_hit(&r, 3);
        assert_eq!(j.read.hit, Some(5004));
    }

    #[test]
    fn one_long_command_keeps_its_heading_and_evicts_old_hits() {
        let mut log = Journal::default();
        log.command("task");
        log.record("task early".into());
        log.query = "task".into();
        assert_eq!(log.results(true).unwrap().hits, [1, 2]);
        for n in 0..12_000 {
            log.record(format!("line {n}"));
        }
        log.record("task final".into());
        assert_eq!(log.title(), "task");
        assert!(log.truncated);
        assert_eq!(log.rows.len(), 5000);
        assert!(!log.contains(2));
        assert!(log.contains(1));
        let r = log.results(true).unwrap();
        assert_eq!(r.hits, [1, 12003]);
        assert_eq!(r.rows, [0, 4999]);
        log.jump = Some(1);
        assert!(log.locate(&r.rows));
        assert_eq!(log.selected, Some(1));
        log.command("next");
        for _ in 0..5001 {
            log.record("more".into());
        }
        assert_eq!(log.rows.front().unwrap().text, "next");
        assert!(!log.contains(1));
        log.query = "task".into();
        assert!(log.results(true).unwrap().hits.is_empty());
    }

    #[test]
    fn issues_skip_commands_wrap_and_leave_filters_recoverable() {
        let mut log = Journal::default();
        log.command("echo ERROR");
        log.record("INFO first".into());
        log.record("WARN network".into());
        log.record("ERROR timeout".into());
        log.folded.insert(1);
        log.query = "first".into();
        assert!(log.problem(false));
        assert_eq!(log.read.issue, Some(3));
        assert_eq!(log.read.resume_filter.as_ref().unwrap().0, "first");
        assert!(log.folded.is_empty());
        log.problem(true);
        assert_eq!(log.read.issue, Some(4));
        log.problem(false);
        assert_eq!(log.read.issue, Some(3));
        log.follow();
        assert!(log.read.issue.is_none());
    }
    #[test]
    fn cache_and_pause_track_new_output() {
        let mut log = Journal::default();
        log.record("INFO hello".into());
        let a = log.results(false).unwrap();
        assert!(Rc::ptr_eq(&a, &log.results(false).unwrap()));
        log.toggle_follow();
        log.record("WARN delayed".into());
        assert_eq!(log.paused_count(), 1);
        assert_eq!(log.counts, [1, 1, 0, 0, 0]);
        let b = log.results(false).unwrap();
        assert!(!Rc::ptr_eq(&a, &b));
        assert_eq!(log.visible_while_paused(&b.rows), [0]);
        log.toggle_follow();
        assert_eq!(log.visible_while_paused(&b.rows), [0, 1]);
    }
}

#[cfg(test)]
mod fold_tests {
    use super::*;
    use crate::terminal::DEFAULT_OUTPUT;
    #[test]
    fn implicit_groups_are_per_lane_and_never_change_text() {
        let mut log = Journal::default();
        log.enter(1);
        log.record("one".into());
        log.enter(2);
        log.record("two".into());
        log.enter(1);
        log.record("more".into());
        assert_eq!(log.headings, [1, 2]);
        assert_eq!(log.title(), DEFAULT_OUTPUT);
        assert_eq!(log.group_text(99).unwrap(), "one\nmore");
        assert_eq!(log.rows.len(), 3);
        log.command("echo ok");
        log.record("ok".into());
        log.toggle_groups();
        let collapsed = log.results(false).unwrap();
        assert_eq!(collapsed.rows, [0, 1, 3]);
        let mut layout = Layout::default();
        layout.live(
            32,
            &collapsed.rows,
            &log.rows,
            &mut log.read.breaks,
            &log.folded,
        );
        assert_eq!(layout.parts.len(), 3);
        assert!(layout.parts[0].is_label() && layout.parts[1].is_label());
        log.jump = Some(1);
        assert!(log.locate(&collapsed.rows));
        assert_eq!(log.results(false).unwrap().rows, [0, 1, 2, 3]);
        log.toggle_groups();
        log.toggle_groups();
        assert!(log.folded.is_empty());
        let all = log.results(false).unwrap();
        let mut expanded = Layout::default();
        expanded.live(32, &all.rows, &log.rows, &mut log.read.breaks, &log.folded);
        assert_eq!(expanded.parts.len(), 7);
        assert_eq!(log.first_piece(&expanded.parts, 2, 0), 0);
        assert_eq!(log.first_piece(&expanded.parts, 2, 1), 1);
        assert_eq!(log.first_piece(&expanded.parts, 2, 0), 1);
    }
    #[test]
    fn finding_a_filtered_hit_opens_only_its_group() {
        let mut log = Journal::default();
        log.command("first");
        log.record("WARN catch".into());
        log.command("second");
        log.record("WARN catch".into());
        log.filter = 2;
        log.query = "catch".into();
        log.toggle_groups();
        let hits = log.results(true).unwrap();
        assert_eq!(hits.rows, [0, 2]);
        assert_eq!(hits.hits, [2, 4]);
        log.find_next(false);
        log.seek_hit(&hits, 2);
        assert_eq!(log.read.hit, Some(2));
        assert_eq!(log.results(true).unwrap().rows, [1, 2]);
        assert!(log.folded.contains(&3));
    }
}
