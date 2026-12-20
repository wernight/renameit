//! Window to edit the tags of MP3 files: all of them at once, or one by one.

use eframe::egui::{self, Color32, RichText};
use renameit::path::PathInfo;
use renameit::tags::{self, Values, FIELDS, TRACK};

pub struct TagEditor {
    files: Vec<String>,
    /// The tags of each file as last read.
    tags: Vec<Result<Values, String>>,
    /// The file edited alone, or `None` for all the files.
    selected: Option<usize>,
    values: Values,
    /// Fields whose value differs between the files.
    different: [bool; 8],
    /// Fields changed by the user (only those are written).
    edited: [bool; 8],
    /// Set the track number to the position in the list.
    number_tracks: bool,
    message: String,
}

impl TagEditor {
    pub fn new(files: Vec<String>) -> Self {
        let tags = files.iter().map(|f| tags::read(f)).collect();
        let mut ed = TagEditor {
            files,
            tags,
            selected: None,
            values: Values::default(),
            different: [false; 8],
            edited: [false; 8],
            number_tracks: false,
            message: String::new(),
        };
        ed.load();
        ed
    }

    fn targets(&self) -> Vec<usize> {
        match self.selected {
            Some(i) => vec![i],
            None => (0..self.files.len()).collect(),
        }
    }

    /// Show the values of the selection: the common value of each field, or
    /// nothing when the files differ.
    fn load(&mut self) {
        self.edited = [false; 8];
        self.number_tracks = false;
        let read: Vec<&Values> = self.targets().into_iter().filter_map(|i| self.tags[i].as_ref().ok()).collect();
        for f in 0..FIELDS.len() {
            let first = read.first().map(|v| v[f].as_str()).unwrap_or("");
            self.different[f] = read.iter().any(|v| v[f] != first);
            self.values[f] = if self.different[f] { String::new() } else { first.to_string() };
        }
    }

    /// Write the changed fields. Returns true when files were written.
    fn save(&mut self) -> bool {
        let numbering = self.number_tracks && self.selected.is_none();
        let mut saved = 0;
        let mut errors = Vec::new();
        for (pos, i) in self.targets().into_iter().enumerate() {
            let name = PathInfo::new(&self.files[i]).file_name().to_string();
            if let Err(e) = &self.tags[i] {
                errors.push(format!("{name}: {e}"));
                continue;
            }
            let mut changes: Vec<(usize, String)> =
                (0..FIELDS.len()).filter(|&f| self.edited[f]).map(|f| (f, self.values[f].clone())).collect();
            if numbering {
                changes.retain(|(f, _)| *f != TRACK);
                changes.push((TRACK, (pos + 1).to_string()));
            }
            if changes.is_empty() {
                continue;
            }
            match tags::write(&self.files[i], &changes) {
                Ok(()) => saved += 1,
                Err(e) => errors.push(format!("{name}: {e}")),
            }
            self.tags[i] = tags::read(&self.files[i]);
        }
        self.message = format!("{saved} file(s) saved.");
        if !errors.is_empty() {
            self.message += &format!("\n{} error(s):\n{}", errors.len(), errors.iter().take(10).cloned().collect::<Vec<_>>().join("\n"));
            if errors.len() > 10 {
                self.message += "\n...";
            }
        }
        self.load();
        saved > 0
    }

    /// Show the window. Returns (closed, files written).
    pub fn show(&mut self, ctx: &egui::Context) -> (bool, bool) {
        let mut close = false;
        let mut saved = false;
        let mut select: Option<Option<usize>> = None;
        let r = egui::Modal::new(egui::Id::unique("mp3-tags")).show(ctx, |ui| {
            ui.set_width(860.0);
            ui.heading("MP3 tags");
            ui.horizontal_top(|ui| {
                // The files: all of them, or one.
                ui.vertical(|ui| {
                    ui.set_width(300.0);
                    ui.set_min_height(380.0);
                    let row_height = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
                    egui::ScrollArea::vertical().id_salt("tag-files").max_height(380.0).auto_shrink([false, true]).show_rows(
                        ui,
                        row_height,
                        self.files.len() + 1,
                        |ui, range| {
                            for row in range {
                                let (sel, text) = match row {
                                    0 => (None, RichText::new(format!("All ({} files)", self.files.len())).strong()),
                                    _ => {
                                        let i = row - 1;
                                        let name = PathInfo::new(&self.files[i]).file_name().to_string();
                                        let text = RichText::new(name);
                                        (Some(i), if self.tags[i].is_err() { text.color(Color32::RED) } else { text })
                                    }
                                };
                                let label = ui.selectable_label(self.selected == sel, text);
                                let label = match sel {
                                    Some(i) => label.on_hover_text(match &self.tags[i] {
                                        Ok(_) => self.files[i].clone(),
                                        Err(e) => format!("{}\n{e}", self.files[i]),
                                    }),
                                    None => label,
                                };
                                if label.clicked() && self.selected != sel {
                                    select = Some(sel);
                                }
                            }
                        },
                    );
                });
                ui.add_space(12.0);
                // The fields.
                ui.vertical(|ui| {
                    let all = self.selected.is_none() && self.files.len() > 1;
                    ui.label(
                        RichText::new(if all {
                            "Changed fields are written to all the files; the others are kept."
                        } else {
                            "Only this file is changed. An empty field is removed from the tag."
                        })
                        .weak(),
                    );
                    egui::Grid::new("tag-fields").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        for f in 0..FIELDS.len() {
                            ui.label(format!("{}:", FIELDS[f]));
                            let numbered = all && f == TRACK && self.number_tracks;
                            let mut edit = egui::TextEdit::singleline(&mut self.values[f]).desired_width(400.0);
                            if self.different[f] && !self.edited[f] {
                                edit = edit.hint_text("(different values)");
                            }
                            if numbered {
                                edit = edit.hint_text("1, 2, 3... in the order of the list");
                            }
                            let resp = ui.add_enabled(!numbered, edit);
                            if resp.changed() {
                                self.edited[f] = true;
                            }
                            ui.end_row();
                        }
                    });
                    ui.add_enabled_ui(all, |ui| {
                        ui.checkbox(&mut self.number_tracks, "Number the tracks in the order of the list");
                    });
                    ui.separator();
                    ui.label(&self.message);
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                let pending = self.edited.iter().any(|e| *e) || (self.number_tracks && self.selected.is_none());
                if ui.add_enabled(pending, egui::Button::new(RichText::new("Save").strong())).clicked() {
                    saved = self.save();
                }
                if ui.add_enabled(pending, egui::Button::new("Undo changes")).clicked() {
                    self.load();
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
                if pending {
                    ui.label(RichText::new("Unsaved changes are lost when another file is selected.").weak());
                }
            });
        });
        if let Some(sel) = select {
            self.selected = sel;
            self.message.clear();
            self.load();
        }
        (close || r.should_close(), saved)
    }
}
