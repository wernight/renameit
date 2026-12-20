//! Path splitting compatible with the original Rename-It! `CPath` / `CFilteredPath`.
//!
//! A path is split into: root (`C:\`), directories (`foo\bar\`), file name
//! (`file`) and extension (`.ext`). For a folder, its own name plays the role
//! of the file name (and may have an "extension" too).

/// Native directory separator.
pub const SEP: char = std::path::MAIN_SEPARATOR;

/// Returns true for a directory separator on this platform.
pub fn is_sep(c: char) -> bool {
    c == SEP || (cfg!(windows) && c == '/')
}

/// A path split into its components (all indices are byte offsets).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PathInfo {
    path: String,
    root_len: usize,
    name_start: usize,
    ext_len: usize,
}

impl PathInfo {
    pub fn new(full_path: &str) -> Self {
        let mut path: String = if cfg!(windows) {
            full_path.replace('/', "\\")
        } else {
            full_path.to_string()
        };

        let root_len = find_root_len(&path);

        // Never keep an ending separator after directory names.
        if path.len() > root_len && path.ends_with(SEP) {
            path.pop();
        }

        // Split into: base + file name + extension.
        let mut ext_len = 0;
        let mut name_start = 0;
        let mut chars = path.char_indices().rev().peekable();
        while let Some((i, c)) = chars.next() {
            if c == SEP {
                name_start = i + c.len_utf8();
                break;
            }
            if c == '.' && ext_len == 0 {
                // Not an extension when the name starts by a dot (".bashrc").
                let prev_is_sep = matches!(chars.peek(), Some(&(_, p)) if p == SEP);
                if i == 0 || !prev_is_sep {
                    ext_len = path.len() - i;
                }
            }
        }

        PathInfo { path, root_len, name_start, ext_len }
    }

    /// The full path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The root, ex: `C:\` or `/`.
    pub fn root(&self) -> &str {
        &self.path[..self.root_len]
    }

    /// The directory including the trailing separator, ex: `C:\foo\`.
    pub fn directory(&self) -> &str {
        &self.path[..self.name_start]
    }

    /// File name with extension, ex: `bar.txt`.
    pub fn file_name(&self) -> &str {
        &self.path[self.name_start..]
    }

    /// File name without the extension, ex: `bar`.
    pub fn stem(&self) -> &str {
        &self.path[self.name_start..self.path.len() - self.ext_len]
    }

    /// Extension including the dot, ex: `.txt` (may be empty).
    pub fn extension(&self) -> &str {
        &self.path[self.path.len() - self.ext_len..]
    }

    /// The parent directories names starting from the root.
    pub fn directories(&self) -> Vec<&str> {
        if self.name_start <= self.root_len {
            return Vec::new();
        }
        let dirs = &self.path[self.root_len..self.name_start];
        dirs.strip_suffix(SEP)
            .unwrap_or(dirs)
            .split(SEP)
            .collect()
    }
}

fn find_root_len(path: &str) -> usize {
    if cfg!(windows) {
        let b = path.as_bytes();
        let drive_at = |i: usize| {
            b.len() >= i + 3 && b[i].is_ascii_alphabetic() && b[i + 1] == b':' && b[i + 2] == b'\\'
        };
        // Skip up to two more separators after `start` (`server\share\`).
        let unc_root = |start: usize| -> usize {
            match path[start..].find('\\') {
                Some(p) => {
                    let after_server = start + p + 1;
                    match path[after_server..].find('\\') {
                        Some(p2) => after_server + p2 + 1,
                        None => after_server,
                    }
                }
                None => start,
            }
        };
        if let Some(rest) = path.strip_prefix(r"\\?\") {
            if rest.len() >= 4 && rest[..4].eq_ignore_ascii_case("UNC\\") {
                let r = unc_root(8);
                if r == 8 { 8 } else { r }
            } else if drive_at(4) {
                7
            } else {
                4
            }
        } else if drive_at(0) {
            3
        } else if path.starts_with(r"\\") {
            let r = unc_root(2);
            if r == 2 { 0 } else { r }
        } else {
            0
        }
    } else if path.starts_with('/') {
        1
    } else {
        0
    }
}

/// Which part of a path is renamed by the filters.
pub mod part {
    pub const ROOT: u32 = 0x01;
    pub const DIRS: u32 = 0x02;
    pub const LAST_DIR: u32 = 0x04;
    pub const FILE: u32 = 0x08;
    pub const EXT: u32 = 0x10;

    /// Returns true if the combination of flags is usable.
    pub fn is_valid(flags: u32) -> bool {
        flags != 0
            && flags & !(ROOT | DIRS | LAST_DIR | FILE | EXT) == 0
            && (flags & LAST_DIR == 0 || flags == LAST_DIR)
    }

    /// True when the renamed part targets files (else folders are renamed).
    pub fn renames_files(flags: u32) -> bool {
        flags & (FILE | EXT) != 0
    }

    /// Serialize as in the `.rit` file (`RenameWhat="Dirs+File+Ext"`).
    pub fn to_rit(flags: u32) -> String {
        if flags & LAST_DIR != 0 {
            return "LastDir".into();
        }
        let mut v = Vec::new();
        if flags & ROOT != 0 {
            v.push("Root");
        }
        if flags & DIRS != 0 {
            v.push("Dirs");
        }
        if flags & FILE != 0 {
            v.push("File");
        }
        if flags & EXT != 0 {
            v.push("Ext");
        }
        v.join("+")
    }

    /// Parse the `.rit` value.
    pub fn from_rit(s: &str) -> u32 {
        if s.contains("LastDir") {
            return LAST_DIR;
        }
        let mut f = 0;
        if s.contains("Root") {
            f |= ROOT;
        }
        if s.contains("Dirs") {
            f |= DIRS;
        }
        if s.contains("File") {
            f |= FILE;
        }
        if s.contains("Ext") {
            f |= EXT;
        }
        f
    }
}

/// A path whose part selected by the [`part`] flags can be read and replaced.
#[derive(Clone, Debug)]
pub struct FilteredPath {
    before: String,
    filtered: String,
    after: String,
}

impl FilteredPath {
    pub fn new(path: &PathInfo, flags: u32) -> Self {
        use part::*;
        debug_assert!(is_valid(flags));
        let len = path.path.len();

        let begin = if flags & ROOT != 0 {
            0
        } else if flags & DIRS != 0 {
            path.root_len
        } else if flags & (LAST_DIR | FILE) != 0 {
            path.name_start
        } else {
            len - path.ext_len
        };

        let end = if flags & (LAST_DIR | EXT) != 0 {
            len
        } else if flags & FILE != 0 {
            len - path.ext_len
        } else if flags & DIRS != 0 {
            len
        } else {
            path.root_len
        };
        let end = end.max(begin);

        FilteredPath {
            before: path.path[..begin].to_string(),
            filtered: path.path[begin..end].to_string(),
            after: path.path[end..].to_string(),
        }
    }

    pub fn filtered(&self) -> &str {
        &self.filtered
    }

    pub fn set_filtered(&mut self, s: String) {
        self.filtered = s;
    }

    pub fn full_path(&self) -> String {
        format!("{}{}{}", self.before, self.filtered, self.after)
    }

    /// The renamed part of `new_path`, the new full path of this file: what
    /// is between the unchanged beginning and end. Ex: renaming the
    /// extension `.test` to `.foo.bar` gives `.foo.bar` (not `.bar`).
    pub fn renamed_part<'a>(&self, new_path: &'a str) -> Option<&'a str> {
        let end = new_path.len().checked_sub(self.after.len())?;
        (new_path.starts_with(&self.before) && new_path.ends_with(&self.after) && end >= self.before.len())
            .then(|| &new_path[self.before.len()..end])
    }
}

/// Key used to compare paths the way the file system does.
pub fn fs_key(path: &str) -> String {
    if cfg!(any(windows, target_os = "macos")) {
        path.to_lowercase()
    } else {
        path.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> String {
        s.replace('\\', &SEP.to_string())
    }

    #[test]
    fn split_file() {
        let path = if cfg!(windows) { r"C:\foo\bar.txt".to_string() } else { "/foo/bar.txt".to_string() };
        let i = PathInfo::new(&path);
        assert_eq!(i.root(), if cfg!(windows) { r"C:\" } else { "/" });
        assert_eq!(i.directory(), p(if cfg!(windows) { r"C:\foo\" } else { r"\foo\" }));
        assert_eq!(i.file_name(), "bar.txt");
        assert_eq!(i.stem(), "bar");
        assert_eq!(i.extension(), ".txt");
        assert_eq!(i.directories(), vec!["foo"]);
    }

    #[test]
    fn dot_files_and_dirs() {
        let i = PathInfo::new(&p(r"\x\.bashrc"));
        assert_eq!(i.stem(), ".bashrc");
        assert_eq!(i.extension(), "");
        let i = PathInfo::new(&p(r"\x\a.b.c\"));
        assert_eq!(i.file_name(), "a.b.c");
        assert_eq!(i.extension(), ".c");
    }

    #[test]
    fn filtered_parts() {
        // An absolute path (on Windows a path without a drive has no root).
        let root = if cfg!(windows) { "C:" } else { "" };
        let i = PathInfo::new(&p(&format!(r"{root}\x\y\name.ext")));
        assert_eq!(FilteredPath::new(&i, part::FILE).filtered(), "name");
        assert_eq!(FilteredPath::new(&i, part::EXT).filtered(), ".ext");
        assert_eq!(FilteredPath::new(&i, part::FILE | part::EXT).filtered(), "name.ext");
        assert_eq!(FilteredPath::new(&i, part::DIRS | part::FILE | part::EXT).filtered(), p(r"x\y\name.ext"));
        let mut f = FilteredPath::new(&i, part::FILE);
        f.set_filtered("other".into());
        assert_eq!(f.full_path(), p(&format!(r"{root}\x\y\other.ext")));
    }

    #[test]
    fn rit_flags() {
        assert_eq!(part::from_rit("Dirs+File+Ext"), part::DIRS | part::FILE | part::EXT);
        assert_eq!(part::to_rit(part::FILE | part::EXT), "File+Ext");
        assert_eq!(part::from_rit("LastDir"), part::LAST_DIR);
        assert!(!part::is_valid(part::LAST_DIR | part::FILE));
    }

    // wernight/renameit#5: renaming the extension ".test" to ".foo.bar".
    #[test]
    fn renamed_part_of_new_path() {
        let before = p(r"\d\name.test");
        let fp = FilteredPath::new(&PathInfo::new(&before), part::EXT);
        assert_eq!(fp.filtered(), ".test");
        assert_eq!(fp.renamed_part(&p(r"\d\name.foo.bar")), Some(".foo.bar"));
        let fp = FilteredPath::new(&PathInfo::new(&before), part::FILE);
        assert_eq!(fp.renamed_part(&p(r"\d\other (2).test")), Some("other (2)"));
        assert_eq!(fp.renamed_part(&p(r"\e\name.test")), None);
    }

    // wernight/renameit#43, #38: files at the root of a drive or of a network share.
    #[cfg(windows)]
    #[test]
    fn roots_and_network_paths() {
        let i = PathInfo::new(r"C:\file.txt");
        assert_eq!((i.root(), i.directory(), i.file_name()), (r"C:\", r"C:\", "file.txt"));
        assert_eq!(FilteredPath::new(&i, part::FILE).filtered(), "file");
        let i = PathInfo::new(r"\\server\share\file.txt");
        assert_eq!((i.root(), i.directory(), i.file_name()), (r"\\server\share\", r"\\server\share\", "file.txt"));
        let i = PathInfo::new(r"\\server\share\dir\file.txt");
        assert_eq!(FilteredPath::new(&i, part::DIRS | part::FILE).filtered(), r"dir\file");
        let i = PathInfo::new(r"\\?\UNC\server\share\file.txt");
        assert_eq!(i.file_name(), "file.txt");
    }
}
