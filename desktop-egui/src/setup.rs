use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui::{self, Color32, RichText, ScrollArea};

use crate::{App, analysis, file_name, model_display_name};

struct ReportRow {
    path: PathBuf,
    label: String,
}

fn report_rows(paths: Vec<PathBuf>) -> Vec<ReportRow> {
    let mut seen = HashSet::new();
    let mut repeated = HashSet::new();
    for path in &paths {
        let name = file_name(path);
        if !seen.insert(name.clone()) {
            repeated.insert(name);
        }
    }
    paths
        .into_iter()
        .map(|path| {
            let name = file_name(&path);
            let label = if repeated.contains(&name) {
                path.display().to_string()
            } else {
                name
            };
            ReportRow { path, label }
        })
        .collect()
}

type Reports = Result<Vec<ReportRow>, String>;

pub(super) struct Preview {
    inputs: Vec<PathBuf>,
    state: Discovery,
}

enum Discovery {
    Finding(Receiver<Reports>),
    Ready(Reports),
}

impl Preview {
    fn start(ctx: &egui::Context, model: PathBuf, inputs: Vec<PathBuf>) -> Self {
        let (send, receive) = channel();
        let ctx = ctx.clone();
        let reports = inputs.clone();
        std::thread::spawn(move || {
            let _ = send.send(analysis::preview_reports(&model, &reports).map(report_rows));
            ctx.request_repaint();
        });
        Self {
            inputs,
            state: Discovery::Finding(receive),
        }
    }

    pub(super) fn scope_changed(&self, inputs: &[PathBuf], last: &analysis::Analysis) -> bool {
        if self.inputs != inputs {
            return false;
        }
        let Discovery::Ready(Ok(rows)) = &self.state else {
            return false;
        };
        if rows.len() != last.report_coverage.len() {
            return true;
        }
        let previous: HashSet<_> = last
            .report_coverage
            .iter()
            .map(|report| &report.path)
            .collect();
        rows.iter().any(|row| !previous.contains(&row.path))
    }

    fn poll(&mut self) {
        if let Discovery::Finding(job) = &self.state {
            self.state = match job.try_recv() {
                Ok(reports) => Discovery::Ready(reports),
                Err(TryRecvError::Disconnected) => {
                    Discovery::Ready(Err("Report discovery stopped unexpectedly.".into()))
                }
                Err(TryRecvError::Empty) => return,
            };
        }
    }
}

impl Discovery {
    /// Returns true if the user requests a new search after a discovery error.
    fn show(&self, ui: &mut egui::Ui) -> bool {
        match self {
            Self::Finding(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Finding reports…");
                });
            }
            Self::Ready(Err(error)) => {
                ui.label(error);
                return ui.button("Retry discovery").clicked();
            }
            Self::Ready(Ok(rows)) if rows.is_empty() => {
                ui.label("No reports found. Add a report project or a folder to search before analyzing.");
            }
            Self::Ready(Ok(rows)) => {
                let noun = if rows.len() == 1 { "report" } else { "reports" };
                ui.weak(format!("{} {noun} will be checked", rows.len()));
                ScrollArea::vertical()
                    .id_salt("planned-reports")
                    .max_height(136.0)
                    .show(ui, |ui| {
                        for row in rows {
                            ui.label(&row.label)
                                .on_hover_text(row.path.display().to_string());
                        }
                    });
            }
        }
        false
    }
}

impl App {
    pub(super) fn setup_form(&mut self, ui: &mut egui::Ui) {
        let Some(model) = self.model.clone() else {
            return;
        };
        ui.heading(
            RichText::new(model_display_name(&model))
                .size(30.0)
                .strong(),
        );
        ui.horizontal_wrapped(|ui| {
            ui.weak(file_name(&model))
                .on_hover_text(model.display().to_string());
            self.model_picker(ui, true);
        });
        if self.model.as_ref() != Some(&model) {
            return;
        }
        ui.add_space(16.0);
        let preview = self
            .setup_preview
            .get_or_insert_with(|| Preview::start(ui.ctx(), model.clone(), self.reports.clone()));
        if preview.inputs != self.reports {
            *preview = Preview::start(ui.ctx(), model.clone(), self.reports.clone());
        }
        preview.poll();
        let card = egui::Frame::group(ui.style())
            .fill(ui.visuals().panel_fill)
            .inner_margin(16)
            .corner_radius(10);
        let retry = card
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.heading("Reports to check");
                ui.add_space(6.0);
                let retry = self
                    .setup_preview
                    .as_ref()
                    .is_some_and(|preview| preview.state.show(ui));
                ui.add_space(8.0);
                ui.separator();
                self.report_controls(ui);
                retry
            })
            .inner;
        if retry {
            self.setup_preview = None;
        }
        let ready = self.setup_preview.as_ref().is_some_and(|p| {
            p.inputs == self.reports
                && matches!(&p.state, Discovery::Ready(Ok(rows)) if !rows.is_empty())
        });
        let after_scan = self.analysis.is_some();
        if after_scan {
            ui.add_space(8.0);
            if self.reports_changed() {
                ui.colored_label(
                    crate::hue(ui, crate::Tone::Warn),
                    "Reports changed. Analyze again to update your results.",
                );
            } else if ready {
                ui.weak("The report selection matches the last scan.");
            }
        }
        ui.add_space(14.0);
        ui.horizontal_wrapped(|ui| {
            let primary = egui::Button::new(
                RichText::new(if after_scan {
                    "Analyze again"
                } else {
                    "Analyze model"
                })
                .color(Color32::WHITE),
            )
            .min_size(egui::vec2(128.0, 34.0))
            .fill(Color32::from_rgb(35, 105, 66));
            if ui.add_enabled(ready, primary).clicked() {
                self.start(ui.ctx());
            }
            if ui
                .add(egui::Button::new("Explore filter paths").min_size(egui::vec2(0.0, 34.0)))
                .on_hover_text("Explore model relationships without scanning reports")
                .clicked()
            {
                if after_scan {
                    self.tab = crate::Tab::FilterPaths;
                    self.editing_inputs = false;
                    return;
                }
                let (send, receive) = channel();
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let result =
                        ripbi_app::filter_paths::load(Path::new("."), Some(&model), true, &mut ())
                            .map_err(|error| error.to_string());
                    let _ = send.send(result);
                    ctx.request_repaint();
                });
                self.path_job = Some(receive);
                self.error = None;
            }
        });
    }
}
