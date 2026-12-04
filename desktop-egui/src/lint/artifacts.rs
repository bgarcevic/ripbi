use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use eframe::egui;
use ripbi_app::lint::LintOutcome;

use super::{artifact_name, display_path};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Model,
    Report,
}

impl Kind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Model => "Semantic model",
            Self::Report => "Report",
        }
    }
}

/// An empty selection shows all current and newly discovered inputs.
#[derive(Default)]
pub(super) struct ArtifactFilter {
    model: Option<PathBuf>,
    reports: HashSet<PathBuf>,
    /// Only present while the picker is open.
    search: Option<String>,
}

impl ArtifactFilter {
    pub(super) fn retain_inputs(&mut self, result: &LintOutcome) {
        if self.model != result.model {
            self.model = None;
        }
        self.reports.retain(|path| result.reports.contains(path));
    }

    pub(super) fn is_all(&self) -> bool {
        self.model.is_none() && self.reports.is_empty()
    }

    fn selected(&self, kind: Kind, path: &Path) -> bool {
        match kind {
            Kind::Model => self.model.as_deref() == Some(path),
            Kind::Report => self.reports.contains(path),
        }
    }

    pub(super) fn includes(&self, kind: Kind, path: &Path) -> bool {
        self.is_all() || self.selected(kind, path)
    }

    fn set(&mut self, kind: Kind, path: &Path, checked: bool) {
        match kind {
            Kind::Model => self.model = checked.then(|| path.to_owned()),
            Kind::Report if checked => {
                self.reports.insert(path.to_owned());
            }
            Kind::Report => {
                self.reports.remove(path);
            }
        }
    }
}

pub(super) fn picker(ui: &mut egui::Ui, result: &LintOutcome, filter: &mut ArtifactFilter) -> bool {
    const ALL: &str = "All models and reports";
    const SEARCH: &str = "Search models and reports";
    let mut names = HashMap::new();
    for path in &result.reports {
        *names.entry(artifact_name(path)).or_insert(0) += 1;
    }
    let label = |kind: Kind, path: &Path| {
        let name = artifact_name(path);
        if kind == Kind::Report && names.get(name).is_some_and(|count| *count > 1) {
            format!("{} · {}", kind.label(), display_path(path))
        } else {
            format!("{} · {name}", kind.label())
        }
    };
    let first = filter
        .model
        .iter()
        .map(|p| (Kind::Model, p))
        .chain(filter.reports.iter().map(|p| (Kind::Report, p)))
        .next();
    let caption = match (first, filter.model.iter().len() + filter.reports.len()) {
        (None, _) => ALL.to_owned(),
        (Some((kind, path)), 1) => label(kind, path),
        (_, count) => format!("{count} selected"),
    };
    let mut changed = false;
    let button = ui.add(
        egui::Button::new(caption.as_str())
            .right_text("▾")
            .min_size(egui::vec2(
                ui.available_width(),
                ui.spacing().interact_size.y,
            ))
            .truncate(),
    );
    let screen = ui.ctx().content_rect();
    let room = (screen.bottom() - button.rect.bottom()).max(button.rect.top() - screen.top());
    let popup = egui::Popup::menu(&button)
        .width(320.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(320.0);
            let top = ui.next_widget_position().y;
            let opening = filter.search.is_none();
            let query = filter.search.get_or_insert_default();
            let search = ui.add(
                egui::TextEdit::singleline(query)
                    .hint_text(SEARCH)
                    .desired_width(f32::INFINITY),
            );
            ui.ctx()
                .accesskit_node_builder(search.id, |node| node.set_label(SEARCH));
            if opening {
                search.request_focus();
            }
            let needle = query.trim().to_lowercase();
            let mut all = filter.is_all();
            if ui.checkbox(&mut all, ALL).clicked() && all {
                filter.model = None;
                filter.reports.clear();
                changed = true;
            }
            ui.separator();
            // A shorter query can add rows to a popup that last measured only one.
            // Size the list from the space around its button, independent of that measurement.
            let header_height = ui.next_widget_position().y - top;
            let margin = egui::Frame::popup(ui.style()).total_margin().sum().y;
            let height = (room - header_height - margin).clamp(1.0, ui.spacing().combo_height);
            let mut list = egui::ScrollArea::vertical()
                .id_salt("artifact-choices")
                .max_height(height)
                .min_scrolled_height(height);
            if opening || search.changed() {
                list = list.vertical_scroll_offset(0.0);
            }
            list.show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                let model = result.model.iter().map(|path| (Kind::Model, path));
                let reports = result.reports.iter().map(|path| (Kind::Report, path));
                let mut matched = false;
                for (kind, path) in model.chain(reports) {
                    let name = label(kind, path);
                    if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                        continue;
                    }
                    matched = true;
                    let mut selected = filter.selected(kind, path);
                    let checkbox = ui
                        .push_id((kind.label(), path), |ui| ui.checkbox(&mut selected, name))
                        .inner;
                    if checkbox.on_hover_text(display_path(path)).changed() {
                        filter.set(kind, path, selected);
                        changed = true;
                    }
                }
                if !matched {
                    ui.weak("No matches");
                }
            });
        });
    if popup.is_some() {
        ui.ctx()
            .accesskit_node_builder(egui::Popup::default_response_id(&button), |node| {
                node.set_role(egui::accesskit::Role::ListBox);
            });
    } else {
        filter.search = None;
    }
    ui.ctx().accesskit_node_builder(button.id, |node| {
        node.set_role(egui::accesskit::Role::ComboBox);
        node.set_label("Model or report");
        node.set_value(caption);
        node.set_expanded(popup.is_some());
    });
    changed
}
