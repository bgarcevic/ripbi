use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, Sender, TryRecvError, channel},
};

use eframe::egui;
use ripbi_app::filter_paths::{FilterGraph, FilterStep, LONG_PATH_PAGE_SIZE};
use ripbi_core::filter_paths::Endpoint;

use super::Page;

pub(super) const LABEL: &str = "Long paths (3+ hops)";

/// Pages stay in the menu until the model or the inactive setting changes.
#[derive(Default)]
pub(super) struct Menu {
    pages: Vec<Page>,
    index: usize,
    worker: Option<Worker>,
    waiting: bool,
    failed: bool,
}

struct Worker {
    request: Sender<()>,
    pages: Receiver<Page>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Worker {
    fn start(ctx: &egui::Context, graph: &Arc<FilterGraph>, include_inactive: bool) -> Self {
        let graph = Arc::clone(graph);
        let ctx = ctx.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancelled);
        let (request, next_page) = channel();
        let (send, pages) = channel();
        std::thread::spawn(move || {
            let mut search = graph.long_paths(include_inactive);
            let mut routes =
                std::iter::from_fn(|| search.next_while(|| !stop.load(Ordering::Relaxed)))
                    .peekable();
            loop {
                let paths = routes
                    .by_ref()
                    .take(LONG_PATH_PAGE_SIZE)
                    .map(|route| route.into_iter().cloned().collect())
                    .collect();
                let more = routes.peek().is_some();
                if send.send(Page { paths, more }).is_err() {
                    break;
                }
                ctx.request_repaint();
                if !more || next_page.recv().is_err() {
                    break;
                }
            }
        });
        Self {
            request,
            pages,
            cancelled,
        }
    }
}

impl Menu {
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        graph: &Arc<FilterGraph>,
        include_inactive: bool,
        focused: Option<&[FilterStep]>,
    ) -> Option<Vec<FilterStep>> {
        let button = ui.button(format!("{LABEL}  ▾"));
        let screen = ui.ctx().content_rect();
        let popup_id = egui::Popup::default_response_id(&button);
        let room = (screen.bottom() - button.rect.bottom()).max(button.rect.top() - screen.top());
        let menu = egui::Popup::menu(&button)
            .width(button.rect.width())
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                if self.pages.is_empty() && self.worker.is_none() && !self.failed {
                    self.worker = Some(Worker::start(ui.ctx(), graph, include_inactive));
                    self.waiting = true;
                }
                self.poll();
                self.page_ui(ui, focused, room)
            });
        ui.ctx().accesskit_node_builder(button.id, |node| {
            node.set_role(egui::accesskit::Role::ComboBox);
            node.set_label(LABEL);
            node.set_expanded(menu.is_some());
        });
        if menu.is_some() {
            ui.ctx().accesskit_node_builder(popup_id, |node| {
                node.set_role(egui::accesskit::Role::ListBox)
            });
        }
        menu.and_then(|menu| menu.inner)
    }

    fn poll(&mut self) {
        if let Some(worker) = &self.worker {
            match worker.pages.try_recv() {
                Ok(page) => {
                    if !page.more {
                        self.worker = None;
                    }
                    self.pages.push(page);
                    self.waiting = false;
                }
                Err(TryRecvError::Disconnected) => {
                    self.failed = true;
                    self.worker = None;
                    self.waiting = false;
                }
                Err(TryRecvError::Empty) => (),
            }
        }
    }

    fn page_ui(
        &mut self,
        ui: &mut egui::Ui,
        focused: Option<&[FilterStep]>,
        room: f32,
    ) -> Option<Vec<FilterStep>> {
        if self.failed {
            ui.label("Could not load long paths.");
            if ui.button("Retry").clicked() {
                *self = Self::default();
            }
            return None;
        }
        let current = self.pages.get(self.index);
        let next = current.is_some_and(|p| p.more);
        let pager = self.index > 0 || next;
        if pager {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(self.index > 0, egui::Button::new("Previous"))
                    .clicked()
                {
                    self.index -= 1;
                }
                ui.label(format!("Page {}", self.index + 1));
                if ui.add_enabled(next, egui::Button::new("Next")).clicked() {
                    self.index += 1;
                    if self.index == self.pages.len()
                        && !self.waiting
                        && let Some(worker) = &self.worker
                    {
                        self.waiting = worker.request.send(()).is_ok();
                    }
                }
            });
            ui.separator();
        }
        let Some(page) = self.pages.get(self.index) else {
            ui.weak("Finding long paths…");
            return None;
        };
        if page.paths.is_empty() {
            ui.weak("No paths with 3 or more hops.");
            return None;
        }
        let labels: Vec<_> = (0..page.paths.len())
            .map(|i| route_label(&page.paths, i, self.index * LONG_PATH_PAGE_SIZE))
            .collect();
        let font = egui::TextStyle::Button.resolve(ui.style());
        let width = labels
            .iter()
            .map(|label| {
                ui.painter()
                    .layout_no_wrap(label.clone(), font.clone(), ui.visuals().text_color())
                    .size()
                    .x
            })
            .fold(0.0, f32::max);
        ui.set_width(
            (width + 2.0 * ui.spacing().button_padding.x + ui.spacing().scroll.bar_width)
                .max(170.0)
                .min((ui.ctx().content_rect().width() - 20.0).max(1.0)),
        );
        // A popup can initially measure just the loading label. Give the
        // scroll area the visible page's height when its rows arrive.
        let row_height = ui.spacing().interact_size.y.max(
            ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y,
        ) + ui.spacing().item_spacing.y;
        let space = room
            - 20.0
            - if pager {
                row_height + ui.spacing().item_spacing.y * 2.0
            } else {
                0.0
            };
        let height = (page.paths.len() as f32 * row_height).min(space.max(row_height));
        egui::ScrollArea::vertical()
            .id_salt(("long-path-page", self.index))
            .max_height(height)
            .min_scrolled_height(height)
            .show(ui, |ui| {
                for (route, label) in page.paths.iter().zip(labels) {
                    let response = ui.add(
                        egui::Button::selectable(focused == Some(route.as_slice()), label)
                            .truncate(),
                    );
                    if response
                        .on_hover_ui(|ui| {
                            for step in route {
                                ui.label(step.to_string());
                            }
                        })
                        .clicked()
                    {
                        ui.close();
                        return Some(route.clone());
                    }
                }
                None
            })
            .inner
    }
}

fn route_label(paths: &[Vec<FilterStep>], index: usize, page_start: usize) -> String {
    let path = &paths[index];
    let (Some(first), Some(last)) = (path.first(), path.last()) else {
        return String::new();
    };
    let hops = path.len();
    let mut label = format!(
        "{} → {} · {hops} hops",
        first.source.table, last.target.table
    );
    let peers: Vec<_> = paths
        .iter()
        .enumerate()
        .filter(|(i, other)| {
            *i != index
                && other.len() == hops
                && other[0].source.table == first.source.table
                && other[hops - 1].target.table == last.target.table
        })
        .collect();
    if !peers.is_empty() {
        // Prefer a distinguishing join column when endpoints and length coincide.
        // Some combinations of parallel relationships need the full route tooltip.
        let differs = |a: &Endpoint, b: &Endpoint| a.table != b.table || a.column != b.column;
        let column = path.iter().enumerate().find_map(|(hop, step)| {
            if peers
                .iter()
                .all(|(_, p)| differs(&p[hop].target, &step.target))
            {
                Some(&step.target)
            } else if peers
                .iter()
                .all(|(_, p)| differs(&p[hop].source, &step.source))
            {
                Some(&step.source)
            } else {
                None
            }
        });
        label.push_str(" · ");
        if let Some(column) = column {
            label.push_str(&column.to_string());
        } else {
            label.push_str(&format!("Route {}", page_start + index + 1));
        }
    }
    if path.iter().any(|step| !step.active) {
        label.push_str(" · inactive");
    }
    label
}
