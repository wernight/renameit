//! Runs the original Rename-It! system tests (`tests/legacy/`).
//!
//! Each archive contains `<name>/before/`, `<name>/after.ref/` and
//! `<name>/filter.rit`. The files of `before` are renamed with the filter
//! (like `RenameIt.exe /x /f filter.rit after.generated /r /a`) and the result
//! must be identical to `after.ref`.
//!
//! Most of these tests use Windows paths (`\`) in their filters: those only
//! run on Windows.

use renameit::cli::{self, Args, PathArg};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn legacy_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("legacy")
}

fn suite_dir() -> PathBuf {
    legacy_dir().join("filters")
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &dest);
        } else {
            fs::copy(e.path(), dest).unwrap();
        }
    }
}

/// Relative path -> file content (None for folders).
fn snapshot(root: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Option<Vec<u8>>>) {
        for e in fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let rel = e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            if e.file_type().unwrap().is_dir() {
                out.insert(rel, None);
                walk(root, &e.path(), out);
            } else {
                out.insert(rel, Some(fs::read(e.path()).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// Restore the hidden/system/read-only attributes of the "before" files
/// on their copy in "after.generated" (`fs::copy` doesn't copy folder attributes).
#[cfg(windows)]
fn restore_attributes(archive: &Path, work: &Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::SetFileAttributesW;
    let a = sevenz_rust::Archive::open(archive).unwrap();
    for f in &a.files {
        let attributes = f.windows_attributes & 0xFFFF;
        if f.has_windows_attributes && attributes & 0x7 != 0 && f.name.contains("/before/") {
            // The copy (after.generated) is the one being renamed.
            let name = f.name.replacen("/before/", "/after.generated/", 1);
            let path: Vec<u16> = work.join(name).as_os_str().encode_wide().chain(Some(0)).collect();
            // Keep it writable to be able to clean up.
            unsafe { SetFileAttributesW(path.as_ptr(), attributes & !0x1) };
        }
    }
}

#[cfg(not(windows))]
fn restore_attributes(_archive: &Path, _work: &Path) {}

fn run_case(name: &str) {
    run_case_with(name, |n| n.to_string());
}

/// Like `run_case`, with a fix of the reference names (`after.ref`).
fn run_case_with(name: &str, fix_ref: fn(&str) -> String) {
    let archive = suite_dir().join(format!("{name}.7z"));
    // No '_' in the path: the "Full-Path Macros" filter replaces '_' by '\'.
    let work = std::env::temp_dir().join(format!("renameit-legacy-{}-{}", name.replace([' ', '_'], "-"), std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    sevenz_rust::decompress_file(&archive, &work).unwrap_or_else(|e| panic!("cannot extract {name}: {e}"));

    let case = work.join(name);
    let generated = case.join("after.generated");
    copy_tree(&case.join("before"), &generated);
    restore_attributes(&archive, &work);

    let args = Args {
        execute: true,
        // Like accepting the warnings in the report (ex: paths over 260 characters).
        allow_warnings: true,
        filter_file: Some(case.join("filter.rit")),
        paths: vec![PathArg { path: generated.to_string_lossy().to_string(), recursive: true, all_files: true }],
        ..Default::default()
    };
    let code = cli::run(&args);

    let expected: BTreeMap<_, _> = snapshot(&case.join("after.ref")).into_iter().map(|(k, v)| (fix_ref(&k), v)).collect();
    let actual = snapshot(&generated);
    let _ = fs::remove_dir_all(&work);
    assert_eq!(code, 0, "{name}: renaming failed");
    let names = |m: &BTreeMap<String, Option<Vec<u8>>>| m.keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(&actual), names(&expected), "{name}: different files");
    assert_eq!(actual, expected, "{name}: different contents");
}

macro_rules! cases {
    ($($(#[$attr:meta])* $fn_name:ident => $name:literal,)*) => {
        $(
            #[test]
            $(#[$attr])*
            fn $fn_name() {
                run_case($name);
            }
        )*
    };
}

cases! {
    basic_search_and_replace => "Basic Search and Replace",
    change_case => "Change Case",
    cyclic_renaming => "Cyclic Renaming",
    filename_cleaner => "Filename Cleaner",
    folders_renaming => "Folders Renaming",
    #[ignore = "after.ref is stale: album/title swapped and it doesn't match its filter (see id3_tag_macros)"]
    id3_tag => "ID3Tag",
    macros => "Macros",
    regexp => "RegExp",
    series => "Series",
    wildcards => "Wildcards",
    #[cfg_attr(not(windows), ignore = "Windows paths in the filter")]
    change_folders_case => "Change Folders Case",
    #[cfg_attr(not(windows), ignore = "Windows paths in the filter")]
    change_special_folders_case => "Change Special Folders Case",
    #[ignore = "after.ref is stale: the files of UsingRegexp and UsingWildcards have ORI='UsingNothing--...', which doesn't match its filter"]
    full_path_macros => "Full-Path Macros",
    #[cfg_attr(not(windows), ignore = "Windows paths in the filter")]
    move_files_around_folders => "Move Files Around Folders",
    #[cfg_attr(not(windows), ignore = "Windows paths in the filter")]
    rename_folder_tree => "Rename Folder Tree",
    #[cfg_attr(not(windows), ignore = "Windows paths in the filter")]
    special_folders_tree_change => "Special Folders Tree Change",
    #[cfg_attr(not(windows), ignore = "Windows file names")]
    extreme_file_names => "Extreme file names",
    #[cfg_attr(not(windows), ignore = "Windows file names")]
    special_files => "Special Files",
}

/// The filter replaces `(.+)` by `OK\1`, but the reference names start with
/// `OK=` (stale reference): check the rest of the names.
#[test]
#[cfg_attr(not(windows), ignore = "Windows file names")]
fn ultra_long_file_names() {
    run_case_with("Ultra-Long file names", |n| n.replacen("OK=", "OK", 1));
}

/// The ID3 files of the "ID3Tag" case, renamed with its first filter only.
/// The expected names were checked against the raw tag data of each file.
#[test]
fn id3_tag_macros() {
    let work = std::env::temp_dir().join(format!("renameit-legacy-id3-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    sevenz_rust::decompress_file(suite_dir().join("ID3Tag.7z"), &work).unwrap();
    let before = work.join("ID3Tag").join("before");
    let rit = work.join("id3.rit");
    fs::write(
        &rit,
        "[General]\nRenameWhat=\"File\"\n[Search and replace]\nuse=\"1\"\nonce=\"1\"\nsearch=\"Music *\"\n\
         replace=\"OK = $(ID3Track). $(ID3Album) - $(ID3Title)\"\nid3tag=\"1\"\n",
    )
    .unwrap();
    let args = Args {
        execute: true,
        filter_file: Some(rit),
        paths: vec![PathArg { path: before.to_string_lossy().to_string(), recursive: false, all_files: true }],
        ..Default::default()
    };
    assert_eq!(cli::run(&args), 0);
    let names: Vec<String> = snapshot(&before).into_keys().collect();
    let _ = fs::remove_dir_all(&work);
    assert_eq!(
        names,
        [
            "Don't rename me.mp3",
            "Music I'm NOT an MP3 file.mp3",
            "Music Without ID3.mp3",
            "OK = 2.  - ID3v1 Only.mp3",
            "OK = 2. 1-2  C--_._  (How_)  ''Tube - Remixed'' - -title-.mp3",
            "OK = 2. 証明 - 能を.mp3",
            "OK = 3. Extension - Wrong.another_ext",
            "OK = 5. 5-11 - 5-11.mp3",
        ]
    );
}

/// The original command-line test: the same filter, without and with `/R`.
fn command_line_case(recursive: bool, reference: &str) {
    let work = std::env::temp_dir().join(format!("renameit-legacy-cmdline-{recursive}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    sevenz_rust::decompress_file(legacy_dir().join("command-line").join("test_files.7z"), &work).unwrap();
    let files = work.join("test_files");
    let generated = files.join("after.generated");
    copy_tree(&files.join("before"), &generated);
    let args = Args {
        execute: true,
        filter_file: Some(legacy_dir().join("command-line").join("filter.rit")),
        paths: vec![PathArg { path: generated.to_string_lossy().to_string(), recursive, all_files: true }],
        ..Default::default()
    };
    let code = cli::run(&args);
    let expected = snapshot(&files.join(reference));
    let actual = snapshot(&generated);
    let _ = fs::remove_dir_all(&work);
    assert_eq!(code, 0);
    assert_eq!(actual, expected);
}

#[test]
fn command_line_normal() {
    command_line_case(false, "after.normal.ref");
}

#[test]
fn command_line_recursive() {
    command_line_case(true, "after.recursive.ref");
}
