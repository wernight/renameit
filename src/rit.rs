//! Load and save `.rit` filter files (INI-like format of Rename-It!).
//!
//! ```text
//! [General]
//! RenameWhat="File"
//!
//! [Search and replace]
//! search="A"
//! replace="B"
//! use="-1"
//! ...
//! ```

use crate::filter::{CaseChange, FilterSet, SearchMode, SearchReplace};
use crate::path::part;
use std::collections::HashMap;
use std::path::Path;

const FILTER_SECTION: &str = "Search and replace";

/// Result of loading a filter file.
pub struct Loaded {
    pub filters: FilterSet,
    /// Non fatal problems (unknown sections...).
    pub warnings: Vec<String>,
}

pub fn load(path: &Path) -> Result<Loaded, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    parse(&decode(&bytes))
}

pub fn save(path: &Path, filters: &FilterSet) -> Result<(), String> {
    std::fs::write(path, to_string(filters)).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

/// Where the GUI keeps the last used filters: `%APPDATA%\Rename-It!\last.rit`
/// on Windows, `$XDG_CONFIG_HOME/renameit/last.rit` (or `~/.config/...`)
/// elsewhere.
pub fn last_used_path() -> Option<std::path::PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
    let dir = if cfg!(windows) {
        env("APPDATA")?.join("Rename-It!")
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")))?.join("renameit")
    };
    Some(dir.join("last.rit"))
}

/// Decode the bytes of a filter file (UTF-16 with BOM, UTF-8, or ANSI).
fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let u: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let u: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u);
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        // Legacy ANSI files: decode as Latin-1.
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

pub fn parse(text: &str) -> Result<Loaded, String> {
    let mut rename_part = None;
    let mut number_duplicates = false;
    let mut filters = Vec::new();
    let mut warnings = Vec::new();

    let mut section: Option<String> = None;
    let mut args: HashMap<String, String> = HashMap::new();

    let mut flush = |section: &Option<String>, args: &mut HashMap<String, String>| {
        match section.as_deref() {
            Some("General") => {
                if let Some(v) = args.get("RenameWhat") {
                    rename_part = Some(part::from_rit(v));
                }
                if let Some(v) = args.get("NumberDuplicates") {
                    number_duplicates = atoi(v) != 0;
                }
            }
            Some(FILTER_SECTION) => filters.push(filter_from_args(args)),
            _ => {}
        }
        args.clear();
    };

    for line in text.lines() {
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            let Some(end) = rest.rfind(']') else {
                warnings.push(format!("Invalid line: {line}"));
                continue;
            };
            flush(&section, &mut args);
            let name = &rest[..end];
            if name != "General" && name != FILTER_SECTION {
                warnings.push(format!("Unknown filter \"{name}\" ignored."));
            }
            section = Some(name.to_string());
        } else if section.is_some() {
            let Some(eq) = line.find('=') else { continue };
            let key = &line[..eq];
            let value = &line[eq + 1..];
            let (Some(start), Some(end)) = (value.find('"'), value.rfind('"')) else { continue };
            if end <= start {
                continue;
            }
            args.insert(key.to_string(), value[start + 1..end].to_string());
        }
    }
    flush(&section, &mut args);

    let rename_part = rename_part.unwrap_or(part::FILE);
    if !part::is_valid(rename_part) {
        return Err(format!("Invalid RenameWhat value ({}).", part::to_rit(rename_part)));
    }
    Ok(Loaded { filters: FilterSet { rename_part, number_duplicates, filters }, warnings })
}

fn filter_from_args(args: &HashMap<String, String>) -> SearchReplace {
    let mut f = SearchReplace::default();
    let int = |k: &str| args.get(k).map(|v| atoi(v));
    if let Some(v) = args.get("search") {
        f.search = v.clone();
    }
    if let Some(v) = args.get("replace") {
        f.replace = v.clone();
    }
    if let Some(v) = int("casesensitive") {
        f.case_sensitive = v != 0;
    }
    if let Some(v) = int("once") {
        f.once = v != 0;
    }
    if let Some(v) = int("matchWholeText") {
        f.match_whole_text = v != 0;
    }
    // Very old filter files.
    if int("regexp") == Some(1) {
        f.mode = SearchMode::RegExp;
    }
    if let Some(m) = int("use").and_then(|v| SearchMode::from_rit(v as i32)) {
        f.mode = m;
    }
    if let Some(c) = int("changeCase").and_then(|v| CaseChange::from_rit(v as i32)) {
        f.change_case = c;
    }
    if let Some(v) = int("series") {
        f.series = v != 0;
    }
    if let Some(v) = int("seriesStart") {
        f.series_start = v;
    }
    if let Some(v) = int("seriesStep") {
        f.series_step = v;
    }
    if let Some(v) = int("id3tag") {
        f.id3_tag = v != 0;
    }
    f
}

/// C `atoi()`: parse the leading integer, 0 if none.
fn atoi(s: &str) -> i64 {
    let s = s.trim_start();
    let (neg, rest) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let n: i64 = rest
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .unwrap_or(0);
    if neg { -n } else { n }
}

pub fn to_string(set: &FilterSet) -> String {
    let mut s = String::new();
    s += "[General]\n";
    s += &format!("RenameWhat=\"{}\"\n", part::to_rit(set.rename_part));
    if set.number_duplicates {
        s += "NumberDuplicates=\"1\"\n";
    }
    s += "\n";
    for f in &set.filters {
        s += &format!("[{FILTER_SECTION}]\n");
        s += &format!("search=\"{}\"\n", f.search);
        s += &format!("replace=\"{}\"\n", f.replace);
        s += &format!("casesensitive=\"{}\"\n", f.case_sensitive as i32);
        s += &format!("once=\"{}\"\n", f.once as i32);
        s += &format!("matchWholeText=\"{}\"\n", f.match_whole_text as i32);
        s += &format!("use=\"{}\"\n", f.mode.to_rit());
        s += &format!("changeCase=\"{}\"\n", f.change_case.to_rit());
        s += &format!("series=\"{}\"\n", f.series as i32);
        s += &format!("seriesStart=\"{}\"\n", f.series_start);
        s += &format!("seriesStep=\"{}\"\n", f.series_step);
        s += &format!("id3tag=\"{}\"\n\n", f.id3_tag as i32);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let text = r#"[General]
RenameWhat="Dirs+File+Ext"

[Search and replace]
use="0"
once="1"
search="[\\/:*?"<>|]"
replace="_"
casesensitive="0"
changeCase="3"
seriesStart="-4"
"#;
        let loaded = parse(text).unwrap();
        let set = loaded.filters;
        assert_eq!(set.rename_part, part::DIRS | part::FILE | part::EXT);
        assert_eq!(set.filters.len(), 1);
        let f = &set.filters[0];
        assert_eq!(f.search, r#"[\\/:*?"<>|]"#);
        assert_eq!(f.mode, SearchMode::RegExp);
        assert!(f.once && !f.case_sensitive);
        assert_eq!(f.change_case, CaseChange::Word);
        assert_eq!(f.series_start, -4);
        assert_eq!(parse(&to_string(&set)).unwrap().filters, set);
    }

    #[test]
    fn unknown_sections() {
        let loaded = parse("[Case filter]\ntype=\"3\"\n[Search and replace]\nsearch=\"a\"\n").unwrap();
        assert_eq!(loaded.filters.filters.len(), 1);
        assert_eq!(loaded.warnings.len(), 1);
        assert_eq!(loaded.filters.rename_part, part::FILE);
    }

    // wernight/renameit#26 (Unicode in saved filters) and #22 (NumberDuplicates).
    #[test]
    fn unicode_and_options_saved() {
        let set = FilterSet {
            rename_part: part::FILE,
            number_duplicates: true,
            filters: vec![SearchReplace { search: "ışık ™ 証明".into(), replace: "Ğ €".into(), ..Default::default() }],
        };
        let dir = std::env::temp_dir().join(format!("renameit-rit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("f.rit");
        save(&file, &set).unwrap();
        let loaded = load(&file).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(loaded.warnings.is_empty());
        assert_eq!(loaded.filters.filters, set.filters);
        assert!(loaded.filters.number_duplicates);
        assert!(!parse("[General]\nRenameWhat=\"File\"\n").unwrap().filters.number_duplicates);
    }
}
