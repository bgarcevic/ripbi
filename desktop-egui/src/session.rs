//! Offline review. Opening a document constructs no analysis graph, tenant
//! session, export queue or model writer. A new local scan is an explicit action.
mod file;
mod inputs;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, ScrollArea};
use serde::{Deserialize, Serialize};

use crate::{
    App, FindingData, Source, Tab, Tone, UnusedView, finding_rows, hue, model_display_name,
};
use file::{Document, Rows};
pub(crate) use inputs::Inputs;
use inputs::{Role, Status};

const EXT: &str = "ripbi-session";

pub(super) fn is_session(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXT))
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Page {
    Unused,
    Broken,
    Dates,
    Coverage,
    Inputs,
}

impl Page {
    fn from_tab(tab: Tab) -> Self {
        match tab {
            Tab::Broken => Self::Broken,
            Tab::Dates => Self::Dates,
            Tab::Coverage => Self::Coverage,
            _ => Self::Unused,
        }
    }
}

pub(super) struct Opened {
    document: Document,
    rows: Rows,
    view: UnusedView,
    statuses: Vec<Status>,
    pending: Option<Receiver<Vec<Status>>>,
    analyze_after_check: bool,
    error: Option<String>,
}

impl Opened {
    fn check(&mut self, ctx: &egui::Context, analyze: bool) {
        self.analyze_after_check = analyze;
        let inputs = self.document.inputs.clone();
        let ctx = ctx.clone();
        let (send, recv) = mpsc::channel();
        self.pending = Some(recv);
        std::thread::spawn(move || {
            _ = send.send(inputs.status());
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) -> bool {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(statuses) => {
                    let proceed = self.analyze_after_check
                        && self.statuses == statuses
                        && !statuses
                            .iter()
                            .any(|s| matches!(s, Status::Missing | Status::Unavailable));
                    self.statuses = statuses;
                    self.pending = None;
                    self.error = None;
                    return proceed;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = Some("The local input check stopped. Retry the check.".into());
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        false
    }

    fn locate(&mut self, index: usize, path: PathBuf, ctx: &egui::Context) {
        match self.document.inputs.relink(index, path) {
            Ok(()) => {
                self.error = None;
                self.check(ctx, false);
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn inputs(&mut self, ui: &mut egui::Ui) {
        let mut relink = None;
        ui.weak("Locate moved inputs for the next scan. Save again to remember new paths.");
        ScrollArea::vertical()
            .id_salt("saved-inputs")
            .show(ui, |ui| {
                for (index, input) in self.document.inputs.files.iter().enumerate() {
                    crate::card(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(input.role.label());
                            if self.pending.is_some() {
                                ui.weak("Checking…");
                            } else if let Some(status) = self.statuses.get(index) {
                                let tone = if *status == Status::Current {
                                    Tone::Good
                                } else {
                                    Tone::Warn
                                };
                                ui.colored_label(hue(ui, tone), status.label());
                            }
                            if input.relinked {
                                ui.weak("Relinked");
                            }
                            if !matches!(input.role, Role::Config | Role::Manifest)
                                && ui.button("Locate…").clicked()
                            {
                                let dialog = rfd::FileDialog::new()
                                    .set_title(format!("Locate {}", input.role.label()));
                                let path = if input.directory {
                                    dialog.pick_folder()
                                } else {
                                    dialog.pick_file()
                                };
                                if let Some(p) = path {
                                    relink = Some((index, p));
                                }
                            }
                        });
                        ui.monospace(input.path.display().to_string());
                        if matches!(input.role, Role::Config | Role::Manifest) {
                            ui.weak("Locate the project or model in its new folder.");
                        }
                    });
                }
            });
        if let Some((index, path)) = relink {
            self.locate(index, path, ui.ctx());
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, running: bool) -> bool {
        let rerun = self.poll();
        let inputs = &self.document.inputs;
        if let Some(model) = inputs.files.iter().find(|f| f.role == Role::Model) {
            ui.heading(model_display_name(&model.path));
        }
        let missing = self
            .statuses
            .iter()
            .any(|s| matches!(s, Status::Missing | Status::Unavailable));
        let changed = self.statuses.contains(&Status::Changed);
        ui.horizontal_wrapped(|ui| {
            ui.strong("Saved results");
            ui.label(format!("Scanned {}", self.document.inputs.scanned_at));
            if running {
                ui.spinner();
                ui.weak("Analyzing local inputs…");
            } else if self.pending.is_some() {
                ui.spinner();
                ui.weak("Checking local inputs…");
            } else {
                if ui.button("Check inputs").clicked() {
                    self.check(ui.ctx(), false);
                }
                let label = if changed {
                    "Analyze changed inputs"
                } else {
                    "Analyze local files"
                };
                if ui
                    .add_enabled(
                        !missing && self.pending.is_none() && !rerun,
                        egui::Button::new(label),
                    )
                    .clicked()
                {
                    // Recheck, including changes made while this review was open.
                    // New warnings need a second, explicit choice to proceed.
                    self.check(ui.ctx(), true);
                }
            }
        });
        if let Some(message) = &self.error {
            ui.colored_label(hue(ui, Tone::Bad), message);
        }
        if self.pending.is_none() && (missing || changed) {
            ui.horizontal_wrapped(|ui| {
                if let Some((input, status)) = self
                    .document
                    .inputs
                    .files
                    .iter()
                    .zip(&self.statuses)
                    .find(|(_, s)| **s != Status::Current)
                {
                    ui.colored_label(
                        hue(ui, Tone::Warn),
                        format!("{} · {}", status.label(), input.path.display()),
                    );
                }
                if ui.link("Review inputs").clicked() {
                    self.document.page = Page::Inputs;
                }
            });
        }
        let results = &self.document.results;
        ui.horizontal_wrapped(|ui| {
            for (page, label, count) in [
                (Page::Unused, "Unused objects", self.rows.findings.len()),
                (Page::Broken, "Broken references", results.broken.len()),
                (Page::Dates, "Date tables", results.dates.len()),
                (Page::Coverage, "Coverage", results.notices.len()),
                (Page::Inputs, "Inputs", self.document.inputs.files.len()),
            ] {
                ui.selectable_value(&mut self.document.page, page, format!("{label} ({count})"));
            }
        });
        ui.separator();
        match self.document.page {
            Page::Unused => {
                let data = FindingData {
                    findings: &self.rows.findings,
                    comparison: !results.comparison.is_empty(),
                    unused_storage: self.rows.storage,
                    model_bytes: results.model_bytes,
                    unused_tables: &self.rows.tables,
                    member_totals: &self.rows.members,
                    offline: true,
                };
                let kinds: BTreeSet<_> = self.rows.findings.iter().map(|f| f.kind).collect();
                finding_rows(
                    ui,
                    &data,
                    &kinds.into_iter().collect::<Vec<_>>(),
                    &mut self.view,
                );
            }
            Page::Inputs => self.inputs(ui),
            page => {
                ScrollArea::vertical()
                    .id_salt("saved-details")
                    .show(ui, |ui| {
                        if page == Page::Coverage {
                            ui.label(format!(
                                "{} of {} objects reachable · {} roots · {} kept · {} queried",
                                results.reachable,
                                results.objects,
                                results.roots,
                                results.kept,
                                results.queried
                            ));
                            for (title, rows) in [
                                ("Baseline comparison", &results.comparison),
                                ("Coverage notices", &results.notices),
                                ("Checked reports", &results.reports),
                                ("Workspace consumers", &results.consumers),
                                ("Possibly used", &results.possible),
                            ] {
                                if !rows.is_empty() {
                                    ui.strong(format!("{title} ({})", rows.len()));
                                }
                                for line in rows {
                                    ui.label(line);
                                }
                            }
                            if !results.duplicates.is_empty() {
                                ui.strong("Duplicate measures");
                                for group in &results.duplicates {
                                    ui.label(group.join(", "));
                                }
                            }
                        } else {
                            let lines = if page == Page::Broken {
                                &results.broken
                            } else {
                                &results.dates
                            };
                            if lines.is_empty() {
                                ui.weak("No entries in the saved scan.");
                            }
                            for line in lines {
                                crate::card(ui, |ui| {
                                    ui.label(line);
                                });
                            }
                        }
                    });
            }
        }
        rerun
    }

    pub(super) fn restore_selection(self, view: &mut UnusedView, analysis: &crate::Analysis) {
        let selected = self.view.selected.and_then(|i| self.rows.findings.get(i));
        *view = self.view;
        view.selected = selected.and_then(|old| {
            analysis
                .output
                .findings
                .iter()
                .position(|f| f.kind == old.kind && f.id == old.id)
        });
    }
}

impl App {
    pub(super) fn open_session(&mut self, path: &Path, ctx: &egui::Context) {
        if self.busy() {
            self.error = Some("Wait until the current operation finishes.".into());
            return;
        }
        let (document, rows, view) = match Document::open(path) {
            Ok(opened) => opened,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let mut saved = Opened {
            document,
            rows,
            view,
            statuses: Vec::new(),
            pending: None,
            analyze_after_check: false,
            error: None,
        };
        saved.check(ctx, false);
        // Only commit the change of view after the complete file validates.
        self.saved = Some(saved);
        self.source = Source::Local;
        self.form = Default::default();
        self.tenant = Default::default();
        self.model = None;
        self.reports.clear();
        self.scan_options = Default::default();
        self.unused = Default::default();
        self.editing_inputs = false;
        self.analysis = None;
        self.tab = Tab::Unused;
        self.pending_scan_destination = None;
        self.lineage = None;
        self.model_paths = None;
        self.setup_preview = None;
        self.search = None;
        self.lint = Default::default();
        self.cleanup = Default::default();
        self.fetch_log.clear();
        self.error = None;
        self.notice = None;
    }

    fn save_session(&mut self, path: &Path) -> Result<(), String> {
        if let Some(saved) = &mut self.saved {
            saved.document.remember(&saved.view, &saved.rows.findings);
            saved.document.save(path)
        } else {
            let analysis = self
                .analysis
                .as_ref()
                .ok_or("Finish a scan before saving a session.")?;
            Document::capture(analysis, &self.unused, Page::from_tab(self.tab)).save(path)
        }
    }

    pub(super) fn session_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Session", |ui| self.session_actions(ui));
    }

    fn session_actions(&mut self, ui: &mut egui::Ui) {
        ui.set_max_width(320.0);
        ui.weak("Includes saved findings, coverage, filters, object names and local paths. Excludes sign-in data, query rows and model expressions.");
        ui.separator();
        if ui
            .add_enabled(!self.busy(), egui::Button::new("Open session…"))
            .clicked()
        {
            ui.close();
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("ripbi session", &[EXT])
                .pick_file()
            {
                self.open_session(&path, ui.ctx());
            }
        }
        if ui
            .add_enabled(
                self.analysis.is_some() || self.saved.is_some(),
                egui::Button::new("Save session…"),
            )
            .clicked()
        {
            ui.close();
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name("review.ripbi-session")
                .add_filter("ripbi session", &[EXT])
                .save_file()
            {
                match self.save_session(&path) {
                    Ok(()) => self.notice = Some(format!("Session saved to {}", path.display())),
                    Err(error) => self.error = Some(error),
                }
            }
        }
        if self.saved.is_some()
            && ui
                .add_enabled(!self.busy(), egui::Button::new("Close session"))
                .clicked()
        {
            ui.close();
            self.saved = None;
            self.model = None;
            self.reports.clear();
            self.scan_options = Default::default();
            self.error = None;
            self.notice = None;
        }
    }

    pub(super) fn saved_review(&mut self, ui: &mut egui::Ui) {
        let Some(saved) = &mut self.saved else {
            return;
        };
        if !saved.ui(ui, self.job.is_some()) {
            return;
        }
        match saved.document.inputs.request() {
            Ok((model, reports, options)) => {
                self.model = Some(model);
                self.reports = reports;
                self.scan_options = options;
                self.start(ui.ctx());
            }
            Err(error) => self.error = Some(error),
        }
    }
}
