//! Resolve positions only after reading all containers. Groups can follow
//! their children in the file, be nested, or have a broken parent chain.
use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::NameKey;
use crate::report::{CanvasBounds, PageMetadata};

struct Position {
    x: f64,
    y: f64,
    size: Option<[f64; 2]>,
    parent: Option<NameKey>,
    group: bool,
}

impl Position {
    fn read(pos: &Value, parent: Option<&Value>, group: bool) -> Option<Self> {
        let parent = match parent {
            None | Some(Value::Null) => None,
            Some(name) => Some(NameKey::new(name.as_str()?)),
        };
        Some(Self {
            x: pos.get("x")?.as_f64()?,
            y: pos.get("y")?.as_f64()?,
            size: dimensions(pos),
            parent,
            group,
        })
    }
}

fn dimensions(value: &Value) -> Option<[f64; 2]> {
    Some([
        value.get("width")?.as_f64()?,
        value.get("height")?.as_f64()?,
    ])
}

#[derive(Default)]
pub(super) struct Layout(HashMap<NameKey, Option<Position>>);

impl Layout {
    pub(super) fn add(&mut self, name: &NameKey, pos: &Value, parent: Option<&Value>, group: bool) {
        self.0
            .entry(name.clone())
            .and_modify(|v| *v = None)
            .or_insert_with(|| Position::read(pos, parent, group));
    }

    pub(super) fn apply(&self, page: &Value, metadata: &mut PageMetadata) {
        let Some(canvas) = dimensions(page) else {
            return;
        };
        for (id, facts) in &mut metadata.visual_facts {
            facts.bounds = self.resolve(id, canvas);
        }
    }

    fn resolve(&self, name: &NameKey, canvas: [f64; 2]) -> Option<CanvasBounds> {
        let pos = self.0.get(name)?.as_ref()?;
        if pos.group {
            return None;
        }
        let [width, height] = pos.size?;
        let (mut x, mut y) = (pos.x, pos.y);
        let mut next = pos.parent.as_ref();
        let mut seen = HashSet::new();
        while let Some(id) = next {
            let group = self.0.get(id)?.as_ref()?;
            if !group.group || !seen.insert(id) {
                return None;
            }
            x += group.x;
            y += group.y;
            next = group.parent.as_ref();
        }
        CanvasBounds::new([x, y, width, height], canvas)
    }
}
