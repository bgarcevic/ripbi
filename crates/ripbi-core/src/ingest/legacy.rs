//! Legacy UTF-16 `Report/Layout` ingestion. References remain written names.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

use crate::Result;
use crate::dax::{self, RawRef};
use crate::identity::{FieldRef, NameKey};
use crate::ingest::{SkipKind, SkipNotice};
use crate::report::{
    Bookmark, BookmarkSection, BookmarkVisual, DatasetReference, FieldTarget, FieldWell, Filter,
    Page, Projection, ReportModel, Visual,
};

pub(super) fn load(bytes: &[u8], path: &Path, skips: &mut Vec<SkipNotice>) -> Result<ReportModel> {
    let text = super::decode_json_text(bytes, "Report/Layout")?;
    let root: Value = serde_json::from_str(&text)?;
    let mut report = ReportModel {
        kind: crate::report::ReportKind::Legacy,
        incomplete_pages: !root.get("sections").is_some_and(Value::is_array),
        name: path
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned()),
        dataset: DatasetReference::Unresolved,
        filters: filters(root.get("filters"), path, "/filters", skips),
        ..Default::default()
    };
    if let Some(sections) = root.get("sections").and_then(Value::as_array) {
        for (index, section) in sections.iter().enumerate() {
            let authored_name = section.get("name").and_then(Value::as_str);
            let page_name = authored_name
                .map(str::to_string)
                .unwrap_or_else(|| format!("section_{index}"));
            report.incomplete_pages |= !section.is_object();
            let visibility = section.get("visibility").map(Value::as_u64);
            let unknown_visibility =
                !section.is_object() || !matches!(visibility, None | Some(Some(0 | 1)));
            if unknown_visibility {
                skips.push(SkipNotice {
                    path: path.to_path_buf(),
                    location: Some(format!("/sections/{index}/visibility")),
                    kind: SkipKind::UnavailableProperty,
                    detail: "unrecognized page visibility".to_string(),
                });
            }
            let mut page = Page {
                metadata: crate::report::PageMetadata {
                    change_detection: blob(
                        section.get("config"),
                        path,
                        &format!("/sections/{index}/config"),
                        skips,
                    )
                    .as_ref()
                    .is_some_and(super::pbir::page_change_detection),
                    height: section.get("height").and_then(Value::as_u64),
                    unknown_name: authored_name.is_none(),
                    unknown_role: true,
                    unknown_visibility,
                    ..Default::default()
                },
                name: NameKey::new(&page_name),
                display_name: string(section, "displayName"),
                is_hidden: visibility == Some(Some(1)),
                filters: filters(
                    section.get("filters"),
                    path,
                    &format!("/sections/{index}/filters"),
                    skips,
                ),
                binding: None,
                visuals: Vec::new(),
            };
            if let Some(containers) = section.get("visualContainers").and_then(Value::as_array) {
                let mut layout = super::canvas::Layout::default();
                for (visual_index, container) in containers.iter().enumerate() {
                    let (visual, facts) = visual(
                        container,
                        path,
                        index,
                        visual_index,
                        skips,
                        Some(&mut layout),
                    );
                    page.metadata
                        .visual_facts
                        .insert(visual.name.clone(), facts);
                    page.visuals.push(visual);
                }
                layout.apply(section, &mut page.metadata);
            }
            report.pages.push(page);
        }
    }
    let live_pages: HashSet<NameKey> = report.pages.iter().map(|page| page.name.clone()).collect();
    if let Some(bookmarks) = root.get("bookmarks").and_then(Value::as_array) {
        for (index, entry) in bookmarks.iter().enumerate() {
            let Some(state) = blob(Some(entry), path, &format!("/bookmarks/{index}"), skips) else {
                continue;
            };
            let mut bookmark = Bookmark {
                name: NameKey::new(
                    state
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("bookmark"),
                ),
                display_name: string(&state, "displayName"),
                filters: filters(
                    state.get("filters"),
                    path,
                    &format!("/bookmarks/{index}/filters"),
                    skips,
                ),
                sections: Vec::new(),
                stale_sections: Vec::new(),
            };
            if let Some(sections) = state.get("sections").and_then(Value::as_array) {
                for section in sections {
                    let Some(name) = section.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    let saved = BookmarkSection {
                        page: NameKey::new(name),
                        filters: filters(
                            section.get("filters"),
                            path,
                            "/bookmarks/sections/filters",
                            skips,
                        ),
                        visuals: section
                            .get("visualContainers")
                            .and_then(Value::as_array)
                            .map(|visuals| {
                                visuals
                                    .iter()
                                    .enumerate()
                                    .map(|(index, item)| {
                                        let (parsed, _) = visual(item, path, 0, index, skips, None);
                                        BookmarkVisual {
                                            visual: parsed.name,
                                            wells: parsed.wells,
                                            filters: parsed.filters,
                                        }
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    };
                    if live_pages.contains(&saved.page) {
                        bookmark.sections.push(saved);
                    } else {
                        bookmark.stale_sections.push(saved);
                    }
                }
            }
            report.bookmarks.push(bookmark);
        }
    }
    Ok(report)
}

fn visual(
    container: &Value,
    path: &Path,
    page_index: usize,
    index: usize,
    skips: &mut Vec<SkipNotice>,
    layout: Option<&mut super::canvas::Layout>,
) -> (Visual, crate::report::VisualFacts) {
    let location = format!("/sections/{page_index}/visualContainers/{index}");
    let config = blob(
        container.get("config"),
        path,
        &format!("{location}/config"),
        skips,
    )
    .unwrap_or(Value::Null);
    let inner = config.get("singleVisual").unwrap_or(&Value::Null);
    let query = blob(
        container.get("query"),
        path,
        &format!("{location}/query"),
        skips,
    )
    .unwrap_or(Value::Null);
    let transforms = blob(
        container.get("dataTransforms"),
        path,
        &format!("{location}/dataTransforms"),
        skips,
    )
    .unwrap_or(Value::Null);
    let name = container
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| config.get("name").and_then(Value::as_str))
        .map(str::to_string)
        .unwrap_or_else(|| format!("visual_{index}"));
    let mut source_aliases = aliases(inner.get("prototypeQuery"));
    if source_aliases.is_empty() {
        let nested = query.pointer("/Commands/0/SemanticQueryDataShapeCommand/Query");
        source_aliases = aliases(nested);
    }
    let mut targets = Vec::new();
    collect_targets(&config, &source_aliases, &mut targets);
    collect_targets(&query, &source_aliases, &mut targets);
    collect_targets(&transforms, &source_aliases, &mut targets);
    let mut calculations = crate::report::VisualCalculations::default();
    collect_visual_calculations(container, &mut targets, &mut calculations);
    collect_visual_calculations(&config, &mut targets, &mut calculations);
    collect_visual_calculations(&query, &mut targets, &mut calculations);
    collect_visual_calculations(&transforms, &mut targets, &mut calculations);
    let mut unique = HashSet::new();
    targets.retain(|target| unique.insert(target.clone()));
    let wells = vec![FieldWell {
        role: "Values".to_string(),
        projections: targets
            .into_iter()
            .map(|target| Projection {
                target,
                query_ref: None,
                active: true,
            })
            .collect(),
    }];
    let filters = filters(
        container.get("filters"),
        path,
        &format!("{location}/filters"),
        skips,
    );
    let mut sorts = Vec::new();
    if let Some(order) = inner.get("prototypeQuery").and_then(|q| q.get("OrderBy")) {
        collect_targets(order, &source_aliases, &mut sorts);
    }
    let mut conditional_formatting = Vec::new();
    if let Some(objects) = inner.get("objects") {
        collect_targets(objects, &source_aliases, &mut conditional_formatting);
    }
    let visual_type = inner
        .get("visualType")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if !config.is_null() && !known_visual_type(visual_type) {
        skips.push(SkipNotice {
            path: path.to_path_buf(),
            location: Some(format!("{location}/config/singleVisual/visualType")),
            kind: SkipKind::UnknownObject,
            detail: format!(
                "unrecognized legacy visual type '{visual_type}'; field references were retained"
            ),
        });
    }
    let mut facts = super::aggregations::legacy(inner, &query);
    facts.is_group =
        config.get("singleVisualGroup").is_some() || container.get("visualGroup").is_some();
    if let Some(layout) = layout {
        let parent = config
            .get("parentGroupName")
            .or_else(|| container.get("parentGroupName"));
        layout.add(&NameKey::new(&name), container, parent, facts.is_group);
    }
    (
        Visual {
            name: NameKey::new(&name),
            visual_type: visual_type.to_string(),
            calculations,
            title: super::pbir::visual_title(inner.get("vcObjects")),
            wells,
            filters,
            sorts,
            conditional_formatting,
            alt_text: Vec::new(),
            tooltip_page: None,
        },
        facts,
    )
}

/// Power BI's built-in `visualType` names, as the Layout writes them (the
/// matrix is `pivotTable`). Anything else is a custom visual or a newer type:
/// its fields are still read, with a notice.
const BUILT_IN_VISUALS: &[&str] = &[
    "actionButton",
    "advancedSlicerVisual",
    "aiNarratives",
    "areaChart",
    "azureMap",
    "barChart",
    "basicShape",
    "bookmarkNavigator",
    "card",
    "cardVisual",
    "clusteredBarChart",
    "clusteredColumnChart",
    "columnChart",
    "comboChart",
    "decompositionTreeVisual",
    "donutChart",
    "filledMap",
    "funnel",
    "gauge",
    "hundredPercentStackedAreaChart",
    "hundredPercentStackedBarChart",
    "hundredPercentStackedColumnChart",
    "image",
    "keyDriversVisual",
    "kpi",
    "lineChart",
    "lineClusteredColumnComboChart",
    "lineStackedColumnComboChart",
    "listSlicer",
    "map",
    "matrix",
    "multiRowCard",
    "pageNavigator",
    "pieChart",
    "pivotTable",
    "pythonVisual",
    "qnaVisual",
    "ribbonChart",
    "scatterChart",
    "scriptVisual",
    "shape",
    "shapeMap",
    "slicer",
    "stackedAreaChart",
    "stackedBarChart",
    "stackedColumnChart",
    "table",
    "tableEx",
    "textSlicer",
    "textbox",
    "treemap",
    "waterfallChart",
];

fn known_visual_type(name: &str) -> bool {
    BUILT_IN_VISUALS.contains(&name)
}

fn filters(
    value: Option<&Value>,
    path: &Path,
    location: &str,
    skips: &mut Vec<SkipNotice>,
) -> Vec<Filter> {
    let Some(value) = blob(value, path, location, skips) else {
        return Vec::new();
    };
    let entries = value
        .as_array()
        .or_else(|| value.get("filters").and_then(Value::as_array));
    let Some(entries) = entries else {
        return Vec::new();
    };
    entries
        .iter()
        .map(|entry| {
            let mut refs = Vec::new();
            collect_targets(entry, &HashMap::new(), &mut refs);
            let target = if refs.is_empty() {
                None
            } else {
                Some(refs.remove(0))
            };
            Filter {
                name: string(entry, "name").map(NameKey::new),
                target,
                references: refs,
                ..Default::default()
            }
        })
        .collect()
}

fn blob(
    value: Option<&Value>,
    path: &Path,
    location: &str,
    skips: &mut Vec<SkipNotice>,
) -> Option<Value> {
    let value = value?;
    if let Some(text) = value.as_str() {
        match serde_json::from_str(text) {
            Ok(parsed) => Some(parsed),
            Err(error) => {
                skips.push(SkipNotice {
                    path: path.to_path_buf(),
                    location: Some(location.to_string()),
                    kind: SkipKind::MalformedValue,
                    detail: format!("stringified JSON could not be parsed: {error}"),
                });
                None
            }
        }
    } else {
        Some(value.clone())
    }
}

fn aliases(query: Option<&Value>) -> HashMap<String, String> {
    query
        .and_then(|query| query.get("From"))
        .and_then(Value::as_array)
        .map(|from| {
            from.iter()
                .filter_map(|source| Some((string(source, "Name")?, string(source, "Entity")?)))
                .collect()
        })
        .unwrap_or_default()
}

fn collect_targets(
    value: &Value,
    aliases: &HashMap<String, String>,
    targets: &mut Vec<FieldTarget>,
) {
    if let Some(items) = value.as_array() {
        for item in items {
            collect_targets(item, aliases, targets);
        }
        return;
    }
    let Some(object) = value.as_object() else {
        if let Some(text) = value.as_str() {
            if (text.starts_with('{') || text.starts_with('['))
                && let Ok(nested) = serde_json::from_str::<Value>(text)
            {
                collect_targets(&nested, aliases, targets);
            }
            for raw in dax::references(text) {
                if let RawRef::Field { table, name, .. } = raw {
                    targets.push(written(table, name));
                }
            }
        }
        return;
    };
    // Hierarchy bindings carry no `Property`, so the name-based matching
    // below never sees them; they are structured like PBIR's.
    if let Some(level) = object.get("HierarchyLevel") {
        if let Some(target) = hierarchy_level(level, aliases) {
            targets.push(target);
            return;
        }
    } else if let Some(hierarchy) = object.get("Hierarchy")
        && let Some(name) = hierarchy.get("Hierarchy").and_then(Value::as_str)
    {
        let table = hierarchy
            .get("Expression")
            .and_then(|source| source_table(source, aliases));
        targets.push(written(table, name));
        return;
    }
    if let (Some(entity), Some(property)) = (
        object.get("Entity").and_then(Value::as_str),
        object.get("Property").and_then(Value::as_str),
    ) {
        targets.push(written(Some(entity), property));
    }
    if let Some(property) = object.get("Property").and_then(Value::as_str)
        && let Some(source) = value
            .get("Expression")
            .and_then(|expression| expression.get("SourceRef"))
    {
        targets.push(written(source_ref_table(source, aliases), property));
    }
    if let Some(query_ref) = object.get("queryRef").and_then(Value::as_str)
        && let Some((table, field)) = query_ref.rsplit_once('.')
    {
        targets.push(written(Some(table.trim_matches('\'')), field));
    }
    for child in object.values() {
        collect_targets(child, aliases, targets);
    }
}

/// A `HierarchyLevel` binding (`Expression` → `Hierarchy` → table source,
/// plus `Level`). `None` when it is too malformed to structure; the caller's
/// walk then keeps whatever names it can still find.
fn hierarchy_level(level: &Value, aliases: &HashMap<String, String>) -> Option<FieldTarget> {
    let hierarchy = level.get("Expression")?.get("Hierarchy")?;
    let name = hierarchy.get("Hierarchy")?.as_str()?;
    let source = hierarchy.get("Expression");
    let table = source.and_then(|source| source_table(source, aliases))?;
    let variation = source.and_then(|source| source.get("PropertyVariationSource"));
    let variation_key = |key: &str| {
        variation
            .and_then(|variation| variation.get(key))
            .and_then(Value::as_str)
            .map(NameKey::new)
    };
    Some(FieldTarget::HierarchyLevel {
        table: NameKey::new(table),
        hierarchy: NameKey::new(name),
        level: NameKey::new(level.get("Level")?.as_str()?),
        via_column: variation_key("Property"),
        via_variation: variation_key("Name"),
    })
}

/// A hierarchy's table source: a `SourceRef`, or the base table under a date
/// variation's `PropertyVariationSource`.
fn source_table<'a>(source: &'a Value, aliases: &'a HashMap<String, String>) -> Option<&'a str> {
    match source.get("SourceRef") {
        Some(source) => source_ref_table(source, aliases),
        None => source_table(
            source.get("PropertyVariationSource")?.get("Expression")?,
            aliases,
        ),
    }
}

/// A `SourceRef`'s table: `Entity` directly, or `Source` through the query's
/// `From` aliases.
fn source_ref_table<'a>(
    source: &'a Value,
    aliases: &'a HashMap<String, String>,
) -> Option<&'a str> {
    source.get("Entity").and_then(Value::as_str).or_else(|| {
        source
            .get("Source")
            .and_then(Value::as_str)
            .and_then(|alias| aliases.get(alias).map(String::as_str))
    })
}

fn collect_visual_calculations(
    value: &Value,
    targets: &mut Vec<FieldTarget>,
    calculations: &mut crate::report::VisualCalculations,
) {
    match value {
        Value::Array(items) => {
            for item in items {
                collect_visual_calculations(item, targets, calculations);
            }
        }
        Value::Object(object) => {
            for calc in object
                .get("visualCalculations")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .chain(object.get("NativeVisualCalculation"))
            {
                if let (Some(name), Some(expr)) = (
                    calc.get("Name").and_then(Value::as_str),
                    calc.get("Expression").and_then(Value::as_str),
                ) && calc
                    .get("Language")
                    .and_then(Value::as_str)
                    .is_none_or(|s| s.eq_ignore_ascii_case("dax"))
                {
                    let pair = (name.to_owned(), expr.to_owned());
                    if !calculations.expressions.contains(&pair) {
                        calculations.expressions.push(pair);
                    }
                }
            }
            if object.get("Name").and_then(Value::as_str).is_some()
                && let Some(expression) = object.get("Expression").and_then(Value::as_str)
            {
                for raw in dax::references(expression) {
                    if let RawRef::Field { table, name, .. } = raw {
                        targets.push(written(table, name));
                    }
                }
            }
            for child in object.values() {
                collect_visual_calculations(child, targets, calculations);
            }
        }
        _ => {}
    }
}

fn written(table: Option<&str>, name: &str) -> FieldTarget {
    FieldTarget::Written(FieldRef {
        table: table.map(NameKey::new),
        name: NameKey::new(name),
    })
}

fn string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::known_visual_type;

    #[test]
    fn built_in_visuals_are_known_by_their_layout_names() {
        for name in [
            "pivotTable",
            "shape",
            "hundredPercentStackedColumnChart",
            "kpi",
        ] {
            assert!(known_visual_type(name), "{name}");
        }
        assert!(!known_visual_type("futureVisual"));
    }
}
