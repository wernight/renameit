//! Command-line interface, compatible with the original Rename-It!:
//!
//! `RenameIt.exe [/X] [/F filter.rit] [/LOG log.txt] path [/R] [/A] [path [/R] [/A]...]`

use crate::collect::FileList;
use crate::renamer::Level;
use std::io::Write;
use std::path::PathBuf;

pub const USAGE: &str = "\
Rename-It! - rename many files and folders at once.

Usage:
  RenameIt [/X] [/F filter.rit] [/LOG log.txt] [/W] path [/R] [/A] [path [/R] [/A] ...]

  path          A file, a folder or a wildcard pattern (ex: C:\\Music\\*.mp3).
                For a folder, the files it contains are added.
  /R            (after a path) Also add the sub-folders, recursively.
  /A            (after a path) Accepted for compatibility (system files and
                folders are never renamed).
  /F file.rit   Load the filters from that file.
  /X            Rename from the command-line without showing the window.
  /W            With /X: rename even when warnings are reported.
  /LOG file     With /X: write what was done to that file.
  /?            Show this help.

Without /X the window opens with the files and filters loaded.
";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PathArg {
    pub path: String,
    pub recursive: bool,
    pub all_files: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Args {
    pub execute: bool,
    pub filter_file: Option<PathBuf>,
    pub log_file: Option<PathBuf>,
    pub allow_warnings: bool,
    pub help: bool,
    pub paths: Vec<PathArg>,
}

pub fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Args, String> {
    let mut out = Args::default();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let lower = a.to_lowercase();
        let opt = lower.strip_prefix('/').or_else(|| lower.strip_prefix('-'));
        match (opt, out.paths.last_mut()) {
            (Some("r"), Some(p)) => p.recursive = true,
            (Some("a"), Some(p)) => p.all_files = true,
            (Some("x"), _) => out.execute = true,
            (Some("w"), _) => out.allow_warnings = true,
            (Some("?" | "h" | "help" | "-help"), _) => out.help = true,
            (Some("f"), _) => {
                out.filter_file = Some(it.next().ok_or("The filter file is not specified after /F.")?.into())
            }
            (Some("log"), _) => {
                out.log_file = Some(it.next().ok_or("The log file is not specified after /LOG.")?.into())
            }
            _ => out.paths.push(PathArg { path: a, ..Default::default() }),
        }
    }
    Ok(out)
}

/// Collect the files given on the command-line.
pub fn collect(args: &Args) -> FileList {
    let mut files = FileList::new();
    for p in &args.paths {
        files.add_path(&p.path, p.recursive);
    }
    files
}

/// Run in command-line mode (`/X`). Returns the process exit code.
pub fn run(args: &Args) -> i32 {
    let mut out = std::io::stdout();
    let mut err = std::io::stderr();

    let Some(filter_file) = &args.filter_file else {
        let _ = writeln!(err, "To rename from the command-line, you have to specify a filter file with /F.");
        return 2;
    };
    let loaded = match crate::rit::load(filter_file) {
        Ok(l) => l,
        Err(e) => {
            let _ = writeln!(err, "{e}");
            return 2;
        }
    };
    for w in &loaded.warnings {
        let _ = writeln!(err, "Warning: {w}");
    }
    if loaded.filters.filters.is_empty() {
        let _ = writeln!(err, "The filter file doesn't contain any filter.");
        return 2;
    }

    let files = collect(args);
    for (p, why) in &files.not_added {
        let _ = writeln!(err, "Not added: {p}: {why}");
    }

    let mut list = crate::build_renaming_list(&files, &loaded.filters);
    if list.is_empty() {
        let _ = writeln!(out, "No file has to be renamed.");
        return 0;
    }

    list.check();
    let (errors, warnings) = (list.error_count(), list.warning_count());
    for (op, problem) in list.ops.iter().zip(&list.problems) {
        if let Some(p) = problem {
            let level = if p.level() == Level::Error { "ERROR" } else { "WARNING" };
            let _ = writeln!(err, "{level}: \"{}\" -> \"{}\": {}", op.before, op.after, p.message);
        }
    }
    if errors > 0 || (warnings > 0 && !args.allow_warnings) {
        let _ = writeln!(
            err,
            "Nothing renamed: {errors} error(s) and {warnings} warning(s) detected{}.",
            if errors == 0 { " (use /W to ignore warnings)" } else { "" }
        );
        return 1;
    }

    let report = list.perform(&mut |_, _| {});
    let mut log = String::new();
    for a in &report.done {
        log += &format!("{a}\n");
    }
    let code = match &report.failure {
        None => {
            let _ = writeln!(out, "Done: {}", report.summary(&list));
            0
        }
        Some((action, e)) => {
            log += &format!("FAILED: {action}: {e}\n");
            let _ = writeln!(err, "Failed to {action}: {e}");
            if report.rollback_failures.is_empty() {
                let _ = writeln!(err, "All changes have been reverted.");
                log += "All changes have been reverted.\n";
            } else {
                for (a, e) in &report.rollback_failures {
                    let _ = writeln!(err, "Could not revert: {a}: {e}");
                    log += &format!("Could not revert: {a}: {e}\n");
                }
            }
            1
        }
    };
    if let Some(log_file) = &args.log_file
        && let Err(e) = std::fs::write(log_file, log) {
            let _ = writeln!(err, "Cannot write the log file: {e}");
        }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn parse() {
        let a = parse_args(v(&["/x", "/F", "f.rit", "dir", "/r", "/A", "other"])).unwrap();
        assert!(a.execute);
        assert_eq!(a.filter_file, Some("f.rit".into()));
        assert_eq!(a.paths.len(), 2);
        assert!(a.paths[0].recursive && a.paths[0].all_files);
        assert!(!a.paths[1].recursive);
        assert!(parse_args(v(&["/f"])).is_err());
    }
}
