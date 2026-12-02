//! Interactive selection of a tenant workspace and semantic model.

use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui::{self, Button, ScrollArea, TextEdit};
use ripbi_app::fetch;
use ripbi_service::api::is_guid;

use crate::fetching::{self, Form};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Workspace,
    Model,
}

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Self::Workspace => "Browse workspaces",
            Self::Model => "Browse models",
        }
    }
}

#[derive(Clone)]
struct Choice {
    id: String,
    name: String,
}

struct Row {
    item: Choice,
    label: String,
    search: String,
}

fn rows(mut items: Vec<Choice>) -> Vec<Row> {
    items.retain(|entry| !entry.id.is_empty());
    items.sort_by_cached_key(|entry| (entry.name.to_lowercase(), entry.id.clone()));
    let mut duplicates = std::collections::HashSet::new();
    for pair in items.windows(2) {
        let name = pair[0].name.to_lowercase();
        if name == pair[1].name.to_lowercase() {
            duplicates.insert(name);
        }
    }
    items
        .into_iter()
        .map(|item| {
            let name = item.name.to_lowercase();
            let label = if item.name.is_empty() {
                item.id.clone()
            } else if duplicates.contains(&name) {
                format!("{} · {}", item.name, item.id)
            } else {
                item.name.clone()
            };
            let search = format!("{} {}", name, item.id.to_lowercase());
            Row {
                item,
                label,
                search,
            }
        })
        .collect()
}

type Choices = Result<Vec<Row>, String>;

fn choices(kind: Kind, form: &Form) -> Choices {
    let service = fetching::service(form)?;
    let list: Vec<Choice> = match kind {
        Kind::Workspace => service
            .workspaces()
            .map_err(fetch::service_error)
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|w| Choice {
                id: w.id,
                name: w.display_name,
            })
            .collect(),
        Kind::Model => {
            let workspace = form.workspace.trim();
            let workspace_id = if is_guid(workspace) {
                workspace.to_owned()
            } else {
                fetch::find_workspace(&service, workspace)
                    .map_err(|e| e.to_string())?
                    .id
            };
            service
                .semantic_models(&workspace_id)
                .map_err(fetch::service_error)
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(|m| Choice {
                    id: m.id,
                    name: m.display_name,
                })
                .collect()
        }
    };
    Ok(rows(list))
}

enum Items {
    Loading(Receiver<Choices>),
    Listed(Choices),
}

struct Picker {
    kind: Kind,
    filter: String,
    items: Items,
}

impl Picker {
    fn load(ctx: &egui::Context, kind: Kind, form: &Form) -> Self {
        let form = form.clone();
        let ctx = ctx.clone();
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(choices(kind, &form));
            ctx.request_repaint();
        });
        Self {
            kind,
            filter: String::new(),
            items: Items::Loading(receive),
        }
    }

    fn poll(&mut self) {
        if let Items::Loading(job) = &self.items {
            self.items = match job.try_recv() {
                Ok(list) => Items::Listed(list),
                Err(TryRecvError::Disconnected) => Items::Listed(Err(
                    "The listing stopped unexpectedly. Try again.".to_string(),
                )),
                Err(TryRecvError::Empty) => return,
            };
        }
    }

    fn show(&mut self, ctx: &egui::Context, form: &Form) -> Option<PickerAction> {
        self.poll();
        let mut action = None;
        let modal = egui::Modal::new(egui::Id::unique(("tenant-item-browser", self.kind.title())))
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 48.0).clamp(200.0, 480.0));
                ui.heading(self.kind.title());
                ui.add_space(6.0);
                match &self.items {
                    Items::Loading(_) => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(match self.kind {
                                Kind::Workspace => "Loading workspaces…",
                                Kind::Model => "Loading semantic models…",
                            });
                        });
                    }
                    Items::Listed(Err(error)) => {
                        ui.label(error);
                        if ui.button("Try again").clicked() {
                            action = Some(PickerAction::Reload);
                        }
                    }
                    Items::Listed(Ok(list)) if list.is_empty() => {
                        ui.label(match self.kind {
                            Kind::Workspace => "No workspaces are available for this account.",
                            Kind::Model => "This workspace has no semantic models.",
                        });
                    }
                    Items::Listed(Ok(list)) => {
                        ui.add(
                            TextEdit::singleline(&mut self.filter)
                                .hint_text("Search by name or ID")
                                .desired_width(f32::INFINITY),
                        );
                        let needle = self.filter.trim().to_lowercase();
                        let matches: Vec<_> = list
                            .iter()
                            .filter(|row| row.search.contains(&needle))
                            .collect();
                        let selected = match self.kind {
                            Kind::Workspace => &form.workspace,
                            Kind::Model => &form.model,
                        };
                        if matches.is_empty() {
                            ui.label("No matches.");
                        }
                        ScrollArea::vertical()
                            .max_height((ctx.content_rect().height() * 0.5).min(320.0))
                            .show_rows(ui, 26.0, matches.len(), |ui, visible| {
                                for row in &matches[visible] {
                                    let button = Button::selectable(
                                        selected == &row.item.id,
                                        row.label.as_str(),
                                    )
                                    .min_size(egui::vec2(ui.available_width(), 26.0))
                                    .truncate();
                                    if ui.add(button).on_hover_text(&row.item.id).clicked() {
                                        action = Some(PickerAction::Select(row.item.clone()));
                                    }
                                }
                            });
                    }
                }
                ui.add_space(8.0);
                if ui.button("Cancel").clicked() {
                    action = Some(PickerAction::Close);
                }
            });
        action.or_else(|| modal.should_close().then_some(PickerAction::Close))
    }
}

enum PickerAction {
    Select(Choice),
    Reload,
    Close,
}

#[derive(Default)]
pub(super) struct Browser {
    workspace: Option<Choice>,
    model: Option<Choice>,
    picker: Option<Picker>,
}

impl Browser {
    pub(super) fn open_workspaces(&mut self, ctx: &egui::Context, form: &Form) {
        self.picker = Some(Picker::load(ctx, Kind::Workspace, form));
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, form: &mut Form) {
        self.show_with(ui, form, Picker::load);
    }

    fn show_with(
        &mut self,
        ui: &mut egui::Ui,
        form: &mut Form,
        load: impl Fn(&egui::Context, Kind, &Form) -> Picker,
    ) {
        let sign_in_required = (!form.can_request()).then_some("Sign in with Microsoft first");
        let (changed, browse) = field(
            ui,
            Kind::Workspace,
            &mut form.workspace,
            self.workspace.as_ref(),
            sign_in_required,
        );
        if changed {
            self.workspace = None;
            self.model = None;
            form.model.clear();
        }
        if browse {
            self.picker = Some(load(ui.ctx(), Kind::Workspace, form));
        }
        ui.add_space(4.0);
        let model_disabled = sign_in_required.or_else(|| {
            form.workspace
                .trim()
                .is_empty()
                .then_some("Choose a workspace first")
        });
        let (changed, browse) = field(
            ui,
            Kind::Model,
            &mut form.model,
            self.model.as_ref(),
            model_disabled,
        );
        if changed {
            self.model = None;
        }
        if browse {
            self.picker = Some(load(ui.ctx(), Kind::Model, form));
        }
        if let Some(picker) = &mut self.picker
            && let Some(action) = picker.show(ui.ctx(), form)
        {
            let kind = picker.kind;
            self.picker = None;
            match action {
                PickerAction::Select(choice) => {
                    self.select(form, kind, choice);
                    if kind == Kind::Workspace {
                        self.picker = Some(load(ui.ctx(), Kind::Model, form));
                    }
                }
                PickerAction::Reload => self.picker = Some(load(ui.ctx(), kind, form)),
                PickerAction::Close => {}
            }
        }
    }

    fn select(&mut self, form: &mut Form, kind: Kind, choice: Choice) {
        match kind {
            Kind::Workspace => {
                if form.workspace != choice.id {
                    self.model = None;
                    form.model.clear();
                }
                form.workspace.clone_from(&choice.id);
                self.workspace = Some(choice);
            }
            Kind::Model => {
                form.model.clone_from(&choice.id);
                self.model = Some(choice);
            }
        }
    }
}

fn field(
    ui: &mut egui::Ui,
    kind: Kind,
    value: &mut String,
    selected: Option<&Choice>,
    disabled: Option<&str>,
) -> (bool, bool) {
    let label = ui.strong(match kind {
        Kind::Workspace => "Workspace",
        Kind::Model => "Semantic model",
    });
    let selected = selected.filter(|item| item.id == *value && !item.name.is_empty());
    let mut display = selected
        .map_or(value.as_str(), |item| &item.name)
        .to_owned();
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 148.0).max(64.0);
        let input = ui
            .add(
                TextEdit::singleline(&mut display)
                    .desired_width(width)
                    .hint_text("Name or ID"),
            )
            .labelled_by(label.id);
        let changed = input.changed();
        if changed {
            *value = display;
        } else if let Some(selected) = selected {
            input.on_hover_text(&selected.id);
        }
        let browse = ui
            .add_enabled(disabled.is_none(), Button::new(kind.title()))
            .on_disabled_hover_text(disabled.unwrap_or_default())
            .clicked();
        (changed, browse)
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };

    fn item(name: &str, id: &str) -> Choice {
        Choice {
            name: name.into(),
            id: id.into(),
        }
    }

    #[test]
    fn selecting_duplicate_names_keeps_identity_and_changing_workspace_clears_the_model() {
        let form = Form {
            auth: Some(fetch::AuthMode::Env),
            ..Form::default()
        };
        let mut harness = Harness::builder()
            .with_size(egui::vec2(720.0, 500.0))
            .build_ui_state(
                |ui, (browser, form): &mut (Browser, Form)| {
                    browser.show_with(ui, form, |_, kind, form| {
                        let items = match kind {
                            Kind::Workspace => vec![
                                item("Finance", "workspace-a"),
                                item("Finance", "workspace-b"),
                            ],
                            Kind::Model => {
                                assert_eq!(form.workspace, "workspace-b");
                                vec![item("Retail", "model-a")]
                            }
                        };
                        Picker {
                            kind,
                            filter: String::new(),
                            items: Items::Listed(Ok(rows(items))),
                        }
                    });
                },
                (Browser::default(), form),
            );
        assert!(
            harness
                .get_by_label("Browse models")
                .accesskit_node()
                .is_disabled()
        );
        harness.get_by_label("Browse workspaces").click();
        harness.run_ok();
        harness.get_by_label("Finance · workspace-b").click();
        harness.run_ok();
        assert_eq!(harness.state().1.workspace, "workspace-b");
        harness.get_by_label("Retail");
        harness.get_by_label("Cancel").click();
        harness.run_ok();
        assert_eq!(harness.state().1.workspace, "workspace-b");
        assert!(harness.state().1.model.is_empty());
        harness.get_by_label("Browse models").click();
        harness.run_ok();
        harness.get_by_label("Retail").click();
        harness.run_ok();
        assert_eq!(harness.state().1.model, "model-a");
        let workspace = harness.get_by_role_and_label(Role::TextInput, "Workspace");
        workspace.focus();
        workspace.type_text("2");
        harness.run_ok();
        assert!(harness.state().1.model.is_empty());
        assert_ne!(harness.state().1.workspace, "workspace-b");
        assert!(harness.state().0.picker.is_none());
    }
}
