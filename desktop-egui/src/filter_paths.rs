//! Table pickers and paged results for the same query used by `ripbi filter-paths`.

mod diagram;
mod long_paths;
#[cfg(test)]
mod view_tests;

use std::sync::{
    Arc,
    mpsc::{Receiver, Sender, TryRecvError, channel},
};

use eframe::egui::{self, ComboBox, RichText, ScrollArea};
use ripbi_app::filter_paths::{FilterGraph, FilterStep};
use ripbi_core::ObjectId;
use ripbi_core::filter_paths::ActivationOwner;

const PAGE_SIZE: usize = 50;

struct Page {
    paths: Vec<Vec<FilterStep>>,
    more: bool,
}

#[derive(Default, PartialEq, Eq)]
enum Presentation {
    #[default]
    Graph,
    List,
}

struct Worker {
    request: Sender<()>,
    pages: Receiver<Result<Page, String>>,
}

/// State for one loaded model. A worker holds the lazy path iterator between
/// page requests. Changing either operand drops its channels and starts afresh.
#[derive(Default)]
pub struct View {
    source: Option<String>,
    target: Option<String>,
    include_inactive: bool,
    long_paths: long_paths::Menu,
    paths: Vec<Vec<FilterStep>>,
    presentation: Presentation,
    focused_path: Option<usize>,
    selected: Option<(usize, usize)>,
    pending_preset: bool,
    reset_scroll: bool,
    worker: Option<Worker>,
    more: bool,
    waiting: bool,
    error: Option<String>,
}

impl View {
    /// Run the launch query as soon as the scan supplies its model graph.
    pub fn set_preset(&mut self, source: String, target: String, include_inactive: bool) {
        self.source = Some(source);
        self.target = Some(target);
        if self.include_inactive != include_inactive {
            self.long_paths = long_paths::Menu::default();
        }
        self.include_inactive = include_inactive;
        self.pending_preset = true;
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, graph: &Arc<FilterGraph>) {
        if graph.tables().nth(1).is_none() {
            ui.label("The model needs at least two tables to trace a filter path.");
            return;
        }
        let mut changed = std::mem::take(&mut self.pending_preset);
        let mut picked_route = None;
        let previous_inactive = self.include_inactive;
        if changed
            && let (Some(source), Some(target)) = (&self.source, &self.target)
            && let Ok(query) = graph.query(source, target, self.include_inactive)
        {
            self.source = Some(query.source.to_owned());
            self.target = Some(query.target.to_owned());
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 28.0;
            changed |= picker(ui, "From", &mut self.source, graph);
            changed |= picker(ui, "To", &mut self.target, graph);
            if ui
                .add_enabled(
                    self.source.is_some() && self.target.is_some(),
                    egui::Button::new("Swap"),
                )
                .clicked()
            {
                std::mem::swap(&mut self.source, &mut self.target);
                changed = true;
            }
            picked_route = self.long_paths.show(
                ui,
                graph,
                self.include_inactive,
                self.focused_path.map(|i| self.paths[i].as_slice()),
            );
            egui::Frame::group(ui.style())
                .inner_margin(2)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.selectable_value(&mut self.presentation, Presentation::Graph, "Graph");
                        ui.selectable_value(&mut self.presentation, Presentation::List, "List");
                    });
                });
            ui.checkbox(&mut self.include_inactive, "Include inactive relationships");
        });
        if self.include_inactive != previous_inactive {
            self.long_paths = long_paths::Menu::default();
        }
        if let Some(path) =
            picked_route.filter(|path| self.include_inactive || path.iter().all(|step| step.active))
        {
            if !changed
                && previous_inactive == self.include_inactive
                && let Some(index) = self.paths.iter().position(|loaded| *loaded == path)
            {
                self.focused_path = Some(index);
                self.selected = None;
                self.reset_scroll = true;
            } else {
                self.source = path.first().map(|step| step.source.table.clone());
                self.target = path.last().map(|step| step.target.table.clone());
                self.start(ui.ctx(), graph, Some(path));
            }
        } else if changed || previous_inactive != self.include_inactive {
            let keep = self
                .focused_path
                .filter(|_| !changed)
                .map(|i| &self.paths[i])
                .filter(|path| self.include_inactive || path.iter().all(|step| step.active))
                .cloned();
            self.start(ui.ctx(), graph, keep);
        }
        self.poll();
        if let Some(error) = &self.error {
            ui.label(error);
            return;
        }
        if self.source.is_none() || self.target.is_none() {
            return;
        }
        if self.paths.is_empty() {
            if self.waiting {
                ui.spinner();
            } else {
                ui.label("No filter path in this direction.");
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let count = self.paths.len();
            let noun = if count == 1 { "path" } else { "paths" };
            ui.weak(if self.more || self.waiting {
                format!("{count} {noun} loaded")
            } else if let [path] = self.paths.as_slice() {
                let hops = path.len();
                let unit = if hops == 1 {
                    "relationship"
                } else {
                    "relationships"
                };
                format!("1 path · {hops} {unit}")
            } else {
                format!("{count} {noun}")
            });
            if count > 1 {
                self.path_picker(ui);
            }
            if self.more
                && ui
                    .add_enabled(
                        !self.waiting,
                        egui::Button::new(if self.waiting {
                            "Loading paths…"
                        } else {
                            "Show more paths"
                        }),
                    )
                    .clicked()
                && let Some(worker) = &self.worker
            {
                self.waiting = worker.request.send(()).is_ok();
            }
        });
        ui.add_space(4.0);
        self.show_results(ui, graph);
    }

    fn show_results(&mut self, ui: &mut egui::Ui, graph: &FilterGraph) {
        let height = ui.available_height();
        let body_height = (height * 0.4).clamp(48.0, 180.0);
        let details_id = ui.make_persistent_id("filter-relationship-details");
        // Reserve only the inspector's measured height. A short graph shrinks
        // to its content; a tall one scrolls above the inspector.
        let inspector_height = ui
            .ctx()
            .read_response(details_id)
            .map_or(body_height + 40.0, |details| details.rect.height());
        let gap = 6.0;
        let graph_height = if self.selected.is_some() {
            height - inspector_height - gap - ui.spacing().item_spacing.y
        } else {
            height
        };
        let mut selected_anchor = None;
        let mut results = ScrollArea::vertical()
            .max_height(graph_height.max(0.0))
            .min_scrolled_height(0.0)
            .auto_shrink([false, true])
            .id_salt((
                "filter-results",
                self.presentation == Presentation::Graph,
                &self.source,
                &self.target,
                self.include_inactive,
            ));
        if std::mem::take(&mut self.reset_scroll) {
            results = results.vertical_scroll_offset(0.0);
        }
        let picked = results
            .show(ui, |ui| match self.presentation {
                Presentation::Graph => diagram::show(
                    ui,
                    &self.paths,
                    self.focused_path,
                    self.selected,
                    &mut selected_anchor,
                ),
                Presentation::List => self.list(ui),
            })
            .inner;
        if let Some((path, hop)) = self.selected {
            let step = &self.paths[path][hop];
            ui.add_space(gap);
            let owners = graph.activation_owners(step);
            let mut bounds = ui.available_rect_before_wrap();
            let preferred_width = if step.active && owners.is_empty() {
                560.0
            } else {
                780.0
            };
            let width = bounds.width().min(preferred_width);
            if let Some(anchor) = selected_anchor {
                bounds.min.x = (anchor.center().x - width / 2.0)
                    .clamp(bounds.left(), (bounds.right() - width).max(bounds.left()));
            }
            bounds.set_width(width);
            let details = ui.scope_builder(
                egui::UiBuilder::new().scope_id(details_id).max_rect(bounds),
                |ui| relationship_details(ui, step, owners, body_height),
            );
            if details.inner {
                self.selected = None;
            } else if (details.response.rect.height() - inspector_height).abs() > 1.0 {
                ui.ctx()
                    .request_discard("Reserve space for the relationship inspector");
            }
        }
        if let Some((path, hop)) = picked {
            self.selected = Some((path, hop));
            if self.focused_path.is_some() {
                self.focused_path = Some(path);
            }
        }
    }

    fn path_picker(&mut self, ui: &mut egui::Ui) {
        let selector = ComboBox::from_id_salt("filter-path-focus")
            .selected_text(
                self.focused_path
                    .map_or_else(|| "All paths".to_owned(), |i| format!("Path {}", i + 1)),
            )
            .show_ui(ui, |ui| {
                let before = self.focused_path;
                ui.selectable_value(&mut self.focused_path, None, "All paths");
                for (i, path) in self.paths.iter().enumerate() {
                    let route = if let [step] = path.as_slice() {
                        format!("{} → {}", step.source.column, step.target.column)
                    } else {
                        std::iter::once(path[0].source.table.as_str())
                            .chain(path.iter().map(|step| step.target.table.as_str()))
                            .collect::<Vec<_>>()
                            .join(" → ")
                    };
                    ui.selectable_value(
                        &mut self.focused_path,
                        Some(i),
                        format!("Path {} · {route}", i + 1),
                    );
                }
                if before != self.focused_path {
                    self.reset_scroll = true;
                    if let Some(focus) = self.focused_path
                        && self.selected.is_some_and(|(path, _)| path != focus)
                    {
                        self.selected = None;
                    }
                }
            })
            .response;
        ui.ctx()
            .accesskit_node_builder(selector.id, |node| node.set_label("Focus path"));
    }

    fn list(&self, ui: &mut egui::Ui) -> Option<(usize, usize)> {
        let mut picked = None;
        for (i, path) in self.paths.iter().enumerate() {
            if self.focused_path.is_some_and(|focus| focus != i) {
                continue;
            }
            let mut heading = RichText::new(format!("Path {}", i + 1)).strong();
            if self.focused_path == Some(i) {
                heading = heading.color(ui.visuals().selection.stroke.color);
            }
            ui.label(heading);
            for (hop, step) in path.iter().enumerate() {
                let position = (i, hop);
                if ui
                    .add(
                        egui::Button::selectable(self.selected == Some(position), step.to_string())
                            .wrap(),
                    )
                    .clicked()
                {
                    picked = Some(position);
                }
            }
            ui.add_space(6.0);
        }
        picked
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        graph: &Arc<FilterGraph>,
        route_to_pin: Option<Vec<FilterStep>>,
    ) {
        self.focused_path = route_to_pin.as_ref().map(|_| 0);
        self.paths = route_to_pin.iter().cloned().collect();
        self.selected = None;
        self.reset_scroll = true;
        self.worker = None;
        self.error = None;
        self.more = false;
        self.waiting = false;
        let (Some(source), Some(target)) = (self.source.clone(), self.target.clone()) else {
            return;
        };
        let graph = Arc::clone(graph);
        let include_inactive = self.include_inactive;
        let (request, next) = channel();
        let (send, receive) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let query = match graph.query(&source, &target, include_inactive) {
                Ok(query) => query,
                Err(error) => {
                    let _ = send.send(Err(error.to_string()));
                    ctx.request_repaint();
                    return;
                }
            };
            // The chosen route is already on screen even when its natural query
            // position is pages away. Skip its first occurrence as pages arrive.
            let mut page_size = PAGE_SIZE - usize::from(route_to_pin.is_some());
            let mut pinned = route_to_pin;
            let mut paths = query
                .paths()
                .filter(|route| {
                    if pinned.as_ref().is_some_and(|p| route.iter().copied().eq(p)) {
                        pinned = None;
                        false
                    } else {
                        true
                    }
                })
                .peekable();
            loop {
                let batch = paths
                    .by_ref()
                    .take(page_size)
                    .map(|path| path.into_iter().cloned().collect())
                    .collect();
                let more = paths.peek().is_some();
                if send.send(Ok(Page { paths: batch, more })).is_err() {
                    break;
                }
                ctx.request_repaint();
                if !more || next.recv().is_err() {
                    break;
                }
                page_size = PAGE_SIZE;
            }
        });
        self.worker = Some(Worker {
            request,
            pages: receive,
        });
        self.waiting = true;
    }

    fn poll(&mut self) {
        let Some(worker) = &self.worker else {
            return;
        };
        match worker.pages.try_recv() {
            Ok(Ok(Page { paths, more })) => {
                self.paths.extend(paths);
                self.more = more;
                self.waiting = false;
                if !more {
                    self.worker = None;
                }
            }
            Err(TryRecvError::Empty) => (),
            Ok(Err(message)) => self.failed(message),
            Err(TryRecvError::Disconnected) => {
                self.failed("Filter-path worker stopped unexpectedly.".to_owned())
            }
        }
    }
    fn failed(&mut self, message: String) {
        self.error = Some(message);
        self.worker = None;
        self.waiting = false;
    }
}

/// The same inspection surface follows the selection in either presentation.
fn relationship_details(
    ui: &mut egui::Ui,
    step: &FilterStep,
    owners: &[ActivationOwner],
    body_height: f32,
) -> bool {
    let mut close = false;
    egui::Frame::group(ui.style())
        .inner_margin(8)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong("Relationship details");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.button("Close details").clicked();
                });
            });
            ScrollArea::vertical()
                .id_salt((
                    "activation-details",
                    &step.source.table,
                    &step.source.column,
                    &step.target.table,
                    &step.target.column,
                ))
                .max_height(body_height)
                .min_scrolled_height(body_height)
                .show(ui, |ui| {
                    if step.active && owners.is_empty() {
                        relationship_metadata(ui, step);
                    } else if ui.available_width() >= 600.0 {
                        ui.columns_const(|[metadata, usage]| {
                            relationship_metadata(metadata, step);
                            activation_usage(usage, owners);
                        });
                    } else {
                        activation_usage(ui, owners);
                        ui.separator();
                        relationship_metadata(ui, step);
                    }
                });
        });
    close
}

fn relationship_metadata(ui: &mut egui::Ui, step: &FilterStep) {
    ui.horizontal_wrapped(|ui| {
        ui.weak("Columns");
        ui.label(format!("{} → {}", step.source, step.target));
    });
    ui.horizontal_wrapped(|ui| {
        ui.horizontal(|ui| {
            ui.weak("Cardinality");
            ui.label(format!(
                "{} → {}",
                step.source.cardinality.symbol(),
                step.target.cardinality.symbol()
            ));
        });
        ui.horizontal(|ui| {
            ui.weak("Cross-filter");
            ui.label(step.cross_filter.label());
        });
        ui.horizontal(|ui| {
            ui.weak("Status");
            ui.label(if step.active { "Active" } else { "Inactive" });
        });
    });
    if let Some(name) = &step.relationship {
        ui.horizontal(|ui| {
            ui.weak("Relationship");
            ui.add(egui::Label::new(RichText::new(name).small()).truncate())
                .on_hover_text(name);
        });
    }
}

fn activation_usage(ui: &mut egui::Ui, owners: &[ActivationOwner]) {
    let measures = owners.iter().filter(|owner| {
        matches!(
            owner.object,
            ObjectId::Measure { .. } | ObjectId::ReportMeasure { .. }
        )
    });
    let count = measures.clone().count();
    if count == 0 {
        ui.label("No measure calls USERELATIONSHIP on these columns.");
    } else {
        ui.strong(format!("Measures using USERELATIONSHIP ({count})"));
        for owner in measures {
            if let (ObjectId::ReportMeasure { measure }, Some(path)) =
                (&owner.object, owner.report.as_deref())
            {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("[{}]", measure.as_str()));
                    ui.weak(crate::file_name(std::path::Path::new(path)))
                        .on_hover_text(path);
                });
            } else {
                ui.label(owner.object.to_string());
            }
        }
    }
    let mut items = owners
        .iter()
        .filter_map(|owner| match &owner.object {
            ObjectId::CalculationItem { table, item } => Some((table, item)),
            _ => None,
        })
        .peekable();
    if items.peek().is_some() {
        ui.strong("Calculation items using USERELATIONSHIP");
        for (table, item) in items {
            ui.label(format!("{}[{}]", table.quoted(), item.as_str()));
        }
    }
}

fn picker(
    ui: &mut egui::Ui,
    label: &str,
    selected: &mut Option<String>,
    graph: &FilterGraph,
) -> bool {
    let caption = ui.label(label);
    let picker = ComboBox::from_id_salt(("filter-table", label))
        .selected_text(selected.as_deref().unwrap_or("Choose table"))
        .show_ui(ui, |ui| {
            let mut changed = false;
            for table in graph.tables() {
                if ui
                    .selectable_label(selected.as_deref() == Some(table), table)
                    .clicked()
                {
                    *selected = Some(table.to_owned());
                    changed = true;
                }
            }
            changed
        });
    picker.response.labelled_by(caption.id);
    picker.inner.unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::accesskit::Role;
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use std::{
        path::Path,
        time::{Duration, Instant},
    };

    #[test]
    fn pick_tables_toggle_inactive_and_swap_in_the_view() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples");
        let size = egui::vec2(900.0, 560.0);
        let mut harness = Harness::builder()
            .with_size(size)
            .with_context_setup(|ctx| {
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
                crate::styled(ctx);
            })
            .build_eframe(|_| crate::App::default());
        assert!(
            harness
                .query_all_by_label("Explore filter paths")
                .next()
                .is_none()
        );
        harness
            .state_mut()
            .set_model(root.join("AdventureWorks Sales.SemanticModel"));
        harness.step();
        harness.get_by_label("Tenant").click();
        harness.run_ok();
        assert!(
            harness
                .query_all_by_label("Explore filter paths")
                .next()
                .is_none()
        );
        harness.get_by_label_contains("Local files").click();
        harness.run_ok();
        let reports = harness.get_by_label("Reports to check").rect();
        let analyze = harness.get_by_label("Analyze model").rect();
        let lint = harness.get_by_label("Lint project").rect();
        let explore = harness.get_by_label("Explore filter paths");
        assert!(reports.bottom() < analyze.top());
        assert!(analyze.right() <= lint.left() && lint.right() <= explore.rect().left());
        assert_eq!(analyze.y_range(), lint.y_range());
        assert_eq!(lint.y_range(), explore.rect().y_range());
        assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(explore.rect()));
        explore.click();
        harness.run_ok();
        let wait_for = |harness: &mut Harness<'_, crate::App>, text: &str| {
            let start = Instant::now();
            while harness.query_all_by_label_contains(text).next().is_none() {
                assert!(
                    start.elapsed() < Duration::from_secs(15),
                    "missing {text:?}"
                );
                std::thread::sleep(Duration::from_millis(5));
                harness.step();
            }
        };
        wait_for(&mut harness, "Include inactive relationships");
        for (index, table) in [(0, "Date"), (1, "Sales")] {
            harness
                .query_all_by_role(Role::ComboBox)
                .nth(index)
                .unwrap()
                .click();
            harness.run();
            harness
                .get_by_role(Role::ListBox)
                .get_by_label(table)
                .click();
            harness.run_ok();
        }
        wait_for(&mut harness, "OrderDateKey");
        assert!(
            harness
                .query_all_by_label_contains("ShipDateKey")
                .next()
                .is_none()
        );
        harness
            .get_by_label("Include inactive relationships")
            .click();
        harness.run_ok();
        wait_for(&mut harness, "ShipDateKey");
        harness.get_by_label("Swap").click();
        harness.run_ok();
        wait_for(&mut harness, "No filter path in this direction.");
        assert!(
            harness
                .query_all_by_label_contains("OrderDateKey")
                .next()
                .is_none()
        );

        // Filter paths can finish loading before report discovery does.
        let deadline = Instant::now() + Duration::from_secs(15);
        while harness
            .get_by_label("Analyze model")
            .accesskit_node()
            .is_disabled()
        {
            assert!(Instant::now() < deadline, "report discovery timed out");
            std::thread::sleep(Duration::from_millis(5));
            harness.step();
        }
        harness.get_by_label("Analyze model").click();
        harness.run_ok();
        wait_for(&mut harness, "Last scan checked 1 report");
        harness.get_by_label("Filter paths").click();
        harness.run_ok();
        harness.get_by_label("Include inactive relationships");
        harness.get_by_label("Analyze again");
    }
}
