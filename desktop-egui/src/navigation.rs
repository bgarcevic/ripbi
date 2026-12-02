use eframe::egui::{self, Atom, Button, Color32, RichText, Stroke, vec2};
use ripbi_app::output::ScanOutput;

use crate::Tab;

impl Tab {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Unused => "Unused objects",
            Self::Broken => "Broken references",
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
            Self::Unused | Self::Broken | Self::Dates => "Findings",
            Self::Inventory | Self::Search | Self::Lineage | Self::FilterPaths => "Explore",
            Self::Coverage => "Scan",
        }
    }
}

const ROW_HEIGHT: f32 = 34.0;

pub(super) fn show(ui: &mut egui::Ui, tab: &mut Tab, output: &ScanOutput) {
    let muted = if ui.visuals().dark_mode {
        Color32::from_rgb(0xac, 0xb8, 0xaf)
    } else {
        Color32::from_rgb(0x56, 0x62, 0x5a)
    };
    let visuals = ui.visuals_mut();
    let accent = visuals.selection.stroke.color;
    visuals.widgets.inactive.fg_stroke.color = muted;
    visuals.widgets.hovered.fg_stroke.color = accent;
    visuals.widgets.hovered.weak_bg_fill = visuals.selection.bg_fill;
    ui.spacing_mut().button_padding = vec2(8.0, 4.0);
    ui.spacing_mut().item_spacing.y = 3.0;

    egui::ScrollArea::vertical()
        .id_salt("results-navigation")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for destinations in [
                &[Tab::Unused, Tab::Broken, Tab::Dates][..],
                &[Tab::Inventory, Tab::Search, Tab::Lineage, Tab::FilterPaths],
            ] {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(destinations[0].section())
                            .small()
                            .color(muted),
                    );
                });
                for &destination in destinations {
                    destination_button(ui, tab, destination);
                }
            }

            ui.add_space((ui.available_height() - ROW_HEIGHT).max(10.0));
            let coverage = destination_button(ui, tab, Tab::Coverage);
            if !output.skips.is_empty() {
                let center = coverage.rect.right_center() - vec2(12.0, 0.0);
                ui.painter()
                    .circle_filled(center, 3.0, crate::hue(ui, crate::Tone::Warn));
                coverage.on_hover_text(format!("Scan notices ({})", output.skips.len()));
            }
        });
}

fn destination_button(ui: &mut egui::Ui, tab: &mut Tab, destination: Tab) -> egui::Response {
    let icon_id = egui::IdSalt::new("destination-icon");
    let contents = (
        Atom::custom(icon_id, vec2(16.0, 16.0)),
        RichText::new(destination.title()).size(13.0),
        Atom::grow(),
    );
    let selected = *tab == destination;
    let button = Button::selectable(selected, contents)
        .min_size(vec2(ui.available_width(), ROW_HEIGHT))
        .corner_radius(7)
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
            7,
            Stroke::new(1.5, ui.visuals().selection.stroke.color),
            egui::StrokeKind::Inside,
        );
    }
    if response.clicked() {
        *tab = destination;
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
