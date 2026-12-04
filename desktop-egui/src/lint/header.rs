//! Project actions, run status, and section-specific controls for the lint workspace.
use super::{
    Action, App, ArtifactFilter, Export, LintOutcome, Profile, Section, Severity, Tone, View,
};
use super::{artifact_name, artifacts, export, hue};
use eframe::egui;
use ripbi_app::lint::CoverageStatus;
use std::path::Path;

impl App {
    pub(super) fn lint_header(&mut self, ui: &mut egui::Ui) {
        let target = self.lint_target().map(Path::to_owned);
        let (_, rerun) = egui::Sides::new()
            .height(32.0)
            .shrink_left()
            .truncate()
            .show(
                ui,
                |ui| {
                    ui.heading(egui::RichText::new("Lint").size(23.0).strong());
                    if let Some(target) = &target {
                        ui.add_space(3.0);
                        ui.weak(artifact_name(target))
                            .on_hover_text(target.display().to_string());
                    }
                },
                |ui| self.lint.run_controls(ui),
            );
        if rerun {
            self.open_lint(ui.ctx());
        }
        if self.lint.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking project…");
            });
        } else if self.lint.stale {
            ui.colored_label(
                hue(ui, Tone::Warn),
                "Inputs changed. Run lint to update these results.",
            );
        }
    }
}

impl View {
    fn run_controls(&mut self, ui: &mut egui::Ui) -> bool {
        ui.spacing_mut().button_padding = egui::vec2(10.0, 5.0);
        if let Some(result) = &self.result {
            let exported = ui
                .add_enabled_ui(!self.stale, |ui| export_menu(ui, result))
                .inner;
            if let Some(message) = exported {
                self.message = Some(message);
            }
        }
        let settings_change = ui
            .add_enabled_ui(self.job.is_none(), |ui| {
                ui.menu_button("Run settings", |ui| self.run_settings(ui))
                    .inner
                    .flatten()
            })
            .inner;
        let run = egui::Button::new(egui::RichText::new("Run lint").color(egui::Color32::WHITE))
            .fill(egui::Color32::from_rgb(35, 105, 66));
        if ui.add_enabled(self.job.is_none(), run).clicked() {
            return true;
        }
        if let Some(action) = settings_change {
            if self.session.is_none() || self.request.is_none() {
                return true;
            }
            self.apply(ui.ctx(), action);
        }
        false
    }

    fn run_settings(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        if let Some(result) = &self.result {
            ui.strong("Project profile")
                .on_hover_text("Saved in ripbi.toml. Individual rule settings still apply.");
            let mut selected = result.profile;
            ui.add_enabled_ui(!self.stale, |ui| {
                for (profile, description) in [
                    (Profile::Minimal, "The original low-noise checks."),
                    (
                        Profile::Essential,
                        "Default. Checks DAX, relationships, and report navigation.",
                    ),
                    (
                        Profile::Full,
                        "All bundled checks, including formatting conventions and budgets.",
                    ),
                ] {
                    ui.selectable_value(&mut selected, profile, profile_name(profile))
                        .on_hover_text(description);
                }
            });
            if selected != result.profile {
                ui.close();
                return Some(Action::Profile(selected));
            }
            ui.separator();
        }
        ui.strong("This run");
        let mut changed = ui
            .checkbox(&mut self.no_user_config, "Skip personal settings")
            .changed();
        changed |= ui
            .checkbox(&mut self.strict, "Fail on incomplete coverage")
            .changed();
        ui.label("Failure threshold");
        ui.horizontal(|ui| {
            for (value, label) in [
                (None, "Configured"),
                (Some(Severity::Info), "Info"),
                (Some(Severity::Warning), "Warning"),
                (Some(Severity::Error), "Error"),
            ] {
                changed |= ui
                    .selectable_value(&mut self.fail_on, value, label)
                    .changed();
            }
        });
        if changed {
            ui.close();
        }
        changed.then_some(Action::Refresh)
    }
}

fn export_menu(ui: &mut egui::Ui, result: &LintOutcome) -> Option<Result<String, String>> {
    let choice = ui.menu_button("Export", |ui| {
        for (format, label) in [
            (Export::Json, "Export JSON"),
            (Export::Sarif, "Export SARIF"),
        ] {
            if ui.button(label).clicked() {
                ui.close();
                return Some((format, label));
            }
        }
        None
    });
    choice
        .response
        .on_hover_text("Export the complete project lint result");
    let (format, label) = choice.inner.flatten()?;
    let path = rfd::FileDialog::new()
        .set_title(label)
        .set_file_name(format!("ripbi-lint.{}", format.extension()))
        .add_filter(label, &[format.extension()])
        .save_file()?;
    Some(export(result, format, &path))
}

fn profile_name(profile: Profile) -> &'static str {
    match profile {
        Profile::Minimal => "Minimal",
        Profile::Essential => "Essential",
        Profile::Full => "Full",
    }
}

pub(super) fn summary(
    ui: &mut egui::Ui,
    result: &LintOutcome,
    section: &mut Section,
    filter: &ArtifactFilter,
) {
    ui.horizontal_wrapped(|ui| {
        let active = result
            .findings
            .iter()
            .filter(|f| f.suppressions.is_empty())
            .count();
        let noun = if active == 1 { "finding" } else { "findings" };
        let filtered = matches!(section, Section::Findings | Section::Coverage) && !filter.is_all();
        ui.strong(if filtered {
            format!("{active} project {noun}")
        } else {
            format!("{active} {noun}")
        });
        if result.suppressed > 0 {
            ui.weak(format!("{} suppressed", result.suppressed)).on_hover_text(
                "These findings matched an ignore setting or BPA annotation and do not count toward the threshold. In Findings, choose Show suppressed findings and open Details to see why.",
            );
        }
        ui.weak("·");
        let exit = result.exit_code();
        if exit == 1 {
            ui.colored_label(hue(ui, Tone::Warn), format!("Meets the {} threshold", result.fail_on));
        } else if exit == 0 {
            ui.weak(format!("Below the {} threshold", result.fail_on));
        }
        let incomplete = result.coverage.iter().any(|row| row.status == CoverageStatus::Incomplete);
        let link = if exit == 2 || incomplete {
            Some("Incomplete coverage")
        } else if !result.notices.is_empty() {
            Some("Input notices")
        } else {
            None
        };
        if let Some(label) = link && ui.link(label).clicked() {
            *section = Section::Coverage;
        }
        ui.weak("·");
        ui.weak(format!("{} profile", profile_name(result.profile)));
    });
}

pub(super) fn navigation(
    ui: &mut egui::Ui,
    section: &mut Section,
    result: &LintOutcome,
    filter: &mut ArtifactFilter,
    show_suppressed: &mut bool,
    enabled: bool,
) -> bool {
    // Keep filters beside the tabs when there is room for both at their natural width.
    let stacked = ui.available_width()
        < if result.suppressed > 0 || *show_suppressed {
            720.0
        } else {
            560.0
        };
    let mut changed = false;
    let mut filters = |ui: &mut egui::Ui, section: Section| {
        if matches!(section, Section::Findings | Section::Coverage) {
            ui.add_enabled_ui(enabled, |ui| {
                let size = egui::vec2(184.0, ui.spacing().interact_size.y);
                changed = ui
                    .allocate_ui_with_layout(
                        size,
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| artifacts::picker(ui, result, filter),
                    )
                    .inner;
                if section == Section::Findings && (result.suppressed > 0 || *show_suppressed) {
                    ui.checkbox(show_suppressed, "Show suppressed findings");
                }
            });
        }
    };
    ui.horizontal(|ui| {
        for (tab, label) in [
            (Section::Findings, "Findings"),
            (Section::Rules, "Rules"),
            (Section::Exceptions, "Saved exceptions"),
            (Section::Coverage, "Coverage"),
        ] {
            ui.selectable_value(section, tab, label);
        }
        if !stacked {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                filters(ui, *section)
            });
        }
    });
    if stacked && matches!(section, Section::Findings | Section::Coverage) {
        ui.horizontal_wrapped(|ui| filters(ui, *section));
    }
    changed
}
