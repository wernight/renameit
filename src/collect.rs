//! Build the lists of files and folders to rename.

use crate::path::{fs_key, PathInfo};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

/// Progress of a folder scan running in another thread.
#[derive(Default, Clone)]
pub struct Progress {
    /// Number of files and folders read so far.
    pub count: Arc<AtomicUsize>,
    /// Set to stop the scan.
    pub cancel: Arc<AtomicBool>,
}

/// The files and folders added for renaming.
#[derive(Default, Clone)]
pub struct FileList {
    pub files: Vec<String>,
    pub dirs: Vec<String>,
    /// Paths that could not be added, with the reason.
    pub not_added: Vec<(String, String)>,
    seen_files: HashSet<String>,
    seen_dirs: HashSet<String>,
    /// Reported while reading folders (and checked to stop).
    pub progress: Option<Progress>,
}

impl FileList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        *self = FileList::default();
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.dirs.is_empty()
    }

    /// Update the paths after a renaming (`(before, after)` pairs): renamed
    /// files and folders get their new path, and so does everything inside a
    /// renamed folder. The order of the lists is kept.
    pub fn apply_renames(&mut self, renames: &[(String, String)]) {
        // Look up each path and its parent folders, longest first, so the
        // deepest renamed folder wins (linear in the size of the list).
        let mut by_key: HashMap<String, &str> = HashMap::with_capacity(renames.len());
        for (before, after) in renames {
            by_key.entry(fs_key(before)).or_insert(after.as_str());
        }
        let new_path = |path: &str| -> Option<String> {
            let ends = std::iter::once(path.len())
                .chain(path.char_indices().rev().filter(|&(_, c)| crate::path::is_sep(c)).map(|(i, _)| i));
            for end in ends {
                if let Some(after) = by_key.get(&fs_key(&path[..end])) {
                    return Some(format!("{after}{}", &path[end..]));
                }
            }
            None
        };
        for f in self.files.iter_mut().chain(self.dirs.iter_mut()) {
            if let Some(p) = new_path(f) {
                *f = p;
            }
        }
        self.seen_files = self.files.iter().map(|f| fs_key(f)).collect();
        self.seen_dirs = self.dirs.iter().map(|d| fs_key(d)).collect();
    }

    /// Add a path given by the user: a file, a folder (its content is added,
    /// recursively if asked), or a wildcard pattern (`C:\foo\*.txt`).
    pub fn add_path(&mut self, arg: &str, recursive: bool) {
        let matches = match expand_wildcards(arg) {
            Some(m) => m,
            None => vec![PathBuf::from(arg)],
        };
        if matches.is_empty() {
            self.not_added.push((arg.to_string(), "No file matches.".into()));
        }
        for p in matches {
            if p.is_dir() {
                self.add_folder(&p);
                self.add_folder_content(&p, recursive);
            } else {
                self.add_file(&p);
            }
        }
    }

    /// Add one file.
    pub fn add_file(&mut self, path: &Path) -> bool {
        let Some(full) = self.full_path(path) else { return false };
        if !path.exists() {
            self.not_added.push((full, "File not found.".into()));
            return false;
        }
        self.insert_file(full, is_system(path))
    }

    fn insert_file(&mut self, full: String, system: bool) -> bool {
        if !self.seen_files.insert(fs_key(&full)) {
            self.not_added.push((full, "Already in the list.".into()));
            return false;
        }
        if system {
            self.not_added.push((full, "System files are not renamed.".into()));
            return false;
        }
        self.files.push(full);
        true
    }

    /// Add one folder (to be able to rename folders).
    pub fn add_folder(&mut self, path: &Path) -> bool {
        let Some(full) = self.full_path(path) else { return false };
        self.insert_folder(full, is_system(path))
    }

    fn insert_folder(&mut self, full: String, system: bool) -> bool {
        if !self.seen_dirs.insert(fs_key(&full)) {
            return false;
        }
        if system {
            self.not_added.push((full, "System folders are not renamed.".into()));
            return false;
        }
        self.dirs.push(full);
        true
    }

    fn cancelled(&self) -> bool {
        self.progress.as_ref().is_some_and(|p| p.cancel.load(Ordering::Relaxed))
    }

    /// Add the files in a folder (and its sub-folders when recursive).
    pub fn add_folder_content(&mut self, dir: &Path, recursive: bool) {
        if self.cancelled() {
            return;
        }
        let entries = match std::fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) => {
                self.not_added.push((dir.display().to_string(), e.to_string()));
                return;
            }
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        // Same order as Windows Explorer / NTFS.
        entries.sort_by_key(|e| e.file_name().to_string_lossy().to_uppercase());
        for e in entries {
            if self.cancelled() {
                return;
            }
            let p = e.path();
            // What the folder listing already tells: no access to each file
            // (slow on Windows, where every opening is scanned).
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let system = entry_is_system(&e);
            let Some(full) = self.full_path(&p) else { continue };
            if !is_dir {
                self.insert_file(full, system);
            } else {
                // The sub-folders can always be renamed; their content only
                // when recursive.
                self.insert_folder(full, system);
                if recursive {
                    self.add_folder_content(&p, recursive);
                }
            }
            if let Some(progress) = &self.progress {
                progress.count.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    fn full_path(&mut self, path: &Path) -> Option<String> {
        match std::path::absolute(path) {
            Ok(p) => {
                let s = p.to_string_lossy().to_string();
                Some(PathInfo::new(&s).path().to_string())
            }
            Err(e) => {
                self.not_added.push((path.display().to_string(), e.to_string()));
                None
            }
        }
    }
}

/// Whether a file or folder has the Windows "system" attribute.
#[cfg(windows)]
pub fn is_system(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
    std::fs::symlink_metadata(path)
        .map(|m| m.file_attributes() & FILE_ATTRIBUTE_SYSTEM != 0)
        .unwrap_or(false)
}

/// Whether a file or folder has the Windows "system" attribute.
#[cfg(not(windows))]
pub fn is_system(_path: &Path) -> bool {
    false
}

/// Whether an entry of a folder listing has the Windows "system" attribute
/// (read from the listing, without opening the file).
#[cfg(windows)]
fn entry_is_system(e: &std::fs::DirEntry) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
    e.metadata().map(|m| m.file_attributes() & FILE_ATTRIBUTE_SYSTEM != 0).unwrap_or(false)
}

#[cfg(not(windows))]
fn entry_is_system(_e: &std::fs::DirEntry) -> bool {
    false
}

/// Expand `?` and `*` in the last component of a path.
/// Returns `None` when there is no wildcard.
fn expand_wildcards(arg: &str) -> Option<Vec<PathBuf>> {
    let path = Path::new(arg);
    let name = path.file_name()?.to_string_lossy().to_string();
    if !name.contains(['*', '?']) {
        return None;
    }
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let mut out: Vec<PathBuf> = std::fs::read_dir(&parent)
        .map(|rd| {
            rd.flatten()
                .filter(|e| wildcard_match(&name, &e.file_name().to_string_lossy()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|p| p.to_string_lossy().to_uppercase());
    Some(out)
}

/// Case-insensitive match of `*` and `?` patterns.
pub fn wildcard_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut ni) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_applied_to_the_list() {
        let sep = crate::path::SEP;
        let p = |parts: &[&str]| parts.join(&sep.to_string());
        let mut list = FileList::new();
        list.files = vec![p(&["", "a", "x.txt"]), p(&["", "a", "sub", "y.txt"]), p(&["", "ab", "z.txt"])];
        list.dirs = vec![p(&["", "a"]), p(&["", "a", "sub"]), p(&["", "ab"])];
        // Renaming folders: the paths of the operations are final ("a\sub"
        // was renamed inside the renamed "a").
        let mut dirs_mode = list.clone();
        dirs_mode.apply_renames(&[(p(&["", "a"]), p(&["", "b"])), (p(&["", "a", "sub"]), p(&["", "b", "sub2"]))]);
        // What is inside a renamed folder follows it, but not "ab".
        assert_eq!(dirs_mode.files, vec![p(&["", "b", "x.txt"]), p(&["", "b", "sub2", "y.txt"]), p(&["", "ab", "z.txt"])]);
        assert_eq!(dirs_mode.dirs, vec![p(&["", "b"]), p(&["", "b", "sub2"]), p(&["", "ab"])]);
        // Renaming files.
        list.apply_renames(&[(p(&["", "a", "x.txt"]), p(&["", "c", "x2.txt"]))]);
        assert_eq!(list.files[0], p(&["", "c", "x2.txt"]));
        assert_eq!(list.dirs, vec![p(&["", "a"]), p(&["", "a", "sub"]), p(&["", "ab"])]);
    }

    #[test]
    fn progress_and_cancel() {
        let d = std::env::temp_dir().join(format!("renameit-progress-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sub")).unwrap();
        for n in ["a", "b", "sub/c"] {
            std::fs::write(d.join(n), "").unwrap();
        }
        let mut list = FileList::new();
        let progress = Progress::default();
        list.progress = Some(progress.clone());
        list.add_folder_content(&d, true);
        assert_eq!((list.files.len(), list.dirs.len()), (3, 1));
        assert_eq!(progress.count.load(Ordering::Relaxed), 4);
        // Cancelled: nothing more is read.
        let mut list = FileList::new();
        list.progress = Some(Progress::default());
        list.progress.as_ref().unwrap().cancel.store(true, Ordering::Relaxed);
        list.add_folder_content(&d, true);
        assert!(list.is_empty());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn wildcards() {
        assert!(wildcard_match("*.txt", "a.TXT"));
        assert!(wildcard_match("a?c*", "abcdef"));
        assert!(!wildcard_match("*.txt", "a.txt.bak"));
    }
}
