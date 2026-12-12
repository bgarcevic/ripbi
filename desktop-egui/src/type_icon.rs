//! Small vector symbols shared by inventory rows and their detail links.
use eframe::egui::{self, Rect, Sense, Stroke, StrokeKind, vec2};

pub fn show(ui: &mut egui::Ui, kind: &str) {
    let (rect, response) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    response.on_hover_text(crate::label(kind));
    let painter = ui.painter();
    let color = crate::lineage::tint(kind);
    let stroke = Stroke::new(1.5, color);
    let pt = |x: i32, y: i32| rect.min + vec2(x as f32, y as f32);
    let line = |x, y, a, b| {
        painter.line_segment([pt(x, y), pt(a, b)], stroke);
    };
    let outline = |x, y, a, b| {
        painter.rect_stroke(
            Rect::from_min_max(pt(x, y), pt(a, b)),
            1,
            stroke,
            StrokeKind::Middle,
        );
    };
    let fill = |x, y, a, b| {
        painter.rect_filled(Rect::from_min_max(pt(x, y), pt(a, b)), 1, color);
    };
    match kind {
        "folder" => {
            line(1, 3, 6, 3);
            line(6, 3, 8, 5);
            line(8, 5, 15, 5);
            line(15, 5, 15, 13);
            line(15, 13, 1, 13);
            line(1, 13, 1, 3);
            line(1, 7, 15, 7);
        }
        "table" | "rdl_dataset" => {
            outline(1, 2, 15, 14);
            line(1, 6, 15, 6);
            line(1, 10, 15, 10);
            line(6, 6, 6, 14);
        }
        "column" | "rdl_field" => {
            outline(4, 1, 12, 15);
            fill(4, 1, 12, 5);
            line(4, 10, 12, 10);
        }
        "measure" | "report_measure" => {
            outline(3, 1, 13, 15);
            fill(5, 3, 11, 6);
            for x in [5, 9] {
                for y in [8, 11] {
                    fill(x, y, x + 2, y + 2);
                }
            }
        }
        "hierarchy" => {
            fill(5, 1, 11, 5);
            line(8, 5, 8, 8);
            line(3, 8, 13, 8);
            for x in [3, 13] {
                line(x, 8, x, 11);
                fill(x - 2, 11, x + 2, 15);
            }
        }
        "relationship" => {
            outline(1, 2, 6, 7);
            outline(10, 9, 15, 14);
            line(6, 5, 10, 5);
            line(10, 5, 10, 9);
        }
        "partition" | "rdl_source" => {
            for y in [2, 7, 12] {
                fill(2, y, 14, y + 3);
            }
        }
        "calculation_item" => {
            line(3, 2, 13, 2);
            line(3, 2, 9, 8);
            line(9, 8, 3, 14);
            line(3, 14, 13, 14);
        }
        "function" | "expression" => {
            line(5, 2, 1, 8);
            line(1, 8, 5, 14);
            line(11, 2, 15, 8);
            line(15, 8, 11, 14);
            if kind == "function" {
                line(10, 1, 6, 15);
            }
        }
        "report" => {
            outline(1, 2, 15, 14);
            line(1, 6, 15, 6);
            line(6, 6, 6, 14);
            line(9, 9, 12, 9);
            line(9, 11, 12, 11);
        }
        "page" => {
            outline(3, 1, 13, 15);
            line(6, 5, 10, 5);
            line(6, 8, 10, 8);
            line(6, 11, 9, 11);
        }
        "visual" => {
            fill(1, 9, 4, 14);
            fill(6, 2, 9, 14);
            fill(11, 5, 14, 14);
        }
        "role" => {
            painter.circle_stroke(pt(8, 5), 3.0, stroke);
            line(2, 14, 4, 10);
            line(4, 10, 12, 10);
            line(12, 10, 14, 14);
        }
        "bookmark" => {
            line(3, 2, 13, 2);
            for x in [3, 13] {
                line(x, 2, x, 14);
                line(x, 14, 8, 10);
            }
        }
        "settings" | "rdl_parameter" => {
            for (x, y) in [(5, 4), (11, 12)] {
                line(1, y, 15, y);
                fill(x - 2, y - 3, x + 2, y + 3);
            }
        }
        _ => {
            outline(2, 2, 14, 14);
        }
    }
}
