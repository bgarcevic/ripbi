//! Searchable supply-side paths. Defer the visual BFS work to a worker and
//! only start it when the reviewer opens the column browser.
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui;
use ripbi_app::deps::{ColumnLineage, Explorer};
use ripbi_core::ObjectId;

#[derive(Default)]
pub(super) struct Columns {
    task: Option<Receiver<Vec<Item>>>,
    rows: Option<Vec<Item>>,
    failed: bool,
    search: String,
    focused: bool,
    page: usize,
}

struct Item {
    row: ColumnLineage,
    heading: String,
    keywords: String,
}

impl Item {
    fn new(row: ColumnLineage) -> Self {
        let t = &row.trace;
        let origin = t
            .source
            .as_ref()
            .map(|s| s.path())
            .or_else(|| t.origin.clone())
            .unwrap_or_else(|| "Unresolved".into());
        let target = t
            .model_column
            .as_ref()
            .map_or_else(|| "Dropped".into(), ToString::to_string);
        let heading = format!(
            "{} [{}] → {} · {}",
            origin,
            t.source_column.as_deref().unwrap_or("?"),
            target,
            t.partition
        );
        let mut keys = vec![
            heading.clone(),
            t.table.clone(),
            t.stopped.clone().unwrap_or_default(),
        ];
        for hop in &t.steps {
            keys.extend([
                hop.query.clone(),
                hop.step.clone(),
                hop.operation.clone(),
                hop.input.clone().unwrap_or_default(),
                hop.output.clone().unwrap_or_default(),
            ]);
        }
        for visual in &row.visuals {
            keys.extend(visual.path.iter().cloned());
            keys.push(visual.site.clone());
            keys.extend(visual.title.iter().chain(&visual.page_name).cloned());
        }
        Self {
            row,
            heading,
            keywords: keys.join(" ").to_lowercase(),
        }
    }

    fn includes(&self, id: &ObjectId) -> bool {
        let trace = &self.row.trace;
        if let ObjectId::Table { table } = id {
            return table.as_str() == trace.table;
        }
        let name = id.to_string();
        trace.model_column.as_ref() == Some(id)
            || self.row.visuals.iter().any(|v| v.path.contains(&name))
    }

    fn show(&self, ui: &mut egui::Ui, index: usize, selected: &mut Option<String>) {
        // CollapsingHeader extends past the viewport for long source names.
        // Keep the entire route clickable, even beside the object browser.
        let id = ui.make_persistent_id(("column", index));
        let mut clicked = false;
        let mut header =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
                .show_header(ui, |ui| {
                    clicked = ui
                        .add(egui::Button::new(&self.heading).frame(false).wrap())
                        .clicked();
                });
        if clicked {
            header.toggle();
        }
        header.body(|ui| self.ui(ui, selected));
    }

    fn ui(&self, ui: &mut egui::Ui, selected: &mut Option<String>) {
        let trace = &self.row.trace;
        if let Some(reason) = &trace.stopped {
            ui.colored_label(ui.visuals().warn_fg_color, format!("Stopped at {reason}"));
        }
        for hop in &trace.steps {
            ui.label(format!(
                "{} / {} · {} · {} → {}",
                hop.query,
                hop.step,
                hop.operation,
                hop.input.as_deref().unwrap_or("?"),
                hop.output.as_deref().unwrap_or("Dropped")
            ));
        }
        if let Some(id) = &trace.model_column {
            if ui.link(format!("Show lineage for {id}")).clicked() {
                *selected = Some(id.to_string());
            }
            if self.row.visuals.is_empty() {
                ui.weak("No visual path found in the loaded reports.");
            }
        }
        for visual in &self.row.visuals {
            ui.horizontal_wrapped(|ui| {
                for name in visual.path.iter().skip(1) {
                    if ui.link(name).clicked() {
                        *selected = Some(name.clone());
                    }
                    ui.weak("→");
                }
                ui.label(visual.title.as_deref().unwrap_or(&visual.visual));
            });
            ui.add(egui::Label::new(egui::RichText::new(&visual.site).small().weak()).wrap());
        }
    }
}

impl Columns {
    pub(super) fn ui(
        &mut self,
        ui: &mut egui::Ui,
        explorer: &Arc<Explorer>,
        focus: Option<&ObjectId>,
    ) -> Option<String> {
        let mut selected = None;
        ui.collapsing("Power Query column lineage", |ui| {
            if self.rows.is_none() && self.task.is_none() && !self.failed {
                let (tx, rx) = channel();
                let explorer = Arc::clone(explorer);
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let rows = explorer
                        .column_lineage(None, None, None)
                        .into_iter()
                        .map(Item::new)
                        .collect();
                    _ = tx.send(rows);
                    ctx.request_repaint();
                });
                self.task = Some(rx);
            }
            if let Some(task) = &self.task {
                match task.try_recv() {
                    Ok(rows) => {
                        self.rows = Some(rows);
                        self.task = None;
                    }
                    Err(TryRecvError::Disconnected) => {
                        self.failed = true;
                        self.task = None;
                    }
                    Err(TryRecvError::Empty) => {
                        ui.spinner();
                        return;
                    }
                }
            }
            let Some(rows) = &self.rows else {
                ui.label("Could not load column paths.");
                return;
            };
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.search)
                            .hint_text("Source, step, field or visual")
                            .desired_width(270.0),
                    )
                    .changed()
                {
                    self.page = 0;
                }
                if ui
                    .add_enabled(
                        focus.is_some(),
                        egui::Checkbox::new(&mut self.focused, "Selected object only"),
                    )
                    .changed()
                {
                    self.page = 0;
                }
                if ui.button("Reset").clicked() {
                    self.page = 0;
                    self.search.clear();
                    self.focused = false;
                }
            });
            let term = self.search.trim().to_lowercase();
            let matches: Vec<_> = rows
                .iter()
                .enumerate()
                .filter(|(_, r)| {
                    r.keywords.contains(&term)
                        && (!self.focused || focus.is_none_or(|id| r.includes(id)))
                })
                .collect();
            ui.weak(format!(
                "{} · Preparation steps alone do not count as report usage.",
                crate::count_label(matches.len(), "path")
            ));
            let pages = matches.len().div_ceil(50);
            self.page = self.page.min(pages.saturating_sub(1));
            if pages > 1 {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(self.page > 0, egui::Button::new("Previous"))
                        .clicked()
                    {
                        self.page -= 1;
                    }
                    ui.label(format!("Page {} of {pages}", self.page + 1));
                    if ui
                        .add_enabled(self.page + 1 < pages, egui::Button::new("Next"))
                        .clicked()
                    {
                        self.page += 1;
                    }
                });
            }
            // Leave room for the graph when the reviewer follows a link.
            let fraction = if focus.is_some() { 0.4 } else { 0.85 };
            egui::ScrollArea::vertical()
                .id_salt(("m-column-paths", self.page))
                .auto_shrink([false, true])
                .max_height((ui.available_height() * fraction).clamp(84.0, 320.0))
                .show(ui, |ui| {
                    for (i, item) in matches.iter().skip(self.page * 50).take(50) {
                        item.show(ui, *i, &mut selected);
                    }
                });
        });
        selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_connects_source_column_and_visual_to_the_same_path() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../crates/ripbi-cli/tests/fixtures/mini-pbip")
            .canonicalize()
            .unwrap();
        let request =
            crate::analysis::deps_request(&root.join("Mini.SemanticModel"), &[root]).unwrap();
        let explorer = super::super::load(&request).unwrap();
        let mut rows: Vec<_> = explorer
            .column_lineage(None, None, None)
            .into_iter()
            .map(Item::new)
            .collect();
        let item = rows
            .iter_mut()
            .find(|row| row.keywords.contains("amount") && row.keywords.contains("v1"))
            .expect("visual path");
        assert!(item.keywords.contains("total"));
        assert!(item.includes(item.row.trace.model_column.as_ref().expect("target")));
        // A qualified physical source can exceed the remaining width when
        // the inventory is open. The heading and binding still need to fit.
        item.heading = format!("{} · {}", "Warehouse.".repeat(7), item.heading);
        let heading = item.heading.clone();
        let site = item.row.visuals[0].site.clone();

        use egui_kittest::{Harness, kittest::Queryable};
        let mut lineage = super::super::Lineage::new(Default::default());
        lineage.objects = explorer
            .object_ids()
            .map(|id| (id.to_string(), id.to_string().to_lowercase(), id.clone()))
            .collect();
        lineage.explorer = Some(Arc::new(explorer));
        lineage.columns.rows = Some(rows);
        lineage.columns.search = "V1".into();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(460.0, 900.0))
            .with_context_setup(|ctx| {
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ))
            })
            .build_ui_state(
                |ui, state: &mut super::super::Lineage| state.ui(ui),
                lineage,
            );
        harness.get_by_label("Power Query column lineage").click();
        harness.run_ok();
        let header = harness.get_by_label(&heading);
        assert!(header.rect().right() <= 460.0, "source heading is clipped");
        header.click();
        harness.run_ok();
        assert!(
            harness.get_by_label(&site).rect().right() <= 460.0,
            "report location is clipped"
        );
        harness.get_by_label_contains("1 path ·");
        harness
            .get_by_label("Show lineage for 'Sales'[Amount]")
            .click();
        harness.run_ok();
        assert_eq!(
            harness
                .state()
                .focus
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
            Some("'Sales'[Amount]")
        );
        harness.get_by_label("'Sales'[Total]").click();
        harness.run_ok();
        assert_eq!(
            harness
                .state()
                .focus
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
            Some("'Sales'[Total]")
        );
    }
}
