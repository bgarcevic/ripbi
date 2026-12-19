use crate::{App, Tab};
use eframe::egui::{self, Atom, Button, RichText, Stroke, vec2};

impl Tab {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Unused => "Unused objects",
            Self::Cleanup => "Cleanup preview",
            Self::Broken => "Broken references",
            Self::Lint => "Lint",
            Self::Dates => "Date tables",
            Self::Inventory => "Inventory",
            Self::Search => "Search expressions",
            Self::Lineage => "Lineage",
            Self::FilterPaths => "Filter paths",
            Self::Coverage => "Scan coverage",
        }
    }

    pub(super) fn section(self) -> &'static str {
        match self {
            Self::Unused | Self::Broken | Self::Dates | Self::Lint | Self::Cleanup => "Findings",
            Self::Inventory | Self::Search | Self::Lineage | Self::FilterPaths => "Explore",
            Self::Coverage => "Scan",
        }
    }
}

const ROW_HEIGHT: f32 = 34.0;

pub(super) fn show(ui: &mut egui::Ui, app: &mut App) {
    let previous = app.tab;
    let has_model =
        app.model_paths.is_some() || app.path_job.is_some() || app.lint.resolved_model().is_some();
    let scanned = app.analysis.is_some();
    let standalone_rdl = app.model.as_deref().is_some_and(ripbi_core::ingest::is_rdl);
    if !scanned && app.job.is_some() {
        ui.disable();
    }
    let muted = ui.visuals().weak_text_color();
    let visuals = ui.visuals_mut();
    let accent = visuals.selection.stroke.color;
    visuals.widgets.inactive.fg_stroke.color = visuals.text_color();
    visuals.widgets.hovered.fg_stroke.color = accent;

    ui.spacing_mut().button_padding = vec2(8.0, 4.0);
    ui.spacing_mut().item_spacing.y = 3.0;

    egui::ScrollArea::vertical()
        .id_salt("results-navigation")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for destinations in [
                &[
                    Tab::Unused,
                    Tab::Broken,
                    Tab::Dates,
                    Tab::Lint,
                    Tab::Cleanup,
                ][..],
                &[Tab::Inventory, Tab::Search, Tab::Lineage, Tab::FilterPaths],
            ] {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        crate::theme::emphasis(destinations[0].section())
                            .size(12.0)
                            .color(muted),
                    );
                });
                if destinations[0] == Tab::Unused && !scanned {
                    let ready = app.scan_readiness(ui.ctx());
                    let button = Button::new(if standalone_rdl {
                        "Analyze reports"
                    } else {
                        "Analyze model"
                    })
                    .min_size(vec2(ui.available_width(), ROW_HEIGHT));
                    let response = ui.add_enabled(ready.is_ok(), button);
                    if let Err(reason) = ready {
                        response.on_disabled_hover_text(reason);
                    } else if response
                        .on_hover_text("Analyze the selected inputs")
                        .clicked()
                    {
                        app.start(ui.ctx());
                    }
                }
                for &destination in destinations {
                    if standalone_rdl
                        && matches!(
                            destination,
                            Tab::Dates | Tab::FilterPaths | Tab::Search | Tab::Cleanup
                        )
                    {
                        continue;
                    }
                    let enabled = scanned
                        || destination == Tab::Lint
                        || (destination == Tab::FilterPaths
                            && (has_model || app.tab == destination));
                    destination_button(ui, &mut app.tab, destination, enabled);
                }
            }

            ui.add_space((ui.available_height() - ROW_HEIGHT).max(10.0));
            let coverage = destination_button(ui, &mut app.tab, Tab::Coverage, scanned);
            if let Some(analysis) = &app.analysis
                && !analysis.output.skips.is_empty()
            {
                let center = coverage.rect.right_center() - vec2(12.0, 0.0);
                ui.painter()
                    .circle_filled(center, 3.0, crate::hue(ui, crate::Tone::Warn));
                coverage.on_hover_text(format!("Scan notices ({})", analysis.output.skips.len()));
            }
        });
    if app.tab == Tab::FilterPaths && previous != app.tab {
        app.open_filter_paths(ui.ctx());
    }
}

fn destination_button(
    ui: &mut egui::Ui,
    tab: &mut Tab,
    destination: Tab,
    enabled: bool,
) -> egui::Response {
    let response = ui
        .add_enabled_ui(enabled, |ui| destination_row(ui, *tab, destination))
        .inner;
    if response.clicked() {
        *tab = destination;
    }
    response.on_disabled_hover_text(if destination == Tab::FilterPaths {
        "Open a project with a local semantic model to explore filter paths."
    } else {
        "Run an analysis under Findings to open this view."
    })
}

fn destination_row(ui: &mut egui::Ui, tab: Tab, destination: Tab) -> egui::Response {
    let icon_id = egui::IdSalt::new("destination-icon");
    let contents = (
        Atom::custom(icon_id, vec2(16.0, 16.0)),
        if tab == destination {
            crate::theme::emphasis(destination.title())
        } else {
            RichText::new(destination.title())
        }
        .size(13.0),
        Atom::grow(),
    );
    let selected = tab == destination;
    let button = Button::selectable(selected, contents)
        .min_size(vec2(ui.available_width(), ROW_HEIGHT))
        .corner_radius(crate::theme::RADIUS)
        .gap(7.0)
        .atom_ui(ui);
    let response = &button.response;
    let color = ui
        .style()
        .interact_selectable(response, selected)
        .fg_stroke
        .color;
    if let Some(rect) = button.rect(icon_id) {
        icon(ui.painter(), rect, destination, Stroke::new(1.4, color));
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            crate::theme::RADIUS,
            Stroke::new(1.5, ui.visuals().selection.stroke.color),
            egui::StrokeKind::Inside,
        );
    }
    button.response
}

/// Draw the sidebar symbols on the same 16-point grid in both themes.
fn icon(painter: &egui::Painter, rect: egui::Rect, destination: Tab, stroke: Stroke) {
    let point = |x, y| rect.min + vec2(x, y);
    let line = |x1, y1, x2, y2| {
        painter.line_segment([point(x1, y1), point(x2, y2)], stroke);
    };
    let path = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::line(
            points.iter().map(|&(x, y)| point(x, y)).collect(),
            stroke,
        ));
    };
    let outline = |x1, y1, x2, y2, radius| {
        painter.rect_stroke(
            egui::Rect::from_min_max(point(x1, y1), point(x2, y2)),
            radius,
            stroke,
            egui::StrokeKind::Middle,
        );
    };
    let circle = |x, y, radius| {
        painter.circle_stroke(point(x, y), radius, stroke);
    };
    match destination {
        Tab::Unused => {
            line(1.5, 5.0, 8.0, 1.8);
            line(8.0, 1.8, 14.5, 5.0);
            for top in [5.0, 8.0, 11.0] {
                line(1.5, top, 8.0, top + 3.2);
                line(8.0, top + 3.2, 14.5, top);
            }
        }
        Tab::Cleanup => {
            line(2.0, 4.0, 14.0, 4.0);
            line(5.5, 2.0, 10.5, 2.0);
            path(&[(3.5, 4.0), (4.5, 14.0), (11.5, 14.0), (12.5, 4.0)]);
            line(6.5, 6.5, 6.5, 11.0);
            line(9.5, 6.5, 9.5, 11.0);
        }
        Tab::Broken => {
            path(&[
                (7.0, 4.5),
                (10.0, 1.5),
                (12.0, 1.5),
                (14.5, 4.0),
                (14.5, 6.0),
                (11.5, 9.0),
            ]);
            path(&[
                (9.0, 11.5),
                (6.0, 14.5),
                (4.0, 14.5),
                (1.5, 12.0),
                (1.5, 10.0),
                (4.5, 7.0),
            ]);
            line(2.0, 2.0, 4.5, 4.5);
            line(11.5, 11.5, 14.0, 14.0);
        }
        Tab::Lint => {
            outline(2.0, 1.5, 14.0, 14.5, 2);
            path(&[(4.0, 7.5), (7.0, 10.5), (12.0, 5.0)]);
        }
        Tab::Dates => {
            outline(2.0, 3.5, 14.0, 14.0, 2);
            line(2.0, 7.0, 14.0, 7.0);
            line(5.0, 1.5, 5.0, 5.0);
            line(11.0, 1.5, 11.0, 5.0);
            for x in [5.5, 8.0, 10.5] {
                painter.circle_filled(point(x, 10.5), 0.75, stroke.color);
            }
        }
        Tab::Inventory => {
            outline(1.5, 2.0, 14.5, 14.0, 2);
            line(2.0, 6.0, 14.0, 6.0);
            line(2.0, 10.0, 14.0, 10.0);
            line(6.0, 6.0, 6.0, 14.0);
        }
        Tab::Search => {
            circle(6.7, 6.7, 4.9);
            line(10.2, 10.2, 14.4, 14.4);
        }
        Tab::Lineage => {
            line(3.0, 4.8, 3.0, 11.2);
            line(4.6, 11.8, 11.4, 8.6);
            for (x, y) in [(3.0, 3.0), (3.0, 13.0), (13.0, 8.0)] {
                circle(x, y, 1.8);
            }
        }
        Tab::FilterPaths => {
            circle(3.0, 12.5, 1.8);
            circle(13.0, 3.5, 1.8);
            path(&[
                (4.8, 12.5),
                (10.0, 12.5),
                (10.0, 8.0),
                (6.0, 8.0),
                (6.0, 3.5),
                (11.2, 3.5),
            ]);
        }
        Tab::Coverage => {
            outline(3.0, 3.0, 13.0, 14.5, 2);
            outline(5.5, 1.5, 10.5, 4.5, 1);
            path(&[(5.5, 9.0), (7.2, 10.7), (10.8, 7.0)]);
        }
    }
}
