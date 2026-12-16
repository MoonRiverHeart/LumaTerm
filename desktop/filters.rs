use crate::{
    terminal::{LEVELS, Line},
    widgets::*,
};
use anyhow::{Result, bail, ensure};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use regex::{Regex, RegexBuilder};

pub fn clock(row: &Line) -> String {
    if row.lane > 1 {
        format!("{} · {}", row.lane, &row.time[..5])
    } else {
        row.time.clone()
    }
}
pub fn label(bits: usize) -> String {
    match bits.count_ones() {
        0 => "全部级别  ▾".into(),
        1 => format!("{}  ▾", LEVELS[bits.trailing_zeros() as usize]),
        n => format!("已选 {n} 级  ▾"),
    }
}
pub fn levels(ui: &mut luma_ui::Ui, r: R, bits: &mut usize) -> bool {
    let old = *bits;
    let width = ((r.w + 5.) / 6.).min(106.);
    for (i, label) in std::iter::once("全部").chain(LEVELS).enumerate() {
        let b = if i == 0 { 0 } else { 1 << (i - 1) };
        if button(
            ui,
            R::new(r.x + i as f32 * width, r.y, width - 5., r.h),
            label,
            if *bits & b != 0 || (*bits == 0 && b == 0) {
                4
            } else {
                0
            },
        ) {
            *bits = if b == 0 { 0 } else { *bits ^ b };
            if *bits == 31 {
                *bits = 0;
            }
        }
    }
    old != *bits
}
pub fn pattern(s: &str, regex: bool) -> Result<Option<Regex>> {
    if s.is_empty() {
        return Ok(None);
    }
    let source = if regex { s.into() } else { regex::escape(s) };
    Ok(Some(
        RegexBuilder::new(&source)
            .case_insensitive(true)
            .size_limit(1 << 20)
            .build()
            .map_err(|_| anyhow::anyhow!("正则表达式无效"))?,
    ))
}
fn boundary(input: &str, end: bool) -> Result<Option<String>> {
    let s = input.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let suffix = if end { ":59" } else { ":00" };
    if let Ok(day) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Ok(Some(format!(
            "{day} {}",
            if end { "23:59:59" } else { "00:00:00" }
        )));
    }
    for fmt in ["%H:%M", "%H:%M:%S"] {
        if let Ok(t) = NaiveTime::parse_from_str(s, fmt) {
            return Ok(Some(if fmt.ends_with('M') {
                format!("{}{suffix}", t.format("%H:%M"))
            } else {
                t.to_string()
            }));
        }
        if let Ok(t) = NaiveDateTime::parse_from_str(s, &format!("%Y-%m-%d {fmt}")) {
            return Ok(Some(if fmt.ends_with('M') {
                format!("{}{suffix}", t.format("%Y-%m-%d %H:%M"))
            } else {
                t.to_string()
            }));
        }
    }
    bail!("时间格式示例  09:30  或  2026-12-17 09:30")
}
pub struct Range {
    from: String,
    to: String,
    clock: bool,
}
impl Range {
    pub fn new(from: &str, to: &str) -> Result<Self> {
        let a = boundary(from, false)?;
        let b = boundary(to, true)?;
        let clock = a.as_ref().or(b.as_ref()).is_some_and(|t| t.len() == 8);
        if let (Some(a), Some(b)) = (&a, &b) {
            ensure!(a.len() == b.len(), "起止时间请使用相同的日期格式");
            ensure!(clock || a <= b, "结束时间早于开始时间");
        }
        Ok(Self {
            from: a.unwrap_or_default(),
            to: b.unwrap_or_else(|| "~".into()),
            clock,
        })
    }
    pub fn accepts(&self, time: &str) -> bool {
        let t = if self.clock {
            time.rsplit(' ').next().unwrap_or("")
        } else {
            time
        };
        if self.from > self.to {
            t >= self.from.as_str() || t <= self.to.as_str()
        } else {
            t >= self.from.as_str() && t <= self.to.as_str()
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inclusive_dates_and_cross_midnight() {
        let span = Range::new("23:20", "01:10").unwrap();
        assert!(span.accepts("2026-12-17 01:10:59"));
        assert!(!span.accepts("12:59:00"));
        let span = Range::new("2026-12-16", "2026-12-17 12:00").unwrap();
        assert!(span.accepts("2026-12-17 12:00:59"));
        assert!(Range::new("2026-12-18", "2026-12-17").is_err());
    }
}
