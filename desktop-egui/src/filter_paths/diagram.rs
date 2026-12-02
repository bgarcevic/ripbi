//! Draw each distinct table sequence as a chain. Relationships connecting the
//! same tables get separate lanes, so the join columns stay visible and clickable.

use std::collections::HashMap;

use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};
use ripbi_app::filter_paths::FilterStep;
use ripbi_core::model::CrossFilter;

mod folded;

type Pick = (usize, usize);

struct Edge<'a> {
    step: &'a FilterStep,
    pick: Pick,
    on_focus_path: bool,
}

struct Chain<'a> {
    tables: Vec<&'a str>,
    // Each hop connects two neighboring tables, and can have parallel edges.
    hops: Vec<Vec<Edge<'a>>>,
}

fn chains(paths: &[Vec<FilterStep>], focus: Option<usize>) -> Vec<Chain<'_>> {
    let mut chains = Vec::<Chain<'_>>::new();
    let mut indices = HashMap::new();
    // Draw the focused chain and its parallel joins at the top, even when its
    // original page index falls below the viewport. Picks keep their query index.
    let order = focus
        .into_iter()
        .chain((0..paths.len()).filter(|p| Some(*p) != focus));
    for p in order {
        let Some(path) = paths.get(p) else { continue };
        let Some(first) = path.first() else { continue };
        if paths.len() > super::PAGE_SIZE && focus.is_some_and(|index| p != index) {
            continue;
        }
        let tables: Vec<_> = std::iter::once(first.source.table.as_str())
            .chain(path.iter().map(|step| step.target.table.as_str()))
            .collect();
        let index = *indices.entry(tables).or_insert_with_key(|tables| {
            let index = chains.len();
            chains.push(Chain {
                tables: tables.clone(),
                hops: (0..path.len()).map(|_| Vec::new()).collect(),
            });
            index
        });
        for (i, (lanes, step)) in chains[index].hops.iter_mut().zip(path).enumerate() {
            if path.len() > 1
                && let Some(edge) = lanes.iter_mut().find(|edge| edge.step == step)
            {
                if focus == Some(p) {
                    edge.on_focus_path = true;
                    edge.pick = (p, i);
                }
            } else {
                lanes.push(Edge {
                    step,
                    pick: (p, i),
                    on_focus_path: focus == Some(p),
                });
            }
        }
    }
    chains
}

const PAD: f32 = 14.0;
const HEADER: f32 = 35.0;
const LANE: f32 = 40.0;

struct Interaction<'a> {
    selected: Option<(Pick, &'a FilterStep)>,
    focused: bool,
    picked: Option<Pick>,
    anchor: Option<Rect>,
}

pub(super) fn show(
    ui: &mut Ui,
    paths: &[Vec<FilterStep>],
    focused_path: Option<usize>,
    selected: Option<Pick>,
    selected_anchor: &mut Option<Rect>,
) -> Option<Pick> {
    let mut interaction = Interaction {
        selected: selected.and_then(|(p, i)| Some(((p, i), paths.get(p)?.get(i)?))),
        focused: focused_path.is_some(),
        picked: None,
        anchor: None,
    };
    let available = ui.available_width();
    for (index, chain) in chains(paths, focused_path).iter().enumerate() {
        ui.push_id(index, |ui| chain.draw(ui, available, &mut interaction));
    }
    *selected_anchor = interaction.anchor;
    interaction.picked
}

impl Chain<'_> {
    fn draw(&self, ui: &mut Ui, available: f32, interaction: &mut Interaction<'_>) {
        let columns = self.tables.len() as f32;
        // Intermediate tables have both incoming and outgoing column labels.
        let interior = columns - 2.0;
        let room = available - 2.0 * PAD;
        let gap = (room / (columns * 2.0 - 1.0 + interior)).clamp(96.0, 245.0);
        let unit = (room - (columns - 1.0) * gap) / (2.0 + 1.6 * interior);
        let endpoint_width = unit.clamp(120.0, 200.0);
        let middle_width = (1.6 * unit).clamp(184.0, 280.0);
        let content_width = 2.0 * endpoint_width + interior * middle_width + (columns - 1.0) * gap;
        if self.tables.len() > 5 || content_width + 2.0 * PAD > available + 0.1 {
            return folded::draw(ui, self, available, interaction);
        }
        let lanes = self.hops.iter().map(Vec::len).max().unwrap_or(1);
        let height = 2.0 * PAD + HEADER + lanes as f32 * LANE;
        let (canvas, _) = ui.allocate_exact_size(
            vec2(available.max(content_width + 2.0 * PAD), height),
            Sense::hover(),
        );
        if !ui.is_rect_visible(canvas) {
            return;
        }
        let mut x = canvas.center().x - content_width / 2.0;
        let y = canvas.top() + PAD;
        let nodes: Vec<_> = self
            .tables
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let left = i.checked_sub(1).map_or(0, |hop| self.hops[hop].len());
                let right = self.hops.get(i).map_or(0, Vec::len);
                let width = if left > 0 && right > 0 {
                    middle_width
                } else {
                    endpoint_width
                };
                let rect = Rect::from_min_size(
                    pos2(x, y),
                    vec2(width, HEADER + left.max(right) as f32 * LANE),
                );
                x += width + gap;
                table(ui, rect, name, HEADER);
                rect
            })
            .collect();

        for (hop, (edges, nodes)) in self.hops.iter().zip(nodes.windows(2)).enumerate() {
            for (lane, edge) in edges.iter().enumerate() {
                let cy = y + HEADER + (lane as f32 + 0.5) * LANE;
                let start = if hop == 0 {
                    nodes[0].left()
                } else {
                    nodes[0].center().x
                };
                let end = if hop + 1 == self.hops.len() {
                    nodes[1].right()
                } else {
                    nodes[1].center().x
                };
                let row =
                    Rect::from_min_max(pos2(start, cy - LANE / 2.0), pos2(end, cy + LANE / 2.0))
                        .shrink2(vec2(1.0, 2.0));
                if !ui.is_rect_visible(row) {
                    continue;
                }
                let (text, emphasized) = edge.button(ui, row, interaction, false);
                let from = pos2(nodes[0].right(), cy);
                let to = pos2(nodes[1].left(), cy);
                text_cell(
                    ui,
                    &edge.step.source.column,
                    Rect::from_min_max(row.left_top(), pos2(from.x, row.bottom())),
                    text,
                );
                text_cell(
                    ui,
                    &edge.step.target.column,
                    Rect::from_min_max(pos2(to.x, row.top()), row.right_bottom()),
                    text,
                );
                link(
                    ui,
                    edge.step,
                    from,
                    to,
                    if edge.step.active || emphasized {
                        text
                    } else {
                        ui.visuals().weak_text_color()
                    },
                    emphasized,
                );
            }
        }
    }
}

impl Edge<'_> {
    fn button(
        &self,
        ui: &Ui,
        row: Rect,
        interaction: &mut Interaction<'_>,
        also_hovered: bool,
    ) -> (Color32, bool) {
        let selected = interaction
            .selected
            .is_some_and(|(_, step)| self.step == step);
        if selected
            && (interaction.anchor.is_none()
                || interaction
                    .selected
                    .is_some_and(|(pick, _)| pick == self.pick))
        {
            interaction.anchor = Some(row.intersect(ui.clip_rect()));
        }
        let response = ui.interact(
            row,
            ui.scope_id().with(("relationship", self.pick)),
            Sense::click(),
        );
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, self.step)
        });
        let highlighted = response.hovered() || response.has_focus() || selected || also_hovered;
        let emphasized = highlighted || self.on_focus_path;
        let visuals = ui.visuals();
        let color = if emphasized {
            visuals.selection.stroke.color
        } else if interaction.focused {
            visuals.weak_text_color()
        } else {
            visuals.text_color()
        };
        if highlighted {
            ui.painter().rect_filled(row, 5, visuals.selection.bg_fill);
        }
        if response.has_focus() {
            ui.painter()
                .rect_stroke(row, 5, visuals.selection.stroke, StrokeKind::Inside);
        }
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(self.step.to_string())
            .clicked()
        {
            interaction.picked = Some(self.pick);
        }
        (color, emphasized)
    }
}

fn table(ui: &Ui, rect: Rect, name: &str, header_height: f32) {
    let visuals = ui.visuals();
    let painter = ui.painter();
    let border = visuals.widgets.noninteractive.bg_stroke;
    painter.rect(rect, 7, visuals.window_fill(), border, StrokeKind::Inside);
    if header_height < rect.height() {
        painter.hline(rect.x_range(), rect.top() + header_height, border);
    }
    let center = pos2(rect.left() + 16.0, rect.top() + header_height * 0.5);
    let symbol = Rect::from_center_size(center, vec2(12.0, 12.0));
    let stroke = Stroke::new(1.15, visuals.weak_text_color());
    painter.rect_stroke(symbol, 2, stroke, StrokeKind::Inside);
    painter.hline(symbol.x_range(), center.y - 2.0, stroke);
    painter.vline(center.x - 1.5, (center.y - 2.0)..=symbol.bottom(), stroke);
    let title = Rect::from_min_max(
        pos2(center.x + 5.0, rect.top()),
        pos2(rect.right(), rect.top() + header_height),
    );
    text_cell(ui, name, title, visuals.strong_text_color());
    let response = ui.interact(title, ui.scope_id().with(("table", name)), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, name));
    response.on_hover_text(name);
}

fn text_cell(ui: &Ui, text: &str, rect: Rect, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_owned(),
        FontId::proportional(14.0),
        color,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 18.0).max(0.0));
    let galley = ui.painter().layout_job(job);
    let origin = rect.left_center() + vec2(9.0, -galley.size().y / 2.0);
    ui.painter().galley(origin, galley, color);
}

fn link(ui: &Ui, step: &FilterStep, from: Pos2, to: Pos2, color: Color32, emphasized: bool) {
    let painter = ui.painter();
    let stroke = Stroke::new(if emphasized { 2.0 } else { 1.4 }, color);
    let mid = from.lerp(to, 0.5);
    let label = if step.active { "Active" } else { "Inactive" };
    let galley = painter.layout_no_wrap(label.to_string(), FontId::proportional(12.0), color);
    let sign = (to.x - from.x).signum();
    let offset = (galley.size().x * 0.5 + 6.0) * sign;
    for segment in [
        [from, mid - vec2(offset, 0.0)],
        [mid + vec2(offset, 0.0), to],
    ] {
        if step.active {
            painter.line_segment(segment, stroke);
        } else {
            painter.extend(Shape::dashed_line(&segment, stroke, 5.0, 3.0));
        }
    }
    let head = |at: Pos2, sign: f32| {
        painter.line(
            vec![at - vec2(6.0 * sign, 3.5), at, at - vec2(6.0 * sign, -3.5)],
            stroke,
        );
    };
    head(to, sign);
    if step.cross_filter == CrossFilter::Both {
        head(from, -sign);
    }
    let font = FontId::proportional(12.0);
    painter.text(
        from + vec2(7.0 * sign, -3.0),
        if sign > 0.0 {
            Align2::LEFT_BOTTOM
        } else {
            Align2::RIGHT_BOTTOM
        },
        step.source.cardinality.symbol(),
        font.clone(),
        color,
    );
    painter.text(
        to - vec2(7.0 * sign, 3.0),
        if sign > 0.0 {
            Align2::RIGHT_BOTTOM
        } else {
            Align2::LEFT_BOTTOM
        },
        step.target.cardinality.symbol(),
        font,
        color,
    );
    let origin = mid - galley.size() / 2.0;
    painter.galley(origin, galley, color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ripbi_core::{filter_paths::Endpoint, model::Cardinality};

    pub(super) fn relation(source: &str, target: &str, column: &str) -> FilterStep {
        FilterStep {
            relationship: None,
            source: Endpoint {
                table: source.into(),
                column: "Key".into(),
                cardinality: Cardinality::One,
            },
            target: Endpoint {
                table: target.into(),
                column: column.into(),
                cardinality: Cardinality::Many,
            },
            active: true,
            cross_filter: CrossFilter::Single,
        }
    }

    #[test]
    fn parallel_edges_keep_their_path_and_shared_edges_follow_the_focus() {
        let calendar = relation("Date", "Calendar", "DateKey");
        let order = relation("Calendar", "Sales", "OrderKey");
        let ship = relation("Calendar", "Sales", "ShipKey");
        let fiscal = relation("Date", "Fiscal", "DateKey");
        let posting = relation("Fiscal", "Sales", "PostingKey");
        let paths = vec![
            vec![calendar.clone(), order],
            vec![calendar, ship],
            vec![fiscal, posting],
        ];
        let graphs = chains(&paths, Some(1));

        assert_eq!(graphs.len(), 2);
        assert_eq!(graphs[0].tables, ["Date", "Calendar", "Sales"]);
        let incoming = &graphs[0].hops[0];
        assert_eq!(incoming.len(), 1);
        assert_eq!(incoming[0].pick, (1, 0));
        assert!(incoming[0].on_focus_path);
        let outgoing = &graphs[0].hops[1];
        assert_eq!(outgoing.len(), 2);
        assert_eq!(outgoing[0].pick, (1, 1));
        assert!(outgoing[0].on_focus_path);
        assert_eq!(outgoing[1].pick, (0, 1));
        assert!(!outgoing[1].on_focus_path);
        assert_eq!(graphs[1].tables, ["Date", "Fiscal", "Sales"]);
        assert_eq!(graphs[1].hops[1][0].pick, (2, 1));
    }
}
