#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analysis;
mod brand;
mod broken;
mod cleanup;
mod comparison;
#[cfg(test)]
mod demo;
mod fetching;
mod filter_paths;
mod inventory;
mod type_icon;
#[cfg(test)]
#[path = "../../crates/ripbi-core/tests/support/where_used.rs"]
mod where_used;

mod lineage;
mod lint;
mod navigation;
#[cfg(test)]
mod results_tests;
mod search;
mod session;
mod setup;
mod startup;
mod tenant;
mod tenant_browser;
mod theme;
mod update;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use analysis::Analysis;
use eframe::egui::{
    self, Align, Color32, ComboBox, Layout, ProgressBar, RichText, ScrollArea, Sense, TextEdit,
};
use egui_extras::{Column, TableBuilder};
use fetching::{Answer, Event, Tone};
use ripbi_app::fetch::AuthMode;
use ripbi_app::output::{Finding, format_bytes};
use ripbi_core::{NameKey, SizeBasis, ingest};
use theme::styled;

const SETUP_ACTION_SIZE: egui::Vec2 = egui::vec2(128.0, 34.0);

/// A tone's colour in the current theme: darker on a light background so
/// coloured text stays legible.
fn hue(ui: &egui::Ui, tone: Tone) -> Color32 {
    let dark = ui.visuals().dark_mode;
    match tone {
        Tone::Plain => ui.visuals().text_color(),
        Tone::Good if dark => Color32::from_rgb(0x3f, 0xb9, 0x50),
        Tone::Good => Color32::from_rgb(0x1a, 0x7f, 0x37),
        Tone::Warn if dark => Color32::from_rgb(0xd2, 0x99, 0x22),
        Tone::Warn => Color32::from_rgb(0x9a, 0x67, 0x00),
        Tone::Bad if dark => Color32::from_rgb(0xe5, 0x53, 0x4b),
        Tone::Bad => Color32::from_rgb(0xcf, 0x22, 0x2e),
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ripbi")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([900.0, 560.0])
            .with_icon(brand::window_icon())
            // Matches StartupWMClass in assets/ripbi.desktop on Linux.
            .with_app_id("ripbi"),
        ..Default::default()
    };
    eframe::run_native(
        "ripbi",
        options,
        Box::new(|cc| {
            // Earlier builds saved egui's memory, which eframe still loads:
            // drop its widget state so panels open at their default sizes.
            cc.egui_ctx.data_mut(|data| data.clear());
            styled(&cc.egui_ctx);
            if let Some(theme) = cc
                .storage
                .and_then(|storage| eframe::get_value::<egui::ThemePreference>(storage, THEME))
            {
                cc.egui_ctx.set_theme(theme);
            }
            let mut app = App::default();
            startup::open_model(&mut app, &cc.egui_ctx, std::env::args_os().skip(1));
            if app.saved.is_none() && app.error.is_none() {
                app.updates = update::spawn(cc.egui_ctx.clone());
            }
            Ok(Box::new(app))
        }),
    )
}

/// One quiet icon that cycles system → light → dark: a half-filled circle, a
/// sun, a crescent. Painted rather than taken from a font, so it is the same
/// thin line weight as the text around it.
fn theme_toggle(ui: &mut egui::Ui) {
    use egui::ThemePreference::{Dark, Light, System};
    use egui::{Shape, Stroke, Vec2, vec2};
    use std::f32::consts::{PI, TAU};

    let preference = ui.options(|options| options.theme_preference);
    let (next, tip) = match preference {
        System => (Light, "Theme follows the system. Click for light."),
        Light => (Dark, "Light theme. Click for dark."),
        Dark => (System, "Dark theme. Click to follow the system."),
    };
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Change theme"));
    let color = if response.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let painter = ui.painter();
    let center = rect.center();
    let stroke = Stroke::new(1.2, color);
    match preference {
        System => {
            let radius = 5.5;
            painter.circle_stroke(center, radius, stroke);
            let half = (0..=16)
                .map(|i| center + Vec2::angled(-PI / 2.0 + PI * i as f32 / 16.0) * radius)
                .collect();
            painter.add(Shape::convex_polygon(half, color, Stroke::NONE));
        }
        Light => {
            painter.circle_stroke(center, 3.2, stroke);
            for i in 0..8 {
                let direction = Vec2::angled(TAU * i as f32 / 8.0);
                painter.line_segment([center + direction * 5.3, center + direction * 7.3], stroke);
            }
        }
        Dark => {
            painter.circle_filled(center, 6.0, color);
            painter.circle_filled(center + vec2(2.6, -2.2), 5.0, ui.visuals().panel_fill);
        }
    }
    if response.on_hover_text(tip).clicked() {
        ui.ctx().set_theme(next);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Unused,
    Cleanup,
    Broken,
    Lint,
    Dates,
    Coverage,
    Inventory,
    Search,
    Lineage,
    FilterPaths,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Source {
    #[default]
    Local,
    Tenant,
}

#[derive(Default)]
struct UnusedView {
    query: String,
    kind: Option<String>,
    largest_first: bool,
    collapsed: HashSet<NameKey>,
    /// Index into `analysis.output.findings`, independent of the display order.
    selected: Option<usize>,
}

/// A fetch in flight, and the question it is waiting on.
struct FetchJob {
    cancelled: Arc<AtomicBool>,
    preview_only: bool,
    events: Receiver<Event>,
    answers: Sender<Answer>,
    status: String,
    prompt: Option<Prompt>,
}

impl FetchJob {
    fn progress(&mut self, ui: &mut egui::Ui) {
        ui.spinner();
        if self.cancelled.load(Ordering::Acquire) {
            ui.label("Cancelling…");
        } else {
            ui.label(&self.status);
            if ui.button("Cancel").clicked() {
                self.cancel();
            }
        }
    }

    fn cancel(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        self.prompt = None;
        // Wake a worker waiting for either kind of prompt, including one still queued.
        let _ = self.answers.send(Answer::Cancel);
    }
}

enum Prompt {
    Pick {
        title: String,
        prompt: String,
        labels: Vec<String>,
        filter: String,
    },
    Confirm {
        unreadable: usize,
        total: usize,
    },
}

#[derive(Default)]
struct App {
    /// Mirrors egui's preference so `save` can store it.
    theme: egui::ThemePreference,
    source: Source,
    form: fetching::Form,
    tenant: tenant::Tenant,
    fetch: Option<FetchJob>,
    /// The last forecast, then the fetch's closing notes.
    fetch_log: Vec<(Tone, String)>,
    /// Local scan target, either a model/project or a standalone RDL.
    model: Option<PathBuf>,
    reports: Vec<PathBuf>,
    scan_options: analysis::ScanOptions,
    setup_preview: Option<setup::Preview>,
    editing_inputs: bool,
    lint: lint::View,
    job: Option<Receiver<Result<Analysis, String>>>,
    analysis: Option<Analysis>,
    paths: filter_paths::View,
    // Applied once, when the launch scan completes.
    pending_scan_destination: Option<startup::ScanDestination>,
    // Local models can be explored before a report-backed scan.
    model_paths: Option<ripbi_app::filter_paths::LoadedGraph>,
    path_job: Option<Receiver<Result<ripbi_app::filter_paths::LoadedGraph, String>>>,
    error: Option<String>,
    notice: Option<String>,
    tab: Tab,
    unused: UnusedView,
    cleanup: cleanup::View,
    saved: Option<session::Opened>,
    /// The Lineage tab for the current analysis.
    lineage: Option<lineage::Lineage>,
    /// The Search tab for the current analysis.
    search: Option<search::Search>,
    /// The background update check, until it stages an update.
    updates: Option<Receiver<update::Staged>>,
    /// A verified update waiting for "Restart to update".
    staged: Option<update::Staged>,
}

const THEME: &str = "theme";

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, THEME, &self.theme);
    }

    /// egui's memory would also keep panel widths, so a panel that once grew
    /// to fit wide content would open that wide every time after.
    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.saved.is_some() && self.job.is_none() {
            return;
        }
        self.poll_sign_in(ctx);
        self.poll_fetch();
        self.sync_lint_inputs();
        self.lint.poll();
        if let Some(lineage) = &mut self.lineage {
            lineage.poll();
        }
        if let Some(search) = &mut self.search {
            search.poll();
        }
        if let Some(staged) = self
            .updates
            .as_ref()
            .and_then(|updates| updates.try_recv().ok())
        {
            self.staged = Some(staged);
            self.updates = None;
        }
        if let Some(job) = &self.path_job {
            match job.try_recv() {
                Ok(Ok(loaded)) => {
                    self.model_paths = Some(loaded);
                    self.paths = filter_paths::View::default();
                    self.path_job = None;
                }
                Ok(Err(error)) => {
                    self.error = Some(error);
                    self.path_job = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.error = Some("Model loader stopped unexpectedly.".into());
                    self.path_job = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let Some(job) = &self.job else { return };
        match job.try_recv() {
            Ok(Ok(analysis)) => {
                self.show(analysis);
                self.job = None;
            }
            Ok(Err(error)) => {
                self.error = Some(error);
                self.job = None;
                self.pending_scan_destination = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.error = Some("Analysis worker stopped unexpectedly.".into());
                self.job = None;
                self.pending_scan_destination = None;
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.theme = ui.options(|options| options.theme_preference);
        self.accept_dropped_files(ui.ctx());

        egui::Panel::top("header")
            .frame(
                egui::Frame::side_top_panel(ui.style())
                    .inner_margin(egui::Margin::symmetric(12, 6)),
            )
            .show(ui, |ui| self.header(ui));

        if !self.editing_inputs
            && (self.analysis.is_some() || matches!(self.tab, Tab::Lint | Tab::FilterPaths))
        {
            egui::Panel::left("workspace-navigation")
                .resizable(false)
                .exact_size(176.0)
                .frame(
                    egui::Frame::side_top_panel(ui.style())
                        .inner_margin(egui::Margin::symmetric(8, 12)),
                )
                .show(ui, |ui| navigation::show(ui, self));
        }

        let frame = egui::Frame::central_panel(ui.style())
            .inner_margin(egui::Margin::symmetric(18, 14))
            .fill(ui.visuals().window_fill);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            if let Some(error) = &self.error
                && banner(ui, Tone::Bad, error)
            {
                self.error = None;
            }
            if let Some(notice) = &self.notice
                && banner(ui, Tone::Good, notice)
            {
                self.notice = None;
            }
            if self.saved.is_some() {
                self.saved_review(ui);
            } else if self.job.is_some() && (self.analysis.is_none() || self.editing_inputs) {
                waiting(
                    ui,
                    "Discovering connected reports and tracing dependencies…",
                );
            } else if self.tab == Tab::Lint && !self.editing_inputs {
                self.lint_workspace(ui);
            } else if self.analysis.is_some() && !self.editing_inputs {
                self.results(ui);
            } else if let Some(fetch) = &mut self.fetch {
                if fetch.preview_only {
                    self.landing(ui);
                } else {
                    ui.vertical_centered(|ui| {
                        ui.add_space(ui.available_height() * 0.25);
                        fetch.progress(ui);
                    });
                }
            } else if self.tab == Tab::FilterPaths && !self.editing_inputs {
                self.model_workspace(ui);
            } else {
                self.landing(ui);
            }
        });

        self.prompt(ui.ctx());
        self.update_ready(ui.ctx());
    }
}

impl App {
    fn header(&mut self, ui: &mut egui::Ui) {
        let changed = self.pending_input_change().is_some();
        let running = self.job.is_some();
        let mut rerun = false;
        let mut export = false;
        ui.horizontal(|ui| {
            let (logo, response) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), Sense::hover());
            brand::paint(ui.painter(), logo);
            response.on_hover_text("Read-only model analysis");
            ui.label(theme::emphasis("ripbi").size(18.0));
            self.session_menu(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                theme_toggle(ui);
                if self.tab == Tab::Lint && !self.editing_inputs {
                    if ui
                        .add_enabled(!self.busy(), egui::Button::new("Edit inputs"))
                        .clicked()
                    {
                        self.editing_inputs = true;
                        self.setup_preview = None;
                        self.source = Source::Local;
                    }
                    return;
                }
                let Some(analysis) = &self.analysis else {
                    if self.tab == Tab::Lint
                        && self.editing_inputs
                        && ui.button("Back to lint").clicked()
                    {
                        self.editing_inputs = false;
                    }
                    return;
                };
                ui.separator();
                export = ui
                    .button(if changed || running {
                        "Export last scan"
                    } else {
                        "Export JSON ↓"
                    })
                    .on_hover_text("Save the displayed scan results as JSON")
                    .clicked();
                let edit = if self.editing_inputs {
                    "Back to results"
                } else {
                    "Edit inputs"
                };
                if ui
                    .add_enabled(!self.busy(), egui::Button::new(edit))
                    .clicked()
                {
                    self.editing_inputs = !self.editing_inputs;
                    if self.editing_inputs {
                        self.setup_preview = None;
                    }
                    if self.model.is_some() {
                        self.source = Source::Local;
                    }
                }
                if self.source == Source::Local && !self.editing_inputs && !changed && !running {
                    rerun = ui.button("Analyze again").clicked();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.separator();
                    let model = Path::new(&analysis.output.target);
                    let name = model_display_name(model);
                    let reserve = 78.0; // Chevron and the section name.
                    ui.scope(|ui| {
                        ui.set_max_width((ui.available_width() - reserve).max(0.0));
                        ui.add(egui::Label::new(RichText::new(name).weak()).truncate())
                            .on_hover_text(&analysis.output.target);
                    });
                    ui.weak("›");
                    ui.strong(if self.editing_inputs {
                        "Setup"
                    } else {
                        self.tab.section()
                    });
                });
            });
        });
        if export {
            self.export();
        }
        if rerun {
            self.start(ui.ctx());
        }
    }

    fn busy(&self) -> bool {
        self.job.is_some()
            || self.fetch.is_some()
            || self.path_job.is_some()
            || self.tenant.signing_in()
    }

    /// A small card in the bottom-left corner once an update is downloaded
    /// and verified: "Restart to update" installs it and reopens ripbi.
    fn update_ready(&mut self, ctx: &egui::Context) {
        let Some(staged) = &self.staged else { return };
        let busy = self.busy();
        let mut restart = false;
        let mut later = false;
        egui::Area::new(egui::Id::unique("update-ready"))
            .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(12.0, -12.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), Sense::hover());
                        ui.painter()
                            .circle_filled(dot.center(), 4.0, hue(ui, Tone::Good));
                        ui.label(format!("ripbi {} is ready", staged.version));
                        restart = ui
                            .add_enabled(!busy, egui::Button::new("Restart to update"))
                            .on_disabled_hover_text("Available when the current job finishes")
                            .clicked();
                        later = ui
                            .add(egui::Button::new(RichText::new("×").weak()).frame(false))
                            .on_hover_text("Later: ripbi asks again next time it starts")
                            .clicked();
                    });
                });
            });
        if restart && let Some(staged) = self.staged.take() {
            match staged.apply() {
                Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(error) => self.error = Some(error),
            }
        } else if later {
            self.staged = None;
        }
    }

    fn source_picker(&mut self, ui: &mut egui::Ui) {
        ui.add_enabled_ui(self.fetch.is_none() && !self.tenant.signing_in(), |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.source, Source::Local, "Local files");
                ui.selectable_value(&mut self.source, Source::Tenant, "Tenant");
            });
        });
    }

    fn landing(&mut self, ui: &mut egui::Ui) {
        let top = ((ui.available_height() - 500.0) * 0.22).clamp(0.0, 40.0);
        ui.add_space(top);
        ui.vertical_centered(|ui| {
            let size = egui::vec2(ui.available_width().min(620.0), ui.available_height());
            ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                self.source_picker(ui);
                ui.add_space(12.0);
                ScrollArea::vertical()
                    .id_salt((
                        "source-form",
                        self.source == Source::Local,
                        self.model.is_some(),
                    ))
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.source {
                        Source::Tenant => self.tenant_inputs(ui),
                        Source::Local if self.model.is_some() => self.setup_form(ui),
                        Source::Local => self.local_landing(ui),
                    });
            });
        });
    }

    fn local_landing(&mut self, ui: &mut egui::Ui) {
        ui.heading(RichText::new("Open a Power BI project").size(26.0).strong());
        ui.weak("Scan a model or paginated report, or lint a Power BI project.");
        ui.add_space(16.0);
        let hovered = ui.input(|input| !input.raw.hovered_files.is_empty());
        let border = if hovered {
            egui::Stroke::new(2.0, hue(ui, Tone::Good))
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke
        };
        egui::Frame::group(ui.style())
            .fill(if hovered {
                ui.visuals().selection.bg_fill
            } else {
                ui.visuals().panel_fill
            })
            .stroke(border)
            .corner_radius(crate::theme::RADIUS)
            .inner_margin(22)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.open_local_model(ui, hovered);
            });
    }

    fn open_local_model(&mut self, ui: &mut egui::Ui, hovered: bool) {
        ui.heading(if hovered {
            "Release to open the project"
        } else {
            "Drop a project, model or report here"
        });
        ui.add_space(4.0);
        ui.weak("PBIP, PBIX, PBIT, BIM, ABF, RDL, or a model or report folder");
        ui.add_space(16.0);
        ui.horizontal_wrapped(|ui| self.model_picker(ui, false));
    }

    fn model_picker(&mut self, ui: &mut egui::Ui, changing: bool) {
        ui.spacing_mut().interact_size.y = if changing { 22.0 } else { 34.0 };
        let open = |label| {
            if changing {
                egui::Button::new(label)
            } else {
                theme::primary(label)
            }
        };
        let dialog = || {
            rfd::FileDialog::new()
                .set_title("Select a project, model or report")
                .add_filter(
                    "Power BI projects, models and reports",
                    &["pbip", "pbix", "pbit", "bim", "abf"],
                )
                .add_filter("Power BI projects", &["pbip"])
                .add_filter("Power BI Desktop files", &["pbix"])
                .add_filter("Power BI templates", &["pbit"])
                .add_filter("Tabular model definitions", &["bim"])
                .add_filter("Analysis Services backups", &["abf"])
        };
        #[cfg(target_os = "macos")]
        let chosen = {
            let label = if changing {
                "Change input…"
            } else {
                "Open file or folder…"
            };
            ui.add(open(label))
                .clicked()
                .then(|| dialog().pick_file_or_folder())
                .flatten()
        };
        #[cfg(not(target_os = "macos"))]
        let chosen = {
            let (file, folder) = if changing {
                ("Change file…", "Change folder…")
            } else {
                ("Open file…", "Open folder…")
            };
            if ui.add(open(file)).clicked() {
                dialog().pick_file()
            } else if ui.button(folder).clicked() {
                rfd::FileDialog::new()
                    .set_title("Select a project, model or report folder")
                    .pick_folder()
            } else {
                None
            }
        };
        if let Some(path) = chosen
            && self.model.as_ref() != Some(&path)
        {
            self.set_model(path);
        }
        if ui
            .button("Open paginated report…")
            .on_hover_text("Scan an RDL on its own for unused declarations and broken references")
            .clicked()
            && let Some(path) = rdl_dialog().pick_file()
            && self.model.as_ref() != Some(&path)
        {
            self.set_model(path);
        }
    }

    fn report_controls(&mut self, ui: &mut egui::Ui) {
        ui.add_enabled_ui(!self.busy() && self.model.is_some(), |ui| {
            if self.model.as_deref().is_some_and(ingest::is_rdl) {
                if ui.button("Add RDL files…").clicked()
                    && let Some(paths) = rdl_dialog().pick_files()
                {
                    self.add_reports(paths);
                }
            } else {
                #[cfg(target_os = "macos")]
                if ui
                    .button("Add reports, workbooks or folders…")
                    .on_hover_text(
                        "Choose PBIP, PBIX, PBIT, RDL, Excel workbooks or folders to search",
                    )
                    .clicked()
                    && let Some(paths) = report_dialog().pick_files_or_folders()
                {
                    self.add_reports(paths);
                }
                #[cfg(not(target_os = "macos"))]
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button("Add reports or workbooks…")
                        .on_hover_text("Choose PBIP, PBIX, PBIT, RDL or Excel workbooks")
                        .clicked()
                        && let Some(paths) = report_dialog().pick_files()
                    {
                        self.add_reports(paths);
                    }
                    if ui.button("Add report or search folders…").clicked()
                        && let Some(paths) = rfd::FileDialog::new()
                            .set_title("Select report or search folders")
                            .pick_folders()
                    {
                        self.add_reports(paths);
                    }
                });
            }
            ui.add_space(4.0);
            let mut remove = None;
            for (i, path) in self.reports.iter().enumerate() {
                ui.horizontal_top(|ui| {
                    let remove_button = egui::Button::new(RichText::new("×").size(16.0))
                        .frame(false)
                        .min_size(egui::vec2(18.0, 18.0));
                    if ui.add(remove_button).on_hover_text("Remove").clicked() {
                        remove = Some(i);
                    }
                    path_label(ui, path);
                });
            }
            if let Some(i) = remove {
                self.reports.remove(i);
                self.sync_lint_inputs();
            }
        });
    }

    fn model_workspace(&mut self, ui: &mut egui::Ui) {
        if self.path_job.is_some() {
            waiting(ui, "Reading model relationships…");
            return;
        }
        if ui.button("Back to setup").clicked() {
            self.model_paths = None;
            self.tab = Tab::Unused;
            return;
        }
        if let Some(loaded) = &self.model_paths {
            ui.add_space(12.0);
            ui.separator();
            ui.heading("Filter paths");
            if !loaded.skips.is_empty() {
                ui.collapsing(
                    format!("{} model parsing notices", loaded.skips.len()),
                    |ui| {
                        for skip in &loaded.skips {
                            ui.label(&skip.detail);
                        }
                    },
                );
            }
            self.paths.ui(ui, &loaded.graph);
        } else if ui.button("Retry loading relationships").clicked() {
            self.open_filter_paths(ui.ctx());
        }
    }

    fn start_fetch(&mut self, ctx: &egui::Context, dry_run: bool) {
        let (events_tx, events) = channel();
        let (answers, answers_rx) = channel();
        let form = self.form.clone();
        let reviewed = if dry_run {
            self.tenant.preview = None;
            None
        } else {
            let Some(preview) = self
                .tenant
                .preview
                .as_ref()
                .filter(|preview| preview.matches(&form))
            else {
                return;
            };
            Some(preview.clone())
        };
        self.tenant.error = None;
        let ctx = ctx.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        std::thread::spawn(move || {
            fetching::run(
                &form,
                reviewed.as_deref(),
                &events_tx,
                &answers_rx,
                &ctx,
                worker_cancelled,
            );
        });
        self.fetch = Some(FetchJob {
            cancelled,
            preview_only: dry_run,
            events,
            answers,
            status: "Starting…".into(),
            prompt: None,
        });

        self.error = None;
        self.notice = None;
    }

    fn poll_fetch(&mut self) {
        let Some(fetch) = &mut self.fetch else { return };
        loop {
            match fetch.events.try_recv() {
                Ok(Event::Done(_)) if fetch.cancelled.load(Ordering::Acquire) => {
                    self.fetch = None;
                    self.notice = Some("Tenant operation cancelled.".into());
                    return;
                }
                Ok(_) if fetch.cancelled.load(Ordering::Acquire) => continue,
                Ok(Event::Status(status)) => fetch.status = status,
                Ok(Event::Forecast(preview)) => self.tenant.preview = Some(preview),
                Ok(Event::Pick {
                    title,
                    prompt,
                    labels,
                }) => {
                    fetch.prompt = Some(Prompt::Pick {
                        title,
                        prompt,
                        labels,
                        filter: String::new(),
                    });
                }
                Ok(Event::ConfirmIncomplete { unreadable, total }) => {
                    fetch.prompt = Some(Prompt::Confirm { unreadable, total });
                }
                Ok(Event::Done(done)) => {
                    self.fetch = None;
                    self.finish_fetch(done);
                    return;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.fetch = None;
                    self.tenant.error = Some("Fetch worker stopped unexpectedly.".into());
                    return;
                }
            }
        }
    }

    fn finish_fetch(&mut self, done: Result<Box<fetching::Fetched>, String>) {
        let fetched = match done {
            Ok(fetched) => fetched,
            Err(error) => {
                self.tenant.error = Some(error);
                return;
            }
        };
        let Some(analysis) = fetched.analysis else {
            return;
        };
        self.fetch_log.clear();
        if let Some(preview) = self.tenant.preview.take() {
            self.fetch_log
                .extend(preview.notes.into_iter().map(|note| (Tone::Plain, note)));
        }
        self.fetch_log.extend(fetched.summary);
        self.model = fetched.model;
        self.scan_options = analysis::ScanOptions::default();
        self.reports.clear();
        let mut notice = format!("Fetched into {}.", fetched.root.display());
        if self.model.is_some() {
            notice.push_str(" To review its reports or analyze again, choose Edit inputs.");
        }
        self.notice = Some(notice);
        self.show(analysis);
    }

    /// The fetch's open question, as a modal; the answer unblocks the worker.
    fn prompt(&mut self, ctx: &egui::Context) {
        let Some(fetch) = &mut self.fetch else { return };
        let Some(prompt) = &mut fetch.prompt else {
            return;
        };
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("fetch-prompt")).show(ctx, |ui| {
            ui.set_width(460.0);
            match prompt {
                Prompt::Pick {
                    title,
                    prompt,
                    labels,
                    filter,
                } => {
                    ui.heading(title.as_str());
                    ui.label(prompt.as_str());
                    ui.add_space(4.0);
                    ui.add(
                        TextEdit::singleline(filter)
                            .hint_text("Filter…")
                            .desired_width(f32::INFINITY),
                    )
                    .request_focus();
                    let needle = filter.to_lowercase();
                    ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for (i, text) in labels.iter().enumerate() {
                            if (needle.is_empty() || text.to_lowercase().contains(&needle))
                                && ui
                                    .add(
                                        egui::Button::selectable(false, text.as_str())
                                            .min_size(egui::vec2(ui.available_width(), 0.0)),
                                    )
                                    .clicked()
                            {
                                answer = Some(Answer::Pick(i));
                            }
                        }
                    });
                    ui.add_space(8.0);
                    if ui.button("Cancel").clicked() {
                        answer = Some(Answer::Cancel);
                    }
                }
                Prompt::Confirm { unreadable, total } => {
                    ui.heading("Some reports can't be read");
                    ui.label(format!(
                        "{unreadable} of {total} downstream reports can't be read. \
                         Objects only they use will show as unused."
                    ));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Fetch the readable reports").clicked() {
                            answer = Some(Answer::Confirm);
                        }
                        if ui.button("Cancel").clicked() {
                            answer = Some(Answer::Cancel);
                        }
                    });
                }
            }
        });
        if answer.is_none() && modal.should_close() {
            answer = Some(Answer::Cancel);
        }
        if let Some(answer) = answer {
            if matches!(answer, Answer::Cancel) {
                fetch.cancel();
            } else {
                _ = fetch.answers.send(answer);
                fetch.prompt = None;
            }
        }
    }

    fn set_model(&mut self, path: PathBuf) {
        self.saved = None;
        self.setup_preview = None;
        self.scan_options = analysis::ScanOptions::default();
        self.model = Some(path);
        self.tab = Tab::Unused;
        self.lint = lint::View::default();
        self.pending_scan_destination = None;
        self.reports.clear();
        self.editing_inputs = false;
        self.analysis = None;
        self.path_job = None;
        self.model_paths = None;
        self.paths = filter_paths::View::default();
        self.error = None;
        self.notice = None;
    }

    fn show(&mut self, analysis: Analysis) {
        self.cleanup = cleanup::View::default();
        self.lineage = Some(lineage::Lineage::new(analysis.deps.clone()));
        self.search = Some(search::Search::new(&analysis.deps));
        self.path_job = None;
        self.model_paths = None;
        self.setup_preview = None;
        self.paths = filter_paths::View::default();
        self.unused = UnusedView {
            collapsed: analysis.unused_tables.clone(),
            ..Default::default()
        };
        if let Some(saved) = self.saved.take() {
            saved.restore_selection(&mut self.unused, &analysis);
        }
        self.analysis = Some(analysis);
        self.editing_inputs = false;
        self.tab = match self.pending_scan_destination.take() {
            Some(startup::ScanDestination::FilterPaths {
                source,
                target,
                include_inactive,
            }) => {
                self.paths.set_preset(source, target, include_inactive);
                Tab::FilterPaths
            }
            Some(startup::ScanDestination::Broken) => Tab::Broken,
            None => Tab::Unused,
        };
    }

    fn pending_input_change(&self) -> Option<&'static str> {
        let analysis = self.analysis.as_ref()?;
        if self.scan_options != analysis.options {
            Some("Scan inputs changed")
        } else if self.reports_changed() {
            Some("Reports changed")
        } else {
            None
        }
    }

    /// Compare the selected inputs with the successful scan's inputs. The
    /// resolved report list also includes reports discovered automatically.
    fn reports_changed(&self) -> bool {
        let Some(analysis) = &self.analysis else {
            return false;
        };
        if self
            .setup_preview
            .as_ref()
            .is_some_and(|p| p.scope_changed(&self.reports, analysis))
        {
            return true;
        }
        let scanned = &analysis.selected_reports;
        if scanned == &self.reports {
            return false;
        }
        scanned.len() != self.reports.len()
            || self.reports.iter().any(|path| !scanned.contains(path))
    }

    fn add_reports(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            if self.model.as_ref() == Some(&path) && ingest::is_rdl(&path) {
                continue;
            }
            if !self.reports.contains(&path) {
                self.reports.push(path);
            }
        }
        self.sync_lint_inputs();
    }

    /// With a target selected, drops extend the set of checked reports.
    fn accept_dropped_files(&mut self, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if let [path] = dropped.as_slice()
            && session::is_session(path)
        {
            self.open_session(path, ctx);
        } else if self.saved.is_none() {
            self.add_dropped_paths(dropped);
        }
    }

    fn add_dropped_paths(&mut self, mut paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        self.source = Source::Local;
        if self.model.is_none() {
            let target = paths
                .iter()
                .position(|path| !ingest::is_rdl(path) && !ingest::is_workbook(path))
                .or_else(|| paths.iter().position(|path| ingest::is_rdl(path)));
            let Some(target) = target else {
                self.error = Some(
                    "Open a semantic model, then add its Excel workbooks under Reports to check."
                        .into(),
                );
                return;
            };
            self.set_model(paths.remove(target));
        }
        if self.model.as_deref().is_some_and(ingest::is_rdl)
            && paths.iter().any(|path| !ingest::is_rdl(path))
        {
            self.error = Some("A standalone paginated report scan accepts RDL files. Open a model to check other report formats.".into());
            return;
        }
        self.add_reports(paths);
    }

    fn start(&mut self, ctx: &egui::Context) {
        let (Some(model), reports) = (self.model.clone(), self.reports.clone()) else {
            return;
        };
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let options = self.scan_options.clone();
        std::thread::spawn(move || {
            _ = tx.send(analysis::run_with_options(&model, &reports, &options));
            ctx.request_repaint();
        });
        self.job = Some(rx);
        self.fetch_log.clear();
        self.error = None;
        self.notice = None;
    }

    fn export(&mut self) {
        let Some(analysis) = &self.analysis else {
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export ripbi analysis")
            .set_file_name("ripbi-analysis.json")
            .add_filter("JSON", &["json"])
            .save_file()
        else {
            return;
        };
        let written = analysis
            .export()
            .and_then(|json| std::fs::write(&path, json).map_err(|e| e.to_string()));
        match written {
            Ok(()) => self.notice = Some(format!("Exported to {}", path.display())),
            Err(error) => self.error = Some(format!("Could not save analysis: {error}")),
        }
    }

    fn results(&mut self, ui: &mut egui::Ui) {
        let Some(analysis) = &self.analysis else {
            return;
        };
        let r = &analysis.output;
        let pending_change = self.pending_input_change();
        let running = self.job.is_some();

        let count = match self.tab {
            Tab::Unused => Some(r.findings.len()),
            Tab::Broken => Some(r.broken.len() + r.broken_artifacts.len()),
            Tab::Dates => Some(r.auto_date_time.len()),
            _ => None,
        };
        ui.horizontal(|ui| {
            let heading = ui.heading(RichText::new(self.tab.title()).size(23.0).strong());
            ui.ctx().accesskit_node_builder(heading.id, |node| {
                node.set_role(egui::accesskit::Role::Heading);
                node.set_label(self.tab.title());
                node.set_level(1);
            });
            if let Some(count) = count {
                egui::Frame::new()
                    .fill(ui.visuals().faint_bg_color)
                    .corner_radius(crate::theme::RADIUS)
                    .inner_margin(egui::Margin::symmetric(7, 2))
                    .show(ui, |ui| ui.strong(count.to_string()));
            }
        });
        let mut details = (self.tab != Tab::Coverage).then(|| {
            egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(),
                ui.make_persistent_id(("scan-details", &r.target)),
                false,
            )
        });
        let incomplete = r
            .skips
            .iter()
            .any(|skip| skip.kind == "incomplete_report_set");
        checked_reports(ui, &r.reports, incomplete, details.as_mut());
        if let Some(compare) = &r.compare {
            comparison::show(ui, r, compare);
        }
        let mut rerun = false;
        if running {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Analyzing… Showing the last scan.");
            });
        } else if let Some(change) = pending_change {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(
                    hue(ui, Tone::Warn),
                    format!("{change}. Analyze again to update these results."),
                );
                rerun = ui.button("Analyze again").clicked();
            });
        }
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for f in &r.findings {
            *counts.entry(f.kind).or_default() += 1;
        }
        if incomplete {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(hue(ui, Tone::Warn), "Some downstream reports could not be checked. Objects they use may appear unused.");
                if self.tab != Tab::Coverage && ui.link("View coverage").clicked() {
                    self.tab = Tab::Coverage;
                }
            });
        }
        if let Some(mut details) = details.filter(|_| self.tab != Tab::Coverage) {
            details.show_body_unindented(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("scan-details-scroll")
                    .max_height(ui.available_height() * 0.45)
                    .show(ui, |ui| {
                        report_list(ui, &r.reports);
                        ui.add_space(8.0);
                        summary(ui, analysis, &counts);
                        if !self.fetch_log.is_empty() {
                            fetch_log(ui, &self.fetch_log);
                        }
                    });
            });
        }
        ui.add_space(9.0);
        let kinds: Vec<&str> = counts.keys().copied().collect();
        let mut trace = None;
        match self.tab {
            Tab::Unused => {
                trace = unused_tab(ui, analysis, &kinds, &mut self.unused);
            }
            Tab::Cleanup => self
                .cleanup
                .ui(ui, analysis, running || pending_change.is_some()),
            Tab::Broken => broken::show(ui, &analysis.output),
            Tab::Dates => dates_tab(ui, analysis),
            Tab::Lint => self.lint_workspace(ui),
            Tab::Coverage => coverage_tab(ui, analysis, &counts, &self.fetch_log),
            Tab::Inventory => {
                if let Some(lineage) = &mut self.lineage
                    && lineage.inventory_ui(ui)
                {
                    self.tab = Tab::Lineage;
                }
            }
            Tab::FilterPaths => self.paths.ui(ui, &analysis.filter_graph),
            Tab::Search => {
                if let Some(search) = &mut self.search {
                    trace = search.ui(ui);
                }
            }
            Tab::Lineage => {
                if let Some(lineage) = &mut self.lineage {
                    lineage.ui(ui);
                }
            }
        }
        if let (Some(id), Some(lineage)) = (trace, &mut self.lineage) {
            lineage.show(ui.ctx(), &id);
            self.tab = Tab::Lineage;
        }

        if rerun {
            self.start(ui.ctx());
        }
    }
}

/// A table can be a finding itself or just context for member findings.
/// Keep indices into the original scan so ordering never changes selection.
struct UnusedRow<'a> {
    section: Option<(&'static str, usize, &'static str)>,
    index: Option<usize>,
    group: Option<&'a NameKey>,
    members: usize,
    by_kind: analysis::MemberTotals,
    child: bool,
}

impl UnusedRow<'_> {
    fn section(title: &'static str, count: usize, description: &'static str) -> Self {
        Self {
            section: Some((title, count, description)),
            index: None,
            group: None,
            members: 0,
            by_kind: Default::default(),
            child: false,
        }
    }

    fn breakdown(&self, totals: Option<&analysis::MemberTotals>) -> String {
        self.by_kind
            .iter()
            .map(|(&kind, &matching)| {
                let total = totals
                    .and_then(|counts| counts.get(kind))
                    .copied()
                    .filter(|&n| n >= matching);
                let n = total.unwrap_or(matching);
                let members = if kind == "hierarchy" && n != 1 {
                    format!("{n} hierarchies")
                } else {
                    count_label(n, &label(kind))
                };
                if total.is_some() {
                    format!("{matching} of {members}")
                } else {
                    members
                }
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }

    fn object(index: usize, child: bool) -> Self {
        Self {
            section: None,
            index: Some(index),
            group: None,
            members: 0,
            by_kind: Default::default(),
            child,
        }
    }
}

fn grouped_findings<'a>(
    findings: &'a [Finding],
    unused_tables: &HashSet<NameKey>,
    indices: &[usize],
    collapsed: &HashSet<NameKey>,
) -> Vec<UnusedRow<'a>> {
    #[derive(Default)]
    struct Group {
        table: Option<usize>,
        members: Vec<usize>,
    }
    let mut groups = BTreeMap::<&NameKey, Group>::new();
    let mut standalone = Vec::new();
    for &index in indices {
        let finding = &findings[index];
        let Some(table) = &finding.table else {
            standalone.push(UnusedRow::object(index, false));
            continue;
        };
        let group = groups.entry(table).or_default();
        if finding.kind == "table" {
            group.table = Some(index);
        } else {
            group.members.push(index);
        }
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(name, _)| !unused_tables.contains(*name));
    let mut rows = Vec::with_capacity(indices.len() + groups.len());
    let table_count = groups.partition_point(|(name, _)| unused_tables.contains(*name));
    let active_count = groups[table_count..]
        .iter()
        .map(|(_, g)| g.members.len())
        .sum();
    if table_count > 0 {
        rows.push(UnusedRow::section(
            "Unused tables",
            table_count,
            "The scan found no active use of these tables.",
        ));
    }
    for (position, (name, group)) in groups.into_iter().enumerate() {
        if position == table_count {
            rows.push(UnusedRow::section(
                "Unused objects in active tables",
                active_count,
                "These tables are in use. Only the listed objects are flagged.",
            ));
        }
        let mut by_kind = analysis::MemberTotals::new();
        if position >= table_count {
            for &i in &group.members {
                *by_kind.entry(findings[i].kind).or_default() += 1;
            }
        }
        rows.push(UnusedRow {
            section: None,
            index: group.table,
            group: Some(name),
            members: group.members.len(),
            by_kind,
            child: false,
        });
        if !collapsed.contains(name) {
            rows.extend(
                group
                    .members
                    .into_iter()
                    .map(|index| UnusedRow::object(index, true)),
            );
        }
    }
    if !rows.is_empty() && !standalone.is_empty() {
        rows.push(UnusedRow::section(
            "Other unused objects",
            standalone.len(),
            "These objects have no parent table.",
        ));
    }
    rows.extend(standalone);
    rows
}

fn unused_tab(
    ui: &mut egui::Ui,
    analysis: &Analysis,
    kinds: &[&str],
    view: &mut UnusedView,
) -> Option<String> {
    let data = FindingData {
        findings: &analysis.output.findings,
        comparison: analysis.output.compare.is_some(),
        unused_storage: analysis.output.unused_storage,
        model_bytes: analysis.output.model_bytes,
        unused_tables: &analysis.unused_tables,
        member_totals: &analysis.member_totals,
        offline: false,
    };
    finding_rows(ui, &data, kinds, view)
}

/// The offline review shares filtering, stable selection and grouping with
/// live results. It has no graph or connection to a tenant.
struct FindingData<'a> {
    findings: &'a [Finding],
    comparison: bool,
    unused_storage: Option<ripbi_app::output::UnusedStorage>,
    model_bytes: Option<u64>,
    unused_tables: &'a HashSet<NameKey>,
    member_totals: &'a std::collections::HashMap<NameKey, analysis::MemberTotals>,
    offline: bool,
}

fn finding_rows(
    ui: &mut egui::Ui,
    data: &FindingData<'_>,
    kinds: &[&str],
    view: &mut UnusedView,
) -> Option<String> {
    let unused = data.findings;
    if unused.is_empty() {
        view.selected = None;
        ui.label(if data.comparison {
            "No new unused objects reported."
        } else {
            "No unused objects found in this scan."
        });
        return None;
    }
    if let Some(storage) = data.unused_storage {
        let estimate = if storage.lower_bound {
            "at least"
        } else {
            "≈"
        };
        let of = data
            .model_bytes
            .map(|bytes| format!(" of {}", format_bytes(bytes)))
            .unwrap_or_default();
        let basis = if storage.in_memory {
            "in memory"
        } else {
            "on disk"
        };
        let objects = count_label(storage.objects, "object");
        ui.horizontal_wrapped(|ui| {
            ui.strong("Unused storage");
            ui.label(format!("{estimate} {}{of} {basis}", format_bytes(storage.bytes)));
            ui.weak(format!("· {objects} with size data"));
        })
        .response
        .on_hover_text("Across all reported unused objects. Each table includes its columns and relationships, counted once in this total.");
    }
    let UnusedView {
        query,
        kind,
        largest_first,
        collapsed,
        selected,
    } = view;
    let mut trace = None;
    let grouped = unused.iter().any(|f| f.table.is_some());
    let previous_kind = kind.clone();
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().interact_size.y = 32.0;
        let picker_width = 148.0;
        let search_width =
            (ui.available_width() - picker_width - ui.spacing().item_spacing.x).clamp(144.0, 365.0);
        let search = ui.add(
            TextEdit::singleline(query)
                .hint_text("Find an object or table")
                .desired_width(search_width)
                .min_size(egui::vec2(0.0, 32.0))
                .align(egui::Align2::LEFT_CENTER)
                .margin(egui::Margin {
                    left: 30,
                    right: 8,
                    top: 3,
                    bottom: 3,
                }),
        );
        ui.ctx()
            .accesskit_node_builder(search.id, |node| node.set_label("Find an object or table"));
        changed = search.changed();
        let lens = search.rect.left_center() + egui::vec2(13.0, -1.0);
        let stroke = egui::Stroke::new(1.4, ui.visuals().weak_text_color());
        ui.painter().circle_stroke(lens, 4.5, stroke);
        ui.painter().line_segment(
            [lens + egui::vec2(3.2, 3.2), lens + egui::vec2(7.0, 7.0)],
            stroke,
        );
        let picker = ComboBox::from_id_salt("finding-object-type")
            .width(picker_width)
            .selected_text(kind.as_deref().map_or("All object types".into(), label))
            .show_ui(ui, |ui| {
                ui.selectable_value(kind, None, "All object types");
                for k in kinds {
                    ui.selectable_value(kind, Some((*k).to_owned()), label(k));
                }
            })
            .response;
        ui.ctx()
            .accesskit_node_builder(picker.id, |node| node.set_label("Object type"));
        if data.unused_storage.is_some() {
            changed |= ui
                .checkbox(largest_first, "Largest first")
                .on_hover_text("Rank individual findings across all tables by size")
                .changed();
        }
    });
    ui.add_space(4.0);
    changed |= previous_kind != *kind;
    if changed {
        collapsed.clear();
        if query.is_empty() && kind.is_none() && !*largest_first {
            collapsed.clone_from(data.unused_tables);
            if let Some(name) = selected
                .and_then(|i| unused.get(i))
                .and_then(|f| f.table.as_ref())
            {
                collapsed.remove(name);
            }
        }
    }
    let needle = query.to_lowercase();
    let mut rows: Vec<usize> = unused
        .iter()
        .enumerate()
        .filter(|(_, f)| kind.as_deref().is_none_or(|k| k == f.kind))
        .filter(|(_, f)| {
            needle.is_empty()
                || f.id.to_lowercase().contains(&needle)
                || f.table
                    .as_ref()
                    .is_some_and(|t| t.as_str().to_lowercase().contains(&needle))
        })
        .map(|(i, _)| i)
        .collect();
    if kind.is_some() || !needle.is_empty() {
        ui.weak(match rows.len() {
            0 => "No matching objects".to_owned(),
            1 => "1 matching object".to_owned(),
            n => format!("{n} matching objects"),
        });
    }

    if *largest_first {
        rows.sort_by_key(|&index| {
            std::cmp::Reverse(unused[index].storage.and_then(|stats| stats.bytes))
        });
    }
    let grouped = grouped && !*largest_first;
    let rows = if grouped {
        ui.horizontal_wrapped(|ui| {
            ui.weak("Grouped by table");
            if ui.link("Expand all").clicked() {
                collapsed.clear();
            }
            if ui.link("Collapse all").clicked() {
                collapsed.extend(rows.iter().filter_map(|&i| unused[i].table.clone()));
                changed = true;
            }
        });
        grouped_findings(unused, data.unused_tables, &rows, collapsed)
    } else {
        rows.into_iter()
            .map(|index| UnusedRow::object(index, false))
            .collect()
    };
    if selected.is_some_and(|i| !rows.iter().any(|row| row.index == Some(i))) {
        *selected = None;
    }
    if let Some(index) = *selected {
        let finding = &unused[index];
        // Put details below when a side panel would squeeze the table.
        let panel = if ui.available_width() >= 800.0 {
            egui::Panel::right("finding-detail")
                .default_size(300.0)
                .min_size(240.0)
                .max_size(ui.available_width() - 500.0)
        } else {
            egui::Panel::bottom("finding-detail-below")
                .default_size(170.0)
                .min_size(72.0)
                .max_size(ui.available_height() * 0.5)
        };
        panel.resizable(true).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong("Object details");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Close details").clicked() {
                        *selected = None;
                    }
                });
            });
            ui.separator();
            ScrollArea::vertical().id_salt(index).show(ui, |ui| {
                if finding_detail(ui, finding, !data.offline) {
                    trace = Some(finding.id.clone());
                }
            });
        });
    }

    let row_height = ui.text_style_height(&egui::TextStyle::Body) + 12.0;
    ui.spacing_mut().scroll.floating_allocated_width = 12.0;
    let table_rect = ui.available_rect_before_wrap();
    let table_width = table_rect.width();
    let rule = egui::Stroke::new(
        1.0,
        ui.visuals()
            .widgets
            .noninteractive
            .bg_stroke
            .color
            .gamma_multiply(0.45),
    );
    let header_painter = ui.painter().with_clip_rect(table_rect);
    let table = TableBuilder::new(ui)
        .striped(false)
        // The object button is the keyboard stop for its entire clickable row.
        .sense(Sense::click() - Sense::FOCUSABLE)
        .cell_layout(Layout::left_to_right(Align::Center))
        .column(Column::remainder().at_least(90.0).clip(true))
        .column(Column::exact((table_width * 0.24).clamp(72.0, 200.0)))
        .column(Column::exact((table_width * 0.18).clamp(100.0, 140.0)))
        .column(Column::exact(38.0));
    let has_sizes = data.unused_storage.is_some();
    let table = if has_sizes {
        table.column(Column::exact(85.0))
    } else {
        table
    };
    let table = if changed {
        table.scroll_to_row(0, Some(Align::TOP))
    } else {
        table
    };
    let mut toggle = None;
    table
        .header(row_height, |mut header| {
            for title in [
                "Object",
                if grouped { "Unused members" } else { "Table" },
                "Type",
                "Refs",
            ]
            .into_iter()
            .chain(has_sizes.then_some("Size"))
            {
                header.col(|ui| {
                    let label = theme::emphasis(title).size(12.0);
                    if matches!(title, "Refs" | "Size") {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(label));
                    } else {
                        ui.label(label);
                    }
                });
            }
            let rect = header.response().rect;
            header_painter.hline(rect.x_range(), rect.bottom(), rule);
        })
        .body(|mut body| {
            body.ui_mut().shrink_clip_rect(table_rect);
            let painter = body.ui_mut().painter().clone();
            let clip = painter.clip_rect();
            let heights = rows.iter().map(|entry| {
                if entry.section.is_some() {
                    row_height * 1.8
                } else {
                    row_height
                }
            });
            body.heterogeneous_rows(heights, |mut row| {
                let entry = &rows[row.index()];
                if let Some((title, count, description)) = entry.section {
                    row.col(|ui| {
                        ui.set_clip_rect(clip);
                        ui.set_width(clip.width() - 8.0);
                        ui.vertical(|ui| {
                            ui.add_space(3.0);
                            ui.label(theme::emphasis(format!("{title} · {count}")));
                            ui.add(
                                egui::Label::new(RichText::new(description).small().weak())
                                    .truncate(),
                            )
                            .on_hover_text(description);
                        });
                    });
                    return;
                }
                let finding = entry.index.map(|index| &unused[index]);
                let table_unused = entry
                    .group
                    .is_some_and(|name| data.unused_tables.contains(name));
                let is_selected = finding.is_some() && *selected == entry.index;
                row.set_selected(is_selected);
                let mut arrow = false;
                let mut clicked = false;
                let mut double = false;
                row.col(|ui| {
                    if let Some(name) = entry.group
                        && entry.members > 0
                    {
                        arrow = inventory::disclosure(ui, !collapsed.contains(name), name.as_str());
                    } else if entry.child {
                        ui.add_space(42.0);
                    }
                    type_icon::show(
                        ui,
                        finding.map_or(if table_unused { "table" } else { "folder" }, |f| f.kind),
                    );
                    let title = match (finding, entry.group) {
                        (Some(f), Some(_)) => theme::emphasis(&f.id),
                        (Some(f), None) => RichText::new(&f.id),
                        (None, Some(name)) => theme::emphasis(name.as_str()),
                        _ => return,
                    };
                    let object = ui.add(
                        egui::Button::selectable(is_selected, title)
                            .frame(false)
                            .truncate(),
                    );
                    if object.has_focus() {
                        ui.painter().rect_stroke(
                            object.rect,
                            3,
                            ui.visuals().selection.stroke,
                            egui::StrokeKind::Inside,
                        );
                    }
                    clicked = object.clicked();
                    double = object.double_clicked();
                    if let Some(f) = finding {
                        object.on_hover_text(&f.id);
                    } else {
                        object.on_hover_text(if table_unused {
                            "The table is unused in this scan. Only matching members are shown."
                        } else {
                            "The table is in use. Only the listed members were flagged as unused."
                        });
                    }
                });
                if let Some(name) = entry.group
                    && !table_unused
                {
                    let breakdown = entry.breakdown(data.member_totals.get(name));
                    row.col(|ui| {
                        let space = clip.right() - ui.min_rect().left() - 8.0;
                        ui.set_clip_rect(clip);
                        ui.set_width(space.max(1.0));
                        ui.add(
                            egui::Label::new(RichText::new(&breakdown).weak())
                                .selectable(false)
                                .truncate(),
                        )
                        .on_hover_text(format!(
                            "{breakdown}\nMatching unused findings out of all members of each type."
                        ));
                    });
                    if arrow || clicked || row.response().clicked() {
                        toggle = Some(name);
                    }
                    return;
                }
                row.col(|ui| {
                    if grouped {
                        if entry.members > 0 {
                            ui.add(
                                egui::Label::new(format!("{} unused", entry.members))
                                    .selectable(false)
                                    .truncate(),
                            )
                            .on_hover_text("Matching unused members, excluding the table itself");
                        }
                    } else {
                        ui.add(
                            egui::Label::new(
                                finding
                                    .and_then(|f| f.table.as_ref())
                                    .map_or("—", |t| t.as_str()),
                            )
                            .selectable(false)
                            .truncate(),
                        );
                    }
                });
                row.col(|ui| {
                    let text = if table_unused {
                        RichText::new("Unused table")
                            .strong()
                            .color(hue(ui, Tone::Warn))
                    } else {
                        RichText::new(finding.map_or_else(String::new, |f| label(f.kind))).weak()
                    };
                    ui.add(egui::Label::new(text).selectable(false).truncate());
                });
                row.col(|ui| {
                    if let Some(f) = finding {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add(egui::Label::new(f.used_by.len().to_string()).selectable(false));
                        });
                    }
                });
                if has_sizes {
                    row.col(|ui| {
                        if let Some(f) = finding {
                            let size = finding_size(f).unwrap_or_else(|| "—".into());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add(egui::Label::new(size).selectable(false));
                            });
                        }
                    });
                }
                let response = row.response();
                painter.hline(response.rect.x_range(), response.rect.bottom(), rule);
                if arrow || (finding.is_none() && (clicked || response.clicked())) {
                    toggle = entry.group;
                } else if let Some(f) = finding {
                    if clicked || response.clicked() {
                        *selected = entry.index;
                    }
                    if !data.offline && (double || response.double_clicked()) {
                        trace = Some(f.id.clone());
                    }
                }
            });
        });
    if let Some(name) = toggle {
        if !collapsed.remove(name) {
            collapsed.insert(name.clone());
        }
        ui.ctx().request_repaint();
    }
    trace
}

fn finding_size(finding: &Finding) -> Option<String> {
    let stats = finding.storage?;
    let bytes = format_bytes(stats.bytes?);
    Some(match stats.basis {
        SizeBasis::LowerBound => format!("≥ {bytes}"),
        SizeBasis::Files | SizeBasis::Engine => bytes,
    })
}

/// True when "Show lineage" was clicked.
fn finding_detail(ui: &mut egui::Ui, f: &Finding, live: bool) -> bool {
    ui.label(RichText::new(label(f.kind)).small().weak());
    ui.label(RichText::new(&f.id).strong().size(16.0));
    if let Some(table) = &f.table {
        ui.label(RichText::new(format!("in {table}")).weak());
    }
    ui.add_space(4.0);
    let trace = live
        && ui
            .button("Show lineage  →")
            .on_hover_text("See what this object uses and what uses it, as a graph")
            .clicked();
    ui.add_space(8.0);
    ui.label(RichText::new("Referenced by").strong());
    if f.used_by.is_empty() {
        ui.label(RichText::new("No other objects reference this object.").weak());
    }
    for u in &f.used_by {
        ui.horizontal_wrapped(|ui| {
            ui.monospace(&u.id);
            ui.label(RichText::new(&u.provenance).weak());
            if u.also_unused {
                ui.label(
                    RichText::new("ALSO UNUSED")
                        .small()
                        .color(hue(ui, Tone::Warn)),
                );
            }
        });
    }
    if !f.named_in_power_query.is_empty() {
        ui.add_space(8.0);
        ui.label(RichText::new("Named in Power Query").strong());
        ui.label(
            RichText::new(
                "These expressions supply the column; they do not establish report usage.",
            )
            .small()
            .weak(),
        );
        for p in &f.named_in_power_query {
            ui.monospace(p);
        }
    }
    trace
}

fn dates_tab(ui: &mut egui::Ui, analysis: &Analysis) {
    let r = &analysis.output;
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        if r.auto_date_time.is_empty() {
            ui.label(if r.compare.is_some() {
                "No date tables to show in this comparison."
            } else {
                "No auto date/time tables found."
            });
        }
        for d in &r.auto_date_time {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(label(d.verdict))
                            .small()
                            .color(hue(ui, Tone::Warn)),
                    );
                    ui.label(RichText::new(&d.id).strong());
                });
                let mut detail = d
                    .source_column
                    .clone()
                    .unwrap_or_else(|| "Date table template".into());
                if let Some(f) = &d.finding {
                    detail += &format!(" · {} referencing objects", f.used_by.len());
                    if let Some(size) = finding_size(f) {
                        detail += &format!(" · {size}");
                    }
                }
                ui.label(RichText::new(detail).weak());
            });
        }
    });
}

fn checked_reports(
    ui: &mut egui::Ui,
    reports: &[String],
    incomplete: bool,
    details: Option<&mut egui::collapsing_header::CollapsingState>,
) {
    let count = reports.len();
    let noun = if count == 1 { "report" } else { "reports" };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if count > 0 && !incomplete {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::hover());
            let center = rect.center();
            let stroke = egui::Stroke::new(1.3, ui.visuals().selection.stroke.color);
            ui.painter().circle_stroke(center, 5.8, stroke);
            ui.painter().line(
                vec![
                    center + egui::vec2(-3.0, 0.0),
                    center + egui::vec2(-0.7, 2.2),
                    center + egui::vec2(3.2, -2.0),
                ],
                stroke,
            );
        }
        ui.weak(format!("Last scan checked {count} {noun}"));
        for path in reports.iter().take(2) {
            ui.weak("·");
            ui.label(file_name(Path::new(path))).on_hover_text(path);
        }
        if count > 2 {
            ui.weak(format!("and {} more", count - 2));
        }
        let Some(details) = details else { return };
        let disclosure = if details.is_open() {
            "▾ Scan details"
        } else {
            "▸ Scan details"
        };
        let button = ui.add(egui::Button::selectable(details.is_open(), disclosure));
        ui.ctx().accesskit_node_builder(button.id, |node| {
            node.set_label("Scan details");
            node.set_expanded(details.is_open());
        });
        if button.clicked() {
            details.toggle(ui);
        }
    });
}

fn report_list(ui: &mut egui::Ui, reports: &[String]) {
    ui.strong(format!("Reports checked ({})", reports.len()));
    for path in reports {
        ui.add(egui::Label::new(RichText::new(path).monospace()).wrap());
    }
}

// The standard CollapsingHeader can extend beyond the viewport for
// qualified source names and long workspace item titles.
fn wrapping_section(ui: &mut egui::Ui, id: egui::Id, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    let mut clicked = false;
    let mut header =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
            .show_header(ui, |ui| {
                clicked = ui
                    .add(egui::Button::new(title).frame(false).wrap())
                    .clicked();
            });
    if clicked {
        header.toggle();
    }
    header.body(add);
}

fn coverage_heading(ui: &mut egui::Ui, title: &str) {
    let response = ui.label(RichText::new(title).size(16.0).strong());
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::Heading);
        node.set_label(title);
        node.set_level(2);
    });
}

fn workspace_coverage(ui: &mut egui::Ui, coverage: &ripbi_app::manifest::Analysis) {
    let heading = if coverage.complete {
        "Workspace consumers"
    } else {
        "Workspace consumers · incomplete"
    };
    coverage_heading(ui, heading);
    for item in &coverage.artifacts {
        let title = format!(
            "{} · {} · {} · {}",
            item.kind,
            item.name,
            item.status.label(),
            item.discovery
        );
        let id =
            ui.make_persistent_id(("workspace", &item.workspace_id, &item.item_id, &item.kind));
        wrapping_section(ui, id, &title, |ui| {
            ui.weak(format!("{}/{}", item.workspace_id, item.item_id));
            if let Some(reason) = &item.reason {
                ui.label(reason);
            }
            for path in &item.paths {
                ui.weak(path.join(" → "));
            }
            for field in &item.fields {
                let certainty = if field.possible {
                    "possible"
                } else {
                    "confirmed"
                };
                ui.label(format!("{} · {certainty}", field.id()));
            }
        });
    }
}

fn coverage_tab(
    ui: &mut egui::Ui,
    analysis: &Analysis,
    counts: &BTreeMap<&str, usize>,
    fetch_notes: &[(Tone, String)],
) {
    let r = &analysis.output;
    ScrollArea::vertical()
        .id_salt("scan-coverage")
        .auto_shrink(false)
        .show(ui, |ui| {
            summary(ui, analysis, counts);
            coverage_heading(ui, &format!("Reports checked ({})", r.reports.len()));
            for report in &analysis.report_coverage {
                coverage_report(ui, report);
                ui.add_space(4.0);
            }
            ui.add_space(8.0);
            if !r.possibly_used.is_empty() {
                let source = if r.consumer_coverage.is_some() {
                    "workspace consumers"
                } else {
                    "app code"
                };
                let heading = format!("Possibly used by {source} ({})", r.possibly_used.len());
                ui.collapsing(heading, |ui| {
                    ui.label("Possible references and their dependencies stay out of removal suggestions.");
                    for id in &r.possibly_used {
                        ui.monospace(id.to_string());
                    }
                });
            }
            if let Some(coverage) = &r.consumer_coverage {
                workspace_coverage(ui, coverage);
            }
            coverage_heading(ui, &format!("Parser notices ({})", r.skips.len()));
            if r.skips.is_empty() {
                ui.label(RichText::new("No parser skips reported.").weak());
            }
            for n in &r.skips {
                card(ui, |ui| {
                    ui.monospace(&n.path);
                    ui.label(RichText::new(&n.detail).weak());
                });
            }
            ui.add_space(8.0);
            if !fetch_notes.is_empty() {
                coverage_heading(ui, "Tenant fetch log");
                fetch_log(ui, fetch_notes);
            }
            coverage_heading(ui, "Discovery & configuration log");
            for line in &analysis.log {
                ui.add(egui::Label::new(RichText::new(line).monospace().small()).wrap());
            }
        });
}

fn coverage_report(ui: &mut egui::Ui, report: &analysis::ReportCoverage) {
    let name = file_name(&report.path);
    let title = if ingest::is_rdl(&report.path) {
        format!("{name} · Paginated report")
    } else if report.stub {
        format!("{name} · Stub report (no bindings)")
    } else if report.pages.is_empty() {
        format!("{name} · No report layout pages")
    } else {
        let pages = count_label(report.pages.len(), "page");
        let visuals = count_label(report.pages.iter().map(|p| p.visuals.len()).sum(), "visual");
        format!("{name} · {pages} · {visuals}")
    };
    ui.strong(title);
    ui.add(
        egui::Label::new(
            RichText::new(report.path.display().to_string())
                .small()
                .weak(),
        )
        .wrap(),
    );
    for (index, page) in report.pages.iter().enumerate() {
        let title = format!(
            "{} · {}",
            page.name,
            count_label(page.visuals.len(), "visual")
        );
        if page.visuals.is_empty() {
            ui.weak(title);
        } else {
            egui::CollapsingHeader::new(title)
                .id_salt((&report.path, index))
                .show(ui, |ui| {
                    for visual in &page.visuals {
                        ui.label(visual);
                    }
                });
        }
    }
}

fn count_label(count: usize, noun: &str) -> String {
    let suffix = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{suffix}")
}

fn waiting(ui: &mut egui::Ui, status: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.25);
        ui.spinner();
        ui.add_space(8.0);
        ui.label(status);
    });
}

fn fetch_log(ui: &mut egui::Ui, lines: &[(Tone, String)]) {
    card(ui, |ui| {
        for (tone, text) in lines {
            let text = RichText::new(text);
            ui.label(match tone {
                Tone::Plain => text.strong(),
                Tone::Good | Tone::Warn | Tone::Bad => text.color(hue(ui, *tone)),
            });
        }
    });
    ui.add_space(8.0);
}

fn auth_label(mode: Option<AuthMode>) -> &'static str {
    match mode {
        None => "Microsoft browser sign-in",
        Some(AuthMode::Auto) => "Automatic",
        Some(AuthMode::Az) => "Azure CLI (az login)",
        Some(AuthMode::Env) => "Token from environment",
        Some(AuthMode::Sp) => "Service principal",
    }
}

fn auth_hint(mode: Option<AuthMode>) -> &'static str {
    match mode {
        None => "Uses the account you choose in your browser.",
        Some(AuthMode::Auto) => {
            "RIPBI_FABRIC_TOKEN if set, else a service principal from AZURE_* variables, \
             else your `az login`."
        }
        Some(AuthMode::Az) => "Uses the account you signed in with `az login`.",
        Some(AuthMode::Env) => "Reads RIPBI_FABRIC_TOKEN (and RIPBI_POWERBI_TOKEN, if set).",
        Some(AuthMode::Sp) => "Reads AZURE_TENANT_ID, AZURE_CLIENT_ID and AZURE_CLIENT_SECRET.",
    }
}

/// A labelled bar. Light mode's tones are dark for legible text, so there
/// the fill is a pale tint under ordinary text; its label runs across both
/// the fill and the track, and one text colour must read on each.
fn bar(ui: &mut egui::Ui, fraction: f32, tone: Tone, text: String) {
    let mut bar = ProgressBar::new(fraction);
    if ui.visuals().dark_mode {
        bar = bar.fill(hue(ui, tone)).text(text);
    } else {
        let tint = hue(ui, tone).gamma_multiply(0.3);
        let color = ui.visuals().strong_text_color();
        bar = bar.fill(tint).text(RichText::new(text).color(color));
    }
    ui.add(bar);
}

fn metric(ui: &mut egui::Ui, title: &str, value: usize, detail: &str, accent: Option<Tone>) {
    card(ui, |ui| {
        ui.label(RichText::new(title).small().weak());
        let mut number = RichText::new(value.to_string()).size(26.0).strong();
        if let Some(tone) = accent {
            number = number.color(hue(ui, tone));
        }
        ui.label(number);
        ui.label(RichText::new(detail).small().weak());
    });
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style())
        .inner_margin(10.0)
        .corner_radius(crate::theme::RADIUS)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// A coloured message with a × to dismiss it; true once dismissed.
fn banner(ui: &mut egui::Ui, tone: Tone, text: &str) -> bool {
    let color = hue(ui, tone);
    let mut dismissed = false;
    egui::Frame::new()
        .fill(color.gamma_multiply(0.15))
        .stroke(egui::Stroke::new(1.0, color))
        .inner_margin(8.0)
        .corner_radius(4.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // A top-aligned row: the text wraps in what the × leaves. (A
            // right-to-left layout here would claim the panel's full height.)
            ui.horizontal_top(|ui| {
                let close = egui::Button::new(RichText::new("×").size(16.0).color(color))
                    .frame(false)
                    .min_size(egui::vec2(18.0, 18.0));
                let room = ui.available_width() - 18.0 - ui.spacing().item_spacing.x;
                ui.allocate_ui(egui::vec2(room, 0.0), |ui| {
                    ui.set_width(room);
                    ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
                });
                dismissed = ui.add(close).on_hover_text("Dismiss").clicked();
            });
        });
    ui.add_space(6.0);
    dismissed
}

fn path_label(ui: &mut egui::Ui, path: &Path) {
    ui.vertical(|ui| {
        ui.label(RichText::new(file_name(path)).strong());
        ui.label(RichText::new(path.display().to_string()).small().weak());
    });
}

fn rdl_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new()
        .set_title("Select paginated reports (.rdl)")
        .add_filter("Paginated reports", &["rdl"])
}

fn report_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new()
        .set_title("Select reports, projects or Excel workbooks")
        .add_filter(
            "Reports and workbooks",
            &[
                "pbip", "pbix", "pbit", "rdl", "xlsx", "xlsm", "xltx", "xltm",
            ],
        )
        .add_filter("Power BI projects and reports", &["pbip", "pbix", "pbit"])
        .add_filter("Paginated reports", &["rdl"])
        .add_filter(
            "Excel workbooks and templates",
            &["xlsx", "xlsm", "xltx", "xltm"],
        )
}

/// Keep internal dots in model names and hide the Power BI format suffix.
fn model_display_name(path: &Path) -> &str {
    let name = path
        .file_name()
        .and_then(|part| part.to_str())
        .unwrap_or_default();
    if let Some((stem, ext)) = name.rsplit_once('.')
        && [
            "SemanticModel",
            "pbip",
            "pbix",
            "pbit",
            "bim",
            "abf",
            "rdl",
            "vpax",
        ]
        .iter()
        .any(|known| ext.eq_ignore_ascii_case(known))
    {
        return stem;
    }
    name
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn label(value: &str) -> String {
    value.replace('_', " ")
}

/// Model-wide metrics and charts for the last completed scan.
fn summary(ui: &mut egui::Ui, analysis: &Analysis, counts: &BTreeMap<&str, usize>) {
    let r = &analysis.output;
    let s = r;
    let standalone_rdl = ingest::is_rdl(Path::new(&r.target));
    let reachable = if s.objects > 0 {
        s.reachable as f32 / s.objects as f32
    } else {
        0.0
    };
    ui.columns(4, |cols| {
        metric(
            &mut cols[0],
            if standalone_rdl {
                "Report objects"
            } else {
                "Model objects"
            },
            s.objects,
            &format!("{} report binding roots", s.roots),
            None,
        );
        metric(
            &mut cols[1],
            "Reachable",
            s.reachable,
            &format!("{:.0}% of the dependency graph", reachable * 100.0),
            Some(Tone::Good),
        );
        metric(
            &mut cols[2],
            "Unused",
            s.unused_raw,
            if standalone_rdl {
                "Unused report declarations"
            } else {
                "Includes hidden date machinery"
            },
            Some(Tone::Warn),
        );
        metric(
            &mut cols[3],
            if standalone_rdl {
                "Paginated reports"
            } else {
                "Connected reports"
            },
            r.reports.len(),
            &count_label(
                s.broken.len() + s.broken_artifacts.len(),
                if r.compare.is_some() {
                    "new broken reference"
                } else {
                    "broken reference"
                },
            ),
            None,
        );
    });
    ui.add_space(8.0);

    ui.columns(2, |cols| {
        card(&mut cols[0], |ui| {
            ui.label(RichText::new("Usage at a glance").strong());
            ui.add_space(4.0);
            bar(
                ui,
                reachable,
                Tone::Good,
                format!("{:.0}% reachable", reachable * 100.0),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Reachability includes indirect dependencies and engine-required objects. \
                         It does not measure memory or file size.",
                )
                .small()
                .weak(),
            );
            if analysis.options.ignore_keep {
                ui.label("This scan ignored ripbi_keep annotations.");
            }
            if analysis.query_logged {
                ui.label(format!(
                    "{} referenced directly by logged queries",
                    count_label(s.queried, "object")
                ));
            }
        });
        card(&mut cols[1], |ui| {
            ui.strong(if r.compare.is_some() {
                "New cleanup candidates by type"
            } else {
                "Cleanup candidates by type"
            });
            if let Some(source) = &r.stats_source {
                ui.weak(format!("Storage from {}", file_name(Path::new(source))))
                    .on_hover_text(source);
            }
            ui.add_space(4.0);
            let max = counts.values().copied().max().unwrap_or(1).max(1);
            let mut by_count: Vec<_> = counts.iter().collect();
            by_count.sort_by(|a, b| b.1.cmp(a.1));
            for (kind, count) in by_count.into_iter().take(5) {
                bar(
                    ui,
                    *count as f32 / max as f32,
                    Tone::Warn,
                    format!("{}  ·  {count}", label(kind)),
                );
            }
            if counts.is_empty() {
                ui.label("No unused object findings in this selection.");
            }
            ui.label(
                RichText::new(format!("{} ignored by project configuration.", s.ignored))
                    .small()
                    .weak(),
            );
        });
    });
    ui.add_space(8.0);
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    use super::*;

    #[test]
    fn landing_switches_sources_and_opens_the_selected_model() {
        let size = egui::vec2(900.0, 560.0);
        let mut harness = Harness::builder()
            .with_size(size)
            .with_context_setup(|ctx| {
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .build_eframe(|_| App::default());
        let visible = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let labels: &[&str] = if cfg!(target_os = "macos") {
            &["Open file or folder…", "Open paginated report…"]
        } else {
            &["Open file…", "Open folder…", "Open paginated report…"]
        };
        let picker_row = harness.get_by_label(labels[0]).rect().y_range();
        for &label in labels {
            let rect = harness.get_by_label(label).rect();
            assert!(visible.contains_rect(rect));
            assert_eq!(rect.y_range(), picker_row, "{label}");
        }
        assert!(harness.query_all_by_label("Analyze model").next().is_none());
        harness.get_by_label("Tenant").focus();
        harness.key_press(egui::Key::Enter);
        harness.run_ok();
        harness.get_by_label("Browse workspaces");
        assert!(harness.query_all_by_label(labels[0]).next().is_none());
        harness.get_by_label("Local files").click();
        harness.run_ok();
        harness.get_by_label(labels[0]);
        let project =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/AdventureWorks Sales.pbip");
        harness.state_mut().set_model(project);
        harness.run_ok();
        harness.get_by_label("Analyze model");
        harness.get_by_label("Explore filter paths");
    }

    #[test]
    fn narrow_findings_workspace_opens_details_below_and_closes_them_on_filter() {
        let model = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../samples/AdventureWorks Sales.SemanticModel");
        let analysis = analysis::run(&model, &[]).unwrap();
        let id = &analysis.output.findings[0].id;
        let mut traced = None;
        let mut harness = Harness::builder()
            .with_size(egui::vec2(570.0, 400.0))
            .with_step_dt(1.0 / 60.0)
            .with_max_steps(60)
            .with_context_setup(|ctx| {
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .build_ui_state(
                |ui, app: &mut App| {
                    if let Some(target) = unused_tab(ui, &analysis, &[], &mut app.unused) {
                        traced = Some(target);
                    }
                },
                App::default(),
            );
        harness.get_by_label(id).focus();
        harness.run_ok();
        harness.key_press(egui::Key::Enter);
        harness.run_ok();
        assert_eq!(harness.state().unused.selected, Some(0));
        assert!(
            harness.get_by_label("Close details").rect().top()
                > harness.get_by_label("Object").rect().bottom()
        );
        let search = harness.get_by_role(egui::accesskit::Role::TextInput);
        search.focus();
        search.type_text("no-such-object");
        harness.run_ok();
        assert!(harness.state().unused.selected.is_none());
        assert!(harness.query_all_by_label("Close details").next().is_none());

        harness.state_mut().unused.query.clear();
        harness.set_size(egui::vec2(900.0, 560.0));
        harness.run_ok();
        // The first click opens a right-hand inspector before the second
        // click at the original position should open the object's lineage.
        let button = harness.get_by_label(id);
        button.click();
        button.click();
        harness.run_ok();
        drop(harness);
        assert_eq!(traced.as_ref(), Some(id));
    }

    #[test]
    fn report_edits_track_the_last_successful_scan() {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples");
        let model = samples.join("AdventureWorks Sales.SemanticModel");
        let report = samples.join("AdventureWorks Sales.Report");
        let mut app = App::default();
        app.set_model(model.clone());
        app.show(analysis::run(&model, &[]).unwrap());
        let checked = app.analysis.as_ref().unwrap().output.reports.clone();
        assert_eq!(checked.len(), 1);
        assert!(
            !app.reports_changed(),
            "automatic discovery is already applied"
        );

        let mut harness = Harness::builder()
            .with_size(egui::vec2(900.0, 560.0))
            .with_context_setup(|ctx| {
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .build_eframe(|_| app);
        let rerun = |harness: &mut Harness<'_, App>| {
            let ctx = harness.ctx.clone();
            harness.state_mut().start(&ctx);
            let started = std::time::Instant::now();
            while harness.state().job.is_some() {
                assert!(started.elapsed() < std::time::Duration::from_secs(15));
                std::thread::sleep(std::time::Duration::from_millis(5));
                harness.step();
            }
        };
        harness
            .state_mut()
            .add_reports(vec![samples.join("missing.Report")]);
        assert!(harness.state().reports_changed());
        rerun(&mut harness);
        assert!(harness.state().error.is_some());
        assert!(harness.state().reports_changed());
        assert_eq!(
            harness.state().analysis.as_ref().unwrap().output.reports,
            checked
        );

        harness.state_mut().reports.clear();
        assert!(
            !harness.state().reports_changed(),
            "reverted to the scanned selection"
        );
        harness.state_mut().add_reports(vec![report, samples]);
        rerun(&mut harness);
        assert!(harness.state().error.is_none());
        assert!(!harness.state().reports_changed());
        harness.state_mut().reports.swap(0, 1);
        assert!(
            !harness.state().reports_changed(),
            "input order does not affect the scope"
        );
        harness.state_mut().reports.pop();
        assert!(harness.state().reports_changed());
    }

    /// Progress occupies the workspace once a tenant fetch starts.
    #[test]
    fn fetch_status_fits_the_workspace_without_a_second_input_panel() {
        let status = "Signed in with az login (tenant 00000000-0000-0000-0000-000000000000); \
                      resolving every downstream report of the model";
        let (_events_tx, events) = channel();
        let (answers, _answers_rx) = channel();
        let app = App {
            source: Source::Tenant,
            fetch: Some(FetchJob {
                cancelled: Arc::default(),
                preview_only: false,
                events,
                answers,
                status: status.into(),
                prompt: None,
            }),
            ..App::default()
        };
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1200.0, 740.0))
            .with_context_setup(|ctx| {
                // As eframe does for the real window: emoji and symbols.
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
                styled(ctx);
            })
            .build_eframe(|_| app);
        // A spinner repaints forever, so step rather than run to rest.
        for _ in 0..5 {
            harness.step();
        }
        let rect = harness.get_by_label(status).rect();
        assert!(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 740.0))
                .contains_rect(rect)
        );
        assert!(harness.query_all_by_label("Local files").next().is_none());
    }
}
