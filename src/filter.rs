//! The "Search and replace" filter: the renaming rule of Rename-It!.

use crate::path::{FilteredPath, PathInfo};
use fancy_regex::{Regex, RegexBuilder};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchMode {
    /// Plain text (`use="-1"`).
    Plain,
    /// Regular expression (`use="0"`).
    RegExp,
    /// Wildcards `?`, `*` and `**` (`use="1"`).
    Wildcards,
}

impl SearchMode {
    pub fn to_rit(self) -> i32 {
        match self {
            SearchMode::Plain => -1,
            SearchMode::RegExp => 0,
            SearchMode::Wildcards => 1,
        }
    }

    pub fn from_rit(v: i32) -> Option<Self> {
        match v {
            -1 => Some(SearchMode::Plain),
            0 => Some(SearchMode::RegExp),
            1 => Some(SearchMode::Wildcards),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseChange {
    None,
    Lower,
    Upper,
    Sentence,
    Word,
    Invert,
}

impl CaseChange {
    pub const ALL: [CaseChange; 6] = [
        CaseChange::None,
        CaseChange::Lower,
        CaseChange::Upper,
        CaseChange::Sentence,
        CaseChange::Word,
        CaseChange::Invert,
    ];

    pub fn to_rit(self) -> i32 {
        match self {
            CaseChange::None => -1,
            CaseChange::Lower => 0,
            CaseChange::Upper => 1,
            CaseChange::Sentence => 2,
            CaseChange::Word => 3,
            CaseChange::Invert => 4,
        }
    }

    pub fn from_rit(v: i32) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.to_rit() == v)
    }

    pub fn label(self) -> &'static str {
        match self {
            CaseChange::None => "Don't change",
            CaseChange::Lower => "lower case",
            CaseChange::Upper => "UPPER CASE",
            CaseChange::Sentence => "Sentence case",
            CaseChange::Word => "Word Case",
            CaseChange::Invert => "iNVERT cASE",
        }
    }

    /// Apply this case change to a string.
    pub fn apply(self, s: &str) -> String {
        match self {
            CaseChange::None => s.to_string(),
            CaseChange::Lower => s.to_lowercase(),
            CaseChange::Upper => s.to_uppercase(),
            CaseChange::Sentence => {
                let lower = s.to_lowercase();
                let mut chars = lower.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().chain(chars).collect(),
                    None => String::new(),
                }
            }
            CaseChange::Word => {
                let mut out = String::with_capacity(s.len());
                let mut in_word = false;
                for c in s.to_lowercase().chars() {
                    if " .,_-+~#=&()[]{}".contains(c) {
                        in_word = false;
                        out.push(c);
                    } else if !in_word {
                        out.extend(c.to_uppercase());
                        in_word = true;
                    } else {
                        out.push(c);
                    }
                }
                out
            }
            CaseChange::Invert => {
                let mut out = String::with_capacity(s.len());
                for c in s.chars() {
                    if c.is_uppercase() {
                        out.extend(c.to_lowercase());
                    } else {
                        out.extend(c.to_uppercase());
                    }
                }
                out
            }
        }
    }
}

/// Macros usable in the replacement string.
pub const MACROS: [&str; 14] = [
    "$(FileDir)",
    "$(FileName)",
    "$(FileExt)",
    "$(UnfilteredName)",
    "$(FilteredName)",
    "$(ID3Track)",
    "$(ID3Artist)",
    "$(ID3Title)",
    "$(ID3Album)",
    "$(ID3Year)",
    "$(ID3Comment)",
    "$(ID3Genre)",
    "$(ModDate)",
    "$(ModTime)",
];
const MACRO_FILE_DIR: usize = 0;
const MACRO_FILE_NAME: usize = 1;
const MACRO_FILE_EXT: usize = 2;
const MACRO_UNFILTERED: usize = 3;
const MACRO_FILTERED: usize = 4;
const MACRO_ID3_FIRST: usize = 5;
const MACRO_MOD_DATE: usize = 12;
const MACRO_MOD_TIME: usize = 13;

/// Private-use characters used as internal markers (never in file names).
const MACRO_MARK: char = '\u{F8F0}';
const CASE_OPEN: char = '\u{F8F1}';
const CASE_CLOSE: char = '\u{F8F2}';

/// The parameters of one "Search and replace" filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchReplace {
    pub search: String,
    pub replace: String,
    pub case_sensitive: bool,
    pub once: bool,
    pub match_whole_text: bool,
    pub mode: SearchMode,
    pub change_case: CaseChange,
    pub series: bool,
    pub series_start: i64,
    pub series_step: i64,
    pub id3_tag: bool,
}

impl Default for SearchReplace {
    fn default() -> Self {
        SearchReplace {
            search: String::new(),
            replace: String::new(),
            case_sensitive: true,
            once: false,
            match_whole_text: false,
            mode: SearchMode::Wildcards,
            change_case: CaseChange::None,
            series: false,
            series_start: 1,
            series_step: 1,
            id3_tag: false,
        }
    }
}

impl SearchReplace {
    /// A human readable description of what the filter does.
    pub fn description(&self) -> String {
        let mut s = String::new();
        if self.id3_tag {
            s += "[ID3] ";
        }
        s += match self.mode {
            SearchMode::RegExp => "Replace RegExp",
            SearchMode::Wildcards => "Replace wildcards",
            SearchMode::Plain => "Replace",
        };
        if !self.search.is_empty() {
            s += &format!(" \"{}\"", self.search);
        }
        s += &format!(" with \"{}\" [", self.replace);
        s += if self.case_sensitive { "match case" } else { "ignore case" };
        if self.once {
            s += ", once";
        }
        if self.match_whole_text {
            s += ", whole text";
        }
        if self.series {
            s += &format!(", series {}{:+}", self.series_start, self.series_step);
        }
        if self.change_case != CaseChange::None {
            s += &format!(", {}", self.change_case.label());
        }
        s += "]";
        s
    }

    /// Compile the filter so it can be applied quickly to many files.
    pub fn compile(&self) -> CompiledFilter<'_> {
        CompiledFilter::new(self)
    }
}

/// A filter prepared to be applied.
pub struct CompiledFilter<'a> {
    pub params: &'a SearchReplace,
    /// `None` in plain mode. `Err` contains the compilation error.
    regex: Option<Result<Regex, String>>,
    /// Replacement where the macros are replaced by `MACRO_MARK` + index.
    replace: String,
    macro_flags: u32,
    counter: i64,
}

impl<'a> CompiledFilter<'a> {
    fn new(params: &'a SearchReplace) -> Self {
        let regex = if params.mode == SearchMode::Plain {
            None
        } else {
            let pattern = if params.search.is_empty() {
                ".*".to_string()
            } else if params.mode == SearchMode::Wildcards {
                let p = wildcards_to_regex(&params.search);
                if params.match_whole_text { format!("^{p}$") } else { p }
            } else {
                params.search.clone()
            };
            Some(
                RegexBuilder::new(&pattern)
                    .case_insensitive(!params.case_sensitive)
                    .build()
                    .map_err(|e| e.to_string()),
            )
        };

        // Pre-compile the macros.
        let mut replace = params.replace.clone();
        let mut macro_flags = 0;
        for (i, name) in MACROS.iter().enumerate() {
            if replace.contains(name) {
                replace = replace.replace(name, &format!("{MACRO_MARK}{}", char::from(b'A' + i as u8)));
                macro_flags |= 1 << i;
            }
        }

        // Pre-compile the wildcards: `*` become `\1`, `\2`...
        if params.mode == SearchMode::Wildcards {
            let mut out = String::with_capacity(replace.len() + 8);
            let mut capture = 1;
            for c in replace.chars() {
                match c {
                    '\\' => out.push_str("\\\\"),
                    '*' if capture <= 9 => {
                        out.push('\\');
                        out.push(char::from(b'0' + capture));
                        capture += 1;
                    }
                    '*' => out.push_str("\\*"),
                    c => out.push(c),
                }
            }
            replace = out;
        }

        CompiledFilter { params, regex, replace, macro_flags, counter: params.series_start }
    }

    /// The regular expression compilation error, if any.
    pub fn error(&self) -> Option<&str> {
        match &self.regex {
            Some(Err(e)) => Some(e),
            _ => None,
        }
    }

    /// Call before filtering a list of files.
    pub fn start(&mut self) {
        self.counter = self.params.series_start;
    }

    /// Filter `name` (the part being renamed).
    /// * `original` — the original full path of the file.
    /// * `unfiltered` — the part being renamed before any filter was applied.
    pub fn filter(&mut self, name: &mut String, original: &PathInfo, unfiltered: &str) {
        let p = self.params;
        let mut values: [String; MACROS.len()] = Default::default();

        if p.id3_tag {
            match read_id3(original.path()) {
                Some(id3) => {
                    for (i, v) in id3.into_iter().enumerate() {
                        values[MACRO_ID3_FIRST + i] = v;
                    }
                }
                // No tag: the filter doesn't change the name.
                None => return,
            }
        }

        let mut matched = false;
        if p.search.is_empty() && self.replace.is_empty() {
            matched = true;
            if p.change_case != CaseChange::None {
                *name = p.change_case.apply(name);
            }
        } else {
            // Prepare the replacement string.
            let mut replace = self.replace.clone();
            if p.series {
                replace = format_series(&replace, self.counter);
            }
            if self.macro_flags != 0 {
                let flags = self.macro_flags;
                let has = |i: usize| flags & (1 << i) != 0;
                if has(MACRO_FILE_DIR) {
                    values[MACRO_FILE_DIR] = original.directory().to_string();
                }
                if has(MACRO_FILE_NAME) {
                    values[MACRO_FILE_NAME] = original.stem().to_string();
                }
                if has(MACRO_FILE_EXT) {
                    values[MACRO_FILE_EXT] = original.extension().to_string();
                }
                if has(MACRO_UNFILTERED) {
                    values[MACRO_UNFILTERED] = unfiltered.to_string();
                }
                if has(MACRO_FILTERED) {
                    values[MACRO_FILTERED] = name.clone();
                }
                if has(MACRO_MOD_DATE) || has(MACRO_MOD_TIME) {
                    let (date, time) = modification_time(original.path());
                    values[MACRO_MOD_DATE] = date;
                    values[MACRO_MOD_TIME] = time;
                }
                let escape = p.mode != SearchMode::Plain;
                replace = replace_macros(&replace, &values, escape);
            }
            if p.change_case != CaseChange::None {
                replace = format!("{CASE_OPEN}{replace}{CASE_CLOSE}");
            }

            match &self.regex {
                Some(Ok(re)) => {
                    if let Some(out) = regex_replace(re, name, &replace, p.once) {
                        *name = out;
                        matched = true;
                    }
                }
                Some(Err(e)) => {
                    *name = format!("*** RegExp Error: {e}");
                    matched = true;
                }
                None => {
                    if self.plain_replace(name, &replace) {
                        matched = true;
                    }
                }
            }

            if p.change_case != CaseChange::None && apply_case_markers(name, p.change_case) {
                matched = true;
            }
        }

        if p.series && matched {
            self.counter += p.series_step;
        }
    }

    fn plain_replace(&self, name: &mut String, replace: &str) -> bool {
        let p = self.params;
        let search = if p.search.is_empty() { name.as_str() } else { p.search.as_str() };
        if p.match_whole_text {
            let equal = if p.case_sensitive {
                name.as_str() == search
            } else {
                name.to_lowercase() == search.to_lowercase()
            };
            if equal {
                *name = replace.to_string();
            }
            return equal;
        }
        let re = RegexBuilder::new(&fancy_regex::escape(search))
            .case_insensitive(!p.case_sensitive)
            .build()
            .expect("escaped pattern is valid");
        let mut out = String::new();
        let mut last = 0;
        let mut found = false;
        for m in re.find_iter(name).flatten() {
            if m.start() == m.end() {
                break;
            }
            found = true;
            out.push_str(&name[last..m.start()]);
            out.push_str(replace);
            last = m.end();
            if p.once {
                break;
            }
        }
        if found {
            out.push_str(&name[last..]);
            *name = out;
        }
        found
    }
}

/// Convert a wildcard expression into a regular expression.
pub fn wildcards_to_regex(wildcards: &str) -> String {
    let not_sep = if cfg!(windows) { r"([^\\/]*)" } else { "([^/]*)" };
    fancy_regex::escape(wildcards)
        .replace(r"\?", ".")
        .replace(r"\*\*", "(.*)")
        .replace(r"\*", not_sep)
}

/// Replace the matches of `re` in `subject` by `replace` where `\0`..`\9` are
/// replaced by the captured groups, and `\x` by `x`.
/// Returns `None` when nothing matched.
fn regex_replace(re: &Regex, subject: &str, replace: &str, once: bool) -> Option<String> {
    let mut out = String::new();
    let mut last = 0;
    let mut count = 0;
    for caps in re.captures_iter(subject) {
        let Ok(caps) = caps else { break };
        let m = caps.get(0).expect("group 0 always exists");
        if !once && m.start() == m.end() {
            break;
        }
        count += 1;
        out.push_str(&subject[last..m.start()]);
        let mut chars = replace.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some(d) if d.is_ascii_digit() => {
                    let idx = (d as u8 - b'0') as usize;
                    match caps.get(idx) {
                        Some(g) => out.push_str(g.as_str()),
                        None => out.push('?'),
                    }
                }
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        }
        last = m.end();
        if once {
            break;
        }
    }
    if count == 0 {
        return None;
    }
    out.push_str(&subject[last..]);
    Some(out)
}

fn replace_macros(template: &str, values: &[String], escape: bool) -> String {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        if c != MACRO_MARK {
            out.push(c);
            continue;
        }
        let Some(code) = chars.next() else { break };
        let idx = (code as u32).wrapping_sub('A' as u32) as usize;
        if let Some(v) = values.get(idx) {
            if escape {
                out.push_str(&v.replace('\\', "\\\\"));
            } else {
                out.push_str(v);
            }
        }
    }
    out
}

/// Change the case of the text between each pair of case markers, and remove the markers.
fn apply_case_markers(s: &mut String, case: CaseChange) -> bool {
    if !s.contains(CASE_OPEN) {
        return false;
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(start) = rest.find(CASE_OPEN) {
        out.push_str(&rest[..start]);
        rest = &rest[start + CASE_OPEN.len_utf8()..];
        let end = rest.find(CASE_CLOSE).unwrap_or(rest.len());
        out.push_str(&case.apply(&rest[..end]));
        rest = rest.get(end + CASE_CLOSE.len_utf8()..).unwrap_or("");
    }
    out.push_str(rest);
    *s = out.replace(CASE_CLOSE, "");
    true
}

/// Format the number series: the first valid `%d` (with optional flag `-`, `+`,
/// `0` or space and a width) is replaced by the counter, `%%` by `%`, and any
/// other `%` is kept as is.
pub fn format_series(template: &str, counter: i64) -> String {
    let chars: Vec<char> = template.chars().collect();
    let mut out = String::with_capacity(template.len() + 8);
    let mut used = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c != '%' {
            out.push(c);
            i += 1;
            continue;
        }
        if chars.get(i + 1) == Some(&'%') {
            out.push('%');
            i += 2;
            continue;
        }
        if !used {
            let mut n = i + 1;
            let flag = match chars.get(n) {
                Some(&f @ ('-' | '+' | '0' | ' ')) => {
                    n += 1;
                    Some(f)
                }
                _ => None,
            };
            let width_start = n;
            while chars.get(n).is_some_and(|c| c.is_ascii_digit()) {
                n += 1;
            }
            let width: usize = chars[width_start..n].iter().collect::<String>().parse().unwrap_or(0);
            if chars.get(n) == Some(&'d') {
                out.push_str(&format_int(counter, flag, width));
                used = true;
                i = n + 1;
                continue;
            }
        }
        out.push('%');
        i += 1;
    }
    out
}

fn format_int(v: i64, flag: Option<char>, width: usize) -> String {
    let sign = if v < 0 {
        "-"
    } else if flag == Some('+') {
        "+"
    } else if flag == Some(' ') {
        " "
    } else {
        ""
    };
    let digits = v.unsigned_abs().to_string();
    let len = sign.len() + digits.len();
    let pad = width.saturating_sub(len);
    match flag {
        Some('-') => format!("{sign}{digits}{}", " ".repeat(pad)),
        Some('0') => format!("{sign}{}{digits}", "0".repeat(pad)),
        _ => format!("{}{sign}{digits}", " ".repeat(pad)),
    }
}

/// Read the ID3 values (track, artist, title, album, year, comment, genre).
fn read_id3(path: &str) -> Option<[String; 7]> {
    use id3::TagLike;
    let tag = id3::v1v2::read_from_path(path).ok()?;
    let text = |id: &str| -> String {
        tag.get(id)
            .and_then(|f| f.content().text())
            .map(|s| s.replace('\0', ", "))
            .unwrap_or_default()
    };
    let track = {
        let t = text("TRCK");
        let t = t.trim_start();
        let (neg, digits) = match t.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, t.strip_prefix('+').unwrap_or(t)),
        };
        let n: i64 = digits
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(0);
        (if neg { -n } else { n }).to_string()
    };
    let mut year = text("TYER");
    if year.is_empty() {
        year = text("TDRC");
    }
    let comment = tag.comments().next().map(|c| c.text.clone()).unwrap_or_default();
    Some([
        track,
        clean_tag_value(&text("TPE1")),
        clean_tag_value(&text("TIT2")),
        clean_tag_value(&text("TALB")),
        clean_tag_value(&year),
        clean_tag_value(&comment),
        clean_tag_value(&text("TCON")),
    ])
}

/// Replace characters that are invalid in file names.
pub fn clean_tag_value(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '/' | '\\' | '|' => out.push('-'),
            '*' | '?' => out.push('_'),
            '<' => out.push('('),
            '>' => out.push(')'),
            ':' => {
                // "xxx: xxx" becomes "xxx - xxx".
                if i > 0 && chars[i - 1] != ' ' && chars.get(i + 1) == Some(&' ') {
                    out.push(' ');
                }
                out.push('-');
            }
            '"' => out.push_str("''"),
            c => out.push(c),
        }
    }
    out
}

/// Give the new names that are already taken (by another renamed file, or by
/// an existing file that isn't renamed) a number: `name (2).ext`,
/// `name (3).ext`... Unchanged names are kept.
fn number_duplicates<S: AsRef<str>>(before: &[S], after: &mut [String], files: bool) {
    use crate::path::fs_key;
    use std::collections::HashSet;
    let renamed: HashSet<String> = before.iter().map(|b| fs_key(b.as_ref())).collect();
    let mut taken: HashSet<String> = HashSet::new();
    for (b, a) in before.iter().zip(after.iter()) {
        if b.as_ref() == a {
            taken.insert(fs_key(a));
        }
    }
    let is_free = |path: &str, taken: &HashSet<String>| {
        let key = fs_key(path);
        !taken.contains(&key) && (renamed.contains(&key) || std::fs::symlink_metadata(path).is_err())
    };
    for (b, a) in before.iter().zip(after.iter_mut()) {
        if b.as_ref() == a {
            continue;
        }
        if !is_free(a, &taken) {
            let info = PathInfo::new(a);
            let (head, tail) = if files {
                (format!("{}{}", info.directory(), info.stem()), info.extension().to_string())
            } else {
                (a.clone(), String::new())
            };
            if let Some(free) = (2..).map(|n| format!("{head} ({n}){tail}")).find(|c| is_free(c, &taken)) {
                *a = free;
            }
        }
        taken.insert(fs_key(a));
    }
}

/// The local modification date (`YYYY-MM-DD`) and time (`HH-MM-SS`, valid in
/// file names) of a file; empty when unknown.
fn modification_time(path: &str) -> (String, String) {
    let Ok(modified) = std::fs::metadata(path).and_then(|m| m.modified()) else {
        return (String::new(), String::new());
    };
    let t: chrono::DateTime<chrono::Local> = modified.into();
    (t.format("%Y-%m-%d").to_string(), t.format("%H-%M-%S").to_string())
}

/// A list of filters with the part of the path they rename.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterSet {
    /// A combination of [`crate::path::part`] flags.
    pub rename_part: u32,
    /// Add " (2)", " (3)"... to the new names that are already taken.
    pub number_duplicates: bool,
    pub filters: Vec<SearchReplace>,
}

impl Default for FilterSet {
    fn default() -> Self {
        FilterSet { rename_part: crate::path::part::FILE, number_duplicates: false, filters: Vec::new() }
    }
}

impl FilterSet {
    /// Compute the new full paths of `paths`.
    pub fn apply<S: AsRef<str>>(&self, paths: &[S]) -> Vec<String> {
        let mut compiled: Vec<CompiledFilter> = self.filters.iter().map(|f| f.compile()).collect();
        for f in &mut compiled {
            f.start();
        }
        let mut out = paths
            .iter()
            .map(|p| {
                let info = PathInfo::new(p.as_ref());
                let mut fp = FilteredPath::new(&info, self.rename_part);
                let unfiltered = fp.filtered().to_string();
                let mut name = unfiltered.clone();
                for f in &mut compiled {
                    f.filter(&mut name, &info, &unfiltered);
                }
                fp.set_filtered(name);
                fp.full_path()
            })
            .collect::<Vec<String>>();
        if self.number_duplicates {
            number_duplicates(paths, &mut out, crate::path::part::renames_files(self.rename_part));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(f: SearchReplace, name: &str) -> String {
        let mut c = f.compile();
        c.start();
        let mut s = name.to_string();
        let info = PathInfo::new(&format!("{0}dir{0}{name}", crate::path::SEP));
        c.filter(&mut s, &info, name);
        s
    }

    #[test]
    fn plain() {
        let f = SearchReplace { search: "a".into(), replace: "b".into(), mode: SearchMode::Plain, ..Default::default() };
        assert_eq!(run(f.clone(), "banana"), "bbnbnb");
        assert_eq!(run(SearchReplace { once: true, ..f.clone() }, "banana"), "bbnana");
        assert_eq!(run(SearchReplace { case_sensitive: false, ..f }, "BANANA"), "BbNbNb");
    }

    #[test]
    fn regexp() {
        let f = SearchReplace {
            search: "(.*) - (.*)".into(),
            replace: r"\2 - \1".into(),
            mode: SearchMode::RegExp,
            ..Default::default()
        };
        assert_eq!(run(f, "Artist - Title"), "Title - Artist");
        let f = SearchReplace { search: "[ABC]".into(), replace: "_".into(), mode: SearchMode::RegExp, case_sensitive: false, ..Default::default() };
        assert_eq!(run(f, "abcd"), "___d");
        let f = SearchReplace { search: "x".into(), replace: r"\5".into(), mode: SearchMode::RegExp, ..Default::default() };
        assert_eq!(run(f, "axb"), "a?b");
    }

    #[test]
    fn wildcards() {
        let f = SearchReplace { search: "?*?".into(), replace: "*".into(), once: true, ..Default::default() };
        assert_eq!(run(f, "__BB__"), "_BB_");
        let f = SearchReplace { search: "*-*".into(), replace: "* - *".into(), ..Default::default() };
        assert_eq!(run(f, "a-b"), "a - b");
    }

    #[test]
    fn macros_and_series() {
        let f = SearchReplace {
            search: "".into(),
            replace: "%03d $(FileName)$(FileExt)".into(),
            series: true,
            series_start: 7,
            ..Default::default()
        };
        assert_eq!(run(f, "x.txt"), "007 x.txt");
    }

    #[test]
    fn series_format() {
        assert_eq!(format_series("Image %03d", -1), "Image -01");
        assert_eq!(format_series("%+d -- x", 3), "+3 -- x");
        assert_eq!(format_series("100%% %d %d %q", 5), "100% 5 %d %q");
        assert_eq!(format_series("%-4d|", 5), "5   |");
    }

    #[test]
    fn case_changes() {
        assert_eq!(CaseChange::Word.apply("aAa bBb.word"), "Aaa Bbb.Word");
        assert_eq!(CaseChange::Sentence.apply("aAa bBb"), "Aaa bbb");
        assert_eq!(CaseChange::Invert.apply("xXx éÉ"), "XxX Éé");
        let f = SearchReplace {
            search: "_o+_".into(),
            replace: r"\0".into(),
            mode: SearchMode::RegExp,
            case_sensitive: false,
            once: true,
            change_case: CaseChange::Invert,
            ..Default::default()
        };
        assert_eq!(run(f, "xXx_oOo_xXx"), "xXx_OoO_xXx");
        let f = SearchReplace { change_case: CaseChange::Upper, ..Default::default() };
        assert_eq!(run(f, "abc"), "ABC");
    }

    #[test]
    fn clean_values() {
        assert_eq!(clean_tag_value(r#"a: b/c "d""#), "a - b-c ''d''");
    }

    // wernight/renameit#42, #41: RegExp + Change case, without "Replace once".
    #[test]
    fn regexp_case_change_all_matches() {
        let f = SearchReplace {
            search: "[a-z]+".into(),
            replace: r"\0".into(),
            mode: SearchMode::RegExp,
            once: false,
            change_case: CaseChange::Upper,
            ..Default::default()
        };
        assert_eq!(run(f, "ab-cd_12.ef"), "AB-CD_12.EF");
        let f = SearchReplace { search: "*".into(), replace: "*".into(), once: false, change_case: CaseChange::Word, ..Default::default() };
        assert_eq!(run(f, "hello world"), "Hello World");
    }

    // wernight/renameit#1: wildcards with characters special in regular expressions.
    #[test]
    fn wildcards_with_special_characters() {
        let f = SearchReplace { search: "*[1](a+b)^$.{x}*".into(), replace: "*-*".into(), ..Default::default() };
        assert_eq!(run(f, "pre[1](a+b)^$.{x}post"), "pre-post");
        let f = SearchReplace { search: "?".into(), replace: "#".into(), once: false, ..Default::default() };
        assert_eq!(run(f, "™é"), "##");
    }

    // wernight/renameit#3, #4: Turkish and other non-ASCII characters.
    #[test]
    fn unicode_names() {
        assert_eq!(CaseChange::Upper.apply("ışık ™"), "IŞIK ™");
        assert_eq!(CaseChange::Lower.apply("İSTANBUL"), "i̇stanbul");
        let f = SearchReplace { search: "™".into(), replace: "(TM)".into(), mode: SearchMode::Plain, ..Default::default() };
        assert_eq!(run(f, "Brand™ ğüşöç"), "Brand(TM) ğüşöç");
    }

    // wernight/renameit#19: modification date and time macros.
    #[test]
    fn modification_macros() {
        let dir = std::env::temp_dir().join(format!("renameit-moddate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "").unwrap();
        let path = file.to_string_lossy().to_string();
        let f = SearchReplace { search: "".into(), replace: "$(ModDate) $(ModTime)".into(), mode: SearchMode::Plain, ..Default::default() };
        let mut c = f.compile();
        c.start();
        let mut name = "a".to_string();
        c.filter(&mut name, &PathInfo::new(&path), "a");
        std::fs::remove_dir_all(&dir).unwrap();
        // "2026-12-20 14-05-09"
        assert_eq!(name.len(), 19, "{name}");
        assert!(name.chars().enumerate().all(|(i, c)| match i {
            4 | 7 | 13 | 16 => c == '-',
            10 => c == ' ',
            _ => c.is_ascii_digit(),
        }), "{name}");
    }

    // wernight/renameit#22: number the new names that are already taken.
    #[test]
    fn numbered_duplicates() {
        let sep = crate::path::SEP;
        let dir = std::env::temp_dir().join(format!("renameit-dupes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = format!("{}{sep}", dir.display());
        // "x.txt" exists and isn't renamed: it's taken too.
        std::fs::write(dir.join("x.txt"), "").unwrap();
        let before: Vec<String> = ["a1.txt", "a2.txt", "b.txt", "c.txt"].iter().map(|n| format!("{d}{n}")).collect();
        let set = FilterSet {
            rename_part: crate::path::part::FILE | crate::path::part::EXT,
            number_duplicates: true,
            filters: vec![SearchReplace { search: "*.txt".into(), replace: "x.txt".into(), ..Default::default() }],
        };
        let after = set.apply(&before);
        let names: Vec<&str> = after.iter().map(|a| a.strip_prefix(&d).unwrap()).collect();
        assert_eq!(names, ["x (2).txt", "x (3).txt", "x (4).txt", "x (5).txt"]);

        // Only the renamed part gets the number (renaming the name only).
        let before = vec![format!("{d}a.jpg"), format!("{d}b.jpg"), format!("{d}c.png")];
        let set = FilterSet {
            number_duplicates: true,
            filters: vec![SearchReplace { search: "".into(), replace: "photo".into(), mode: SearchMode::Plain, ..Default::default() }],
            ..Default::default()
        };
        let after = set.apply(&before);
        let names: Vec<&str> = after.iter().map(|a| a.strip_prefix(&d).unwrap()).collect();
        assert_eq!(names, ["photo.jpg", "photo (2).jpg", "photo.png"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
