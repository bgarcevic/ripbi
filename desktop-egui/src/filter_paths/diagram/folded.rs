//! Wrap long table chains in reading order. At a row boundary a real relationship
//! runs down to the next table; its arrow, cardinalities and hit target stay intact.
use super::{Chain, Edge, Interaction, PAD, link, table};
use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2,
};
use ripbi_app::filter_paths::FilterStep;
use ripbi_core::model::CrossFilter;

const MIN_CARD: f32 = 112.0;
const MIN_LINK: f32 = 126.0;
const EDGE_PITCH: f32 = 55.0;
const TURN_PITCH: f32 = 42.0;

/// One rect per table, in path order, relative to the canvas.
struct Layout {
    nodes: Vec<Rect>,
    columns: usize,
    height: f32,
}

impl Layout {
    fn new(chain: &Chain<'_>, width: f32) -> Self {
        let n = chain.tables.len();
        let pad = PAD.min(width * 0.05);
        let room = (width - 2.0 * pad).max(1.0);
        let capacity = ((room + MIN_LINK) / (MIN_CARD + MIN_LINK))
            .floor()
            .clamp(1.0, 4.0) as usize;
        let columns = n.div_ceil(n.div_ceil(capacity));
        // A single column leaves space beside its vertical arrows for their labels.
        let card = if columns == 1 {
            (room * 0.58).clamp(1.0, 192.0)
        } else {
            ((room - (columns - 1) as f32 * MIN_LINK) / columns as f32).clamp(MIN_CARD, 178.0)
        };
        let gap = if columns == 1 {
            0.0
        } else {
            ((room - columns as f32 * card) / (columns - 1) as f32).min(260.0)
        };
        let grid_width = card * columns as f32 + gap * (columns - 1) as f32;
        let left = if columns == 1 {
            pad
        } else {
            (width - grid_width) * 0.5
        };
        let mut y = pad;
        let mut nodes = Vec::with_capacity(n);
        for row_start in (0..n).step_by(columns) {
            let end = (row_start + columns).min(n);
            let lanes = chain.hops[row_start..end - 1]
                .iter()
                .map(Vec::len)
                .max()
                .unwrap_or(1);
            let h = 39.0 + lanes.saturating_sub(1) as f32 * EDGE_PITCH;
            let reverse = (row_start / columns) % 2 == 1;
            for local in 0..end - row_start {
                let col = if reverse { columns - 1 - local } else { local };
                nodes.push(Rect::from_min_size(
                    pos2(left + col as f32 * (card + gap), y),
                    vec2(card, h),
                ));
            }
            y += h;
            if end < n {
                y += 8.0 + TURN_PITCH * chain.hops[end - 1].len() as f32;
            }
        }
        Self {
            nodes,
            columns,
            height: y + pad,
        }
    }
}

pub(super) fn draw(ui: &mut Ui, chain: &Chain<'_>, width: f32, interaction: &mut Interaction<'_>) {
    let layout = Layout::new(chain, width);
    let (canvas, _) = ui.allocate_exact_size(vec2(width, layout.height), Sense::hover());
    if !ui.is_rect_visible(canvas) {
        return;
    }
    for (rect, name) in layout.nodes.iter().zip(&chain.tables) {
        let rect = rect.translate(canvas.min.to_vec2());
        if ui.is_rect_visible(rect) {
            table(ui, rect, name, rect.height());
        }
    }
    for (hop, edges) in chain.hops.iter().enumerate() {
        let nodes =
            [layout.nodes[hop], layout.nodes[hop + 1]].map(|r| r.translate(canvas.min.to_vec2()));
        for (i, edge) in edges.iter().enumerate() {
            let lane = i as f32 - (edges.len() - 1) as f32 / 2.0;
            if (hop + 1) % layout.columns == 0 {
                edge.turn(ui, canvas, nodes, lane, edges.len(), interaction);
            } else {
                edge.across(ui, nodes, lane, interaction);
            }
        }
    }
}

impl Edge<'_> {
    fn across(&self, ui: &Ui, [from, to]: [Rect; 2], lane: f32, interaction: &mut Interaction<'_>) {
        let cy = from.center().y + lane * EDGE_PITCH;
        let rightwards = from.left() < to.left();
        let a = pos2(
            if rightwards {
                from.right()
            } else {
                from.left()
            },
            cy,
        );
        let b = pos2(if rightwards { to.left() } else { to.right() }, cy);
        let hit = Rect::from_two_pos(a, b).expand2(vec2(-1.0, EDGE_PITCH * 0.5 - 1.0));
        if !ui.is_rect_visible(hit) {
            return;
        }
        let (color, emphasized) = self.button(ui, hit, interaction, false);
        let source = &self.step.source.column;
        let target = &self.step.target.column;
        if source == target {
            caption_text(
                ui,
                hit.translate(vec2(0.0, -13.0)),
                source,
                Align2::CENTER_CENTER,
                13.0,
                color,
            );
            link(
                ui,
                self.step,
                a + vec2(0.0, 7.0),
                b + vec2(0.0, 7.0),
                color,
                emphasized,
            );
        } else {
            let (start, end) = if rightwards {
                (Align2::LEFT_CENTER, Align2::RIGHT_CENTER)
            } else {
                (Align2::RIGHT_CENTER, Align2::LEFT_CENTER)
            };
            caption_text(
                ui,
                hit.translate(vec2(0.0, -18.0)),
                source,
                start,
                13.0,
                color,
            );
            link(ui, self.step, a, b, color, emphasized);
            caption_text(ui, hit.translate(vec2(0.0, 17.0)), target, end, 13.0, color);
        }
    }

    fn turn(
        &self,
        ui: &Ui,
        canvas: Rect,
        [from, to]: [Rect; 2],
        lane: f32,
        count: usize,
        interaction: &mut Interaction<'_>,
    ) {
        let center_x = from.center().x;
        let spacing = (from.width() / count as f32).min(32.0);
        let x = center_x + lane * spacing;
        let stem = Rect::from_min_max(
            pos2(x - 0.45 * spacing, from.bottom()),
            pos2(x + 0.45 * spacing, to.top()),
        );
        if !ui.is_rect_visible(stem) {
            return;
        }
        let stem_hit = ui
            .interact(
                stem,
                ui.scope_id().with(("turn-stem", self.pick)),
                Sense::click() - Sense::FOCUSABLE,
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(self.step.to_string());
        let label = if self.step.source.column == self.step.target.column {
            std::borrow::Cow::Borrowed(self.step.source.column.as_str())
        } else {
            std::borrow::Cow::Owned(format!(
                "{} → {}",
                self.step.source.column, self.step.target.column
            ))
        };
        // At the right edge captions grow leftwards and vice versa. With parallel
        // arrows, keep their caption targets separate and all stems clickable.
        let left_side = center_x > canvas.center().x;
        let gutter = (count - 1) as f32 * spacing * 0.5 + 12.0;
        let label_width = (ui
            .painter()
            .layout_no_wrap(
                label.to_string(),
                FontId::proportional(13.0),
                ui.visuals().text_color(),
            )
            .size()
            .x
            + 12.0)
            .clamp(62.0, 310.0);
        let (l, r, align) = if left_side {
            let right = center_x - gutter;
            (
                (right - label_width).max(canvas.left() + 2.0),
                right,
                Align2::RIGHT_CENTER,
            )
        } else {
            let left = center_x + gutter;
            (
                left,
                (left + label_width).min(canvas.right() - 2.0),
                Align2::LEFT_CENTER,
            )
        };
        let cy = (from.bottom() + to.top()) * 0.5 + lane * TURN_PITCH;
        let caption = Rect::from_center_size(
            pos2((l + r) * 0.5, cy),
            vec2((r - l).max(0.0), TURN_PITCH - 4.0),
        );
        let (color, emphasized) = self.button(ui, caption, interaction, stem_hit.hovered());
        if stem_hit.clicked() {
            interaction.picked = Some(self.pick);
        }
        caption_text(
            ui,
            caption.translate(vec2(0.0, -8.0)),
            &label,
            align,
            13.0,
            color,
        );
        let state = if self.step.active {
            "Active"
        } else {
            "Inactive"
        };
        caption_text(
            ui,
            caption.translate(vec2(0.0, 8.0)),
            state,
            align,
            12.0,
            color,
        );
        vertical_link(
            ui,
            self.step,
            pos2(x, from.bottom()),
            pos2(x, to.top()),
            color,
            emphasized,
        );
    }
}

fn caption_text(ui: &Ui, rect: Rect, text: &str, align: Align2, size: f32, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_owned(),
        FontId::proportional(size),
        color,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 10.0).max(0.0));
    let galley = ui.painter().layout_job(job);
    let origin = align
        .align_size_within_rect(galley.size(), rect.shrink2(vec2(5.0, 0.0)))
        .min;
    ui.painter().galley(origin, galley, color);
}

fn vertical_link(
    ui: &Ui,
    step: &FilterStep,
    from: Pos2,
    to: Pos2,
    color: Color32,
    emphasized: bool,
) {
    let painter = ui.painter();
    let stroke = Stroke::new(if emphasized { 2.0 } else { 1.4 }, color);
    if step.active {
        painter.line_segment([from, to], stroke);
    } else {
        painter.extend(Shape::dashed_line(&[from, to], stroke, 5.0, 3.0));
    }
    for (at, direction) in [(to, 1.0), (from, -1.0)] {
        if at == from && step.cross_filter != CrossFilter::Both {
            continue;
        }
        painter.line(
            vec![
                at - vec2(3.5, 6.0 * direction),
                at,
                at - vec2(-3.5, 6.0 * direction),
            ],
            stroke,
        );
    }
    let font = FontId::proportional(12.0);
    painter.text(
        from + vec2(6.0, 3.0),
        Align2::LEFT_TOP,
        step.source.cardinality.symbol(),
        font.clone(),
        color,
    );
    painter.text(
        to + vec2(6.0, -3.0),
        Align2::LEFT_BOTTOM,
        step.target.cardinality.symbol(),
        font,
        color,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter_paths::diagram::{chains, tests::relation};

    #[test]
    fn wrapped_rows_keep_adjacent_tables_connected_and_parallel_turns_separate() {
        let names = ["A", "B", "C", "D", "E", "F", "G"];
        let path: Vec<_> = names
            .windows(2)
            .map(|pair| relation(pair[0], pair[1], "Key"))
            .collect();
        let mut alternative = path.clone();
        alternative[2] = relation("C", "D", "Other key");
        let paths = [path, alternative];
        let groups = chains(&paths, None);
        let layout = Layout::new(&groups[0], 780.0);
        assert_eq!(layout.columns, 3);
        let nodes = &layout.nodes;
        assert!(
            nodes
                .iter()
                .all(|rect| rect.left() >= 0.0 && rect.right() <= 780.0)
        );
        assert!(nodes[1].left() > nodes[0].right() && nodes[4].right() < nodes[3].left());
        assert_eq!(nodes[2].center().x, nodes[3].center().x);
        assert!(nodes[3].top() - nodes[2].bottom() >= 2.0 * TURN_PITCH);
        assert_eq!(nodes[5].center().x, nodes[6].center().x);
    }
}
