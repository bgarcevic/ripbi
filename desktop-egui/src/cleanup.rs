//! Review-only selection, disposable tomix worker, then an independent export.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui::{self, RichText, ScrollArea};
use ripbi_app::cleanup::{self, Destination, Plan, Selection};

use crate::{Analysis, Tone, analysis, count_label, hue};

enum ResultView {
    Review(Box<Plan>),
    Exported(PathBuf),
}

#[derive(Default)]
pub(super) struct View {
    filter: String,
    choices: BTreeMap<String, Choice>,
    strict: Option<bool>,
    review: Option<Box<Plan>>,
    accept: bool,
    job: Option<Receiver<Result<ResultView, String>>>,
    message: Option<(Tone, String)>,
}

#[derive(PartialEq, Eq)]
enum Choice {
    Remove,
    Keep(String),
}

impl View {
    fn selection(&self) -> Selection {
        let mut selection = Selection::default();
        for (id, choice) in &self.choices {
            match choice {
                Choice::Remove => selection.remove.push(id.clone()),
                Choice::Keep(reason) => {
                    selection.keep.insert(id.clone(), reason.trim().to_owned());
                }
            }
        }
        selection
    }

    fn spawn(
        &mut self,
        ctx: &egui::Context,
        work: impl FnOnce() -> Result<ResultView, ripbi_app::ScanError> + Send + 'static,
    ) {
        let (send, recv) = mpsc::channel();
        let ctx = ctx.clone();
        self.message = None;
        self.job = Some(recv);
        std::thread::spawn(move || {
            _ = send.send(work().map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }

    fn receive(&mut self) {
        let Some(rx) = &self.job else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(ResultView::Review(plan))) => {
                self.review = Some(plan);
                self.accept = false;
            }
            Ok(Ok(ResultView::Exported(path))) => {
                self.message = Some((Tone::Good, format!("Exported {}", path.display())))
            }
            Ok(Err(message)) => self.message = Some((Tone::Bad, message)),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.message = Some((
                    Tone::Bad,
                    "The cleanup worker stopped. Refresh the preview.".into(),
                ))
            }
        }
        self.job = None;
    }

    pub(super) fn ui(&mut self, ui: &mut egui::Ui, analysis: &Analysis, changed: bool) {
        self.receive();
        if self.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking the project and reviewing the temporary copy…");
            });
            return;
        }
        if let Some((tone, text)) = &self.message {
            ui.colored_label(hue(ui, *tone), text);
        }
        if changed || analysis.output.ignore_keep || analysis.options.compare_root.is_some() {
            ui.label("Analyze the current inputs with keep annotations enabled and comparison turned off to review cleanup.");
            return;
        }
        if !Path::new(&analysis.output.target).is_dir() {
            ui.label("Open a local TMDL semantic model or PBIP project to preview changes.");
            return;
        }
        let mut request = analysis::scan_request(&analysis.deps);
        request.stats_from = analysis.options.stats_from.clone();
        if let Some(plan) = &self.review {
            let mut back = false;
            let mut export = None;
            ui.horizontal_wrapped(|ui| {
                back = ui.button("Edit selection").clicked();
                if ui.button("Discard preview").clicked() {
                    back = true;
                    self.choices.clear();
                }
                if plan.requires_cascade {
                    ui.checkbox(
                        &mut self.accept,
                        "I reviewed and approve the listed cascades",
                    );
                }
            });
            ui.horizontal_wrapped(|ui| {
                let check = plan.check(self.accept);
                if ui
                    .add_enabled(check.is_ok(), egui::Button::new("Export patch…"))
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_title("Export a new patch")
                        .set_file_name("cleanup.patch")
                        .save_file()
                {
                    export = Some((path, false));
                }
                if ui
                    .add_enabled(check.is_ok(), egui::Button::new("Export project copy…"))
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_title("Choose a parent for the new cleaned-project folder")
                        .pick_folder()
                {
                    export = Some((path.join("cleaned-project"), true));
                }
                if let Err(e) = check {
                    ui.colored_label(hue(ui, Tone::Warn), e.message);
                }
            });
            if back {
                self.review = None;
                self.message = None;
                self.accept = false;
                return;
            }
            if let Some((path, copy)) = export {
                let review = plan.clone();
                let accept = self.accept;
                self.spawn(ui.ctx(), move || {
                    let dest = if copy {
                        Destination::Copy(&path)
                    } else {
                        Destination::Patch(&path)
                    };
                    cleanup::export(&request, &review, dest, accept)?;
                    Ok(ResultView::Exported(path))
                });
                return;
            }
            show_review(ui, plan);
            return;
        }
        ui.weak("Select unused objects. Tomix edits a temporary copy and ripbi checks it with the same evidence. The original stays unchanged.");
        let strict = *self.strict.get_or_insert(true);
        let selection = self.selection();
        let valid = !self.choices.is_empty() && selection.keep.values().all(|v| !v.is_empty());
        let mut preview = false;
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Filter candidates");
            ui.add(egui::TextEdit::singleline(&mut self.filter).desired_width(155.0))
                .labelled_by(label.id);
            ui.checkbox(
                self.strict.get_or_insert(strict),
                "Require complete coverage",
            );
            if ui.button("Clear selection").clicked() {
                self.choices.clear();
                self.message = None;
            }
        });
        ui.horizontal_wrapped(|ui| {
            preview = ui
                .add_enabled(valid, egui::Button::new("Preview changes"))
                .clicked();
            ui.label(format!(
                "{} to remove · {} to keep",
                selection.remove.len(),
                selection.keep.len()
            ));
            if !valid && !selection.keep.is_empty() {
                ui.weak("Give each kept measure a reason.");
            }
        });
        if preview {
            self.spawn(ui.ctx(), move || {
                cleanup::preview(&request, selection, strict)
                    .map(|p| ResultView::Review(Box::new(p)))
            });
            return;
        }
        ui.separator();
        let filter = self.filter.to_lowercase();
        let rows: Vec<_> = analysis
            .output
            .findings
            .iter()
            .filter(|f| {
                matches!(f.kind, "measure" | "column" | "table")
                    && f.id.to_lowercase().contains(&filter)
            })
            .collect();
        if rows.is_empty() {
            ui.weak("No matching unused measures, columns or tables.");
        }
        ScrollArea::vertical()
            .id_salt("cleanup-selection")
            .show(ui, |ui| {
                for f in rows {
                    let id = &f.id;
                    ui.push_id((f.kind, id), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let remove = matches!(self.choices.get(id), Some(Choice::Remove));
                            let keep = matches!(self.choices.get(id), Some(Choice::Keep(_)));
                            if ui.selectable_label(remove, "Remove").clicked() {
                                if remove {
                                    self.choices.remove(id);
                                } else {
                                    self.choices.insert(id.clone(), Choice::Remove);
                                }
                            }
                            if f.kind == "measure" && ui.selectable_label(keep, "Keep").clicked() {
                                if keep {
                                    self.choices.remove(id);
                                } else {
                                    self.choices.insert(id.clone(), Choice::Keep(String::new()));
                                }
                            }
                            ui.weak(f.kind);
                            ui.monospace(id);
                        });
                        if let Some(Choice::Keep(reason)) = self.choices.get_mut(id) {
                            let label = ui.label("Reason for keeping");
                            ui.text_edit_singleline(reason).labelled_by(label.id);
                        }
                    });
                }
            });
    }
}

fn show_review(ui: &mut egui::Ui, plan: &Plan) {
    ui.label(format!(
        "{} · {} · {} · coverage gaps {} → {}",
        count_label(plan.reports, "report"),
        count_label(plan.removed.len(), "removal"),
        count_label(plan.new_broken.len(), "new broken reference"),
        plan.gaps_before.len(),
        plan.gaps_after.len()
    ));
    ScrollArea::both().id_salt("cleanup-diff").show(ui, |ui| {
        for (name, reason) in &plan.selection.keep {
            ui.label(format!("Keep {name} · {reason}"));
        }
        for (label, items, tone) in [
            ("Remove", &plan.removed, Tone::Plain),
            ("Retained", &plan.retained, Tone::Good),
            ("Dependent", &plan.dependents, Tone::Plain),
            ("Cascade", &plan.cascades, Tone::Warn),
            ("Blocked", &plan.blocked, Tone::Bad),
            ("New breakage", &plan.new_broken, Tone::Bad),
            ("Coverage before", &plan.gaps_before, Tone::Warn),
            ("Coverage after", &plan.gaps_after, Tone::Warn),
        ] {
            for item in items {
                ui.colored_label(hue(ui, tone), format!("{label} · {item}"));
            }
        }
        for size in &plan.storage {
            ui.label(format!(
                "{} · {} bytes ({})",
                size.id, size.bytes, size.basis
            ));
        }
        ui.separator();
        for line in plan.patch.lines() {
            let tone = if line.starts_with('+') {
                Tone::Good
            } else if line.starts_with('-') {
                Tone::Bad
            } else {
                Tone::Plain
            };
            ui.label(
                RichText::new(line.replace('\t', "    "))
                    .monospace()
                    .color(hue(ui, tone)),
            );
        }
    });
}
