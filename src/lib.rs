//! Rename-It!: rename thousands of files and folders at once, safely.
//!
//! Rust port of the original C++ Rename-It! by Werner Beroux and Markus
//! Eriksson. Licensed under the Apache License 2.0 (see LICENSE and NOTICE).

pub mod cli;
pub mod collect;
pub mod filter;
pub mod path;
pub mod renamer;
pub mod rit;
pub mod tags;

use filter::FilterSet;
use renamer::RenamingList;

/// Apply the filters to the files (or folders, depending on the renamed part)
/// of the list, and create the list of renaming operations.
pub fn build_renaming_list(files: &collect::FileList, filters: &FilterSet) -> RenamingList {
    let directories = !path::part::renames_files(filters.rename_part);
    let before = if directories { &files.dirs } else { &files.files };
    let after = filters.apply(before);
    RenamingList::new(before, &after, directories)
}
