//! Safe renaming of a list of files or folders.
//!
//! * Problems are detected before renaming anything (conflicts, invalid names...).
//! * The renaming order is computed: `A->B, B->C` renames `B` first.
//! * Cycles use a temporary name: `A->B, B->A` becomes `A->T, B->A, T->B`.
//! * Folders are first moved flat into a temporary folder and then to their
//!   final place, so any reorganization of a folder tree is possible.
//! * Missing folders are created and emptied folders are removed.
//! * When a step fails, everything done so far is rolled back.

use crate::path::{fs_key, PathInfo, SEP};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operation {
    pub before: String,
    pub after: String,
}

/// The higher the value, the more serious the problem.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProblemCode {
    RiskyFileName,
    RiskyDirectoryName,
    LongerThanMaxPath,
    RootChanged,
    Conflict,
    InvalidFileName,
    InvalidDirectoryName,
    SeparatorMissing,
    FileMissing,
    InUse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Warning,
    Error,
}

impl ProblemCode {
    pub fn level(self) -> Level {
        match self {
            ProblemCode::RiskyFileName | ProblemCode::RiskyDirectoryName | ProblemCode::LongerThanMaxPath => {
                Level::Warning
            }
            _ => Level::Error,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub code: ProblemCode,
    pub message: String,
}

impl Problem {
    pub fn level(&self) -> Level {
        self.code.level()
    }
}

/// A list of renaming operations, of files only or of folders only.
#[derive(Clone, Debug)]
pub struct RenamingList {
    pub ops: Vec<Operation>,
    /// The most serious problem of each operation (filled by [`RenamingList::check`]).
    pub problems: Vec<Option<Problem>>,
    pub directories: bool,
}

/// One action performed on the disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Rename { from: String, to: String },
    CreateDir(String),
    RemoveDir(String),
}

impl std::fmt::Display for Action {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Action::Rename { from, to } => write!(f, "rename \"{from}\" -> \"{to}\""),
            Action::CreateDir(d) => write!(f, "create folder \"{d}\""),
            Action::RemoveDir(d) => write!(f, "remove empty folder \"{d}\""),
        }
    }
}

#[derive(Clone, Debug)]
pub struct RenameReport {
    /// Actions done (and still in effect) on the disk.
    pub done: Vec<Action>,
    /// The step that failed, with the error.
    pub failure: Option<(Action, String)>,
    /// Actions that could not be undone during the roll back.
    pub rollback_failures: Vec<(Action, String)>,
}

impl RenameReport {
    /// Summary for the user, ex: "3 files renamed (5 operations: 3 renamings,
    /// 1 folder created, 1 empty folder removed)."
    pub fn summary(&self, list: &RenamingList) -> String {
        let n = list.len();
        let what = match (list.directories, n) {
            (true, 1) => "folder",
            (true, _) => "folders",
            (false, 1) => "file",
            (false, _) => "files",
        };
        let count = |f: fn(&Action) -> bool| self.done.iter().filter(|a| f(a)).count();
        let renames = count(|a| matches!(a, Action::Rename { .. }));
        let created = count(|a| matches!(a, Action::CreateDir(_)));
        let removed = count(|a| matches!(a, Action::RemoveDir(_)));
        let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        let mut details = vec![plural(renames, "renaming", "renamings")];
        if created > 0 {
            details.push(plural(created, "folder created", "folders created"));
        }
        if removed > 0 {
            details.push(plural(removed, "empty folder removed", "empty folders removed"));
        }
        format!("{n} {what} renamed ({}: {}).", plural(self.done.len(), "operation", "operations"), details.join(", "))
    }

    pub fn success(&self) -> bool {
        self.failure.is_none()
    }
}

enum Step {
    Rename(String, String),
    /// Create the missing folders of this path.
    EnsureDir(String),
    RemoveDirIfEmpty(String),
}

impl RenamingList {
    /// Create the list of operations. Operations not changing the path are dropped.
    /// For folders, the renaming of a parent folder is applied to its sub-folders.
    pub fn new(before: &[String], after: &[String], directories: bool) -> Self {
        assert_eq!(before.len(), after.len());
        let mut ops: Vec<Operation> = before
            .iter()
            .zip(after)
            .map(|(b, a)| Operation {
                before: PathInfo::new(b).path().to_string(),
                // A trailing separator means an empty name: keep it for check().
                after: if a.ends_with(crate::path::is_sep) { a.clone() } else { PathInfo::new(a).path().to_string() },
            })
            .filter(|o| o.before != o.after)
            .collect();
        if directories {
            propagate_parent_renames(&mut ops);
        }
        let problems = vec![None; ops.len()];
        RenamingList { ops, problems, directories }
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn error_count(&self) -> usize {
        self.problems.iter().flatten().filter(|p| p.level() == Level::Error).count()
    }

    pub fn warning_count(&self) -> usize {
        self.problems.iter().flatten().filter(|p| p.level() == Level::Warning).count()
    }

    fn set_problem(&mut self, i: usize, code: ProblemCode, message: impl Into<String>) {
        let slot = &mut self.problems[i];
        if slot.as_ref().is_none_or(|p| code > p.code) {
            *slot = Some(Problem { code, message: message.into() });
        }
    }

    /// Look for problems before renaming. Returns true when there is none.
    pub fn check(&mut self) -> bool {
        self.problems = vec![None; self.ops.len()];
        let befores: HashSet<String> = self.ops.iter().map(|o| fs_key(&o.before)).collect();
        let mut afters: HashMap<String, usize> = HashMap::new();

        for i in 0..self.ops.len() {
            let before = self.ops[i].before.clone();
            let after = self.ops[i].after.clone();
            let after_info = PathInfo::new(&after);

            // Conflicts.
            let key = fs_key(&after);
            if path_exists(&after) && !befores.contains(&key) {
                self.set_problem(i, ProblemCode::Conflict, "Conflict: A file with the same name already exists on the disk.");
            } else if let Some(&j) = afters.get(&key) {
                let (bi, bj) = (self.ops[i].before.clone(), self.ops[j].before.clone());
                self.set_problem(i, ProblemCode::Conflict, format!("Conflict: '{bj}' is going to have the same name as this one."));
                self.set_problem(j, ProblemCode::Conflict, format!("Conflict: '{bi}' is going to have the same name as this one."));
            } else {
                afters.insert(key, i);
            }

            // Still existing / in use.
            if !path_exists(&before) {
                self.set_problem(i, ProblemCode::FileMissing, "Removed: The file has been deleted from the disk.");
            } else if is_in_use(&before) {
                self.set_problem(i, ProblemCode::InUse, "In use: The file is opened by another process.");
            }

            // New name (a path ending by a separator has an empty name).
            let name = if after.ends_with(crate::path::is_sep) { "" } else { after_info.file_name() };
            if let Some((code, msg)) = check_name(name, after_info.stem(), !self.directories) {
                self.set_problem(i, code, msg);
            }

            // New directories.
            if after_info.root().is_empty() {
                self.set_problem(i, ProblemCode::SeparatorMissing, format!("Directory separator missing: The path must start with a root (ex: {}).", if cfg!(windows) { r"C:\" } else { "/" }));
            }
            for dir in after_info.directories() {
                let without_ext = dir.split('.').next().unwrap_or(dir);
                if let Some((code, msg)) = check_name(dir, without_ext, false) {
                    self.set_problem(i, code, msg);
                    break;
                }
            }
            if cfg!(windows) && after.encode_utf16().count() >= 260 {
                self.set_problem(i, ProblemCode::LongerThanMaxPath, "Risky file name: The full path's length exceeds the 260 characters limit. Some applications may not support it.");
            }

            if self.directories && fs_key(PathInfo::new(&before).root()) != fs_key(after_info.root()) {
                self.set_problem(i, ProblemCode::RootChanged, "Cannot move a folder from one drive to another.");
            }
        }
        self.error_count() == 0 && self.warning_count() == 0
    }

    /// Rename everything. On failure, what was done is rolled back.
    pub fn perform(&self, progress: &mut dyn FnMut(usize, usize)) -> RenameReport {
        let steps = if self.directories { self.plan_directories() } else { self.plan_files() };
        execute(steps, progress)
    }

    /// The ordered list of disk actions that would be performed (for display).
    pub fn plan(&self) -> Vec<String> {
        let steps = if self.directories { self.plan_directories() } else { self.plan_files() };
        steps
            .iter()
            .map(|s| match s {
                Step::Rename(a, b) => format!("rename \"{a}\" -> \"{b}\""),
                Step::EnsureDir(d) => format!("create folder \"{d}\" if missing"),
                Step::RemoveDirIfEmpty(d) => format!("remove folder \"{d}\" if empty"),
            })
            .collect()
    }

    fn plan_files(&self) -> Vec<Step> {
        let (folder_moves, moved_ops) = folder_moves(&self.ops);
        let ops = &moved_ops;
        let n = ops.len();
        let after_index: HashMap<String, usize> =
            ops.iter().enumerate().map(|(i, o)| (fs_key(&o.after), i)).collect();
        let all_afters: HashSet<String> = after_index.keys().cloned().collect();

        // succ[i] = j  <=>  op j takes the name freed by op i (i must be renamed before j).
        let mut succ = vec![None; n];
        let mut has_pred = vec![false; n];
        for i in 0..n {
            if let Some(&j) = after_index.get(&fs_key(&ops[i].before))
                && j != i {
                    succ[i] = Some(j);
                    has_pred[j] = true;
                }
        }

        let mut renames: Vec<(String, String)> = Vec::with_capacity(n);
        let mut visited = vec![false; n];

        // Chains: start from operations nobody waits for, longest path first.
        let mut starts: Vec<usize> = (0..n).filter(|&i| !has_pred[i]).collect();
        starts.sort_by(|&a, &b| ops[b].before.len().cmp(&ops[a].before.len()).then(ops[a].before.cmp(&ops[b].before)));
        for s in starts {
            let mut i = s;
            loop {
                visited[i] = true;
                renames.push((ops[i].before.clone(), ops[i].after.clone()));
                match succ[i] {
                    Some(j) if !visited[j] => i = j,
                    _ => break,
                }
            }
        }

        // What remains are cycles: break each one with a temporary name.
        for x in 0..n {
            if visited[x] {
                continue;
            }
            let temp = unique_temp_name(&ops[x].after, &all_afters);
            renames.push((ops[x].before.clone(), temp.clone()));
            visited[x] = true;
            let mut i = x;
            while let Some(j) = succ[i] {
                if visited[j] {
                    break;
                }
                visited[j] = true;
                renames.push((ops[j].before.clone(), ops[j].after.clone()));
                i = j;
            }
            renames.push((temp, ops[x].after.clone()));
        }

        let mut steps: Vec<Step> = directory_case_renames(&self.ops)
            .into_iter()
            .map(|(from, to)| Step::Rename(from, to))
            .collect();
        for (from, to) in folder_moves {
            steps.push(Step::EnsureDir(PathInfo::new(&to).directory().to_string()));
            steps.push(Step::Rename(from, to));
        }
        for (from, to) in renames {
            steps.push(Step::EnsureDir(PathInfo::new(&to).directory().to_string()));
            steps.push(Step::Rename(from, to));
        }
        steps.extend(emptied_dirs(&self.ops).into_iter().map(Step::RemoveDirIfEmpty));
        steps
    }

    fn plan_directories(&self) -> Vec<Step> {
        let mut steps = Vec::new();
        let (case_only, moved): (Vec<&Operation>, Vec<&Operation>) =
            self.ops.iter().partition(|o| fs_key(&o.before) == fs_key(&o.after));

        for o in &case_only {
            steps.push(Step::Rename(o.before.clone(), o.after.clone()));
        }
        if moved.is_empty() {
            return steps;
        }

        // One temporary folder per root, in the common parent folder.
        let afters: Vec<String> = moved.iter().map(|o| fs_key(&o.after)).collect();
        let mut temps: HashMap<String, String> = HashMap::new();
        for o in &moved {
            let info = PathInfo::new(&o.before);
            let root = fs_key(info.root());
            let parent = info.directory().trim_end_matches(SEP).to_string();
            let common = match temps.get(&root) {
                None => parent,
                Some(c) => common_dir(c, &parent),
            };
            temps.insert(root, common);
        }
        for common in temps.values_mut() {
            *common = unique_temp_dir(common, &afters);
            steps.push(Step::EnsureDir(format!("{common}{SEP}")));
        }

        // Move flat into the temporary folder, longest path first.
        let mut first: Vec<(usize, &Operation)> = moved.iter().copied().enumerate().collect();
        first.sort_by(|a, b| b.1.before.len().cmp(&a.1.before.len()).then(a.1.before.cmp(&b.1.before)));
        let mut temp_of = vec![String::new(); moved.len()];
        for (k, o) in &first {
            let info = PathInfo::new(&o.before);
            let temp_dir = &temps[&fs_key(info.root())];
            let flat = format!("{temp_dir}{SEP}{k}_{}", info.file_name());
            temp_of[*k] = flat.clone();
            steps.push(Step::Rename(o.before.clone(), flat));
        }

        // Move to the final place, shortest path first.
        let mut second: Vec<(usize, &Operation)> = moved.iter().copied().enumerate().collect();
        second.sort_by(|a, b| a.1.after.len().cmp(&b.1.after.len()).then(a.1.after.cmp(&b.1.after)));
        for (k, o) in second {
            steps.push(Step::EnsureDir(PathInfo::new(&o.after).directory().to_string()));
            steps.push(Step::Rename(temp_of[k].clone(), o.after.clone()));
        }

        for temp in temps.values() {
            steps.push(Step::RemoveDirIfEmpty(temp.clone()));
        }
        let moved_ops: Vec<Operation> = moved.into_iter().cloned().collect();
        steps.extend(emptied_dirs(&moved_ops).into_iter().map(Step::RemoveDirIfEmpty));
        steps
    }
}

/// When renaming `A -> X` and `A/B -> A/C`, make the second `A/B -> X/C`.
fn propagate_parent_renames(ops: &mut [Operation]) {
    let mut order: Vec<usize> = (0..ops.len()).collect();
    order.sort_by_key(|&i| ops[i].before.len());
    // before key + SEP -> after + SEP
    let mut done: HashMap<String, String> = HashMap::with_capacity(ops.len());
    for i in order {
        let after_key = fs_key(&ops[i].after);
        // The longest renamed parent folder (prefix ending by a separator).
        let best = after_key
            .char_indices()
            .rev()
            .filter(|&(_, c)| c == SEP)
            .find_map(|(p, c)| done.get(&after_key[..p + c.len_utf8()]).map(|a| (p + c.len_utf8(), a)));
        if let Some((key_len, a)) = best {
            // Byte offset in the original string corresponding to the key prefix.
            let prefix_chars = after_key[..key_len].chars().count();
            let cut = ops[i].after.char_indices().nth(prefix_chars).map(|(p, _)| p).unwrap_or(ops[i].after.len());
            ops[i].after = format!("{a}{}", &ops[i].after[cut..]);
        }
        done.insert(format!("{}{SEP}", fs_key(&ops[i].before)), format!("{}{SEP}", ops[i].after));
    }
}

/// Replace the first `prefix_chars` characters of `path` by `new_prefix`.
fn replace_prefix(path: &str, prefix_chars: usize, new_prefix: &str) -> String {
    let cut = path.char_indices().nth(prefix_chars).map(|(p, _)| p).unwrap_or(path.len());
    format!("{new_prefix}{}", &path[cut..])
}

/// When all the files of a folder are moved into the same new folder
/// (`D\x -> E\x` for every file of `D`, and `E` doesn't exist), the folder
/// itself is moved, with its sub-folders and attributes.
///
/// Returns the folder moves (parents first) and the operations with their
/// "before" paths updated as they will be after the folder moves (operations
/// that have nothing left to do are removed).
fn folder_moves(ops: &[Operation]) -> (Vec<(String, String)>, Vec<Operation>) {
    let mut ops = ops.to_vec();
    let original: Vec<String> = ops.iter().map(|o| o.before.clone()).collect();

    // Operations grouped by their original folder, parents first.
    let mut groups: BTreeMap<(usize, String), Vec<usize>> = BTreeMap::new();
    for (i, b) in original.iter().enumerate() {
        let dir = PathInfo::new(b).directory().to_string();
        groups.entry((dir.len(), fs_key(&dir))).or_default().push(i);
    }

    let mut moves = Vec::new();
    let mut created: HashSet<String> = HashSet::new();
    for idx in groups.into_values() {
        let dir_of = |p: &str| PathInfo::new(p).directory().trim_end_matches(SEP).to_string();
        let current = dir_of(&ops[idx[0]].before);
        let target = dir_of(&ops[idx[0]].after);
        let (cur_key, target_key) = (fs_key(&current), fs_key(&target));

        // All the operations of the folder go to the same other folder.
        if cur_key == target_key || idx.iter().any(|&i| fs_key(&dir_of(&ops[i].after)) != target_key) {
            continue;
        }
        // Not a root, not into itself, not into one of its parents.
        if PathInfo::new(&current).file_name().is_empty()
            || PathInfo::new(&target).file_name().is_empty()
            || target_key.starts_with(&format!("{cur_key}{SEP}"))
            || cur_key.starts_with(&format!("{target_key}{SEP}"))
        {
            continue;
        }
        // The new folder doesn't exist yet.
        if path_exists(&target) || created.contains(&target_key) {
            continue;
        }
        // Every file of the folder is moved.
        let original_dir = PathInfo::new(&original[idx[0]]).directory().to_string();
        let moved: HashSet<String> = idx.iter().map(|&i| fs_key(&original[i])).collect();
        let Ok(entries) = std::fs::read_dir(long_path(&original_dir)) else { continue };
        let all_moved = entries
            .flatten()
            .filter(|e| !e.file_type().map(|t| t.is_dir()).unwrap_or(true))
            .all(|e| moved.contains(&fs_key(&format!("{original_dir}{}", e.file_name().to_string_lossy()))));
        if !all_moved {
            continue;
        }

        // Move the folder, and update the paths of everything inside it
        // (what was going to stay inside it follows it).
        let prefix = format!("{cur_key}{SEP}");
        let prefix_chars = current.chars().count() + 1;
        for o in ops.iter_mut() {
            if fs_key(&o.before).starts_with(&prefix) {
                o.before = replace_prefix(&o.before, prefix_chars, &format!("{target}{SEP}"));
            }
            if fs_key(&o.after).starts_with(&prefix) {
                o.after = replace_prefix(&o.after, prefix_chars, &format!("{target}{SEP}"));
            }
        }
        created.insert(target_key);
        moves.push((current, target));
    }
    ops.retain(|o| o.before != o.after);
    (moves, ops)
}

/// On case-insensitive file systems, moving `A\x` to `a\x` doesn't change the
/// case of the existing folder `A`: rename the folders whose case was changed
/// by the filters (parents first). When operations disagree, the case of the
/// shortest path prevails.
fn directory_case_renames(ops: &[Operation]) -> Vec<(String, String)> {
    if !cfg!(any(windows, target_os = "macos")) {
        return Vec::new();
    }
    let mut order: Vec<&Operation> = ops.iter().collect();
    order.sort_by_key(|o| PathInfo::new(&o.after).directory().len());

    let mut seen = HashSet::new();
    let mut wanted: Vec<String> = Vec::new();
    for o in order {
        let after = PathInfo::new(&o.after);
        let mut prefix = after.root().to_string();
        for d in after.directories() {
            prefix.push_str(d);
            // Only the folders whose case was changed by the filters.
            let changed = !o.before.starts_with(&format!("{prefix}{SEP}"))
                && fs_key(&o.before).starts_with(&fs_key(&format!("{prefix}{SEP}")));
            if changed && seen.insert(fs_key(&prefix)) {
                wanted.push(prefix.clone());
            }
            prefix.push(SEP);
        }
    }
    wanted.sort_by_key(|w| w.len());

    let mut out = Vec::new();
    for w in wanted {
        let info = PathInfo::new(&w);
        let (parent, name) = (info.directory(), info.file_name());
        let Ok(entries) = std::fs::read_dir(long_path(parent)) else { continue };
        let actual = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .find(|n| n.to_lowercase() == name.to_lowercase());
        if let Some(actual) = actual.filter(|a| a != name) {
            let current = format!("{parent}{actual}");
            // Like the original, system folders are never renamed.
            if !crate::collect::is_system(std::path::Path::new(&long_path(&current))) {
                out.push((current, w));
            }
        }
    }
    out
}

/// Parent folders that may become empty after renaming, deepest first.
fn emptied_dirs(ops: &[Operation]) -> Vec<String> {
    let mut set: BTreeSet<(std::cmp::Reverse<usize>, String)> = BTreeSet::new();
    let mut seen = HashSet::new();
    for o in ops {
        let b = PathInfo::new(&o.before);
        let a = PathInfo::new(&o.after);
        if fs_key(b.directory()) == fs_key(a.directory()) {
            continue;
        }
        let mut parent = b.root().to_string();
        for d in b.directories() {
            parent.push_str(d);
            parent.push(SEP);
            if seen.insert(fs_key(&parent)) {
                set.insert((std::cmp::Reverse(parent.len()), parent.clone()));
            }
        }
    }
    set.into_iter().map(|(_, p)| p).collect()
}

fn common_dir(a: &str, b: &str) -> String {
    let mut c = a.to_string();
    while !fs_key(&format!("{b}{SEP}")).starts_with(&fs_key(&format!("{c}{SEP}"))) {
        match c.rfind(SEP) {
            Some(p) => c.truncate(p),
            None => {
                c.clear();
                break;
            }
        }
    }
    c
}

fn pseudo_random() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.finish()
}

fn unique_temp_dir(parent: &str, afters: &[String]) -> String {
    loop {
        let r = pseudo_random() % 100_000_000;
        let candidate = format!("{parent}{SEP}renameit-{:04}-{:04}", r / 10_000, r % 10_000);
        let key = fs_key(&candidate);
        if !path_exists(&candidate) && !afters.iter().any(|a| a.starts_with(&key)) {
            return candidate;
        }
    }
}

fn unique_temp_name(path: &str, afters: &HashSet<String>) -> String {
    let base = format!("{path}~TMP");
    let mut candidate = base.clone();
    let mut k = 2;
    while path_exists(&candidate) || afters.contains(&fs_key(&candidate)) {
        candidate = format!("{base}{k}");
        k += 1;
    }
    candidate
}

fn execute(steps: Vec<Step>, progress: &mut dyn FnMut(usize, usize)) -> RenameReport {
    let total = steps.len();
    let mut done: Vec<Action> = Vec::new();
    let mut failure = None;

    for (n, step) in steps.into_iter().enumerate() {
        progress(n, total);
        match step {
            Step::Rename(from, to) => {
                let action = Action::Rename { from: from.clone(), to: to.clone() };
                match rename_no_replace(&from, &to) {
                    Ok(()) => done.push(action),
                    Err(e) => {
                        failure = Some((action, e.to_string()));
                        break;
                    }
                }
            }
            Step::EnsureDir(dir) => {
                if let Err((d, e)) = create_missing_dirs(&dir, &mut done) {
                    failure = Some((Action::CreateDir(d), e.to_string()));
                    break;
                }
            }
            Step::RemoveDirIfEmpty(dir) => {
                if dir_is_empty(&dir) && std::fs::remove_dir(long_path(&dir)).is_ok() {
                    done.push(Action::RemoveDir(dir));
                }
            }
        }
    }
    progress(total, total);

    let mut rollback_failures = Vec::new();
    if failure.is_some() {
        while let Some(action) = done.pop() {
            let undo = match &action {
                Action::Rename { from, to } => rename_no_replace(to, from),
                Action::CreateDir(d) => std::fs::remove_dir(long_path(d)),
                Action::RemoveDir(d) => std::fs::create_dir(long_path(d)),
            };
            if let Err(e) = undo {
                rollback_failures.push((action, e.to_string()));
            }
        }
    }
    RenameReport { done, failure, rollback_failures }
}

fn create_missing_dirs(dir: &str, done: &mut Vec<Action>) -> Result<(), (String, io::Error)> {
    let mut missing = Vec::new();
    let mut cur = dir.trim_end_matches(SEP).to_string();
    while !cur.is_empty() && !path_exists(&cur) {
        missing.push(cur.clone());
        match cur.rfind(SEP) {
            Some(p) if p > 0 => cur.truncate(p),
            _ => break,
        }
    }
    for d in missing.into_iter().rev() {
        std::fs::create_dir(long_path(&d)).map_err(|e| (d.clone(), e))?;
        done.push(Action::CreateDir(d));
    }
    Ok(())
}

fn dir_is_empty(dir: &str) -> bool {
    std::fs::read_dir(long_path(dir)).map(|mut d| d.next().is_none()).unwrap_or(false)
}

/// The path to use with the system functions (handles long paths on Windows).
pub fn long_path(path: &str) -> String {
    if cfg!(windows) {
        if path.starts_with(r"\\?\") {
            path.to_string()
        } else if let Some(rest) = path.strip_prefix(r"\\") {
            format!(r"\\?\UNC\{rest}")
        } else if PathInfo::new(path).root().len() == 3 {
            format!(r"\\?\{path}")
        } else {
            path.to_string()
        }
    } else {
        path.to_string()
    }
}

pub fn path_exists(path: &str) -> bool {
    if cfg!(windows) && path.trim_end_matches(SEP).ends_with('.') {
        return false; // No file or folder can end by a dot.
    }
    std::fs::symlink_metadata(long_path(path)).is_ok()
}

#[cfg(windows)]
fn is_in_use(path: &str) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    match std::fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(7)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(long_path(path))
    {
        Ok(_) => false,
        Err(e) => e.raw_os_error() == Some(ERROR_SHARING_VIOLATION),
    }
}

#[cfg(not(windows))]
fn is_in_use(_path: &str) -> bool {
    false
}

/// Rename without ever replacing an existing file.
#[cfg(windows)]
pub fn rename_no_replace(from: &str, to: &str) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let wide = |s: &str| -> Vec<u16> { long_path(s).encode_utf16().chain(std::iter::once(0)).collect() };
    let (f, t) = (wide(from), wide(to));
    // Flags = 0: fails if the destination exists (except for a case-only change).
    if unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Rename without ever replacing an existing file.
#[cfg(not(windows))]
pub fn rename_no_replace(from: &str, to: &str) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    if let Ok(dest) = std::fs::symlink_metadata(to) {
        let src = std::fs::symlink_metadata(from)?;
        // Allowed only when it's the same file (case change on a case-insensitive file system).
        if src.dev() != dest.dev() || src.ino() != dest.ino() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "the destination already exists"));
        }
    }
    std::fs::rename(from, to)
}

fn check_name(name: &str, without_ext: &str, is_file: bool) -> Option<(ProblemCode, &'static str)> {
    use ProblemCode::*;
    let (invalid, risky) = if is_file { (InvalidFileName, RiskyFileName) } else { (InvalidDirectoryName, RiskyDirectoryName) };

    if name.is_empty() {
        return Some((invalid, if is_file { "Empty file name." } else { "Empty folder name: there is a double separator in the path." }));
    }
    let bad_char = if cfg!(windows) {
        name.chars().any(|c| "\\/:*?\"<>|".contains(c) || (c as u32) < 0x20) || name.ends_with('.')
    } else {
        name.chars().any(|c| c == '/' || c == '\0')
    };
    if bad_char {
        return Some((
            invalid,
            if cfg!(windows) {
                "Invalid name: Contains forbidden characters (\\ / : * ? \" < > | or control characters) or ends by a dot."
            } else {
                "Invalid name: Contains forbidden characters."
            },
        ));
    }
    // File systems limit a name to 255 UTF-16 units (Windows) or bytes (Unix).
    let units = if cfg!(windows) { name.encode_utf16().count() } else { name.len() };
    if units > 255 {
        return Some((invalid, "Invalid name: The name is too long (exceeds 255 characters)."));
    }
    if name.chars().count() > 120 {
        return Some((risky, if is_file { "Risky file name: The name is too long (exceeds 120 characters)." } else { "Risky folder name: The name is too long (exceeds 120 characters)." }));
    }
    if cfg!(windows) {
        let upper = without_ext.to_uppercase();
        let reserved = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "CLOCK$" | "NUL")
            || (upper.len() == 4
                && (upper.starts_with("COM") || upper.starts_with("LPT"))
                && matches!(upper.as_bytes()[3], b'1'..=b'9'));
        if reserved {
            return Some((risky, "Risky name: The name is reserved by the system (CON, PRN, AUX, CLOCK$, NUL, COM1..9, LPT1..9)."));
        }
    }
    if name.starts_with(' ') || name.ends_with(' ') {
        return Some((risky, if is_file { "Risky file name: Spaces before or after the name should be avoided." } else { "Risky folder name: Spaces before or after the name should be avoided." }));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("renameit-test-{name}-{}", pseudo_random()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn s(p: &std::path::Path) -> String {
        p.to_string_lossy().to_string()
    }

    #[test]
    fn cycle() {
        let d = temp_dir("cycle");
        for n in ["1", "2", "3"] {
            fs::write(d.join(n), n).unwrap();
        }
        // 1->2, 2->3, 3->1
        let before: Vec<String> = ["1", "2", "3"].iter().map(|n| s(&d.join(n))).collect();
        let after: Vec<String> = ["2", "3", "1"].iter().map(|n| s(&d.join(n))).collect();
        let mut list = RenamingList::new(&before, &after, false);
        assert!(list.check(), "{:?}", list.problems);
        let r = list.perform(&mut |_, _| {});
        assert!(r.success(), "{:?}", r.failure);
        assert_eq!(fs::read_to_string(d.join("2")).unwrap(), "1");
        assert_eq!(fs::read_to_string(d.join("3")).unwrap(), "2");
        assert_eq!(fs::read_to_string(d.join("1")).unwrap(), "3");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn conflicts_detected() {
        let d = temp_dir("conflict");
        fs::write(d.join("a"), "").unwrap();
        fs::write(d.join("b"), "").unwrap();
        fs::write(d.join("c"), "").unwrap();
        let before = vec![s(&d.join("a")), s(&d.join("b"))];
        let after = vec![s(&d.join("c")), s(&d.join("x"))];
        let mut list = RenamingList::new(&before, &after, false);
        assert!(!list.check());
        assert_eq!(list.problems[0].as_ref().unwrap().code, ProblemCode::Conflict);
        assert!(list.problems[1].is_none());
        fs::remove_dir_all(d).unwrap();
    }

    // wernight/renameit#50: renaming must never delete or overwrite a file,
    // even when the problems are ignored.
    #[test]
    fn never_overwrites() {
        let d = temp_dir("overwrite");
        fs::write(d.join("a"), "A").unwrap();
        fs::write(d.join("b"), "B").unwrap();
        fs::write(d.join("keep"), "K").unwrap();
        let before = vec![s(&d.join("a")), s(&d.join("b"))];
        let after = vec![s(&d.join("x")), s(&d.join("x"))];
        let mut list = RenamingList::new(&before, &after, false);
        assert!(!list.check());
        assert!(list.problems.iter().all(|p| p.as_ref().is_some_and(|p| p.level() == Level::Error)));
        // Ignoring the problems: the renaming fails and is reverted.
        assert!(!list.perform(&mut |_, _| {}).success());
        // Onto an existing file that isn't renamed.
        let list = RenamingList::new(&[s(&d.join("a"))], &[s(&d.join("keep"))], false);
        assert!(!list.perform(&mut |_, _| {}).success());
        let content = |n: &str| fs::read_to_string(d.join(n)).unwrap();
        assert_eq!((content("a"), content("b"), content("keep")), ("A".into(), "B".into(), "K".into()));
        assert!(!d.join("x").exists());
        fs::remove_dir_all(d).unwrap();
    }

    // wernight/renameit#2: renaming to an empty name.
    #[test]
    fn empty_name_is_an_error() {
        let d = temp_dir("empty");
        fs::write(d.join("a"), "").unwrap();
        let mut list = RenamingList::new(&[s(&d.join("a"))], &[format!("{}{SEP}", s(&d))], false);
        assert!(!list.check());
        assert_eq!(list.problems[0].as_ref().unwrap().code, ProblemCode::InvalidFileName);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn rollback_on_failure() {
        let d = temp_dir("rollback");
        fs::write(d.join("a"), "").unwrap();
        // "b" doesn't exist: its renaming fails, "a" must be restored.
        let before = vec![s(&d.join("a")), s(&d.join("b"))];
        let after = vec![s(&d.join("sub").join("a2")), s(&d.join("b2"))];
        let list = RenamingList::new(&before, &after, false);
        let r = list.perform(&mut |_, _| {});
        assert!(!r.success());
        assert!(d.join("a").exists());
        assert!(!d.join("sub").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn name_length_limits() {
        let long = "a".repeat(256);
        assert_eq!(check_name(&long, &long, true).map(|p| p.0), Some(ProblemCode::InvalidFileName));
        let risky = "a".repeat(200);
        assert_eq!(check_name(&risky, &risky, true).map(|p| p.0), Some(ProblemCode::RiskyFileName));
    }

    #[test]
    fn folder_moved_with_its_files() {
        let d = temp_dir("move");
        fs::create_dir_all(d.join("A").join("Sub")).unwrap();
        fs::write(d.join("A").join("f"), "").unwrap();
        fs::write(d.join("A").join("Sub").join("g"), "").unwrap();
        fs::create_dir_all(d.join("A").join("Sub2")).unwrap();
        fs::write(d.join("A").join("Sub2").join("h"), "").unwrap();
        fs::create_dir_all(d.join("B")).unwrap();
        fs::write(d.join("B").join("f"), "").unwrap();
        fs::write(d.join("B").join("keep"), "").unwrap();
        // All the files of A go to A2 (new): A is moved with Sub.
        // Not all the files of B go to B2: only B\f is moved.
        // A\Sub2 is renamed A\Sub3 "in place": it follows A to A2.
        let before = vec![s(&d.join("A").join("f")), s(&d.join("B").join("f")), s(&d.join("A").join("Sub2").join("h"))];
        let after = vec![s(&d.join("A2").join("f")), s(&d.join("B2").join("f")), s(&d.join("A").join("Sub3").join("h"))];
        let mut list = RenamingList::new(&before, &after, false);
        assert!(list.check(), "{:?}", list.problems);
        let r = list.perform(&mut |_, _| {});
        assert!(r.success(), "{:?}", r.failure);
        assert!(d.join("A2").join("f").exists());
        assert!(d.join("A2").join("Sub").join("g").exists());
        assert!(d.join("A2").join("Sub3").join("h").exists());
        assert!(!d.join("A").exists());
        assert!(d.join("B2").join("f").exists());
        assert!(d.join("B").join("keep").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn folder_tree() {
        let d = temp_dir("tree");
        fs::create_dir_all(d.join("A-x").join("B-x")).unwrap();
        fs::write(d.join("A-x").join("B-x").join("f"), "").unwrap();
        let before = vec![s(&d.join("A-x")), s(&d.join("A-x").join("B-x"))];
        let after = vec![s(&d.join("A")), s(&d.join("A-x").join("B"))];
        let mut list = RenamingList::new(&before, &after, true);
        assert!(list.check(), "{:?}", list.problems);
        let r = list.perform(&mut |_, _| {});
        assert!(r.success(), "{:?}", r.failure);
        assert!(d.join("A").join("B").join("f").exists());
        assert!(!d.join("A-x").exists());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
        fs::remove_dir_all(d).unwrap();
    }
}
