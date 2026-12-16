use std::path::{Path, PathBuf};

use eframe::egui;
use rfd::FileDialog;

use crate::analysis::ScanOptions;
use crate::file_name;

pub(super) fn show(
    ui: &mut egui::Ui,
    project: Option<&Path>,
    standalone_rdl: bool,
    options: &mut ScanOptions,
) {
    ui.add_space(6.0);
    let heading = if standalone_rdl {
        "Compare scans"
    } else {
        "Comparison and evidence"
    };
    ui.collapsing(heading, |ui| {
        ui.strong("Baseline folder");
        if let Some(project) = project {
            ui.label(format!(
                "Choose the folder in the other checkout that corresponds to {}.",
                project.display()
            ));
        }
        path_picker(
            ui,
            "Choose baseline…",
            "No comparison",
            &mut options.compare_root,
            || {
                FileDialog::new()
                    .set_title("Choose baseline folder")
                    .pick_folder()
            },
        );
        if standalone_rdl {
            return;
        }

        ui.add_space(6.0);
        ui.checkbox(&mut options.ignore_keep, "Ignore ripbi_keep annotations")
            .on_hover_text(
                "Check usage without these annotations in both the current model and the baseline.",
            );

        ui.add_space(6.0);
        ui.strong("Storage statistics");
        let off = options.stats_from.as_deref() == Some(Path::new("none"));
        if !off {
            path_picker(
                ui,
                "Choose storage file…",
                "Use project settings or detected storage",
                &mut options.stats_from,
                || {
                    FileDialog::new()
                        .set_title("Choose storage statistics")
                        .add_filter("Storage statistics", &["vpax", "abf", "pbix"])
                        .pick_file()
                },
            );
        }
        let mut disable = off;
        if ui
            .checkbox(&mut disable, "Disable external storage statistics")
            .changed()
        {
            options.stats_from = disable.then(|| PathBuf::from("none"));
        }

        ui.add_space(6.0);
        ui.strong("Observed queries");
        path_picker(
            ui,
            "Choose query log…",
            "Use project settings",
            &mut options.queries_from,
            || {
                FileDialog::new()
                    .set_title("Choose a CSV, JSON, gzip or ZIP query log")
                    .pick_file()
            },
        );
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Model name or item ID");
            ui.add(
                egui::TextEdit::singleline(&mut options.queries_item)
                    .hint_text("From project or model name"),
            )
            .labelled_by(label.id);
        });
    });
}

fn path_picker(
    ui: &mut egui::Ui,
    action: &str,
    fallback: &str,
    value: &mut Option<PathBuf>,
    choose: impl FnOnce() -> Option<PathBuf>,
) {
    ui.horizontal_wrapped(|ui| {
        if ui.button(action).clicked()
            && let Some(path) = choose()
        {
            *value = Some(path);
        }
        if let Some(path) = value.as_deref() {
            ui.label(file_name(path))
                .on_hover_text(path.display().to_string());
            if ui.small_button("Clear").clicked() {
                *value = None;
            }
        } else {
            ui.weak(fallback);
        }
    });
}
