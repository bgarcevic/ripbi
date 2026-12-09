use std::collections::HashMap;
use std::path::Path;

use eframe::egui::{self, RichText, ScrollArea};
use ripbi_app::output::{BrokenOut, ScanOutput, reason_phrase};

use crate::{Tone, card, file_name, hue, label, setup};

pub(super) fn show(ui: &mut egui::Ui, scan: &ScanOutput) {
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        if scan.broken.is_empty() && scan.broken_artifacts.is_empty() {
            ui.label(if scan.compare.is_some() {
                "No new broken references reported."
            } else {
                "No broken references reported. Check coverage notices for parser limitations."
            });
            return;
        }

        let repeated = setup::repeated_report_names(&scan.reports);
        let report = |ui: &mut egui::Ui, path: &str| {
            detail(
                ui,
                "Report",
                &setup::report_label(Path::new(path), &repeated),
            )
            .on_hover_text(path);
        };
        // A report-local measure name is unique only within its defining report.
        let mut uses: HashMap<_, Vec<&BrokenOut>> = HashMap::new();
        for binding in &scan.broken {
            card(ui, |ui| {
                ui.label(
                    RichText::new(&binding.target)
                        .strong()
                        .color(hue(ui, Tone::Bad)),
                );
                report(ui, &binding.report);
                detail(ui, "Location", &binding.location);
                ui.label(reason_phrase(binding));
            });
            if let Some(id) = binding.bound_artifact.as_deref() {
                uses.entry((id, binding.bound_artifact_report.as_deref()))
                    .or_default()
                    .push(binding);
            }
        }

        for artifact in &scan.broken_artifacts {
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&artifact.id)
                            .strong()
                            .color(hue(ui, Tone::Bad)),
                    );
                    ui.weak(label(artifact.kind));
                });
                let path = if let Some(owner) = &artifact.report {
                    report(ui, owner);
                    owner
                } else {
                    detail(ui, "Semantic model", &file_name(Path::new(&scan.target)))
                        .on_hover_text(&scan.target);
                    &scan.target
                };
                if let Some(site) = &artifact.source {
                    let relative = site
                        .path
                        .strip_prefix(path)
                        .ok()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or(&site.path);
                    let mut source = relative.display().to_string();
                    if let Some(line) = site.line {
                        source = format!("{source}:{line}");
                    }
                    detail(ui, "Defined in", &source)
                        .on_hover_text(site.path.display().to_string());
                }
                for name in &artifact.visual_only_functions {
                    ui.label(format!("{name} requires a visual calculation."));
                }
                for error in &artifact.invalid_arguments {
                    detail(ui, "Invalid DAX argument", &error.to_string());
                }
                for missing in &artifact.unresolved_references {
                    detail(ui, "Missing reference", missing);
                }
                if let Some(locations) =
                    uses.get(&(artifact.id.as_str(), artifact.report.as_deref()))
                {
                    ui.push_id((&artifact.id, &artifact.report), |ui| {
                        ui.collapsing(format!("Report locations ({})", locations.len()), |ui| {
                            for binding in locations {
                                report(ui, &binding.report);
                                ui.label(&binding.location);
                            }
                        });
                    });
                }
            });
        }
    });
}

fn detail(ui: &mut egui::Ui, caption: &str, value: &str) -> egui::Response {
    ui.horizontal_wrapped(|ui| {
        ui.weak(caption);
        ui.add(egui::Label::new(value).wrap().selectable(true))
    })
    .inner
}
