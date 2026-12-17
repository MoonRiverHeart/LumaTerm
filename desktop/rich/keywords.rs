//! Highlight only the original UTF-8 ranges. Neither automatic nor personal
//! rules rewrite output or alter the bytes used for search and copy.
use regex::Regex;
use std::{cmp::Reverse, collections::HashMap, ops::Range, sync::LazyLock};

pub const KEYWORD_STYLES: [&str; 4] = ["重点", "提示", "注意", "警告"];

#[derive(Clone, Default)]
pub struct Keywords {
    pattern: Option<Regex>,
    groups: HashMap<String, usize>,
}

impl Keywords {
    pub fn new(groups: &[String; 4]) -> Self {
        let mut words = HashMap::new();
        for (i, group) in groups.iter().enumerate() {
            for word in group
                .split([',', '，', '\n'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                words.entry(word.to_ascii_lowercase()).or_insert(i);
            }
        }
        if words.is_empty() {
            return Self::default();
        }
        // Leftmost, then longest, then the first group for duplicates.
        // Escape *after* sorting so metacharacters don't affect the order.
        let mut terms: Vec<_> = words.keys().collect();
        terms.sort_unstable_by_key(|s| Reverse(s.len()));
        let pattern = terms
            .into_iter()
            .map(|s| regex::escape(s))
            .collect::<Vec<_>>()
            .join("|");
        let pattern = regex::RegexBuilder::new(&pattern)
            .unicode(false)
            .case_insensitive(true)
            .build()
            .ok();
        Self {
            pattern,
            groups: words,
        }
    }

    pub(super) fn find<'a>(
        &'a self,
        line: &'a str,
    ) -> impl Iterator<Item = (Range<usize>, usize)> + 'a {
        self.pattern
            .iter()
            .flat_map(move |re| re.find_iter(line))
            .filter_map(|m| {
                let word = m.as_str();
                let style = self
                    .groups
                    .get(word)
                    .or_else(|| self.groups.get(&word.to_ascii_lowercase()))?;
                Some((m.range(), *style))
            })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Hint {
    Success,
    Failure,
    Warning,
    Tip,
    Link,
    Location,
    Measure,
}

// ASCII boundaries work even when a status or unit touches Chinese text.
// Recognize paths and URLs before looking for words inside their components.
static TERMS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?ix)
        (?P<url> (?-u:\b) (?:https?|ssh|ftp|file):// [^\s<>"'，。；！？]+ )
      | (?P<path> (?:[a-z]:[/\\]|\\\\|(?:\.\.?|~)?/) [^\s<>"'，。；！？]+ )
      | (?P<address> (?: \[[0-9a-f]*:[0-9a-f:]+\] | (?-u:\b) (?: localhost | (?: (?:25[0-5]|2[0-4][0-9]|[01]?[0-9]?[0-9]) \. ){3}
          (?:25[0-5]|2[0-4][0-9]|[01]?[0-9]?[0-9]) ) (?-u:\b) ) (?::[0-9]{1,5}(?-u:\b))? )
      | (?P<failure> (?-u:\b) (?:err(?:or)?|failed|fail(?:ure)?|fatal|panic|exception|denied|timeout|timed\ out|offline|disconnected|not\ (?:ready|connected|found)) (?-u:\b)
          | 失败|错误|异常|超时|拒绝|崩溃|离线|未连接|未完成|未通过|未就绪|未成功 )
      | (?P<success> (?-u:\b) (?:ok|success(?:ful(?:ly)?)?|ready|passed|done|completed?|connected|online|healthy) (?-u:\b)
          | 成功|完成|通过|就绪|已连接|已启动|在线 )
      | (?P<warning> (?-u:\b) (?:warn(?:ing)?|retry(?:ing)?|pending|deprecated|unstable|slow) (?-u:\b)
          | 告警|警告|重试|等待|已弃用|不稳定 )
      | (?P<tip> (?-u:\b) (?:hint|tip|note|notice|todo|fixme) (?-u:\b) | 提示|建议|注意|说明|备注 )
      | (?P<measure> (?-u:\b) [0-9]+ (?:\.[0-9]+)? [\x20]? (?:
          (?:[nμµum]?s|sec(?:onds?)?|min(?:utes?)?|hrs?|[kmgtp]?i?b(?:/s)?|bytes?|items?|rows?|files?|requests?) (?-u:\b)
          | %|毫秒|微秒|秒|分钟|小时|字节|条|个|项|次|行|台|份|张 ) )
    "#).unwrap()
});

pub(super) fn hints(line: &str) -> impl Iterator<Item = (Range<usize>, Hint)> + '_ {
    TERMS.captures_iter(line).map(|caps| {
        let m = caps.get(0).unwrap();
        let mut range = m.range();
        let hint = if caps.name("url").is_some() || caps.name("path").is_some() {
            range.end = range.start + m.as_str().trim_end_matches([',', '.', ';', ':', '!']).len();
            if caps.name("url").is_some() {
                Hint::Link
            } else {
                Hint::Location
            }
        } else if caps.name("address").is_some() {
            Hint::Location
        } else if caps.name("failure").is_some() {
            Hint::Failure
        } else if caps.name("success").is_some() {
            Hint::Success
        } else if caps.name("warning").is_some() {
            Hint::Warning
        } else if caps.name("tip").is_some() {
            Hint::Tip
        } else {
            Hint::Measure
        };
        (range, hint)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_terms_are_literal_case_insensitive_and_longest_first() {
        let keywords = Keywords::new(&[
            " 设备，HTTP, a.*，  ".into(),
            "设备名\nconnection reset".into(),
            "HTTP 503,设备".into(),
            r"C:\bin, (bad)".into(),
        ]);
        let line = r"设备名 设备 a.* HTTP 503 http Connection RESET (bad) c:\BIN";
        let found: Vec<_> = keywords.find(line).map(|(r, i)| (&line[r], i)).collect();
        assert_eq!(
            found,
            [
                ("设备名", 1),
                ("设备", 0),
                ("a.*", 0),
                ("HTTP 503", 2),
                ("http", 0),
                ("Connection RESET", 1),
                ("(bad)", 3),
                (r"c:\BIN", 3)
            ]
        );
        assert!(keywords.find("bad aXYZ").next().is_none());
    }

    #[test]
    fn plain_text_hints_respect_word_boundaries_and_paths() {
        use Hint::*;
        let line = r"提示 部署成功 耗时12.5ms，102条 failed NOT READY 重试 10.0.0.1:80 /var/log/error C:\logs\failed.txt https://host/error。book";
        let tokens: Vec<_> = hints(line).map(|(r, h)| (&line[r], h)).collect();
        assert_eq!(
            tokens,
            [
                ("提示", Tip),
                ("成功", Success),
                ("12.5ms", Measure),
                ("102条", Measure),
                ("failed", Failure),
                ("NOT READY", Failure),
                ("重试", Warning),
                ("10.0.0.1:80", Location),
                ("/var/log/error", Location),
                (r"C:\logs\failed.txt", Location),
                ("https://host/error", Link),
            ]
        );
        for url in [
            "https://[::1]:8080/help(topic)?topic=retry",
            "https://host.example.org/v2/fail?x=y",
        ] {
            assert_eq!(hints(url).collect::<Vec<_>>(), [(0..url.len(), Link)]);
        }
        for addr in ["localhost:3000", "[::1]:8000", "10.0.2.2:9000"] {
            assert_eq!(hints(addr).collect::<Vec<_>>(), [(0..addr.len(), Location)]);
        }
        assert!(
            hints("book errors_ok 5000 999.2.3.4 successRate")
                .next()
                .is_none()
        );
    }
}
