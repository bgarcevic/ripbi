use std::path::Path;

use eframe::egui::{self, ScrollArea};
use ripbi_app::compare::{Coverage, Entry};
use ripbi_app::output::{CompareOut, ScanOutput};

use crate::{Tone, count_label, file_name, hue, label};

pub(super) fn show(ui: &mut egui::Ui, scan: &ScanOutput, compare: &CompareOut) {
    let baseline = file_name(Path::new(&compare.root));
    let title = format!(
        "{} · {} fixed · {} existing in {baseline}",
        count_label(scan.reported(), "new finding"),
        compare.fixed.len(),
        compare.existing,
    );
    egui::CollapsingHeader::new(title)
        .id_salt(("comparison", &compare.root, &scan.target))
        .show(ui, |ui| {
            ui.label(format!("Baseline folder · {}", compare.root));
            if let Some(detail) = &compare.coverage_detail {
                ui.label(detail);
            }
            if scan.fixed_uncertain() {
                ui.colored_label(
                    hue(ui, Tone::Warn),
                    "Some findings may appear fixed because parts of the current model could not be parsed.",
                );
            }
            let fixed = &compare.fixed;
            let unverified = &compare.unverified;
            if fixed.is_empty() && unverified.is_empty() {
                return;
            }
            let height = ui.text_style_height(&egui::TextStyle::Body);
            ScrollArea::vertical()
                .id_salt("comparison-entries")
                .max_height(ui.available_height() * 0.35)
                .show_rows(ui, height, fixed.len() + unverified.len(), |ui, range| {
                    for index in range {
                        let (status, entry) = if let Some(entry) = fixed.get(index) {
                            ("Fixed", entry)
                        } else {
                            ("Unverified", &unverified[index - fixed.len()])
                        };
                        let text = entry_text(status, entry);
                        ui.add(egui::Label::new(&text).truncate())
                            .on_hover_text(text);
                    }
                });
        });
    match compare.coverage {
        Coverage::Scanned => {}
        Coverage::Skipped => {
            ui.colored_label(
                hue(ui, Tone::Warn),
                format!(
                    "The baseline had no connected reports. Unverified usage findings · {}",
                    compare.unverified.len()
                ),
            );
        }
        Coverage::Unavailable => {
            ui.colored_label(
                hue(ui, Tone::Warn),
                "The baseline could not be scanned. Every finding counts as new.",
            );
        }
    }
}

pub(super) fn entry_text(status: &str, entry: &Entry) -> String {
    let mut row = format!("{status} · {} · {}", label(&entry.kind), entry.id);
    for detail in [
        &entry.report,
        &entry.reason,
        &entry.provenance,
        &entry.verdict,
    ]
    .into_iter()
    .flatten()
    {
        row.push_str(" · ");
        row.push_str(detail);
    }
    row
}
