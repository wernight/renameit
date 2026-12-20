//! The Rename-It! window.

use eframe::egui::{self, Color32, RichText};
use renameit::collect::{FileList, Progress};
use renameit::filter::{CaseChange, FilterSet, SearchMode, SearchReplace, MACROS};
use renameit::path::{part, FilteredPath, PathInfo};
use renameit::renamer::{Level, Problem, RenamingList};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use crate::tag_editor::TagEditor;

/// Files and folders being read in another thread (the window stays usable).
struct Loading {
    progress: Progress,
    thread: JoinHandle<FileList>,
    /// The list before, kept when the reading is cancelled or fails.
    previous: FileList,
}

/// What the user is asked or told in a modal dialog.
enum Dialog {
    None,
    Message(String, String),
    /// Problems were found: list them, allow to continue when there are only warnings.
    Problems { list: RenamingList, only_warnings: bool },
}

/// One row of the preview.
struct Row {
    before: String,
    after: String,
    changed: bool,
    problem: Option<Problem>,
}

pub struct App {
    files: FileList,
    file_checked: Vec<bool>,
    dir_checked: Vec<bool>,
    filters: FilterSet,
    selected: Option<usize>,
    filter_path: Option<PathBuf>,
    rows: Vec<Row>,
    stats: (usize, usize, usize),
    dirty: bool,
    recursive: bool,
    dialog: Dialog,
    loading: Option<Loading>,
    tag_editor: Option<TagEditor>,
    /// The filters as last saved in `rit::last_used_path()`.
    saved_filters: String,
}

impl App {
    pub fn new(files: FileList, filters: FilterSet, filter_path: Option<PathBuf>, messages: Vec<String>) -> Self {
        let mut app = App {
            file_checked: vec![true; files.files.len()],
            dir_checked: vec![true; files.dirs.len()],
            files,
            selected: if filters.filters.is_empty() { None } else { Some(0) },
            filters,
            filter_path,
            rows: Vec::new(),
            stats: (0, 0, 0),
            dirty: true,
            recursive: true,
            dialog: Dialog::None,
            loading: None,
            tag_editor: None,
            saved_filters: String::new(),
        };
        app.show_not_added(messages);
        app
    }

    fn show_not_added(&mut self, mut messages: Vec<String>) {
        messages.extend(self.files.not_added.drain(..).map(|(p, why)| format!("{p}: {why}")));
        if !messages.is_empty() {
            self.dialog = Dialog::Message("Some files were not added".into(), messages.join("\n"));
        }
    }

    fn renames_dirs(&self) -> bool {
        !part::renames_files(self.filters.rename_part)
    }

    fn sync_checked(&mut self) {
        self.file_checked.resize(self.files.files.len(), true);
        self.dir_checked.resize(self.files.dirs.len(), true);
        self.dirty = true;
    }

    /// Add files and folders, reading them in another thread.
    fn add_paths(&mut self, paths: Vec<PathBuf>, recursive: bool) {
        if self.loading.is_some() {
            return;
        }
        let progress = Progress::default();
        let previous = self.files.clone();
        let mut files = std::mem::take(&mut self.files);
        files.progress = Some(progress.clone());
        let thread = std::thread::spawn(move || {
            for p in paths {
                if p.is_dir() {
                    files.add_folder(&p);
                    files.add_folder_content(&p, recursive);
                } else {
                    files.add_file(&p);
                }
            }
            files.progress = None;
            files
        });
        self.files = previous.clone();
        self.loading = Some(Loading { progress, thread, previous });
    }

    /// Take the result of the reading when it is over.
    fn poll_loading(&mut self) {
        if !self.loading.as_ref().is_some_and(|l| l.thread.is_finished()) {
            return;
        }
        let Some(Loading { progress, thread, previous }) = self.loading.take() else { return };
        match thread.join() {
            Ok(_) if progress.cancel.load(Ordering::Relaxed) => self.files = previous,
            Ok(files) => {
                self.files = files;
                // Only folders (ex: empty folders): show them.
                if self.files.files.is_empty() && !self.files.dirs.is_empty() && !self.renames_dirs() {
                    self.set_renames_dirs(true);
                }
                self.sync_checked();
                self.show_not_added(Vec::new());
            }
            Err(e) => {
                self.files = previous;
                let why = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
                self.dialog = Dialog::Message("Reading failed".into(), why.unwrap_or_else(|| "Unknown error.".into()));
            }
        }
        self.dirty = true;
    }

    /// Switch between renaming files and renaming folders.
    fn set_renames_dirs(&mut self, dirs: bool) {
        if dirs != self.renames_dirs() {
            self.filters.rename_part = if dirs { part::LAST_DIR } else { part::FILE };
            self.dirty = true;
        }
    }

    fn clear_files(&mut self) {
        if self.loading.is_some() {
            return;
        }
        self.files.clear();
        self.file_checked.clear();
        self.dir_checked.clear();
        self.dirty = true;
    }

    /// The checked paths of the displayed list.
    fn checked_paths(&self) -> Vec<String> {
        let (paths, checked) = if self.renames_dirs() {
            (&self.files.dirs, &self.dir_checked)
        } else {
            (&self.files.files, &self.file_checked)
        };
        paths.iter().zip(checked).filter(|(_, c)| **c).map(|(p, _)| p.clone()).collect()
    }

    /// The checked MP3 files of the list.
    fn checked_mp3s(&self) -> Vec<String> {
        self.files
            .files
            .iter()
            .zip(&self.file_checked)
            .filter(|(f, c)| **c && renameit::tags::is_mp3(f))
            .map(|(f, _)| f.clone())
            .collect()
    }

    fn build_list(&self) -> RenamingList {
        let before = self.checked_paths();
        let after = self.filters.apply(&before);
        RenamingList::new(&before, &after, self.renames_dirs())
    }

    /// Recompute the preview.
    fn refresh(&mut self) {
        self.dirty = false;
        let mut list = self.build_list();
        list.check();
        let by_before: HashMap<&str, usize> = list.ops.iter().enumerate().map(|(i, o)| (o.before.as_str(), i)).collect();

        let flags = self.filters.rename_part;
        let (paths, checked) = if self.renames_dirs() {
            (&self.files.dirs, &self.dir_checked)
        } else {
            (&self.files.files, &self.file_checked)
        };
        let part_of = |p: &str| FilteredPath::new(&PathInfo::new(p), flags).filtered().to_string();
        let new_part_of = |before: &str, after: &str| {
            let fp = FilteredPath::new(&PathInfo::new(before), flags);
            fp.renamed_part(after).map(str::to_string).unwrap_or_else(|| part_of(after))
        };
        self.rows = paths
            .iter()
            .zip(checked)
            .map(|(p, &c)| {
                let before = part_of(p);
                match by_before.get(p.as_str()).filter(|_| c) {
                    Some(&i) => Row {
                        before,
                        after: new_part_of(p, &list.ops[i].after),
                        changed: true,
                        problem: list.problems[i].clone(),
                    },
                    None => Row { after: before.clone(), before, changed: false, problem: None },
                }
            })
            .collect();
        self.stats = (list.len(), list.error_count(), list.warning_count());
    }

    fn rename(&mut self, allow_warnings: bool) {
        if self.loading.is_some() {
            return;
        }
        let mut list = self.build_list();
        if list.is_empty() {
            self.dialog = Dialog::Message("Rename-It!".into(), "No file has to be renamed.".into());
            return;
        }
        list.check();
        let (errors, warnings) = (list.error_count(), list.warning_count());
        if errors > 0 || (warnings > 0 && !allow_warnings) {
            self.dialog = Dialog::Problems { list, only_warnings: errors == 0 };
            return;
        }
        let report = list.perform(&mut |_, _| {});
        self.dialog = match report.failure {
            None => {
                // Keep the files in the list, with their new names.
                let renames: Vec<(String, String)> = list.ops.iter().map(|o| (o.before.clone(), o.after.clone())).collect();
                self.files.apply_renames(&renames);
                self.dirty = true;
                Dialog::Message("Rename-It!".into(), report.summary(&list))
            }
            Some((action, e)) => {
                let mut msg = format!("Failed to {action}:\n{e}\n\n");
                if report.rollback_failures.is_empty() {
                    msg += "All the changes have been reverted.";
                } else {
                    msg += "Some changes could not be reverted:\n";
                    for (a, e) in report.rollback_failures {
                        msg += &format!("{a}: {e}\n");
                    }
                }
                self.dirty = true;
                Dialog::Message("Renaming failed".into(), msg)
            }
        };
    }

    /// Remember the filters for the next start (when they changed).
    fn save_last_used(&mut self) {
        let text = renameit::rit::to_string(&self.filters);
        if text == self.saved_filters {
            return;
        }
        if let Some(path) = renameit::rit::last_used_path() {
            let _ = path.parent().map(std::fs::create_dir_all);
            if std::fs::write(&path, &text).is_ok() {
                self.saved_filters = text;
            }
        }
    }

    fn load_filters(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter("Rename-It! filters", &["rit"]).pick_file() else { return };
        match renameit::rit::load(&path) {
            Ok(loaded) => {
                self.filters = loaded.filters;
                self.selected = if self.filters.filters.is_empty() { None } else { Some(0) };
                self.filter_path = Some(path);
                self.dirty = true;
                if !loaded.warnings.is_empty() {
                    self.dialog = Dialog::Message("Filters loaded with warnings".into(), loaded.warnings.join("\n"));
                }
            }
            Err(e) => self.dialog = Dialog::Message("Error".into(), e),
        }
    }

    fn save_filters(&mut self) {
        let mut dlg = rfd::FileDialog::new().add_filter("Rename-It! filters", &["rit"]);
        if let Some(p) = &self.filter_path
            && let Some(name) = p.file_name() {
                dlg = dlg.set_file_name(name.to_string_lossy());
            }
        let Some(mut path) = dlg.save_file() else { return };
        if path.extension().is_none() {
            path.set_extension("rit");
        }
        match renameit::rit::save(&path, &self.filters) {
            Ok(()) => self.filter_path = Some(path),
            Err(e) => self.dialog = Dialog::Message("Error".into(), e),
        }
    }

    fn menu(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("Add files...").clicked()
                    && let Some(files) = rfd::FileDialog::new().pick_files() {
                        self.add_paths(files, false);
                    }
                if ui.button("Add folder...").clicked()
                    && let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        let r = self.recursive;
                        self.add_paths(vec![dir], r);
                    }
                ui.checkbox(&mut self.recursive, "Include sub-folders");
                if ui.button("Clear the list").clicked() {
                    self.clear_files();
                }
                ui.separator();
                if ui.button("Open filters...").clicked() {
                    self.load_filters();
                }
                if ui.button("Save filters...").clicked() {
                    self.save_filters();
                }
                ui.separator();
                if ui.button("Quit").clicked() {
                    ui.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Help", |ui| {
                if ui.button("Macros...").clicked() {
                    self.dialog = Dialog::Message("Macros".into(), MACRO_HELP.into());
                }
                if ui.button("Command-line...").clicked() {
                    self.dialog = Dialog::Message("Command-line".into(), renameit::cli::USAGE.into());
                }
                if ui.button("About...").clicked() {
                    self.dialog = Dialog::Message(
                        "About Rename-It!".into(),
                        format!("Rename-It! {}\nRename thousands of files and folders at once, safely.\n\nCopyright 2004-2016 Werner Beroux and contributors,\n2002 Markus Eriksson. Rust port 2026.\nLicensed under the Apache License 2.0.\nThird-party licenses: THIRD-PARTY-LICENSES.html", env!("CARGO_PKG_VERSION")),
                    );
                }
            });
        });
    }

    fn filters_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Rename");
        let flags = &mut self.filters.rename_part;
        let before = *flags;
        let mut last_dir = *flags == part::LAST_DIR;
        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut last_dir, "Last folder only").changed() {
                *flags = if last_dir { part::LAST_DIR } else { part::FILE };
            }
            if !last_dir {
                for (bit, label) in [(part::ROOT, "Root"), (part::DIRS, "Folders"), (part::FILE, "Name"), (part::EXT, "Extension")] {
                    let mut on = *flags & bit != 0;
                    if ui.checkbox(&mut on, label).changed() {
                        let new = if on { *flags | bit } else { *flags & !bit };
                        if part::is_valid(new) {
                            *flags = new;
                        }
                    }
                }
            }
        });
        if *flags != before {
            self.dirty = true;
        }
        if ui
            .checkbox(&mut self.filters.number_duplicates, "Number duplicates: name (2), name (3)...")
            .on_hover_text("When a new name is already taken, add a number instead of reporting a conflict.")
            .changed()
        {
            self.dirty = true;
        }
        ui.label(
            RichText::new(if part::renames_files(*flags) { "Files are renamed." } else { "Folders are renamed." })
                .small()
                .weak(),
        );

        ui.separator();
        ui.horizontal(|ui| {
            ui.heading("Filters");
            if ui.button("Open...").clicked() {
                self.load_filters();
            }
            if ui.button("Save...").clicked() {
                self.save_filters();
            }
        });

        let n = self.filters.filters.len();
        egui::ScrollArea::vertical().id_salt("filters").max_height(160.0).show(ui, |ui| {
            for i in 0..n {
                let text = format!("{}. {}", i + 1, self.filters.filters[i].description());
                if ui.selectable_label(self.selected == Some(i), text).clicked() {
                    self.selected = Some(i);
                }
            }
            if n == 0 {
                ui.label(RichText::new("No filter: add one.").weak());
            }
        });
        ui.horizontal(|ui| {
            if ui.button("Add").clicked() {
                self.filters.filters.push(SearchReplace::default());
                self.selected = Some(self.filters.filters.len() - 1);
                self.dirty = true;
            }
            let sel = self.selected.filter(|&i| i < n);
            if ui.add_enabled(sel.is_some(), egui::Button::new("Remove")).clicked() {
                let i = sel.unwrap();
                self.filters.filters.remove(i);
                self.selected = if self.filters.filters.is_empty() { None } else { Some(i.min(self.filters.filters.len() - 1)) };
                self.dirty = true;
            }
            if ui.add_enabled(sel.is_some_and(|i| i > 0), egui::Button::new("Up")).clicked() {
                let i = sel.unwrap();
                self.filters.filters.swap(i, i - 1);
                self.selected = Some(i - 1);
                self.dirty = true;
            }
            if ui.add_enabled(sel.is_some_and(|i| i + 1 < n), egui::Button::new("Down")).clicked() {
                let i = sel.unwrap();
                self.filters.filters.swap(i, i + 1);
                self.selected = Some(i + 1);
                self.dirty = true;
            }
            if ui.add_enabled(n > 0, egui::Button::new("Clear")).clicked() {
                self.filters.filters.clear();
                self.selected = None;
                self.dirty = true;
            }
        });

        if let Some(i) = self.selected.filter(|&i| i < self.filters.filters.len()) {
            ui.separator();
            ui.heading(format!("Filter {}", i + 1));
            let f = &mut self.filters.filters[i];
            let old = f.clone();
            filter_editor(ui, f);
            if *f != old {
                self.dirty = true;
            }
        }
    }

    fn files_panel(&mut self, ui: &mut egui::Ui) {
        let (count, errors, warnings) = self.stats;
        ui.horizontal_wrapped(|ui| {
            let dirs = self.renames_dirs();
            ui.label("Rename:");
            if ui.selectable_label(!dirs, format!("Files ({})", self.files.files.len())).clicked() {
                self.set_renames_dirs(false);
            }
            if ui.selectable_label(dirs, format!("Folders ({})", self.files.dirs.len())).clicked() {
                self.set_renames_dirs(true);
            }
            ui.separator();
            if ui.button("Add files...").clicked()
                && let Some(files) = rfd::FileDialog::new().pick_files() {
                    self.add_paths(files, false);
                }
            if ui.button("Add folder...").clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    let r = self.recursive;
                    self.add_paths(vec![dir], r);
                }
            ui.checkbox(&mut self.recursive, "sub-folders");
            if ui.button("Clear").clicked() {
                self.clear_files();
            }
            if !dirs {
                let any_mp3 = self.loading.is_none()
                    && self.files.files.iter().zip(&self.file_checked).any(|(f, c)| *c && renameit::tags::is_mp3(f));
                if ui
                    .add_enabled(any_mp3, egui::Button::new("MP3 tags..."))
                    .on_hover_text("Edit the tags of the checked MP3 files")
                    .on_disabled_hover_text("Check MP3 files in the list to edit their tags")
                    .clicked()
                {
                    self.tag_editor = Some(TagEditor::new(self.checked_mp3s()));
                }
            }
            ui.separator();
            let rename = egui::Button::new(RichText::new("Rename").strong());
            if ui.add_enabled(count > 0, rename).clicked() {
                self.rename(false);
            }
            ui.label(format!("{count} to rename"));
            if errors > 0 {
                ui.colored_label(Color32::RED, format!("{errors} error(s)"));
            }
            if warnings > 0 {
                ui.colored_label(Color32::from_rgb(220, 150, 0), format!("{warnings} warning(s)"));
            }
        });
        ui.separator();

        if let Some(l) = &self.loading {
            let n = l.progress.count.load(Ordering::Relaxed);
            let mut cancel = false;
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() / 3.0);
                    ui.spinner();
                    ui.label(format!("Reading... {n} files and folders"));
                    cancel = ui.button("Cancel").clicked();
                });
            });
            if cancel {
                l.progress.cancel.store(true, Ordering::Relaxed);
            }
            return;
        }

        let dirs = self.renames_dirs();
        let total = if dirs { self.files.dirs.len() } else { self.files.files.len() };
        if total == 0 {
            let hint = match (dirs, self.files.files.len(), self.files.dirs.len()) {
                (false, 0, n) if n > 0 => format!("No file in the list, but {n} folder(s): choose \"Folders\" above to rename them."),
                (true, n, 0) if n > 0 => format!("No folder in the list, but {n} file(s): choose \"Files\" above to rename them."),
                _ => "Drop files or folders here, or use \"Add files...\".".to_string(),
            };
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new(hint).weak());
            });
            return;
        }

        let row_height = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        let width = ui.available_width();
        let col = ((width - 40.0) / 2.0).max(100.0);
        ui.horizontal(|ui| {
            let mut all = if dirs { self.dir_checked.iter().all(|c| *c) } else { self.file_checked.iter().all(|c| *c) };
            if ui.checkbox(&mut all, "").changed() {
                let v = if dirs { &mut self.dir_checked } else { &mut self.file_checked };
                v.iter_mut().for_each(|c| *c = all);
                self.dirty = true;
            }
            ui.add_sized([col - 20.0, row_height], egui::Label::new(RichText::new(if dirs { "Folder" } else { "Before" }).strong()));
            ui.add_sized([col, row_height], egui::Label::new(RichText::new("After").strong()));
        });

        egui::ScrollArea::both().id_salt("files").auto_shrink([false, false]).show_rows(ui, row_height, total, |ui, range| {
            for i in range {
                let Some(row) = self.rows.get(i) else { break };
                ui.horizontal(|ui| {
                    let checked = if dirs { &mut self.dir_checked[i] } else { &mut self.file_checked[i] };
                    if ui.checkbox(checked, "").changed() {
                        self.dirty = true;
                    }
                    let full = if dirs { &self.files.dirs[i] } else { &self.files.files[i] };
                    ui.add_sized([col - 20.0, row_height], egui::Label::new(&row.before).truncate()).on_hover_text(full);
                    let color = match row.problem.as_ref().map(|p| p.level()) {
                        Some(Level::Error) => Color32::RED,
                        Some(Level::Warning) => Color32::from_rgb(220, 150, 0),
                        None if row.changed => ui.visuals().strong_text_color(),
                        None => ui.visuals().weak_text_color(),
                    };
                    let after = ui.add_sized([col, row_height], egui::Label::new(RichText::new(&row.after).color(color)).truncate());
                    if let Some(p) = &row.problem {
                        after.on_hover_text(&p.message);
                    }
                });
            }
        });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let mut close = false;
        let mut rename_anyway = false;
        match &self.dialog {
            Dialog::None => return,
            Dialog::Message(title, text) => {
                let (title, text) = (title.clone(), text.clone());
                let r = egui::Modal::new(egui::Id::unique("message")).show(ctx, |ui| {
                    ui.set_max_width(600.0);
                    ui.heading(title);
                    egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                        ui.label(RichText::new(text).monospace());
                    });
                    ui.separator();
                    if ui.button("OK").clicked() {
                        close = true;
                    }
                });
                if r.should_close() {
                    close = true;
                }
            }
            Dialog::Problems { list, only_warnings } => {
                let only_warnings = *only_warnings;
                let r = egui::Modal::new(egui::Id::unique("problems")).show(ctx, |ui| {
                    ui.set_max_width(800.0);
                    ui.heading(if only_warnings { "Warnings detected" } else { "Errors detected: nothing renamed" });
                    egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                        for (op, p) in list.ops.iter().zip(&list.problems) {
                            if let Some(p) = p {
                                let color = if p.level() == Level::Error { Color32::RED } else { Color32::from_rgb(220, 150, 0) };
                                ui.label(RichText::new(format!("{}\n  -> {}", op.before, op.after)).monospace());
                                ui.colored_label(color, format!("  {}", p.message));
                            }
                        }
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if only_warnings && ui.button("Rename anyway").clicked() {
                            rename_anyway = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                });
                if r.should_close() {
                    close = true;
                }
            }
        }
        if close || rename_anyway {
            self.dialog = Dialog::None;
        }
        if rename_anyway {
            self.rename(true);
        }
    }
}

const MACRO_HELP: &str = "\
$(FileDir)          Folder of the original file (ending by a separator)
$(FileName)         Original file name without extension
$(FileExt)          Original extension (with the dot)
$(UnfilteredName)   The renamed part before any filter
$(FilteredName)     The renamed part before this filter
$(ID3Track) $(ID3Artist) $(ID3Title) $(ID3Album)
$(ID3Year) $(ID3Comment) $(ID3Genre)
                    MP3 tags (check \"Use ID3 tag\")
$(ModDate)          Last modification date (2026-12-20)
$(ModTime)          Last modification time (14-05-09)

Number series (check \"Number series\"): %d, %03d, %+d...
RegExp replacement: \\0 to \\9 are the captured groups.
Wildcards: ? any character, * anything but a separator, ** anything;
           each * of the replacement is what the n-th * matched.";

fn filter_editor(ui: &mut egui::Ui, f: &mut SearchReplace) {
    egui::Grid::new("filter_editor").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
        ui.label("Search:");
        ui.add(egui::TextEdit::singleline(&mut f.search).desired_width(f32::INFINITY).hint_text("(empty: whole name)"));
        ui.end_row();

        ui.label("Replace:");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut f.replace).desired_width(ui.available_width() - 70.0));
            ui.menu_button("Macro", |ui| {
                for m in MACROS {
                    if ui.button(m).clicked() {
                        f.replace.push_str(m);
                        ui.close();
                    }
                }
            });
        });
        ui.end_row();

        ui.label("Using:");
        ui.horizontal(|ui| {
            ui.radio_value(&mut f.mode, SearchMode::Plain, "Plain text");
            ui.radio_value(&mut f.mode, SearchMode::Wildcards, "Wildcards");
            ui.radio_value(&mut f.mode, SearchMode::RegExp, "RegExp");
        });
        ui.end_row();

        ui.label("Options:");
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut f.case_sensitive, "Match case");
            ui.checkbox(&mut f.once, "Replace once");
            if f.mode != SearchMode::RegExp {
                ui.checkbox(&mut f.match_whole_text, "Whole text");
            }
        });
        ui.end_row();

        ui.label("Case:");
        egui::ComboBox::from_id_salt("case").selected_text(f.change_case.label()).show_ui(ui, |ui| {
            for c in CaseChange::ALL {
                ui.selectable_value(&mut f.change_case, c, c.label());
            }
        });
        ui.end_row();

        ui.label("Series:");
        ui.horizontal(|ui| {
            ui.checkbox(&mut f.series, "Number series");
            ui.add_enabled_ui(f.series, |ui| {
                ui.label("start");
                ui.add(egui::DragValue::new(&mut f.series_start));
                ui.label("step");
                ui.add(egui::DragValue::new(&mut f.series_step));
            });
        });
        ui.end_row();

        ui.label("MP3:");
        ui.checkbox(&mut f.id3_tag, "Use ID3 tag (skip files without tag)");
        ui.end_row();
    });

    if let Some(e) = f.compile().error() {
        ui.colored_label(Color32::RED, format!("RegExp error: {e}"));
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let dropped: Vec<PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            self.add_paths(dropped, true);
        }
        self.poll_loading();
        if self.loading.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        if self.dirty {
            self.refresh();
            self.save_last_used();
        }

        egui::Panel::top("menu").show(ui, |ui| self.menu(ui));
        egui::Panel::left("filters").resizable(true).default_size(420.0).min_size(320.0).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("left").show(ui, |ui| self.filters_panel(ui));
        });
        egui::CentralPanel::default().show(ui, |ui| self.files_panel(ui));

        let ctx = ui.ctx().clone();
        self.dialogs(&ctx);
        if let Some(editor) = &mut self.tag_editor {
            let (closed, saved) = editor.show(&ctx);
            if saved {
                // The ID3 macros may give other names now.
                self.dirty = true;
            }
            if closed {
                self.tag_editor = None;
            }
        }
    }
}

pub fn run(files: FileList, filters: FilterSet, filter_path: Option<PathBuf>, messages: Vec<String>) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Rename-It!")
            .with_inner_size([1100.0, 700.0])
            .with_min_inner_size([700.0, 400.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "Rename-It!",
        options,
        Box::new(move |_cc| Ok(Box::new(App::new(files, filters, filter_path, messages)))),
    )
}
