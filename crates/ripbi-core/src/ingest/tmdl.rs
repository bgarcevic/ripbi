//! TMDL semantic-model parsing: a `definition/` folder into a
//! [`TabularDatabase`].
//!
//! Parsing is two stages. Stage one scans each `.tmdl` file into a generic node
//! tree ([`Node`]): tab-depth nesting, `key: value` properties, bare flags,
//! object headers, and multi-line expression blocks — with no knowledge of what
//! the objects mean. Stage two pattern-matches known descriptors into the AST.
//! Anything the AST does not carry is either on the curated ignore list
//! ([`IGNORED_KEYS`], deliberately unmodeled metadata, silent) or reported as a
//! [`SkipNotice`] (unexpected drift). Only a file whose lines cannot be parsed
//! into a tree at all fails with [`Error::Tmdl`]; a malformed *object* is a
//! notice, never a failed run.

mod catalog;
mod catalog_extra;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::identity::{NameKey, ObjectId, fold_name};
use crate::ingest::{SkipKind, SkipNotice, SourceLocation};
use crate::m::refs::has_native_query_call;
use crate::model::{
    CalculationGroup, CalculationItem, Calendar, Column, ColumnKind, ColumnPermission, Function,
    Hierarchy, HierarchyLevel, HierarchyRef, Kpi, Measure, MetadataPermission,
    ParameterValuesColumn, Partition, PartitionMode, PartitionSource, RefreshPolicy, Relationship,
    Role, SecurityFilter, SharedExpression, Table, TablePermission, TabularDatabase, Variation,
};
use crate::{Error, Result};

/// Keys this crate deliberately does not model, skipped silently wherever they
/// appear — Tier 1 of the drift policy in `docs/formats.md`. Everything here is
/// metadata that cannot consume a model object, so skipping it cannot cause a
/// false "unused" finding. Anything unknown *off* this list is reported as a
/// skip notice instead.
const IGNORED_KEYS: &[&str] = &[
    // Universal metadata
    "lineageTag",
    "sourceLineageTag",
    "changedProperty",
    "description",
    "annotation",
    // map_measure reads ChangeDetectionMetadata before this ignore list. The dynamic M
    // parameter binding marker (`ParameterMetadata` with kind 1 on a column)
    // is the anonymous half of that binding — the authoritative half is the
    // parameter expression's `parameterValuesColumn`, modeled in
    // `map_expression`. Other `ParameterMetadata` shapes mark field
    // parameters (kind 2) and what-if parameters (version 0); they keep
    // their objects alive through ordinary DAX references.
    "extendedProperty",
    // Column metadata
    "dataType",
    "isNullable",
    "formatString",
    "summarizeBy",
    "sourceProviderType",
    "dataCategory",
    "isNameInferred",
    "isDataTypeInferred",
    "isUnique",
    "isDefaultImage",
    "isAvailableInMdx",
    "keepUniqueRows",
    "tableDetailPosition",
    // Measure and table metadata
    "displayFolder",
    "excludeFromModelRefresh",
    // Engine-only table visibility flag on the auto date/time machinery; the
    // machinery itself is identified by its `__PBI_*DateTable` annotations and
    // the name prefixes, so this flag carries nothing the AST needs.
    "showAsVariationsOnly",
    // Model and database metadata
    "culture",
    "sourceQueryCulture",
    "defaultPowerBIDataSourceVersion",
    "discourageImplicitMeasures",
    "dataAccessOptions",
    "valueFilterBehavior",
    "compatibilityLevel",
    // Fabric exports carry these beside `compatibilityLevel` on `database`:
    // the item's service id, the serialization mode (`powerBI`), and the
    // user interface language LCID. Opaque metadata — no liveness meaning.
    "compatibilityMode",
    "id",
    "language",
    "createOrReplace",
    "retainDataTillForceCalculate",
    // Power Query query groups: declared as blocks in model.tmdl (handled by
    // the object match there) and assigned to expressions and partitions as a
    // property. Purely organizational metadata — no liveness meaning.
    "queryGroup",
    // Cultures (the cultures/ folder is never read; keys kept for stray uses)
    "cultureInfo",
    "linguisticMetadata",
    "contentType",
    // Calculation groups
    "precedence",
    // Roles
    "modelPermission",
    // Relationships
    "joinOnDateBehavior",
    "hideArrows",
    "reliability",
    // Hierarchies and levels
    "ordinal",
    // Calendars (the group's time unit names no column, so it binds no
    // liveness; the canonical spelling carries it as the group's `=` value)
    "timeUnit",
    // KPIs
    "statusGraphic",
];

/// Refresh-policy keys that name no model object — the policy type's own
/// scalars: periods, granularities, offsets. Tier 1 of the drift policy, same
/// rationale as `IGNORED_KEYS`: skipping them cannot cause a false "unused"
/// finding. The policy's two expression properties (`sourceExpression`,
/// `pollingExpression`) are deliberately *not* here — they are modeled, in
/// `map_refresh_policy`.
const REFRESH_POLICY_IGNORED_KEYS: &[&str] = &[
    "incrementalGranularity",
    "incrementalPeriods",
    "incrementalPeriodsOffset",
    "rollingWindowGranularity",
    "rollingWindowPeriods",
];

/// Object descriptors that must carry a name after the descriptor. A file
/// where one does not is malformed TMDL, not drift.
const NAMED_DESCRIPTORS: &[&str] = &[
    "annotation",
    "calculationItem",
    "calendar",
    "column",
    "columnPermission",
    "dataSource",
    "expression",
    "extendedProperty",
    "function",
    "hierarchy",
    "level",
    "measure",
    "model",
    "partition",
    "perspective",
    "relationship",
    "role",
    "table",
    "tablePermission",
    "variation",
];

/// Parses a semantic model's `definition/` folder into a [`TabularDatabase`].
///
/// Files are processed in a fixed order (database, model, relationships,
/// expressions, `tables/`, `roles/`, then anything else) so notices come out
/// deterministic. Tables are ordered by `model.tmdl`'s `ref table` directives,
/// with unreferenced table files appended in file-name order.
pub(super) fn load_database(
    definition: &Path,
    name: Option<String>,
    skips: &mut Vec<SkipNotice>,
    lint: bool,
) -> Result<TabularDatabase> {
    let mut loader = Loader::new(name, lint);

    for (file_name, path, is_dir) in &sorted_entries(definition)? {
        if *is_dir {
            match file_name.as_str() {
                "tables" => loader.load_tables_dir(path, skips)?,
                "roles" => loader.load_roles_dir(path, skips)?,
                "dataSources" | "perspectives" if lint => {
                    for (name, entry, folder) in sorted_entries(path)? {
                        if !folder && name.ends_with(".tmdl") {
                            loader.load_extra_tmdl(&entry, skips)?;
                        }
                    }
                }
                "cultures" | "perspectives" => {}
                other => notice(
                    skips,
                    path,
                    None,
                    SkipKind::UnknownObject,
                    format!("unknown directory '{other}' in definition/"),
                ),
            }
            continue;
        }
        match file_name.as_str() {
            "database.tmdl" => loader.load_database_tmdl(path, skips)?,
            "model.tmdl" => loader.load_model_tmdl(path, skips)?,
            "relationships.tmdl" => loader.load_relationships_tmdl(path, skips)?,
            "expressions.tmdl" => loader.load_expressions_tmdl(path, skips)?,
            file_name if file_name.ends_with(".tmdl") => loader.load_extra_tmdl(path, skips)?,
            other => notice(
                skips,
                path,
                None,
                SkipKind::UnknownObject,
                format!("unexpected file '{other}' in definition/"),
            ),
        }
    }

    Ok(loader.finish(definition, skips))
}

/// Declaration sites of every object a `definition/` folder declares, in file
/// order (issue #142). Reads the same files [`load_database`] reads and
/// tokenizes them the same way, but keeps only each object header's line;
/// drift is [`load_database`]'s to report, so notices are discarded here.
pub(super) fn source_locations(definition: &Path) -> Result<Vec<SourceLocation>> {
    let mut files: Vec<PathBuf> = Vec::new();
    for (file_name, path, is_dir) in sorted_entries(definition)? {
        if is_dir {
            if matches!(file_name.as_str(), "tables" | "roles") {
                files.extend(
                    sorted_entries(&path)?
                        .into_iter()
                        .filter(|(name, _, is_dir)| !is_dir && name.ends_with(".tmdl"))
                        .map(|(_, path, _)| path),
                );
            }
        } else if file_name.ends_with(".tmdl") {
            files.push(path);
        }
    }

    let mut locations = Locations::default();
    let mut discarded = Vec::new();
    for path in &files {
        for root in &parse_file(path, &mut discarded, false)? {
            locations.root(root, path, &mut discarded);
        }
    }
    Ok(locations.found)
}

/// [`source_locations`]' accumulator: first declaration wins.
#[derive(Default)]
struct Locations {
    found: Vec<SourceLocation>,
    seen: HashSet<ObjectId>,
}

impl Locations {
    fn add(&mut self, id: ObjectId, path: &Path, line: usize) {
        if self.seen.insert(id.clone()) {
            self.found.push(SourceLocation {
                id,
                path: path.to_path_buf(),
                line,
            });
        }
    }

    fn root(&mut self, root: &Node, path: &Path, discarded: &mut Vec<SkipNotice>) {
        let name = || NameKey::new(unquote(root.name.as_deref().unwrap_or_default()));
        match root.key.as_str() {
            "table" => self.table(root, path),
            "relationship" => {
                if let Some(relationship) = map_relationship(root, path, discarded) {
                    let id = ObjectId::Relationship {
                        from_table: NameKey::new(&relationship.from_table),
                        from_column: NameKey::new(&relationship.from_column),
                        to_table: NameKey::new(&relationship.to_table),
                        to_column: NameKey::new(&relationship.to_column),
                    };
                    self.add(id, path, root.line);
                }
            }
            "role" => self.add(ObjectId::Role { role: name() }, path, root.line),
            "expression" => self.add(ObjectId::Expression { name: name() }, path, root.line),
            "function" => self.add(ObjectId::Function { name: name() }, path, root.line),
            _ => {}
        }
    }

    fn table(&mut self, node: &Node, path: &Path) {
        let table = NameKey::new(unquote(node.name.as_deref().unwrap_or_default()));
        self.add(
            ObjectId::Table {
                table: table.clone(),
            },
            path,
            node.line,
        );
        for child in &node.children {
            let name = || NameKey::new(unquote(child.name.as_deref().unwrap_or_default()));
            let table = table.clone();
            let id = match child.key.as_str() {
                "measure" => ObjectId::Measure {
                    table,
                    measure: name(),
                },
                "column" => ObjectId::Column {
                    table,
                    column: name(),
                },
                "hierarchy" => ObjectId::Hierarchy {
                    table,
                    hierarchy: name(),
                },
                "partition" => ObjectId::Partition {
                    table,
                    partition: name(),
                },
                "calculationGroup" => {
                    for item in child
                        .children
                        .iter()
                        .filter(|item| item.key == "calculationItem")
                    {
                        let item_name =
                            NameKey::new(unquote(item.name.as_deref().unwrap_or_default()));
                        self.add(
                            ObjectId::CalculationItem {
                                table: table.clone(),
                                item: item_name,
                            },
                            path,
                            item.line,
                        );
                    }
                    continue;
                }
                _ => continue,
            };
            self.add(id, path, child.line);
        }
    }
}

/// Accumulates parsed objects across files and assembles the final ordering.
struct Loader {
    lint: bool,
    database: TabularDatabase,
    /// Tables pending ordering; `model.tmdl`'s refs decide their final order.
    tables: Vec<Table>,
    seen_tables: HashSet<String>,
    table_refs: Vec<(String, usize)>,
    model_tmdl: Option<PathBuf>,
}

impl Loader {
    fn roots(&mut self, path: &Path, skips: &mut Vec<SkipNotice>) -> Result<Vec<Node>> {
        let nodes = parse_file(path, skips, self.lint)?;
        if self.lint {
            catalog::capture(&mut self.database, &nodes, path, skips);
        }
        Ok(nodes)
    }

    fn new(name: Option<String>, lint: bool) -> Self {
        Self {
            lint,
            database: TabularDatabase {
                name,
                ..Default::default()
            },
            tables: Vec::new(),
            seen_tables: HashSet::new(),
            table_refs: Vec::new(),
            model_tmdl: None,
        }
    }

    fn load_database_tmdl(&mut self, path: &Path, skips: &mut Vec<SkipNotice>) -> Result<()> {
        for root in &self.roots(path, skips)? {
            match root.key.as_str() {
                "database" => {
                    for child in &root.children {
                        if child.key == "compatibilityLevel" {
                            if self.lint {
                                self.database.compatibility_level =
                                    child.text().and_then(|s| s.parse().ok());
                            }
                            continue;
                        }
                        if is_ignored(child) {
                            continue;
                        }
                        notice(
                            skips,
                            path,
                            Some(child.line),
                            SkipKind::UnknownProperty,
                            format!("unknown property '{}' on database", child.key),
                        );
                    }
                }
                "annotation" | "extendedProperty" => {}
                other => notice(
                    skips,
                    path,
                    Some(root.line),
                    SkipKind::UnknownObject,
                    format!("'{other}' does not belong in database.tmdl"),
                ),
            }
        }
        Ok(())
    }

    fn load_model_tmdl(&mut self, path: &Path, skips: &mut Vec<SkipNotice>) -> Result<()> {
        self.model_tmdl = Some(path.to_path_buf());
        let roots = self.roots(path, skips)?;
        // Power BI serializes model annotations at the file root. An
        // explicitly nested model annotation is also owned by the model.
        let model_children = roots
            .iter()
            .filter(|root| root.key == "model")
            .flat_map(|root| root.children.iter());
        self.database.bpa_ignored_rules =
            bpa_ignores(roots.iter().chain(model_children), path, "model", skips);
        for root in &roots {
            match root.key.as_str() {
                "model" => {
                    for child in &root.children {
                        if child.key == "defaultMode" {
                            self.database.default_mode =
                                PartitionMode::from_metadata(child.text().unwrap_or_default());
                            continue;
                        }
                        if is_ignored(child) {
                            continue;
                        }
                        notice(
                            skips,
                            path,
                            Some(child.line),
                            SkipKind::UnknownProperty,
                            format!("unknown property '{}' on model", child.key),
                        );
                    }
                }
                "ref" => match root.name.as_deref() {
                    Some("table") => {
                        let referenced = root.tail.as_deref().map(unquote).unwrap_or_default();
                        self.table_refs.push((referenced, root.line));
                    }
                    // Expression, culture, role, and perspective refs are
                    // valid directives whose order this crate does not need.
                    Some("cultureInfo") | Some("expression") | Some("role")
                    | Some("perspective") => {}
                    other => notice(
                        skips,
                        path,
                        Some(root.line),
                        SkipKind::UnknownObject,
                        format!("unknown ref type '{other:?}' in model.tmdl"),
                    ),
                },
                // TMDL permits objects to live in model.tmdl; rare, but legal.
                "table" => self.add_table(path, root.line, map_table(root, path, skips), skips),
                "relationship" => self.add_relationship(root, path, skips),
                "role" => self.database.roles.push(map_role(root, path, skips)),
                "expression" => self
                    .database
                    .expressions
                    .push(map_expression(root, path, skips)),
                "function" => self
                    .database
                    .functions
                    .push(map_function(root, path, skips)),
                "annotation" | "extendedProperty" | "dataSource" | "perspective" => {}
                // Query groups are declared here in real models; the crate
                // neither models nor needs them.
                "queryGroup" => {}
                other => notice(
                    skips,
                    path,
                    Some(root.line),
                    SkipKind::UnknownObject,
                    format!("unknown object '{other}' in model.tmdl"),
                ),
            }
        }
        Ok(())
    }

    fn load_relationships_tmdl(&mut self, path: &Path, skips: &mut Vec<SkipNotice>) -> Result<()> {
        for root in &self.roots(path, skips)? {
            match root.key.as_str() {
                "relationship" => self.add_relationship(root, path, skips),
                "annotation" | "extendedProperty" => {}
                other => notice(
                    skips,
                    path,
                    Some(root.line),
                    SkipKind::UnknownObject,
                    format!("'{other}' does not belong in relationships.tmdl"),
                ),
            }
        }
        Ok(())
    }

    fn load_expressions_tmdl(&mut self, path: &Path, skips: &mut Vec<SkipNotice>) -> Result<()> {
        for root in &self.roots(path, skips)? {
            match root.key.as_str() {
                "expression" => self
                    .database
                    .expressions
                    .push(map_expression(root, path, skips)),
                "function" => self
                    .database
                    .functions
                    .push(map_function(root, path, skips)),
                "annotation" | "extendedProperty" => {}
                other => notice(
                    skips,
                    path,
                    Some(root.line),
                    SkipKind::UnknownObject,
                    format!("'{other}' does not belong in expressions.tmdl"),
                ),
            }
        }
        Ok(())
    }

    fn load_extra_tmdl(&mut self, path: &Path, skips: &mut Vec<SkipNotice>) -> Result<()> {
        // A .tmdl file this crate does not know by name: known objects are
        // still mapped (TMDL allows any object in any file); anything else is
        // drift worth a notice.
        for root in &self.roots(path, skips)? {
            match root.key.as_str() {
                "table" => self.add_table(path, root.line, map_table(root, path, skips), skips),
                "relationship" => self.add_relationship(root, path, skips),
                "role" => self.database.roles.push(map_role(root, path, skips)),
                "expression" => self
                    .database
                    .expressions
                    .push(map_expression(root, path, skips)),
                "function" => self
                    .database
                    .functions
                    .push(map_function(root, path, skips)),
                "annotation" | "extendedProperty" | "dataSource" | "perspective" => {}
                other => notice(
                    skips,
                    path,
                    Some(root.line),
                    SkipKind::UnknownObject,
                    format!("unknown object '{other}'"),
                ),
            }
        }
        Ok(())
    }

    fn load_tables_dir(&mut self, dir: &Path, skips: &mut Vec<SkipNotice>) -> Result<()> {
        for (file_name, path, is_dir) in sorted_entries(dir)? {
            if is_dir {
                notice(
                    skips,
                    &path,
                    None,
                    SkipKind::UnknownObject,
                    format!("unexpected directory '{file_name}' in tables/"),
                );
                continue;
            }
            if !file_name.ends_with(".tmdl") {
                notice(
                    skips,
                    &path,
                    None,
                    SkipKind::UnknownObject,
                    format!("unexpected file '{file_name}' in tables/"),
                );
                continue;
            }
            for root in &self.roots(&path, skips)? {
                match root.key.as_str() {
                    "table" => {
                        self.add_table(&path, root.line, map_table(root, &path, skips), skips)
                    }
                    "annotation" | "extendedProperty" => {}
                    other => notice(
                        skips,
                        &path,
                        Some(root.line),
                        SkipKind::UnknownObject,
                        format!("'{other}' does not belong in a table file"),
                    ),
                }
            }
        }
        Ok(())
    }

    fn load_roles_dir(&mut self, dir: &Path, skips: &mut Vec<SkipNotice>) -> Result<()> {
        for (file_name, path, is_dir) in sorted_entries(dir)? {
            if is_dir {
                notice(
                    skips,
                    &path,
                    None,
                    SkipKind::UnknownObject,
                    format!("unexpected directory '{file_name}' in roles/"),
                );
                continue;
            }
            if !file_name.ends_with(".tmdl") {
                notice(
                    skips,
                    &path,
                    None,
                    SkipKind::UnknownObject,
                    format!("unexpected file '{file_name}' in roles/"),
                );
                continue;
            }
            for root in &self.roots(&path, skips)? {
                match root.key.as_str() {
                    "role" => self.database.roles.push(map_role(root, &path, skips)),
                    "annotation" | "extendedProperty" => {}
                    other => notice(
                        skips,
                        &path,
                        Some(root.line),
                        SkipKind::UnknownObject,
                        format!("'{other}' does not belong in a role file"),
                    ),
                }
            }
        }
        Ok(())
    }

    fn add_table(&mut self, path: &Path, line: usize, table: Table, skips: &mut Vec<SkipNotice>) {
        if self.seen_tables.insert(fold_name(&table.name)) {
            self.tables.push(table);
        } else {
            notice(
                skips,
                path,
                Some(line),
                SkipKind::MalformedValue,
                format!("duplicate table '{}'", table.name),
            );
        }
    }

    fn add_relationship(&mut self, root: &Node, path: &Path, skips: &mut Vec<SkipNotice>) {
        if let Some(relationship) = map_relationship(root, path, skips) {
            self.database.relationships.push(relationship);
        }
    }

    /// Applies `ref table` ordering and appends unreferenced tables in
    /// file-name order, noticing references with no matching file.
    fn finish(mut self, definition: &Path, skips: &mut Vec<SkipNotice>) -> TabularDatabase {
        let folded: Vec<String> = self.tables.iter().map(|t| fold_name(&t.name)).collect();
        let mut slots: Vec<Option<Table>> = self.tables.drain(..).map(Some).collect();

        for (reference, line) in &self.table_refs {
            let wanted = fold_name(reference);
            let mut found = None;
            for (index, slot) in slots.iter().enumerate() {
                if slot.is_some() && folded[index] == wanted {
                    found = Some(index);
                    break;
                }
            }
            match found {
                Some(index) => {
                    if let Some(table) = slots[index].take() {
                        self.database.tables.push(table);
                    }
                }
                None => notice(
                    skips,
                    self.model_tmdl.as_deref().unwrap_or(definition),
                    Some(*line),
                    SkipKind::UnknownObject,
                    format!("ref table '{reference}' has no matching table definition"),
                ),
            }
        }
        for table in slots.into_iter().flatten() {
            self.database.tables.push(table);
        }
        self.database
    }
}

/// A directory listing sorted by file name, as `(name, path, is_dir)`.
fn sorted_entries(dir: &Path) -> Result<Vec<(String, PathBuf, bool)>> {
    let mut entries: Vec<(String, PathBuf, bool)> = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let name = entry.file_name();
        if !is_dir && name == ".DS_Store" {
            continue;
        }
        entries.push((name.to_string_lossy().into_owned(), entry.path(), is_dir));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(entries)
}

/// Reads and parses one `.tmdl` file into its root nodes.
fn parse_file(path: &Path, skips: &mut Vec<SkipNotice>, descriptions: bool) -> Result<Vec<Node>> {
    let text = fs::read_to_string(path)?;
    let nodes = parse_document(&text, path, skips, descriptions)?;
    validate(&nodes, path)?;
    Ok(nodes)
}

// --- Stage 1: the generic node tree -----------------------------------------

/// One parsed TMDL line, owning the lines nested beneath it by tab depth.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Node {
    /// First token: an object descriptor (`table`) or a property key
    /// (`dataType`).
    key: String,
    description: Option<String>,
    /// The name after the descriptor, as written (quotes kept).
    name: Option<String>,
    /// Leftover text after the name, as written — `ref table`'s target.
    tail: Option<String>,
    /// The value after `:` or `=`, or a captured multi-line block.
    value: NodeValue,
    /// 1-based line number the node started on.
    line: usize,
    /// Lines nested beneath this one by tab depth.
    children: Vec<Node>,
}

impl Node {
    /// The node's text value, inline or block — `None` for flags and nameless
    /// headers.
    fn text(&self) -> Option<&str> {
        match &self.value {
            NodeValue::Inline(text) | NodeValue::Block(text) => Some(text),
            NodeValue::None => None,
        }
    }
}

/// A node's value: nothing, a single-line value, or a dedented multi-line
/// block captured after a bare `=`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum NodeValue {
    /// A bare flag (`isHidden`) or a nameless header (`calculationGroup`).
    #[default]
    None,
    /// `key: value`, `key = value`, or `descriptor name = inline`.
    Inline(String),
    /// A multi-line block following `key =` / `descriptor name =`, dedented by
    /// its own first line's depth, blank lines inside preserved.
    Block(String),
}

/// Parses a TMDL document into its root nodes.
///
/// Every non-blank, non-`///` line becomes a node; nesting follows tab depth.
/// A line indented with spaces is placed by its descriptor or skipped, with a
/// notice either way (see [`TreeBuilder::place_spaced`]). Fails only when a
/// line cannot be tokenized at all.
fn parse_document(
    text: &str,
    path: &Path,
    skips: &mut Vec<SkipNotice>,
    descriptions: bool,
) -> Result<Vec<Node>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let mut builder = TreeBuilder {
        roots: Vec::new(),
        stack: Vec::new(),
        block: None,
    };
    builder.run(&lines, path, skips, descriptions)?;
    Ok(builder.roots)
}

/// Stack-based tree builder. The stack holds open nodes; a node is attached to
/// its parent when the parent closes (is popped), so children land in source
/// order. While a multi-line block is open, its lines are consumed raw and the
/// stack is guaranteed untouched, so the block's opener is always the top.
struct TreeBuilder {
    roots: Vec<Node>,
    stack: Vec<(usize, Node)>,
    block: Option<Block>,
}

/// An open multi-line expression. Desktop can put the first line of the
/// expression on the opener itself (`prefix`).
struct Block {
    /// Minimum (tabs, additional spaces) for a non-blank body line.
    min_indent: (usize, usize),
    /// Strip at most the first body line's tab count from each unfenced line.
    dedent_tabs: usize,
    body: Vec<String>,
    prefix: Option<String>,
    fenced: bool,
}

/// Where [`TreeBuilder::place_spaced`] puts a line indented with spaces.
enum Placement {
    /// Its tab depth is already where it belongs.
    Unchanged,
    /// Read it at this depth instead.
    At(usize),
    /// Skip it.
    Unplaceable,
}

/// The TMDL verbatim-expression delimiter.
const FENCE: &str = "```";

impl TreeBuilder {
    fn run(
        &mut self,
        lines: &[&str],
        path: &Path,
        skips: &mut Vec<SkipNotice>,
        descriptions: bool,
    ) -> Result<()> {
        for (index, raw) in lines.iter().enumerate() {
            let mut depth = tab_depth(raw);

            let absorbed = match self.block.as_mut() {
                // A fenced block takes every line verbatim up to its closing
                // fence. A non-blank line at or above the opener's depth means
                // the fence was never closed: end the block there rather than
                // swallow the rest of the file.
                Some(block) if block.fenced => {
                    if raw.trim() == FENCE {
                        self.close_block();
                        continue;
                    }
                    let inside =
                        raw.trim().is_empty() || indent_with_spaces(raw, depth) >= block.min_indent;
                    if inside {
                        block.body.push((*raw).to_string());
                    }
                    inside
                }
                // Trailing blank lines are trimmed on close.
                Some(block) if raw.trim().is_empty() => {
                    block.body.push(String::new());
                    true
                }
                Some(block) if indent_with_spaces(raw, depth) >= block.min_indent => {
                    block
                        .body
                        .push(raw[depth.min(block.dedent_tabs)..].to_string());
                    true
                }
                _ => false,
            };
            if absorbed {
                continue;
            }
            if self.block.is_some() {
                self.close_block();
            }

            let content = raw[depth..].trim_start();
            if content.is_empty() || content.starts_with("///") {
                continue;
            }

            let line = tokenize(content).map_err(|malformed| {
                Error::Tmdl(format!(
                    "{}: line {}: {malformed}",
                    path.display(),
                    index + 1
                ))
            })?;
            let node = Node {
                key: line.key.to_string(),
                description: if descriptions {
                    let mut docs: Vec<_> = lines[..index]
                        .iter()
                        .rev()
                        .map_while(|line| line.trim_start().strip_prefix("///"))
                        .map(str::trim_start)
                        .collect();
                    docs.reverse();
                    (!docs.is_empty()).then(|| docs.join("\n"))
                } else {
                    None
                },
                name: line.name.map(str::to_string),
                tail: line.tail.map(str::to_string),
                value: match line.value {
                    Some(value) => NodeValue::Inline(value.to_string()),
                    None => NodeValue::None,
                },
                line: index + 1,
                children: Vec::new(),
            };

            // An indent that starts with a space makes the tab depth
            // meaningless (spaces after the tabs are content, as before). Left
            // as is, a hand-edited `    measure X = 1` would become a root
            // that swallows the rest of its table.
            if raw.starts_with(' ') {
                match self.place_spaced(&node.key, depth) {
                    Placement::Unchanged => {}
                    Placement::At(placed) => {
                        notice(
                            skips,
                            path,
                            Some(index + 1),
                            SkipKind::MalformedValue,
                            format!(
                                "'{}' is indented with spaces (TMDL indents with tabs); \
                                 read at tab depth {placed}",
                                node.key
                            ),
                        );
                        depth = placed;
                    }
                    Placement::Unplaceable => {
                        notice(
                            skips,
                            path,
                            Some(index + 1),
                            SkipKind::UnknownObject,
                            format!(
                                "'{}' is indented with spaces (TMDL indents with tabs) \
                                 and could not be placed; line skipped",
                                node.key
                            ),
                        );
                        continue;
                    }
                }
            }

            if line.equals_form {
                let value = line.value.unwrap_or_default();
                // A partition source has no child properties. It can use spaces
                // beyond the opener's tabs for any line of its body (#223).
                let source_min_indent = (line.key == "source" && line.name.is_none()).then(|| {
                    let (tabs, spaces) = indent_with_spaces(raw, depth);
                    (tabs, spaces + 1)
                });
                // `key = ```` opens a verbatim block ending at a ```` ``` ````
                // line (TMDL spec); `key = ```text```` is verbatim inline.
                if value.trim_end() == FENCE {
                    self.open(node, depth);
                    self.block = Some(Block {
                        min_indent: source_min_indent.unwrap_or((depth + 1, 0)),
                        dedent_tabs: 0,
                        body: Vec::new(),
                        prefix: None,
                        fenced: true,
                    });
                    continue;
                }
                if let Some(inner) = value
                    .trim_end()
                    .strip_prefix(FENCE)
                    .and_then(|rest| rest.strip_suffix(FENCE))
                {
                    let mut node = node;
                    node.value = NodeValue::Inline(inner.to_string());
                    self.open(node, depth);
                    continue;
                }

                // Object headers grow an expression block in two ways:
                //
                // 1. `key =` with nothing after it — the whole value is the
                //    following, deeper-indented block. Its first line fixes the
                //    block's indent, and the block ends at the first non-blank
                //    line above that, which is how a sibling property at
                //    depth+1 (a measure's formatString) closes the expression.
                //
                // 2. `key = start` where the expression continues below the
                //    property level (deeper than depth+1) — multi-line DAX
                //    whose first line sits on the header itself.
                let continuation = !value.is_empty();
                let next = lines[index + 1..]
                    .iter()
                    .find(|probe| !probe.trim().is_empty());
                if let Some(next) = next {
                    let indent = tab_depth(next);
                    let opening_indent =
                        source_min_indent.unwrap_or((depth + 1 + usize::from(continuation), 0));
                    if indent_with_spaces(next, indent) >= opening_indent {
                        let prefix = continuation.then(|| value.to_string());
                        self.open(node, depth);
                        self.block = Some(Block {
                            min_indent: source_min_indent.unwrap_or((indent, 0)),
                            dedent_tabs: indent,
                            body: Vec::new(),
                            prefix,
                            fenced: false,
                        });
                        continue;
                    }
                }
                // No block follows: the inline value (possibly empty) stands.
            }

            self.open(node, depth);
        }

        if self.block.is_some() {
            self.close_block();
        }
        while let Some((_, node)) = self.stack.pop() {
            self.attach(node);
        }
        Ok(())
    }

    /// Where a line indented with spaces belongs. Its tab depth is untrustworthy,
    /// so an object descriptor is placed by the schema instead: a root object
    /// at depth 0, a table member one level under the nearest open table, and
    /// so on. A line whose tab depth already matches that stays silent. Any
    /// other line (a property, an unknown key, or a member with no open parent)
    /// cannot be placed without guessing an indent width, so it is skipped
    /// alone rather than being allowed to restructure the lines after it.
    fn place_spaced(&self, key: &str, depth: usize) -> Placement {
        const ROOTS: &[&str] = &[
            "table",
            "role",
            "relationship",
            "expression",
            "function",
            "model",
            "database",
        ];
        let parents: &[&str] = match key {
            _ if ROOTS.contains(&key) => {
                return if depth == 0 {
                    Placement::Unchanged
                } else {
                    Placement::At(0)
                };
            }
            "measure" | "column" | "hierarchy" | "partition" | "calculationGroup" | "calendar"
            | "refreshPolicy" => &["table"],
            "level" => &["hierarchy"],
            "calculationItem" => &["calculationGroup"],
            "kpi" => &["measure"],
            "variation" => &["column"],
            "tablePermission" => &["role"],
            "columnPermission" => &["tablePermission", "role"],
            _ => {
                return if self.stack.is_empty() && depth == 0 {
                    Placement::Unchanged
                } else {
                    Placement::Unplaceable
                };
            }
        };
        match self
            .stack
            .iter()
            .rev()
            .find(|(_, open)| parents.contains(&open.key.as_str()))
        {
            Some((parent, _)) if parent + 1 == depth => Placement::Unchanged,
            Some((parent, _)) => Placement::At(parent + 1),
            None => Placement::Unplaceable,
        }
    }

    /// Pushes a node at `depth`, closing everything at or above that depth.
    fn open(&mut self, node: Node, depth: usize) {
        while self.stack.last().is_some_and(|(open, _)| *open >= depth) {
            let Some((_, popped)) = self.stack.pop() else {
                break;
            };
            self.attach(popped);
        }
        self.stack.push((depth, node));
    }

    fn attach(&mut self, node: Node) {
        match self.stack.last_mut() {
            Some((_, parent)) => parent.children.push(node),
            None => self.roots.push(node),
        }
    }

    /// Finishes the open block, trimming trailing blank lines, and stores its
    /// body — prefixed by the opener line's own value, when it had one — as
    /// the opener's value.
    fn close_block(&mut self) {
        let Some(block) = self.block.take() else {
            return;
        };
        if block.fenced {
            if let Some((_, node)) = self.stack.last_mut() {
                node.value = NodeValue::Block(dedent_verbatim(&block.body));
            }
            return;
        }
        let mut body = block.body;
        while body.last().is_some_and(String::is_empty) {
            body.pop();
        }
        if let Some((_, node)) = self.stack.last_mut() {
            node.value = match block.prefix {
                Some(prefix) => NodeValue::Block(format!("{prefix}\n{}", body.join("\n"))),
                None => NodeValue::Block(body.join("\n")),
            };
        }
    }
}

/// Joins a fenced block's raw lines, removing the tab indent they share
/// (whitespace-only lines don't set it) and nothing else: leading and trailing
/// blank lines, spaces, and trailing whitespace are all part of the expression.
fn dedent_verbatim(lines: &[String]) -> String {
    let indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| tab_depth(line))
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|line| &line[tab_depth(line).min(indent)..])
        .collect::<Vec<_>>()
        .join("\n")
}

/// Leading tab count. TMDL is tab-indented; spaces after the tabs belong to
/// the line's content.
fn tab_depth(line: &str) -> usize {
    line.bytes().take_while(|b| *b == b'\t').count()
}

/// Compare structural tabs first, then any additional spaces at that tab depth.
fn indent_with_spaces(line: &str, tabs: usize) -> (usize, usize) {
    (
        tabs,
        line[tabs..].bytes().take_while(|b| *b == b' ').count(),
    )
}

/// One tokenized line, borrowing the content it was parsed from.
struct Line<'a> {
    key: &'a str,
    name: Option<&'a str>,
    tail: Option<&'a str>,
    value: Option<&'a str>,
    /// Whether the value came after `=` (expressions, raw values) rather than
    /// `:` (single-line scalars) — only `=` values can grow blocks.
    equals_form: bool,
}

/// Tokenizes one line: `key`, optional `name` (quoted or bare), then a
/// `key: value` property, a `key = value` raw property or expression header, a
/// leftover tail (`ref table X`), or nothing (a flag).
fn tokenize(content: &str) -> std::result::Result<Line<'_>, String> {
    let key_end = content
        .find(|c: char| c.is_whitespace() || c == ':' || c == '=')
        .unwrap_or(content.len());
    let key = &content[..key_end];
    if key.is_empty() {
        return Err(format!("unparsable line {content:?}"));
    }
    let rest = content[key_end..].trim_start();

    let (name, rest) = read_name(rest);
    let rest = rest.trim_start();

    if let Some(value) = rest.strip_prefix(':') {
        return Ok(Line {
            key,
            name,
            tail: None,
            value: Some(value.trim_start()),
            equals_form: false,
        });
    }
    if let Some(value) = rest.strip_prefix('=') {
        return Ok(Line {
            key,
            name,
            tail: None,
            value: Some(value.trim_start()),
            equals_form: true,
        });
    }
    if !rest.is_empty() {
        return Ok(Line {
            key,
            name,
            tail: Some(rest.trim_end()),
            value: None,
            equals_form: false,
        });
    }
    Ok(Line {
        key,
        name,
        tail: None,
        value: None,
        equals_form: false,
    })
}

/// Reads the optional name after the key: a quoted identifier (kept with its
/// quotes, `''` escapes intact) or a bare word ending at whitespace, `:`, or
/// `=`.
fn read_name(rest: &str) -> (Option<&str>, &str) {
    if let Some(quoted) = rest.strip_prefix('\'') {
        let bytes = quoted.as_bytes();
        let mut cursor = 0;
        while cursor < quoted.len() {
            if bytes[cursor] == b'\'' {
                if bytes.get(cursor + 1) == Some(&b'\'') {
                    cursor += 2;
                    continue;
                }
                // `cursor` indexes the closing quote inside `quoted`; +2 in
                // `rest` covers that quote plus the opening one.
                let end = cursor + 2;
                return (Some(&rest[..end]), &rest[end..]);
            }
            cursor += 1;
        }
        // Unterminated quote: treat the whole rest as the name.
        return (Some(rest), "");
    }
    if rest.is_empty() || rest.starts_with(':') || rest.starts_with('=') {
        return (None, rest);
    }
    let end = rest
        .find(|c: char| c.is_whitespace() || c == ':' || c == '=')
        .unwrap_or(rest.len());
    (Some(&rest[..end]), &rest[end..])
}

/// Rejects descriptors that lost their required name — broken TMDL, not drift.
///
/// A descriptor with a *value* is a property that happens to share the name
/// (`column: X` on a hierarchy level), so only flag-shaped nodes — no value,
/// no name — can be a header that lost its name.
fn validate(nodes: &[Node], path: &Path) -> Result<()> {
    for node in nodes {
        if NAMED_DESCRIPTORS.contains(&node.key.as_str())
            && node.name.is_none()
            && node.value == NodeValue::None
        {
            return Err(Error::Tmdl(format!(
                "{}: line {}: '{}' requires a name",
                path.display(),
                node.line,
                node.key
            )));
        }
        if node.key == "ref" && (node.name.is_none() || node.tail.is_none()) {
            return Err(Error::Tmdl(format!(
                "{}: line {}: ref requires a type and a target",
                path.display(),
                node.line
            )));
        }
        validate(&node.children, path)?;
    }
    Ok(())
}

// --- Stage 2: AST mapping ----------------------------------------------------

/// Records one skip.
fn notice(
    skips: &mut Vec<SkipNotice>,
    path: &Path,
    line: Option<usize>,
    kind: SkipKind,
    detail: String,
) {
    skips.push(SkipNotice {
        path: path.to_path_buf(),
        location: line.map(|line| format!("line {line}")),
        kind,
        detail,
    });
}

/// Whether a node's key is deliberately unmodeled metadata (Tier 1).
fn is_ignored(node: &Node) -> bool {
    IGNORED_KEYS.contains(&node.key.as_str())
}

/// The reason of a [`KEEP_ANNOTATION`](crate::model::KEEP_ANNOTATION) node
/// (`annotation ripbi_keep = reason`), or `None` for any other node. A bare
/// `annotation ripbi_keep` or an empty value still keeps: the reason is
/// documentation, the annotation is the declaration.
fn keep_reason(node: &Node) -> Option<String> {
    let name = unquote(node.name.as_deref()?);
    (node.key == "annotation" && crate::model::is_keep_annotation(&name))
        .then(|| node.text().unwrap_or_default().trim().to_string())
}

fn bpa_ignores<'a>(
    nodes: impl Iterator<Item = &'a Node>,
    path: &Path,
    owner: &str,
    skips: &mut Vec<SkipNotice>,
) -> Vec<String> {
    let selected = nodes
        .filter(|node| node.key == "annotation")
        .filter_map(|node| {
            let priority = super::bpa::priority(node.name.as_deref()?.trim_matches('\''))?;
            Some((priority, node))
        })
        .max_by_key(|(priority, _)| *priority);
    selected.map_or_else(Vec::new, |(_, node)| {
        super::bpa::decode(
            node.text().unwrap_or_default(),
            path,
            format!("line {}", node.line),
            owner,
            skips,
        )
    })
}

/// Unquotes a TMDL identifier: `'Sales Order'` → `Sales Order`, `''` → `'`.
/// Unquoted names pass through unchanged.
fn unquote(name: &str) -> String {
    let Some(inner) = name.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) else {
        return name.to_string();
    };
    inner.replace("''", "'")
}

/// Parses a column reference: `Table.Column`, `'Quoted Table'.Column`,
/// `'Quoted Table'.'Quoted Column'`, or a bare (possibly quoted) `Column` —
/// the same-table form used by `sortByColumn`. Returns `(table, column)` with
/// the table absent for the bare form; `None` when nothing parses.
fn parse_column_ref(text: &str) -> Option<(Option<String>, String)> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix('\'') {
        let bytes = rest.as_bytes();
        let mut cursor = 0;
        while cursor < rest.len() {
            if bytes[cursor] == b'\'' {
                if bytes.get(cursor + 1) == Some(&b'\'') {
                    cursor += 2;
                    continue;
                }
                let remainder = &rest[cursor + 1..];
                if !remainder.starts_with('.') {
                    // No member access after the quotes: a bare quoted name,
                    // the same-table form (sortByColumn and friends).
                    return (!rest[..cursor].is_empty()).then(|| (None, unquote(text)));
                }
                let table = rest[..cursor].replace("''", "'");
                return Some((Some(table), unquote(&remainder[1..])));
            }
            cursor += 1;
        }
        return None;
    }
    if let Some((table, column)) = text.split_once('.') {
        return Some((Some(table.to_string()), unquote(column)));
    }
    (!text.is_empty()).then(|| (None, unquote(text)))
}

/// Parses `true`/`false`; anything else is drift the caller notices.
fn parse_bool(value: Option<&str>) -> Option<bool> {
    match value {
        Some("true") => Some(true),
        Some("false") => Some(false),
        _ => None,
    }
}

fn lineage_tags(node: &Node) -> crate::model::LineageTags {
    let get = |key| {
        node.children
            .iter()
            .find(|c| c.key == key)
            .and_then(Node::text)
            .map(unquote)
            .filter(|s| !s.is_empty())
    };
    crate::model::LineageTags {
        tag: get("lineageTag"),
        source: get("sourceLineageTag"),
    }
}

fn map_table(node: &Node, path: &Path, skips: &mut Vec<SkipNotice>) -> Table {
    let name = unquote(node.name.as_deref().unwrap_or_default());
    let mut table = Table {
        lineage: lineage_tags(node),
        bpa_ignored_rules: bpa_ignores(node.children.iter(), path, &name, skips),
        name,
        ..Default::default()
    };
    for child in &node.children {
        // Annotations are otherwise-uninteresting metadata, but these two name
        // the auto date/time machinery and map straight onto Table flags — the
        // same facts VertiPaq Analyzer exposes as IsLocalDateTable and
        // IsTemplateDateTable.
        if let Some(reason) = keep_reason(child) {
            table.keep = Some(reason);
            continue;
        }
        if child.key == "annotation" {
            if let (Some(name), Some("true")) = (child.name.as_deref(), child.text()) {
                match name {
                    "__PBI_LocalDateTable" => table.is_local_date_table = true,
                    "__PBI_TemplateDateTable" => table.is_template_date_table = true,
                    _ => {}
                }
            }
            continue;
        }
        if is_ignored(child) {
            continue;
        }
        match child.key.as_str() {
            "measure" => table.measures.push(map_measure(child, path, skips)),
            "column" => table.columns.push(map_column(child, path, skips)),
            "hierarchy" => table.hierarchies.push(map_hierarchy(child, path, skips)),
            "partition" => table
                .partitions
                .push(map_partition(child, &table.name, path, skips)),
            "calendar" => table.calendars.push(map_calendar(child, path, skips)),
            "calculationGroup" => {
                table.calculation_group = Some(map_calculation_group(child, path, skips));
            }
            "isHidden" => {
                let hidden = child
                    .text()
                    .map_or(Some(true), |text| parse_bool(Some(text)));
                table.is_hidden = hidden.unwrap_or_default();
                table.unknown_visibility = hidden.is_none();
            }
            "isPrivate" => table.is_private = true,
            "defaultDetailRowsDefinition" => {
                table.detail_rows_expression = child.text().map(str::to_string);
            }
            "refreshPolicy" => {
                table.refresh_policy = Some(map_refresh_policy(child, &table.name, path, skips));
            }
            other => notice(
                skips,
                path,
                Some(child.line),
                SkipKind::UnknownProperty,
                format!("unknown property '{other}' on table '{}'", table.name),
            ),
        }
    }
    // Formats that carry no flags or annotations still name the machinery:
    // the prefixes are the engine's own convention.
    table.is_local_date_table |= table.name.starts_with("LocalDateTable_");
    table.is_template_date_table |= table.name.starts_with("DateTableTemplate_");
    // TMDL writes no `type: calculatedTableColumn` line, so a calculated
    // table's columns read as data columns. TOM (and so TMSL and the ABF
    // catalog) records them as calculated-table columns, which ride along
    // with their table; the partition source is the only TMDL tell.
    if table.is_calculated() && table.calculation_group.is_none() {
        for column in &mut table.columns {
            if column.kind == ColumnKind::Data {
                column.kind = ColumnKind::CalculatedTableColumn;
            }
        }
    }
    table
}

fn map_measure(node: &Node, path: &Path, skips: &mut Vec<SkipNotice>) -> Measure {
    let name = unquote(node.name.as_deref().unwrap_or_default());
    if node.text().is_none() {
        notice(
            skips,
            path,
            Some(node.line),
            SkipKind::MalformedValue,
            format!("measure '{name}' has no expression"),
        );
    }
    let mut measure = Measure {
        lineage: lineage_tags(node),
        is_change_detection_measure: node.children.iter().any(|child| {
            child.key == "extendedProperty"
                && child
                    .name
                    .as_deref()
                    .is_some_and(|name| unquote(name) == super::CHANGE_DETECTION_METADATA)
        }),
        bpa_ignored_rules: bpa_ignores(node.children.iter(), path, &name, skips),
        name,
        expression: node.text().unwrap_or_default().to_string(),
        ..Default::default()
    };
    for child in &node.children {
        if let Some(reason) = keep_reason(child) {
            measure.keep = Some(reason);
            continue;
        }
        if is_ignored(child) {
            continue;
        }
        match child.key.as_str() {
            "isHidden" => {
                let hidden = child
                    .text()
                    .map_or(Some(true), |text| parse_bool(Some(text)));
                measure.is_hidden = hidden.unwrap_or_default();
                measure.unknown_visibility = hidden.is_none();
            }
            "formatStringDefinition" => {
                measure.format_string_expression = child.text().map(str::to_string);
            }
            "detailRowsDefinition" => {
                measure.detail_rows_expression = child.text().map(str::to_string);
            }
            "kpi" => measure.kpi = Some(map_kpi(child, path, skips)),
            other => notice(
                skips,
                path,
                Some(child.line),
                SkipKind::UnknownProperty,
                format!("unknown property '{other}' on measure '{}'", measure.name),
            ),
        }
    }
    measure
}

/// Maps a `kpi` block: `statusGraphic` plus the three TOM expression
/// properties. Spellings verified against the Analysis Services engine — the
/// short forms (`target =`, `status =`, `trend =`) are not valid TMDL.
fn map_kpi(node: &Node, path: &Path, skips: &mut Vec<SkipNotice>) -> Kpi {
    let mut kpi = Kpi::default();
    for child in &node.children {
        if is_ignored(child) {
            continue;
        }
        match child.key.as_str() {
            "targetExpression" => {
                kpi.target_expression = child.text().map(str::to_string);
            }
            "statusExpression" => {
                kpi.status_expression = child.text().map(str::to_string);
            }
            "trendExpression" => {
                kpi.trend_expression = child.text().map(str::to_string);
            }
            other => notice(
                skips,
                path,
                Some(child.line),
                SkipKind::UnknownProperty,
                format!("unknown property '{other}' on kpi"),
            ),
        }
    }
    kpi
}

fn map_column(node: &Node, path: &Path, skips: &mut Vec<SkipNotice>) -> Column {
    let kind = match node.text() {
        Some(expression) => ColumnKind::Calculated {
            expression: expression.to_string(),
        },
        None => ColumnKind::Data,
    };
    let mut column = Column {
        lineage: lineage_tags(node),
        name: unquote(node.name.as_deref().unwrap_or_default()),
        kind,
        ..Default::default()
    };
    for child in &node.children {
        if let Some(reason) = keep_reason(child) {
            column.keep = Some(reason);
            continue;
        }
        if is_ignored(child) {
            continue;
        }
        match child.key.as_str() {
            "isHidden" => column.is_hidden = true,
            "isKey" | "isDefaultLabel" => {
                let Ok(enabled) = child.text().unwrap_or("true").parse::<bool>() else {
                    notice(
                        skips,
                        path,
                        Some(child.line),
                        SkipKind::MalformedValue,
                        format!("invalid {} on column '{}'", child.key, column.name),
                    );
                    continue;
                };
                if child.key == "isKey" {
                    column.is_key = enabled;
                } else {
                    column.is_default_label = enabled;
                }
            }
            "sourceColumn" => column.source_column = child.text().map(unquote),
            "sortByColumn" => column.sort_by_column = child.text().map(unquote),
            "variation" => column.variations.push(map_variation(child, path, skips)),
            // Group-by columns live inside a nameless relatedColumnDetails
            // object, one groupByColumn per grouped column (verified shape —
            // samples/…/Toggle for breakdown.tmdl).
            "relatedColumnDetails" => {
                for detail in &child.children {
                    if detail.key == "groupByColumn" {
                        if let Some(text) = detail.text() {
                            column.group_by_columns.push(unquote(text));
                        }
                    } else if !is_ignored(detail) {
                        notice(
                            skips,
                            path,
                            Some(detail.line),
                            SkipKind::UnknownProperty,
                            format!("unknown property '{}' on relatedColumnDetails", detail.key),
                        );
                    }
                }
            }
            other => notice(
                skips,
                path,
                Some(child.line),
                SkipKind::UnknownProperty,
                format!("unknown property '{other}' on column '{}'", column.name),
            ),
        }
    }
    column
}

/// Parses a column `variation` object: the model's declaration that the column
/// is served by a hierarchy on another table — for auto date/time, the engine's
/// hidden `LocalDateTable_*` via a hidden relationship.
///
/// Report bindings written against the varied column resolve through this
/// declaration (see the graph's hierarchy-level resolution), so the
/// relationship and default-hierarchy references are load-bearing, not
/// diagnostics.
fn map_variation(node: &Node, path: &Path, skips: &mut Vec<SkipNotice>) -> Variation {
    let mut variation = Variation {
        name: unquote(node.name.as_deref().unwrap_or_default()),
        ..Default::default()
    };
    for child in &node.children {
        if is_ignored(child) {
            continue;
        }
        match child.key.as_str() {
            "isDefault" => variation.is_default = true,
            "relationship" => variation.relationship = child.text().map(str::to_string),
            // `Table.'Hierarchy'`, parsed with the same reader as column refs.
            "defaultHierarchy" => {
                variation.default_hierarchy = child.text().and_then(|text| {
                    parse_column_ref(text).map(|(table, hierarchy)| HierarchyRef {
                        table: table.unwrap_or_default(),
                        hierarchy,
                    })
                });
                if variation.default_hierarchy.is_none() {
                    notice(
                        skips,
                        path,
                        Some(child.line),
                        SkipKind::MalformedValue,
                        format!(
                            "variation '{}' has an unreadable defaultHierarchy",
                            variation.name
                        ),
                    );
                }
            }
            other => notice(
                skips,
                path,
                Some(child.line),
                SkipKind::UnknownProperty,
                format!(
                    "unknown property '{other}' on variation '{}'",
                    variation.name
                ),
            ),
        }
    }
    variation
}

fn map_hierarchy(node: &Node, path: &Path, skips: &mut Vec<SkipNotice>) -> Hierarchy {
    let mut hierarchy = Hierarchy {
        name: unquote(node.name.as_deref().unwrap_or_default()),
        ..Default::default()
    };
    for child in &node.children {
        if let Some(reason) = keep_reason(child) {
            hierarchy.keep = Some(reason);
            continue;
        }
        if is_ignored(child) {
            continue;
        }
        match child.key.as_str() {
            "isHidden" => hierarchy.is_hidden = true,
            "level" => {
                let name = unquote(child.name.as_deref().unwrap_or_default());
                let column = child
                    .children
                    .iter()
                    .find(|sub| sub.key == "column")
                    .and_then(Node::text)
                    .map(unquote);
                let Some(column) = column else {
                    notice(
                        skips,
                        path,
                        Some(child.line),
                        SkipKind::MalformedValue,
                        format!("level '{name}' has no column"),
                    );
                    hierarchy.levels.push(HierarchyLevel {
                        name,
                        column: String::new(),
                    });
                    continue;
                };
                hierarchy.levels.push(HierarchyLevel { name, column });
            }
            other => notice(
                skips,
                path,
                Some(child.line),
                SkipKind::UnknownProperty,
                format!(
                    "unknown property '{other}' on hierarchy '{}'",
                    hierarchy.name
                ),
            ),
        }
    }
    hierarchy
}

/// Maps a `calendar` block — the engine's date-table calendar (shape verified
/// against the Analysis Services engine via tomix-cli). Its column bindings all
/// live inside nameless `calendarColumnGroup` objects, in two forms: a
/// time-related group lists plain `column:` references, and a time-unit
/// association carries the unit as its `=` value plus `primaryColumn:` and
/// `associatedColumn:` references. Every one of those names a column of the
/// owning table, so all are collected — the graph treats calendar-bound columns
/// as engine-managed liveness, and missing one would report live code unused.
fn map_calendar(node: &Node, path: &Path, skips: &mut Vec<SkipNotice>) -> Calendar {
    let mut calendar = Calendar {
        name: unquote(node.name.as_deref().unwrap_or_default()),
        ..Default::default()
    };
    for child in &node.children {
        if is_ignored(child) {
            continue;
        }
        match child.key.as_str() {
            "calendarColumnGroup" => {
                for property in &child.children {
                    match property.key.as_str() {
                        "column" | "primaryColumn" | "associatedColumn" => {
                            if let Some(text) = property.text() {
                                if property.key == "primaryColumn" && !text.trim().is_empty() {
                                    calendar
                                        .primary_time_units
                                        .push(child.text().unwrap_or("unknown").trim().to_owned());
                                }
                                calendar.columns.push(unquote(text));
                            }
                        }
                        other if !is_ignored(property) => notice(
                            skips,
                            path,
                            Some(property.line),
                            SkipKind::UnknownProperty,
                            format!("unknown property '{other}' on calendarColumnGroup"),
                        ),
                        _ => {}
                    }
                }
            }
            other => notice(
                skips,
                path,
                Some(child.line),
                SkipKind::UnknownProperty,
                format!("unknown property '{other}' on calendar '{}'", calendar.name),
            ),
        }
    }
    calendar
}

fn map_partition(node: &Node, table: &str, path: &Path, skips: &mut Vec<SkipNotice>) -> Partition {
    let name = unquote(node.name.as_deref().unwrap_or_default());
    let kind = node.text();
    let source_node = node.children.iter().find(|child| child.key == "source");
    let source = source_node.and_then(|source| {
        source.text().or_else(|| {
            (kind == Some("query"))
                .then(|| source.children.iter().find(|c| c.key == "query")?.text())
                .flatten()
        })
    });

    let expression = match (kind, source) {
        (Some("m" | "calculated" | "query"), Some(text)) => text.to_string(),
        (Some("m" | "calculated" | "query"), None) => {
            notice(
                skips,
                path,
                Some(node.line),
                SkipKind::MalformedValue,
                format!("partition '{name}' has no source"),
            );
            String::new()
        }
        _ => String::new(),
    };
    let entity_expression = source_node
        .and_then(|n| n.children.iter().find(|c| c.key == "expressionSource"))
        .and_then(Node::text)
        .filter(|text| !text.is_empty());
    let source = match kind {
        Some("m") => {
            if has_native_query_call(&expression) {
                notice(
                    skips,
                    path,
                    Some(node.line),
                    SkipKind::OpaqueSource,
                    format!(
                        "partition '{name}' on table '{table}' sources through a native query; references inside the SQL text are not analyzed."
                    ),
                );
            }
            PartitionSource::M { expression }
        }
        Some("calculated") => PartitionSource::Calculated { expression },
        Some("query") => PartitionSource::Query { query: expression },
        Some("entity") if let Some(name) = entity_expression => PartitionSource::Entity {
            expression_source: unquote(name),
        },
        Some(other) => {
            // Other entity sources, calculationGroup, future kinds: the
            // designated drift catch-all, kind string preserved.
            PartitionSource::Other {
                kind: Some(other.to_string()),
            }
        }
        None => {
            notice(
                skips,
                path,
                Some(node.line),
                SkipKind::MalformedValue,
                format!("partition '{name}' has no kind"),
            );
            PartitionSource::Other { kind: None }
        }
    };
    let mut mode = PartitionMode::Default;
    for child in &node.children {
        if child.key == "mode" {
            mode = PartitionMode::from_metadata(child.text().unwrap_or_default());
            continue;
        }
        if is_ignored(child) || child.key == "source" {
            continue;
        }
        notice(
            skips,
            path,
            Some(child.line),
            SkipKind::UnknownProperty,
            format!(
                "unknown property '{child}' on partition '{name}'",
                child = child.key
            ),
        );
    }
    Partition { name, source, mode }
}

/// A table's incremental refresh policy (TMDL refreshPolicy / TOM
/// BasicRefreshPolicy). Only its two expression properties are modeled: both
/// are evaluated at refresh time, where deleting what they reference breaks
/// refresh. The scalar vocabulary is skipped by `REFRESH_POLICY_IGNORED_KEYS`.
fn map_refresh_policy(
    node: &Node,
    table: &str,
    path: &Path,
    skips: &mut Vec<SkipNotice>,
) -> RefreshPolicy {
    let mut policy = RefreshPolicy::default();
    for child in &node.children {
        if is_ignored(child) {
            continue;
        }
        match child.key.as_str() {
            "policyType" => policy.policy_type = child.text().map(str::to_string),
            "sourceExpression" => policy.source_expression = child.text().map(str::to_string),
            "pollingExpression" => policy.change_detection = child.text().map(str::to_string),
            other if REFRESH_POLICY_IGNORED_KEYS.contains(&other) => {}
            other => notice(
                skips,
                path,
                Some(child.line),
                SkipKind::UnknownProperty,
                format!("unknown property '{other}' on refresh policy of table '{table}'"),
            ),
        }
    }
    policy
}

fn map_calculation_group(
    node: &Node,
    path: &Path,
    skips: &mut Vec<SkipNotice>,
) -> CalculationGroup {
    let mut group = CalculationGroup::default();
    for child in &node.children {
        if is_ignored(child) {
            continue;
        }
        match child.key.as_str() {
            "calculationItem" => group.items.push(map_calculation_item(child, path, skips)),
            // Selection expressions are objects: the expression itself, with
            // an optional nested formatStringDefinition for its dynamic
            // format string. Standalone format-string spellings are not valid
            // TMDL (verified against the Analysis Services engine).
            "noSelectionExpression" => {
                group.no_selection_expression = child.text().map(str::to_string);
                group.no_selection_format_string_expression = nested_format_string(child);
            }
            "multipleOrEmptySelectionExpression" => {
                group.multiple_or_empty_selection_expression = child.text().map(str::to_string);
                group.multiple_or_empty_selection_format_string_expression =
                    nested_format_string(child);
            }
            other => notice(
                skips,
                path,
                Some(child.line),
                SkipKind::UnknownProperty,
                format!("unknown property '{other}' on calculation group"),
            ),
        }
    }
    group
}

/// A selection expression's nested `formatStringDefinition` child, if any.
fn nested_format_string(node: &Node) -> Option<String> {
    node.children
        .iter()
        .find(|child| child.key == "formatStringDefinition")
        .and_then(Node::text)
        .map(str::to_string)
}

fn map_calculation_item(node: &Node, path: &Path, skips: &mut Vec<SkipNotice>) -> CalculationItem {
    let name = unquote(node.name.as_deref().unwrap_or_default());
    if node.text().is_none() {
        notice(
            skips,
            path,
            Some(node.line),
            SkipKind::MalformedValue,
            format!("calculation item '{name}' has no expression"),
        );
    }
    let mut item = CalculationItem {
        name,
        expression: node.text().unwrap_or_default().to_string(),
        ..Default::default()
    };
    for child in &node.children {
        if let Some(reason) = keep_reason(child) {
            item.keep = Some(reason);
            continue;
        }
        if is_ignored(child) {
            continue;
        }
        match child.key.as_str() {
            "formatStringDefinition" => {
                item.format_string_expression = child.text().map(str::to_string);
            }
            other => notice(
                skips,
                path,
                Some(child.line),
                SkipKind::UnknownProperty,
                format!(
                    "unknown property '{other}' on calculation item '{}'",
                    item.name
                ),
            ),
        }
    }
    item
}

/// Maps a relationship; `None` when its references are missing or unreadable,
/// with a notice already recorded. Active by default, matching TOM: TMDL omits
/// `isActive` for active relationships.
fn map_relationship(node: &Node, path: &Path, skips: &mut Vec<SkipNotice>) -> Option<Relationship> {
    let mut relationship = Relationship {
        name: node.name.as_deref().map(unquote),
        ..Default::default()
    };
    let mut from: Option<(Option<String>, String)> = None;
    let mut to: Option<(Option<String>, String)> = None;
    let mut cross_filtering: Option<&str> = None;
    let (mut from_cardinality, mut to_cardinality): (Option<&str>, Option<&str>) = (None, None);
    for child in &node.children {
        if let Some(reason) = keep_reason(child) {
            relationship.keep = Some(reason);
            continue;
        }
        if is_ignored(child) {
            continue;
        }
        match child.key.as_str() {
            "fromColumn" => from = child.text().and_then(parse_column_ref),
            "toColumn" => to = child.text().and_then(parse_column_ref),
            "crossFilteringBehavior" => cross_filtering = Some(child.text().unwrap_or_default()),
            "fromCardinality" => from_cardinality = Some(child.text().unwrap_or_default()),
            "toCardinality" => to_cardinality = Some(child.text().unwrap_or_default()),
            "securityFilteringBehavior" => {
                relationship.security_filter =
                    SecurityFilter::from_metadata(child.text().unwrap_or_default())
            }
            "relyOnReferentialIntegrity" => match child.text() {
                None | Some("true") => relationship.rely_on_referential_integrity = true,
                Some("false") => relationship.rely_on_referential_integrity = false,
                Some(value) => notice(
                    skips,
                    path,
                    Some(child.line),
                    SkipKind::MalformedValue,
                    format!("cannot parse relyOnReferentialIntegrity '{value}'"),
                ),
            },
            "isActive" => match parse_bool(child.text()) {
                Some(value) => relationship.is_active = value,
                None => notice(
                    skips,
                    path,
                    Some(child.line),
                    SkipKind::MalformedValue,
                    format!(
                        "cannot parse isActive '{}'",
                        child.text().unwrap_or_default()
                    ),
                ),
            },
            other => notice(
                skips,
                path,
                Some(child.line),
                SkipKind::UnknownProperty,
                format!("unknown property '{other}' on relationship"),
            ),
        }
    }

    let (from, to) = match (from, to) {
        (Some(from), Some(to)) => (from, to),
        _ => {
            notice(
                skips,
                path,
                Some(node.line),
                SkipKind::MalformedValue,
                format!(
                    "relationship '{}' is missing or unreadable fromColumn/toColumn",
                    node.name.as_deref().unwrap_or_default()
                ),
            );
            return None;
        }
    };
    // Relationship references must be table-qualified.
    let (Some(from_table), from_column) = from else {
        notice(
            skips,
            path,
            Some(node.line),
            SkipKind::MalformedValue,
            "fromColumn is not table-qualified".to_string(),
        );
        return None;
    };
    let (Some(to_table), to_column) = to else {
        notice(
            skips,
            path,
            Some(node.line),
            SkipKind::MalformedValue,
            "toColumn is not table-qualified".to_string(),
        );
        return None;
    };
    relationship.from_table = from_table;
    relationship.from_column = from_column;
    relationship.to_table = to_table;
    relationship.to_column = to_column;
    relationship.filtering = crate::model::RelationshipFiltering::from_metadata(
        cross_filtering,
        from_cardinality,
        to_cardinality,
    );
    Some(relationship)
}

fn map_role(node: &Node, path: &Path, skips: &mut Vec<SkipNotice>) -> Role {
    let mut role = Role {
        name: unquote(node.name.as_deref().unwrap_or_default()),
        ..Default::default()
    };
    for child in &node.children {
        if is_ignored(child) {
            continue;
        }
        match child.key.as_str() {
            // The filter is the `=` expression (inline or block); a
            // `filterExpression` child also loads — both spellings verified
            // against the Analysis Services engine.
            "tablePermission" => {
                let table = unquote(child.name.as_deref().unwrap_or_default());
                let filter_expression = child.text().map(str::to_string).or_else(|| {
                    child
                        .children
                        .iter()
                        .find(|sub| sub.key == "filterExpression")
                        .and_then(Node::text)
                        .map(str::to_string)
                });
                for sub in &child.children {
                    if is_ignored(sub) {
                        continue;
                    }
                    match sub.key.as_str() {
                        // Object-level security rides on the table
                        // permission: Desktop serializes
                        // `columnPermission <Column> = none` nested under
                        // its table's permission (verified against the
                        // Analysis Services engine).
                        "columnPermission" => role.column_permissions.push(map_column_permission(
                            &table,
                            sub.name.as_deref().unwrap_or_default(),
                            sub.text(),
                            sub,
                            path,
                            skips,
                        )),
                        // Whole-table OLS spells `metadataPermission: none`
                        // here; the value is unmodeled because the permission
                        // edge keeps the table alive either way.
                        "filterExpression" | "metadataPermission" => {}
                        other => notice(
                            skips,
                            path,
                            Some(sub.line),
                            SkipKind::UnknownProperty,
                            format!("unknown property '{other}' on tablePermission '{table}'"),
                        ),
                    }
                }
                role.table_permissions.push(TablePermission {
                    table,
                    filter_expression,
                });
            }
            // A role-level sibling spells out its own target as a qualified
            // `'Table'[Column]` name. A quoted table ends `read_name` at the
            // closing quote, so a following bracket — and any `= value` —
            // lands in the line's tail; stitch the target back together and
            // lift the value out.
            "columnPermission" => {
                let mut target = child.name.clone().unwrap_or_default();
                let mut inline = child.text().map(str::to_string);
                if let Some(tail) = &child.tail {
                    match tail.split_once('=') {
                        Some((bracketed, value)) => {
                            target.push_str(bracketed.trim_end());
                            inline = Some(value.trim().to_string());
                        }
                        None => target.push_str(tail.trim_end()),
                    }
                }
                match split_qualified_column(&target) {
                    Some((table, column)) => role.column_permissions.push(map_column_permission(
                        &table,
                        &column,
                        inline.as_deref(),
                        child,
                        path,
                        skips,
                    )),
                    None => notice(
                        skips,
                        path,
                        Some(child.line),
                        SkipKind::MalformedValue,
                        format!(
                            "column permission '{target}' on role '{}' names no table",
                            role.name
                        ),
                    ),
                }
            }
            other => notice(
                skips,
                path,
                Some(child.line),
                SkipKind::UnknownProperty,
                format!("unknown property '{other}' on role '{}'", role.name),
            ),
        }
    }
    role
}

/// Maps one `columnPermission` entry. The permission keeps its column alive
/// whether it grants or revokes access, so an unparsable value is drift worth
/// a notice — not a reason to drop the permission. `inline` is the permission
/// value after `=` when the line carries one.
fn map_column_permission(
    table: &str,
    column: &str,
    inline: Option<&str>,
    node: &Node,
    path: &Path,
    skips: &mut Vec<SkipNotice>,
) -> ColumnPermission {
    let mut permission = ColumnPermission {
        table: table.to_string(),
        column: unquote(column),
        metadata_permission: None,
    };
    // The TOM metadata permission rides inline (`= none`) or in a
    // `metadataPermission` child (verified against the Analysis Services
    // engine); both spellings load.
    match inline {
        Some(value) => match metadata_permission(value) {
            Some(parsed) => permission.metadata_permission = Some(parsed),
            None => notice(
                skips,
                path,
                Some(node.line),
                SkipKind::MalformedValue,
                format!(
                    "unknown metadata permission value '{value}' on columnPermission '{}' of table '{table}'",
                    permission.column
                ),
            ),
        },
        None => {
            for sub in &node.children {
                if is_ignored(sub) {
                    continue;
                }
                match sub.key.as_str() {
                    "metadataPermission" => match sub.text() {
                        Some(value) => match metadata_permission(value) {
                            Some(parsed) => {
                                permission.metadata_permission = Some(parsed);
                            }
                            None => notice(
                                skips,
                                path,
                                Some(sub.line),
                                SkipKind::MalformedValue,
                                format!(
                                    "unknown metadata permission value '{value}' on columnPermission '{}' of table '{table}'",
                                    permission.column
                                ),
                            ),
                        },
                        None => notice(
                            skips,
                            path,
                            Some(sub.line),
                            SkipKind::MalformedValue,
                            format!(
                                "metadataPermission on columnPermission '{}' of table '{table}' has no value",
                                permission.column
                            ),
                        ),
                    },
                    other => notice(
                        skips,
                        path,
                        Some(sub.line),
                        SkipKind::UnknownProperty,
                        format!(
                            "unknown property '{other}' on columnPermission '{}' of table '{table}'",
                            permission.column
                        ),
                    ),
                }
            }
        }
    }
    permission
}

/// Parses a TOM metadata permission value (`none`/`read`, case-insensitive).
fn metadata_permission(value: &str) -> Option<MetadataPermission> {
    match value.trim().to_ascii_lowercase().as_str() {
        "none" => Some(MetadataPermission::Denied),
        "read" => Some(MetadataPermission::Granted),
        _ => None,
    }
}

/// Splits a qualified `'Table'[Column]` permission name into its parts,
/// honoring `''` escapes inside the quoted table. Unquoted tables
/// (`Table[Column]`) load too; anything else is not a column permission name.
fn split_qualified_column(name: &str) -> Option<(String, String)> {
    if let Some(rest) = name.strip_prefix('\'') {
        let mut table = String::new();
        let mut chars = rest.chars();
        loop {
            match chars.next()? {
                '\'' => {
                    if chars.as_str().starts_with('\'') {
                        table.push('\'');
                        chars.next();
                    } else {
                        break;
                    }
                }
                c => table.push(c),
            }
        }
        let column = chars.as_str().trim();
        let column = column.strip_prefix('[')?;
        let column = column.strip_suffix(']')?;
        Some((table, column.to_string()))
    } else {
        let (table, column) = name.split_once('[')?;
        let column = column.strip_suffix(']')?;
        if table.is_empty() {
            return None;
        }
        Some((table.trim().to_string(), column.to_string()))
    }
}

fn map_expression(node: &Node, path: &Path, skips: &mut Vec<SkipNotice>) -> SharedExpression {
    let name = unquote(node.name.as_deref().unwrap_or_default());
    if node.text().is_none() {
        notice(
            skips,
            path,
            Some(node.line),
            SkipKind::MalformedValue,
            format!("expression '{name}' has no body"),
        );
    }
    let mut expression = SharedExpression {
        name,
        expression: node.text().unwrap_or_default().to_string(),
        ..Default::default()
    };
    for child in &node.children {
        if let Some(reason) = keep_reason(child) {
            expression.keep = Some(reason);
            continue;
        }
        if is_ignored(child) {
            continue;
        }
        match child.key.as_str() {
            // Dynamic M query parameter binding: the parameter names the
            // column whose values feed it at view time, e.g.
            // `parameterValuesColumn: DaysList.Days` (validated against a
            // live Power BI Desktop model). The graph links the expression
            // to that column structurally, so a consumed parameter keeps
            // its bound column alive.
            "parameterValuesColumn" => {
                expression.parameter_values_column = child.text().and_then(|text| {
                    parse_column_ref(text).map(|(table, column)| ParameterValuesColumn {
                        table: table.unwrap_or_default(),
                        column,
                    })
                });
                if expression.parameter_values_column.is_none() {
                    notice(
                        skips,
                        path,
                        Some(child.line),
                        SkipKind::MalformedValue,
                        format!(
                            "expression '{}' has an unreadable parameterValuesColumn",
                            expression.name
                        ),
                    );
                }
            }
            other => notice(
                skips,
                path,
                Some(child.line),
                SkipKind::UnknownProperty,
                format!(
                    "unknown property '{other}' on expression '{}'",
                    expression.name
                ),
            ),
        }
    }
    expression
}

fn map_function(node: &Node, path: &Path, skips: &mut Vec<SkipNotice>) -> Function {
    let name = unquote(node.name.as_deref().unwrap_or_default());
    if node.text().is_none() {
        notice(
            skips,
            path,
            Some(node.line),
            SkipKind::MalformedValue,
            format!("function '{name}' has no body"),
        );
    }
    let mut function = Function {
        name,
        expression: node.text().unwrap_or_default().to_string(),
        ..Default::default()
    };
    for child in &node.children {
        if let Some(reason) = keep_reason(child) {
            function.keep = Some(reason);
            continue;
        }
        if is_ignored(child) {
            continue;
        }
        match child.key.as_str() {
            "isHidden" => function.is_hidden = true,
            other => notice(
                skips,
                path,
                Some(child.line),
                SkipKind::UnknownProperty,
                format!("unknown property '{other}' on function '{}'", function.name),
            ),
        }
    }
    function
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[test]
    fn finder_metadata_is_ignored_in_model_directories() {
        let definition = tempfile::tempdir().unwrap();
        for subdir in ["", "tables", "roles"] {
            let dir = definition.path().join(subdir);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(".DS_Store"), []).unwrap();
        }
        let unknown = definition.path().join(".unknown");
        fs::write(&unknown, []).unwrap();

        let mut skips = Vec::new();
        load_database(definition.path(), None, &mut skips, false).unwrap();
        assert_eq!(skips.len(), 1);
        assert_eq!(skips[0].path, unknown);
        assert_eq!(skips[0].kind, SkipKind::UnknownObject);
    }

    fn parse(text: &str) -> Vec<Node> {
        parse_document(text, Path::new("test.tmdl"), &mut Vec::new(), false)
            .expect("valid document")
    }

    fn map_one(text: &str, key: &str) -> Node {
        parse(text)
            .into_iter()
            .find(|node| node.key == key)
            .unwrap_or_else(|| panic!("no '{key}' root in document"))
    }

    fn key_at<'a>(node: &'a Node, key: &str) -> &'a Node {
        node.children
            .iter()
            .find(|child| child.key == key)
            .unwrap_or_else(|| panic!("no '{key}' child"))
    }

    mod scanner {
        use super::*;

        #[test]
        fn nests_children_by_tab_depth() {
            let roots = parse("table Sales\n\tmeasure M = 1\n\t\tisHidden\n\tcolumn C\n");
            assert_eq!(roots.len(), 1);
            let table = &roots[0];
            assert_eq!(table.key, "table");
            assert_eq!(table.name.as_deref(), Some("Sales"));
            assert_eq!(table.line, 1);
            assert_eq!(table.children.len(), 2);
            assert_eq!(table.children[0].key, "measure");
            assert_eq!(table.children[1].key, "column");
            let measure = &table.children[0];
            assert_eq!(measure.value, NodeValue::Inline("1".to_string()));
            assert_eq!(measure.children[0].key, "isHidden");
            assert_eq!(measure.children[0].value, NodeValue::None);
        }

        fn parse_with_skips(text: &str) -> (Vec<Node>, Vec<SkipNotice>) {
            let mut skips = Vec::new();
            let roots = parse_document(text, Path::new("test.tmdl"), &mut skips, false)
                .expect("valid document");
            (roots, skips)
        }

        /// A hand-edited member indented with spaces has tab depth 0. Read
        /// literally it would become a root and swallow the rest of its table;
        /// instead it is placed under the open table, with a notice.
        #[test]
        fn places_a_space_indented_member_under_its_table() {
            let (roots, skips) = parse_with_skips(
                "table Sales\n\tmeasure A = 1\n\t\tlineageTag: a\n    measure 'Try Me' = 1\n\t\tformatString: 0\n\tcolumn C\n",
            );
            assert_eq!(roots.len(), 1, "no stray root: {roots:?}");
            let keys: Vec<(&str, Option<&str>)> = roots[0]
                .children
                .iter()
                .map(|child| (child.key.as_str(), child.name.as_deref()))
                .collect();
            assert_eq!(
                keys,
                [
                    ("measure", Some("A")),
                    ("measure", Some("'Try Me'")),
                    ("column", Some("C")),
                ]
            );
            assert_eq!(roots[0].children[1].children[0].key, "formatString");
            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::MalformedValue);
            assert_eq!(skips[0].location.as_deref(), Some("line 4"));
            assert!(
                skips[0].detail.contains("indented with spaces"),
                "{skips:?}"
            );
        }

        /// A property's parent is not knowable from its key: the line is
        /// skipped alone, and the lines after it keep their structure.
        #[test]
        fn skips_an_unplaceable_space_indented_line_alone() {
            let (roots, skips) =
                parse_with_skips("table Sales\n\tmeasure A = 1\n    isHidden\n\tcolumn C\n");
            assert_eq!(roots.len(), 1);
            assert_eq!(roots[0].children.len(), 2, "{roots:?}");
            assert!(roots[0].children[0].children.is_empty());
            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::UnknownObject);
        }

        /// Spaces after the tabs were always content-level noise and stay
        /// silent; a space-indented object already at its depth does too.
        #[test]
        fn leaves_tab_led_and_correctly_placed_lines_alone() {
            let (roots, skips) = parse_with_skips("  table Sales\n\t  measure A = 1\n");
            assert_eq!(roots.len(), 1);
            assert_eq!(roots[0].children.len(), 1);
            assert!(skips.is_empty(), "{skips:?}");
        }

        #[rstest]
        #[case("flag", None, NodeValue::None)]
        #[case("key: value", None, NodeValue::Inline("value".to_string()))]
        #[case("key = raw", None, NodeValue::Inline("raw".to_string()))]
        #[case("annotation N = v", Some("N"), NodeValue::Inline("v".to_string()))]
        fn reads_line_forms(
            #[case] text: &str,
            #[case] name: Option<&str>,
            #[case] value: NodeValue,
        ) {
            let roots = parse(text);
            assert_eq!(roots.len(), 1);
            assert_eq!(roots[0].name.as_deref(), name);
            assert_eq!(roots[0].value, value);
        }

        #[test]
        fn reads_ref_directives_with_their_target_as_tail() {
            let roots = parse("ref table 'Sales Order'\n");
            assert_eq!(roots[0].key, "ref");
            assert_eq!(roots[0].name.as_deref(), Some("table"));
            assert_eq!(roots[0].tail.as_deref(), Some("'Sales Order'"));
        }

        #[test]
        fn keeps_quoted_names_raw_with_escapes() {
            let roots = parse("measure 'It''s' = 1\n");
            assert_eq!(roots[0].name.as_deref(), Some("'It''s'"));
        }

        #[test]
        fn stops_names_at_equals_without_space() {
            let roots = parse("measure M= 1\n");
            assert_eq!(roots[0].name.as_deref(), Some("M"));
            assert_eq!(roots[0].value, NodeValue::Inline("1".to_string()));
        }

        #[test]
        fn captures_blocks_dedented_with_inner_blank_lines() {
            let roots = parse(
                "expression E =\n\t\tlet\n\t\t    x = 1\n\n\t\tin\n\t\t    x\n\nannotation A = 1\n",
            );
            assert_eq!(roots.len(), 2);
            assert_eq!(
                roots[0].value,
                NodeValue::Block("let\n    x = 1\n\nin\n    x".to_string())
            );
            assert_eq!(roots[1].key, "annotation");
        }

        #[test]
        fn closes_a_block_at_a_shallower_sibling_property() {
            // The expressions.tmdl shape: the block sits two levels deep, a
            // sibling property one level deep must not be swallowed.
            let roots = parse("expression E =\n\t\tbody\n\tlineageTag: t\n");
            assert_eq!(roots[0].value, NodeValue::Block("body".to_string()));
            assert_eq!(roots[0].children.len(), 1);
            assert_eq!(roots[0].children[0].key, "lineageTag");
        }

        #[rstest]
        #[case::unfenced("", "")]
        #[case::fenced(" ```", "\t  ```\n")]
        fn a_source_can_start_with_spaces_after_the_property_tabs(
            #[case] opener: &str,
            #[case] closer: &str,
        ) {
            let text = format!(
                "partition P = calculated\n\t  source ={opener}\n\t    {{1}}\n{closer}\t  mode: import\n"
            );
            let partition = map_one(&text, "partition");
            assert_eq!(key_at(&partition, "source").text(), Some("    {1}"));
            assert_eq!(key_at(&partition, "mode").text(), Some("import"));
        }

        #[test]
        fn closes_a_block_at_a_sibling_object_header() {
            let roots = parse("measure M =\n\t\tVAR x = 1\n\t\tRETURN x\nmeasure N = 2\n");
            assert_eq!(roots.len(), 2);
            assert_eq!(
                roots[0].value,
                NodeValue::Block("VAR x = 1\nRETURN x".to_string())
            );
            assert_eq!(roots[1].value, NodeValue::Inline("2".to_string()));
        }

        /// Multi-line DAX can start on the header itself; the rest continues
        /// below the property level. A property at depth+1 must close the
        /// expression, not join it.
        #[test]
        fn continues_an_inline_expression_below_property_depth() {
            let roots = parse("measure M = VAR x = 1\n\t\t\tRETURN x\n\t\tformatString: 0\n");
            assert_eq!(
                roots[0].value,
                NodeValue::Block("VAR x = 1\nRETURN x".to_string())
            );
            assert_eq!(roots[0].children.len(), 1);
            assert_eq!(roots[0].children[0].key, "formatString");
        }

        /// The Regional Sales Sample shape: the body between the fences is the
        /// expression verbatim — its leading blank line, inner spaces, and
        /// trailing whitespace included — minus only the shared tab indent.
        #[test]
        fn reads_a_fenced_expression_verbatim_between_the_fences() {
            let roots = parse(
                "table T\n\tmeasure 'Revenue Won' = ```\n\t\t\t\n\t\t\t CALCULATE(\n\t\t\t     SUM(T[V]) \n\t\t\t )\n\t\t\t```\n\t\tformatString: 0\n",
            );
            let measure = &roots[0].children[0];
            assert_eq!(
                measure.value,
                NodeValue::Block("\n CALCULATE(\n     SUM(T[V]) \n )".to_string())
            );
            assert_eq!(measure.children.len(), 1);
            assert_eq!(measure.children[0].key, "formatString");
        }

        /// Blank lines before the closing fence are content, not padding —
        /// PBIX catalogs store the trailing newline.
        #[test]
        fn keeps_blank_lines_around_a_fenced_body() {
            let roots = parse("measure M = ```\n\t\t\n\t\t1\n\t\t\n\n\t\t```\n");
            assert_eq!(roots[0].value, NodeValue::Block("\n1\n\n".to_string()));
        }

        /// The closing fence ends the block even when the body holds lines
        /// that would otherwise read as properties or object headers.
        #[test]
        fn a_fenced_body_swallows_property_shaped_lines() {
            let roots = parse(
                "measure M = ```\n\t\tVAR x = 1\n\tformatString: 0\n\t\tRETURN x\n\t\t```\n\tlineageTag: t\n",
            );
            assert_eq!(
                roots[0].value,
                NodeValue::Block("\tVAR x = 1\nformatString: 0\n\tRETURN x".to_string())
            );
            assert_eq!(roots[0].children.len(), 1);
            assert_eq!(roots[0].children[0].key, "lineageTag");
        }

        /// Property-form expressions (`source =`, `expression =`,
        /// `formatStringDefinition =`) fence the same way as object headers.
        #[rstest]
        #[case("source")]
        #[case("expression")]
        #[case("formatStringDefinition")]
        #[case("detailRowsDefinition")]
        fn fences_property_form_expressions(#[case] key: &str) {
            let text = format!(
                "partition P = calculated\n\t{key} = ```\n\t\t\t\n\t\t\tVAR d = 1\n\t\t\tRETURN d\n\t\t\t```\n\tmode: import\n"
            );
            let partition = map_one(&text, "partition");
            assert_eq!(
                key_at(&partition, key).value,
                NodeValue::Block("\nVAR d = 1\nRETURN d".to_string())
            );
            assert_eq!(key_at(&partition, "mode").text(), Some("import"));
        }

        #[test]
        fn reads_a_single_line_fence_verbatim() {
            let roots = parse("measure M = ```1 + 1 ```\n");
            assert_eq!(roots[0].value, NodeValue::Inline("1 + 1 ".to_string()));
        }

        #[test]
        fn accepts_a_closing_fence_with_trailing_whitespace_and_crlf() {
            let roots = parse("measure M = ``` \r\n\t\t1\r\n\t\t``` \r\nmeasure N = 2\r\n");
            assert_eq!(roots[0].value, NodeValue::Block("1".to_string()));
            assert_eq!(roots[1].value, NodeValue::Inline("2".to_string()));
        }

        /// A fence that is never closed ends at the next line back at the
        /// opener's depth, so a sibling object isn't swallowed.
        #[test]
        fn ends_an_unterminated_fence_at_a_sibling() {
            let roots = parse("measure M = ```\n\t\t1\nmeasure N = 2\n");
            assert_eq!(roots.len(), 2);
            assert_eq!(roots[0].value, NodeValue::Block("1".to_string()));
            assert_eq!(roots[1].value, NodeValue::Inline("2".to_string()));
        }

        /// A plain property at depth+1 after an inline value is a sibling, not
        /// a continuation — the expression stops at the header line.
        #[test]
        fn does_not_continue_an_inline_value_at_property_depth() {
            let roots = parse("measure M = 1 + 1\n\tformatString: 0\n");
            assert_eq!(roots[0].value, NodeValue::Inline("1 + 1".to_string()));
            assert_eq!(roots[0].children.len(), 1);
        }

        #[test]
        fn keeps_an_empty_value_when_equals_has_no_block() {
            let roots = parse("source =\nsource2 = x\n");
            assert_eq!(roots[0].value, NodeValue::Inline(String::new()));
        }

        #[test]
        fn rejects_unparsable_lines() {
            let error =
                parse_document("= broken\n", Path::new("test.tmdl"), &mut Vec::new(), false);
            assert!(error.is_err());
        }

        #[test]
        fn numbers_lines_from_one() {
            let roots = parse("\n\ntable Sales\n");
            assert_eq!(roots[0].line, 3);
        }
    }

    mod unquote {
        use super::*;

        #[rstest]
        #[case("Sales", "Sales")]
        #[case("'Sales Order'", "Sales Order")]
        #[case("'It''s quoted'", "It's quoted")]
        #[case("'A.B: C'", "A.B: C")]
        #[case("'", "'")]
        fn strips_quotes_and_unescapes(#[case] raw: &str, #[case] expected: &str) {
            assert_eq!(unquote(raw), expected);
        }
    }

    mod column_refs {
        use super::*;

        #[rstest]
        #[case("Sales.CustomerKey", Some((Some("Sales".into()), "CustomerKey".into())))]
        #[case(
            "'Sales Order'.SalesOrderLineKey",
            Some((Some("Sales Order".into()), "SalesOrderLineKey".into()))
        )]
        #[case(
            "'T'.'Col Name'",
            Some((Some("T".into()), "Col Name".into()))
        )]
        #[case(
            "Sales.'Order Quantity'",
            Some((Some("Sales".into()), "Order Quantity".into()))
        )]
        #[case("'Mth of year'", Some((None, "Mth of year".into())))]
        #[case("Plain", Some((None, "Plain".into())))]
        #[case("", None)]
        #[case("'Unterminated", None)]
        // Indistinguishable from the bare form — relationship mapping is what
        // rejects it, by requiring a table part.
        #[case("'TableOnly'", Some((None, "TableOnly".into())))]
        fn parses_written_forms(
            #[case] text: &str,
            #[case] expected: Option<(Option<String>, String)>,
        ) {
            assert_eq!(parse_column_ref(text), expected);
        }
    }

    mod validation {
        use super::*;

        #[test]
        fn rejects_a_table_without_a_name() {
            let error = validate(
                &[Node {
                    key: "table".to_string(),
                    ..Default::default()
                }],
                Path::new("test.tmdl"),
            );
            assert!(error.is_err());
        }

        #[test]
        fn rejects_an_incomplete_ref() {
            let error = validate(
                &[Node {
                    key: "ref".to_string(),
                    name: Some("table".to_string()),
                    ..Default::default()
                }],
                Path::new("test.tmdl"),
            );
            assert!(error.is_err());
        }

        #[test]
        fn accepts_nameless_calculation_groups() {
            let nodes = parse("calculationGroup\n\tprecedence: 1\n");
            assert!(validate(&nodes, Path::new("test.tmdl")).is_ok());
        }
    }

    mod mapping {
        use super::*;

        #[test]
        fn notices_an_unknown_property_with_its_line() {
            let mut skips = Vec::new();
            let node = map_one(
                "table Sales\n\tcolumn Amount\n\t\tdataType: double\n\t\taiHint: smart\n",
                "table",
            );
            let table = map_table(&node, Path::new("tables/Sales.tmdl"), &mut skips);

            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::UnknownProperty);
            assert_eq!(skips[0].location.as_deref(), Some("line 4"));
            assert!(skips[0].detail.contains("aiHint"));
            assert_eq!(skips[0].path, Path::new("tables/Sales.tmdl"));
            assert_eq!(table.columns[0].name, "Amount");
        }

        #[test]
        fn ignores_deliberately_unmodeled_metadata_silently() {
            let mut skips = Vec::new();
            let node = map_one(
                "table Sales\n\tlineageTag: g\n\tsourceLineageTag: s\n\tisHidden\n\texcludeFromModelRefresh\n\tcolumn Amount\n\t\tdataType: double\n\t\tisNullable: false\n\t\tformatString: 0\n\t\tsummarizeBy: sum\n\t\tsourceColumn: Amount\n\t\tsourceLineageTag: c\n\t\tchangedProperty = IsHidden\n\t\tannotation SetBy = User\n\tmeasure M = 1\n\t\tdisplayFolder: Core\n",
                "table",
            );
            let table = map_table(&node, Path::new("t"), &mut skips);

            assert!(
                skips.is_empty(),
                "unmodeled metadata must be silent: {skips:?}"
            );
            assert!(table.is_hidden);
            assert_eq!(table.columns.len(), 1);
            assert_eq!(table.measures.len(), 1);
        }

        /// The auto date/time machinery, exactly as the engine writes it: the
        /// annotation names the table kind and the flags stay silent — the
        /// same facts VertiPaq Analyzer exposes as IsLocalDateTable.
        #[test]
        fn the_engine_annotations_mark_a_local_date_table() {
            let mut skips = Vec::new();
            let node = map_one(
                "table 'LocalDateTable_9e0bbdfc-9803-41d0-b204-481ce398f228'\n\tisHidden\n\tshowAsVariationsOnly\n\tannotation __PBI_LocalDateTable = true\n\tannotation SummarizationSetBy = Automatic\n",
                "table",
            );
            let table = map_table(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty(), "{skips:?}");
            assert!(table.is_hidden);
            assert!(table.is_local_date_table);
            assert!(!table.is_template_date_table);
            assert!(!table.is_private);
        }

        /// The template table carries `isPrivate` instead of
        /// `showAsVariationsOnly` — VertiPaq's IsPrivate.
        #[test]
        fn the_engine_annotation_and_isprivate_mark_the_template_table() {
            let mut skips = Vec::new();
            let node = map_one(
                "table 'DateTableTemplate_0039983e-de71-45fb-bd88-812f61c0ff38'\n\tisHidden\n\tisPrivate\n\tannotation __PBI_TemplateDateTable = true\n",
                "table",
            );
            let table = map_table(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty(), "{skips:?}");
            assert!(table.is_private);
            assert!(table.is_template_date_table);
            assert!(!table.is_local_date_table);
        }

        /// A format that carries neither the annotations nor the flags still
        /// names the machinery: the prefixes are the engine's own convention.
        #[test]
        fn the_name_prefixes_fall_back_when_no_metadata_names_the_machinery() {
            let mut skips = Vec::new();
            let local = map_one("table LocalDateTable_deadbeef-1\n", "table");
            let local = map_table(&local, Path::new("t"), &mut skips);
            assert!(skips.is_empty());
            assert!(local.is_local_date_table);
            assert!(!local.is_template_date_table);

            let template = map_one("table DateTableTemplate_deadbeef-1\n", "table");
            let template = map_table(&template, Path::new("t"), &mut skips);
            assert!(template.is_template_date_table);

            let plain = map_one("table Sales\n", "table");
            let plain = map_table(&plain, Path::new("t"), &mut skips);
            assert!(!plain.is_local_date_table);
            assert!(!plain.is_template_date_table);
        }

        /// A calculated table's columns are calculated-table columns, as TOM
        /// records them (samples/…/Calendar.tmdl); its calculated columns
        /// stay calculated, and an M-backed table's columns stay data.
        #[test]
        fn a_calculated_tables_columns_are_calculated_table_columns() {
            let mut skips = Vec::new();
            let node = map_one(
                "table Calendar\n\tcolumn Date\n\t\tisNameInferred\n\t\tsourceColumn: [Date]\n\tcolumn Year = YEAR('Calendar'[Date])\n\tpartition Calendar = calculated\n\t\tmode: import\n\t\tsource = CALENDARAUTO()\n",
                "table",
            );
            let table = map_table(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty(), "{skips:?}");
            assert!(table.is_calculated());
            assert_eq!(table.columns[0].kind, ColumnKind::CalculatedTableColumn);
            assert!(matches!(
                table.columns[1].kind,
                ColumnKind::Calculated { .. }
            ));

            let node = map_one(
                "table Sales\n\tcolumn Amount\n\t\tsourceColumn: Amount\n\tpartition Sales = m\n\t\tmode: import\n\t\tsource = Sql.Database(\"srv\", \"db\")\n",
                "table",
            );
            let table = map_table(&node, Path::new("t"), &mut skips);
            assert_eq!(table.columns[0].kind, ColumnKind::Data);
        }

        /// A plain user table may be engine-private too (seen in the Store
        /// Sales sample) — private is not date machinery.
        #[test]
        fn a_private_user_table_is_not_date_machinery() {
            let mut skips = Vec::new();
            let node = map_one("table 'ClusterMappingTable 2'\n\tisPrivate\n", "table");
            let table = map_table(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty(), "{skips:?}");
            assert!(table.is_private);
            assert!(!table.is_local_date_table);
            assert!(!table.is_template_date_table);
        }

        /// The declaration a report's date-hierarchy binding resolves through:
        /// the relationship GUID and the table-qualified default hierarchy.
        #[test]
        fn a_variation_declares_its_relationship_and_default_hierarchy() {
            let mut skips = Vec::new();
            let node = map_one(
                "column Date\n\tisHidden\n\tvariation Variation\n\t\tisDefault\n\t\trelationship: b10a0bfa-b7fe-4437-8b2d-85624b0f085f\n\t\tdefaultHierarchy: LocalDateTable_9e0bbdfc-9803-41d0-b204-481ce398f228.'Date Hierarchy'\n",
                "column",
            );
            let column = map_column(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty(), "{skips:?}");
            assert_eq!(column.variations.len(), 1);
            let variation = &column.variations[0];
            assert_eq!(variation.name, "Variation");
            assert!(variation.is_default);
            assert_eq!(
                variation.relationship.as_deref(),
                Some("b10a0bfa-b7fe-4437-8b2d-85624b0f085f")
            );
            assert_eq!(
                variation.default_hierarchy,
                Some(HierarchyRef {
                    table: "LocalDateTable_9e0bbdfc-9803-41d0-b204-481ce398f228".to_string(),
                    hierarchy: "Date Hierarchy".to_string(),
                })
            );
        }

        /// TMDL writes `isDefault` only when true.
        #[test]
        fn an_unmarked_variation_is_not_the_default() {
            let mut skips = Vec::new();
            let node = map_one(
                "column Date\n\tvariation Variation\n\t\trelationship: r1\n",
                "column",
            );
            let column = map_column(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty(), "{skips:?}");
            assert!(!column.variations[0].is_default);
            assert_eq!(column.variations[0].relationship.as_deref(), Some("r1"));
            assert_eq!(column.variations[0].default_hierarchy, None);
        }

        #[test]
        fn an_unknown_variation_child_is_drift() {
            let mut skips = Vec::new();
            let node = map_one(
                "column Date\n\tvariation Variation\n\t\tdefaultHierarchy: 'D'.'Date Hierarchy'\n\t\taiHint: x\n",
                "column",
            );
            let column = map_column(&node, Path::new("t"), &mut skips);

            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::UnknownProperty);
            assert!(skips[0].detail.contains("aiHint"));
            assert_eq!(
                column.variations[0].default_hierarchy,
                Some(HierarchyRef {
                    table: "D".to_string(),
                    hierarchy: "Date Hierarchy".to_string(),
                })
            );
        }

        /// Real Desktop models assign Power Query query groups to expressions
        /// and partitions; purely organizational, so never a notice.
        #[test]
        fn query_group_membership_is_deliberately_unmodeled() {
            let mut skips = Vec::new();
            let expression = map_one(
                "expression E =\n\t\tlet\n\t\t    S = 1\n\t\tin\n\t\t    S\n\tlineageTag: t\n\tqueryGroup: 'Extract Tables\\\\e_X'\n",
                "expression",
            );
            let expression = map_expression(&expression, Path::new("t"), &mut skips);
            let partition = map_one(
                "partition P = m\n\tmode: import\n\tqueryGroup: 'Extract Tables\\\\e_X'\n\tsource =\n\t\tlet\n\t\t    S = 1\n\t\tin\n\t\t    S\n",
                "partition",
            );
            let partition = map_partition(&partition, "Sales", Path::new("t"), &mut skips);

            assert!(skips.is_empty(), "query groups must be silent: {skips:?}");
            assert!(expression.expression.contains("S = 1"));
            assert!(matches!(partition.source, PartitionSource::M { .. }));
        }

        /// The dynamic M parameter binding: the parameter expression names the
        /// column its view-time values are bound from (validated against a
        /// live Power BI Desktop model). This is the binding's authoritative
        /// half — the column side only carries an anonymous marker.
        #[test]
        fn maps_the_dynamic_m_parameter_binding() {
            let mut skips = Vec::new();
            let node = map_one(
                "expression MinDays = 15 meta [IsParameterQuery=true, Type=\"Number\", IsParameterQueryRequired=true]\n\tlineageTag: t\n\tparameterValuesColumn: DaysList.Days\n",
                "expression",
            );
            let expression = map_expression(&node, Path::new("t"), &mut skips);

            assert!(
                skips.is_empty(),
                "the binding is modeled, never drift: {skips:?}"
            );
            assert_eq!(
                expression.parameter_values_column,
                Some(ParameterValuesColumn {
                    table: "DaysList".to_string(),
                    column: "Days".to_string(),
                })
            );
        }

        #[test]
        fn maps_the_binding_with_quoted_names() {
            let mut skips = Vec::new();
            let node = map_one(
                "expression P = 1\n\tparameterValuesColumn: 'Days List'.'Days Column'\n",
                "expression",
            );
            let expression = map_expression(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty());
            assert_eq!(
                expression.parameter_values_column,
                Some(ParameterValuesColumn {
                    table: "Days List".to_string(),
                    column: "Days Column".to_string(),
                })
            );
        }

        #[test]
        fn notices_an_unreadable_parameter_values_column() {
            let mut skips = Vec::new();
            let node = map_one(
                "expression P = 1\n\tparameterValuesColumn: 'Unclosed\n",
                "expression",
            );
            let expression = map_expression(&node, Path::new("t"), &mut skips);

            assert_eq!(expression.parameter_values_column, None);
            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::MalformedValue);
        }

        /// The column side of the binding is an anonymous marker (kind 1 =
        /// dynamic M parameter); the inline and the block spelling must both
        /// stay silent — the authoritative half is the expression's property.
        #[test]
        fn the_column_side_binding_marker_stays_silent() {
            let mut skips = Vec::new();
            let inline = map_one(
                "column Days\n\tdataType: int64\n\tsourceColumn: Days\n\textendedProperty ParameterMetadata = {\"version\":2,\"kind\":1}\n",
                "column",
            );
            map_column(&inline, Path::new("t"), &mut skips);
            let block = map_one(
                "column Days\n\tdataType: int64\n\textendedProperty ParameterMetadata =\n\t\t\t\t{\n\t\t\t\t  \"version\": 2,\n\t\t\t\t  \"kind\": 1,\n\t\t\t\t  \"selectAllValue\": \"__SelectAll__\"\n\t\t\t\t}\n",
                "column",
            );
            map_column(&block, Path::new("t"), &mut skips);

            assert!(
                skips.is_empty(),
                "markers are Tier 1, never notices: {skips:?}"
            );
        }

        /// Field parameters (kind 2) and what-if parameters (version 0) share
        /// the `ParameterMetadata` name; they are not bindings and stay silent.
        #[test]
        fn field_and_what_if_parameter_markers_stay_silent() {
            let mut skips = Vec::new();
            for shape in ["{\"version\":3,\"kind\":2}", "{\"version\":0}"] {
                let node = map_one(
                    &format!(
                        "column C\n\tdataType: string\n\textendedProperty ParameterMetadata = {shape}\n"
                    ),
                    "column",
                );
                map_column(&node, Path::new("t"), &mut skips);
            }

            assert!(skips.is_empty(), "{skips:?}");
        }

        #[test]
        fn maps_a_measure_with_kpi_and_dynamic_format_string() {
            let mut skips = Vec::new();
            let node = map_one(
                "measure 'Growth %' =\n\t\tVAR p = 1\n\t\tRETURN p\n\tisHidden\n\tformatStringDefinition = \"0%\"\n\tdetailRowsDefinition = DR\n\tkpi\n\t\tstatusGraphic: Three Traffic Lights\n\t\ttargetExpression = [B]\n\t\tstatusExpression = IF(1, 1, -1)\n\t\ttrendExpression = [T]\n",
                "measure",
            );
            let measure = map_measure(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty());
            assert!(measure.is_hidden);
            assert_eq!(measure.expression, "VAR p = 1\nRETURN p");
            assert_eq!(measure.format_string_expression.as_deref(), Some("\"0%\""));
            assert_eq!(measure.detail_rows_expression.as_deref(), Some("DR"));
            let kpi = measure.kpi.expect("kpi mapped");
            assert_eq!(kpi.target_expression.as_deref(), Some("[B]"));
            assert_eq!(kpi.status_expression.as_deref(), Some("IF(1, 1, -1)"));
            assert_eq!(kpi.trend_expression.as_deref(), Some("[T]"));
        }

        /// The short KPI spellings are not valid TMDL — the AS engine rejects
        /// `target =` — so they must surface as drift here, not map silently.
        #[test]
        fn notices_the_invalid_short_kpi_spellings() {
            let mut skips = Vec::new();
            let node = map_one("measure M = 1\n\tkpi\n\t\ttarget = [B]\n", "measure");
            let measure = map_measure(&node, Path::new("t"), &mut skips);

            let kpi = measure.kpi.expect("kpi block still maps");
            assert_eq!(kpi.target_expression, None);
            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::UnknownProperty);
        }

        #[test]
        fn notices_a_measure_without_an_expression() {
            let mut skips = Vec::new();
            // `measure M` with no `=` at all: value None, noticed, kept empty.
            let node = map_one("measure M\n", "measure");
            let measure = map_measure(&node, Path::new("t"), &mut skips);

            assert_eq!(measure.expression, "");
            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::MalformedValue);
        }

        #[test]
        fn maps_calculated_columns_sort_and_group_by() {
            let mut skips = Vec::new();
            let node = map_one(
                "column 'Margin %' = DIVIDE([Sales Amount], 10)\n\tsortByColumn: 'Sales Amount'\n\trelatedColumnDetails\n\t\tgroupByColumn: 'A'\n\t\tgroupByColumn: B\n",
                "column",
            );
            let column = map_column(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty());
            assert_eq!(
                column.kind,
                ColumnKind::Calculated {
                    expression: "DIVIDE([Sales Amount], 10)".to_string()
                }
            );
            assert_eq!(column.sort_by_column.as_deref(), Some("Sales Amount"));
            assert_eq!(column.group_by_columns, ["A", "B"]);
        }

        #[test]
        fn maps_hierarchies_with_quoted_level_columns() {
            let mut skips = Vec::new();
            let node = map_one(
                "hierarchy Fiscal\n\tlevel 'Month Name'\n\t\tcolumn: 'Mth of year'\n\tlevel Year\n\t\tcolumn: YearNum\n",
                "hierarchy",
            );
            let hierarchy = map_hierarchy(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty());
            assert_eq!(
                hierarchy.levels,
                [
                    HierarchyLevel {
                        name: "Month Name".to_string(),
                        column: "Mth of year".to_string(),
                    },
                    HierarchyLevel {
                        name: "Year".to_string(),
                        column: "YearNum".to_string(),
                    }
                ]
            );
        }

        #[test]
        fn notices_a_level_without_a_column() {
            let mut skips = Vec::new();
            let node = map_one("hierarchy H\n\tlevel Year\n", "hierarchy");
            let hierarchy = map_hierarchy(&node, Path::new("t"), &mut skips);

            assert_eq!(hierarchy.levels[0].column, "");
            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::MalformedValue);
        }

        #[test]
        fn maps_calendar_column_groups() {
            let mut skips = Vec::new();
            let node = map_one(
                "calendar 'Fiscal Calendar'\n\tlineageTag: x\n\tcalendarColumnGroup\n\t\tcolumn: Year\n\t\tcolumn: 'Month Name'\n",
                "calendar",
            );
            let calendar = map_calendar(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty(), "{skips:#?}");
            assert_eq!(calendar.name, "Fiscal Calendar");
            assert!(calendar.primary_time_units.is_empty());
            assert_eq!(calendar.columns, ["Year", "Month Name"]);
        }

        #[test]
        fn maps_a_time_unit_association_group() {
            let mut skips = Vec::new();
            let node = map_one(
                "calendar 'Fiscal Calendar'\n\tcalendarColumnGroup = month\n\t\tprimaryColumn: Month Num\n\t\tassociatedColumn: 'Month Name'\n",
                "calendar",
            );
            let calendar = map_calendar(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty(), "{skips:#?}");
            assert_eq!(calendar.primary_time_units, ["month"]);
            assert_eq!(calendar.columns, ["Month Num", "Month Name"]);
        }

        #[test]
        fn notices_unknown_calendar_properties_without_losing_the_group() {
            let mut skips = Vec::new();
            let node = map_one(
                "calendar C\n\tcalendarColumnGroup\n\t\tcolumn: Year\n\t\tmystery: 1\n\tcalendarColumnGroup\n\t\tcolumn: Month\n",
                "calendar",
            );
            let calendar = map_calendar(&node, Path::new("t"), &mut skips);

            assert_eq!(calendar.columns, ["Year", "Month"]);
            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::UnknownProperty);
        }

        #[rstest]
        // (kind on the header, expected source)
        #[case::m("m", PartitionSource::M { expression: "let x = 1 in x".to_string() })]
        #[case::calculated(
            "calculated",
            PartitionSource::Calculated { expression: "TOPN(10, T)".to_string() }
        )]
        #[case::query("query", PartitionSource::Query { query: "SELECT 1".to_string() })]
        #[case::calculation_group(
            "calculationGroup",
            PartitionSource::Other { kind: Some("calculationGroup".to_string()) }
        )]
        #[case::entity(
            "entity",
            PartitionSource::Other { kind: Some("entity".to_string()) }
        )]
        fn maps_partition_kinds(#[case] kind: &str, #[case] expected: PartitionSource) {
            let mut skips = Vec::new();
            let text = match kind {
                "calculationGroup" | "entity" => format!("partition P = {kind}\n"),
                _ => format!(
                    "partition P = {kind}\n\tmode: import\n\tsource = {}\n",
                    match kind {
                        "m" => "let x = 1 in x",
                        "calculated" => "TOPN(10, T)",
                        _ => "SELECT 1",
                    }
                ),
            };
            let node = map_one(&text, "partition");
            let partition = map_partition(&node, "Sales", Path::new("t"), &mut skips);

            assert!(skips.is_empty());
            assert_eq!(partition.source, expected);
        }

        #[test]
        fn keeps_mixed_indent_rows_in_a_calculated_partition_source() {
            let path = Path::new("Slots.tmdl");
            let text = concat!(
                "table Slots\n",
                "\tpartition Slots = calculated\n",
                "\t\tsource =\n",
                "\t\t\tDATATABLE(\n",
                "\t\t\t    \"m\", STRING, {\n",
                "\t\t\t        {\"Echo\"},\n",
                "\t\t        {\"Tree\"}\n",
                "\t\t\t    }\n",
                "\t\t\t)\n",
                "\t\tmode: import\n",
            );
            let mut skips = Vec::new();
            let roots = parse_document(text, path, &mut skips, false).expect("valid TMDL");
            let partition = key_at(&roots[0], "partition");
            let mapped = map_partition(partition, "Slots", path, &mut skips);

            assert_eq!(
                mapped.source,
                PartitionSource::Calculated {
                    expression: "DATATABLE(\n    \"m\", STRING, {\n        {\"Echo\"},\n        {\"Tree\"}\n    }\n)"
                        .to_string()
                }
            );
            assert_eq!(key_at(partition, "mode").text(), Some("import"));
            assert!(skips.is_empty(), "{skips:?}");
        }

        #[test]
        fn notices_an_m_partition_without_a_source() {
            let mut skips = Vec::new();
            let node = map_one("partition P = m\n\tmode: import\n", "partition");
            let partition = map_partition(&node, "Sales", Path::new("t"), &mut skips);

            assert_eq!(
                partition.source,
                PartitionSource::M {
                    expression: String::new()
                }
            );
            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::MalformedValue);
        }

        #[test]
        fn notices_a_native_query_once_per_m_partition() {
            let mut skips = Vec::new();
            let node = map_one(
                "partition P = m\n\tsource = Value.NativeQuery(Source, \"SELECT 1\") & Odbc.Query(\"dsn\", \"SELECT 2\")\n",
                "partition",
            );
            let partition = map_partition(&node, "Sales", Path::new("Sales.tmdl"), &mut skips);

            assert!(matches!(partition.source, PartitionSource::M { .. }));
            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::OpaqueSource);
            assert_eq!(skips[0].location.as_deref(), Some("line 1"));
            assert_eq!(skips[0].path, Path::new("Sales.tmdl"));
            assert_eq!(
                skips[0].detail,
                "partition 'P' on table 'Sales' sources through a native query; references inside the SQL text are not analyzed."
            );
        }

        #[test]
        fn non_m_and_missing_partition_sources_do_not_false_notice() {
            for text in [
                "partition P = m\n\tsource = Sql.Database(\"srv\", \"db\")\n",
                "partition P = m\n",
                "partition P = query\n\tsource = Value.NativeQuery(Source, \"SELECT 1\")\n",
                "partition P = future\n\tsource = Value.NativeQuery(Source, \"SELECT 1\")\n",
            ] {
                let mut skips = Vec::new();
                let node = map_one(text, "partition");
                map_partition(&node, "Sales", Path::new("Sales.tmdl"), &mut skips);
                assert!(skips.iter().all(|skip| skip.kind != SkipKind::OpaqueSource));
            }
        }

        #[test]
        fn maps_relationships_with_quoted_tables_and_defaults_active() {
            let mut skips = Vec::new();
            let node = map_one(
                "relationship guid-1\n\tfromColumn: Sales.Key\n\ttoColumn: 'Sales Order'.Key\n",
                "relationship",
            );
            let relationship = map_relationship(&node, Path::new("t"), &mut skips).expect("mapped");

            assert!(skips.is_empty());
            assert!(relationship.is_active);
            assert_eq!(relationship.from_table, "Sales");
            assert_eq!(relationship.to_table, "Sales Order");
            assert_eq!(relationship.name.as_deref(), Some("guid-1"));
        }

        #[test]
        fn maps_inactive_relationships_and_ignores_unmodeled_flags() {
            let mut skips = Vec::new();
            let node = map_one(
                "relationship g\n\tisActive: false\n\tcrossFilteringBehavior: bothDirections\n\tfromColumn: A.X\n\ttoColumn: B.Y\n",
                "relationship",
            );
            let relationship = map_relationship(&node, Path::new("t"), &mut skips).expect("mapped");

            assert!(skips.is_empty());
            assert!(!relationship.is_active);
        }

        #[test]
        fn drops_a_relationship_with_missing_references() {
            let mut skips = Vec::new();
            let node = map_one("relationship g\n\tfromColumn: A.X\n", "relationship");

            assert!(map_relationship(&node, Path::new("t"), &mut skips).is_none());
            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::MalformedValue);
        }

        #[test]
        fn notices_an_unparseable_is_active() {
            let mut skips = Vec::new();
            let node = map_one(
                "relationship g\n\tisActive: maybe\n\tfromColumn: A.X\n\ttoColumn: B.Y\n",
                "relationship",
            );
            let relationship = map_relationship(&node, Path::new("t"), &mut skips).expect("mapped");

            assert!(
                relationship.is_active,
                "malformed value keeps the TOM default"
            );
            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::MalformedValue);
        }

        #[test]
        fn maps_roles_with_block_and_metadata_only_permissions() {
            let mut skips = Vec::new();
            let node = map_one(
                "role Admin\n\tmodelPermission: read\n\ttablePermission Sales =\n\t\tFILTER('Sales', [Amount] > 0)\n\ttablePermission 'Sales Order'\n",
                "role",
            );
            let role = map_role(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty());
            assert_eq!(role.name, "Admin");
            assert_eq!(
                role.table_permissions,
                [
                    TablePermission {
                        table: "Sales".to_string(),
                        filter_expression: Some("FILTER('Sales', [Amount] > 0)".to_string()),
                    },
                    TablePermission {
                        table: "Sales Order".to_string(),
                        filter_expression: None,
                    },
                ]
            );
        }

        /// Desktop serializes object-level security as a `columnPermission`
        /// child of the table permission it rides on (verified against the
        /// Analysis Services engine).
        #[test]
        fn maps_a_nested_column_permission() {
            let mut skips = Vec::new();
            let node = map_one(
                "role Admin\n\ttablePermission Sales = [Amount] > 0\n\t\tcolumnPermission 'Supplier Phone' = none\n",
                "role",
            );
            let role = map_role(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty());
            assert_eq!(
                role.column_permissions,
                [ColumnPermission {
                    table: "Sales".to_string(),
                    column: "Supplier Phone".to_string(),
                    metadata_permission: Some(MetadataPermission::Denied),
                }]
            );
            assert_eq!(
                role.table_permissions[0].filter_expression.as_deref(),
                Some("[Amount] > 0")
            );
        }

        /// The TMDL-view spelling carries the value in a
        /// `metadataPermission` child property instead.
        #[test]
        fn maps_column_permissions_with_metadata_permission_properties() {
            let mut skips = Vec::new();
            let node = map_one(
                "role Admin\n\ttablePermission Sales\n\t\tcolumnPermission Amount\n\t\t\tmetadataPermission: none\n\t\tcolumnPermission Phone\n\t\t\tmetadataPermission: read\n",
                "role",
            );
            let role = map_role(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty());
            assert_eq!(
                role.column_permissions,
                [
                    ColumnPermission {
                        table: "Sales".to_string(),
                        column: "Amount".to_string(),
                        metadata_permission: Some(MetadataPermission::Denied),
                    },
                    ColumnPermission {
                        table: "Sales".to_string(),
                        column: "Phone".to_string(),
                        metadata_permission: Some(MetadataPermission::Granted),
                    },
                ]
            );
        }

        /// A role-level sibling spells out its own target; quoted tables with
        /// `''` escapes and unquoted tables both load.
        #[test]
        fn maps_role_level_qualified_column_permissions() {
            let mut skips = Vec::new();
            let node = map_one(
                "role Admin\n\tcolumnPermission 'Sales''s Data'[Amount] = read\n\tcolumnPermission Sales[Phone] = none\n",
                "role",
            );
            let role = map_role(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty());
            assert_eq!(
                role.column_permissions,
                [
                    ColumnPermission {
                        table: "Sales's Data".to_string(),
                        column: "Amount".to_string(),
                        metadata_permission: Some(MetadataPermission::Granted),
                    },
                    ColumnPermission {
                        table: "Sales".to_string(),
                        column: "Phone".to_string(),
                        metadata_permission: Some(MetadataPermission::Denied),
                    },
                ]
            );
        }

        /// The permission still loads — it keeps the column alive — but the
        /// value it could not parse is drift worth noticing.
        #[test]
        fn notices_an_unknown_column_permission_value() {
            let mut skips = Vec::new();
            let node = map_one(
                "role Admin\n\ttablePermission Sales\n\t\tcolumnPermission Amount = sometimes\n",
                "role",
            );
            let role = map_role(&node, Path::new("t"), &mut skips);

            assert_eq!(role.column_permissions.len(), 1);
            assert_eq!(role.column_permissions[0].metadata_permission, None);
            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::MalformedValue);
            assert!(skips[0].detail.contains("'sometimes'"));
        }

        #[test]
        fn notices_unknown_properties_on_a_column_permission() {
            let mut skips = Vec::new();
            let node = map_one(
                "role Admin\n\ttablePermission Sales\n\t\tcolumnPermission Amount\n\t\t\tsomeFuturePermission: write\n",
                "role",
            );
            let role = map_role(&node, Path::new("t"), &mut skips);

            assert_eq!(role.column_permissions.len(), 1);
            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::UnknownProperty);
            assert!(skips[0].detail.contains("someFuturePermission"));
        }

        /// A sibling naming no table cannot be resolved to a column at all.
        #[test]
        fn notices_a_role_level_column_permission_without_a_table() {
            let mut skips = Vec::new();
            let node = map_one("role Admin\n\tcolumnPermission Amount = none\n", "role");
            let role = map_role(&node, Path::new("t"), &mut skips);

            assert!(role.column_permissions.is_empty());
            assert_eq!(skips.len(), 1);
            assert_eq!(skips[0].kind, SkipKind::MalformedValue);
        }

        /// Whole-table OLS rides on the table permission as a
        /// `metadataPermission` child; the value is unmodeled — the permission
        /// edge keeps the table alive either way — so it stays silent.
        #[test]
        fn maps_whole_table_ols_as_a_metadata_only_permission() {
            let mut skips = Vec::new();
            let node = map_one(
                "role Admin\n\ttablePermission Customers\n\t\tmetadataPermission: none\n",
                "role",
            );
            let role = map_role(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty());
            assert_eq!(
                role.table_permissions,
                [TablePermission {
                    table: "Customers".to_string(),
                    filter_expression: None,
                }]
            );
        }

        #[test]
        fn maps_calculation_groups_with_selection_expressions() {
            let mut skips = Vec::new();
            // Selection expressions carry their dynamic format strings as a
            // nested formatStringDefinition child (verified against the AS
            // engine; the standalone spellings are not valid TMDL).
            let node = map_one(
                "calculationGroup\n\tprecedence: 100\n\tcalculationItem Current = SELECTEDMEASURE()\n\tcalculationItem 'YoY %' = 1\n\t\tformatStringDefinition = \"0%\"\n\tnoSelectionExpression = SELECTEDMEASURE()\n\t\tformatStringDefinition = F()\n\tmultipleOrEmptySelectionExpression = ERROR(\"x\")\n\t\tformatStringDefinition = \"G\"\n",
                "calculationGroup",
            );
            let group = map_calculation_group(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty());
            assert_eq!(group.items.len(), 2);
            assert_eq!(
                group.items[1].format_string_expression.as_deref(),
                Some("\"0%\"")
            );
            assert_eq!(
                group.no_selection_expression.as_deref(),
                Some("SELECTEDMEASURE()")
            );
            assert_eq!(
                group.no_selection_format_string_expression.as_deref(),
                Some("F()")
            );
            assert_eq!(
                group.multiple_or_empty_selection_expression.as_deref(),
                Some("ERROR(\"x\")")
            );
            assert_eq!(
                group
                    .multiple_or_empty_selection_format_string_expression
                    .as_deref(),
                Some("\"G\"")
            );
        }
    }

    mod ignore_list {
        use super::*;

        /// Every key on the ignore list must actually be silent under the
        /// object that carries it — a typo in the list would surface as noise.
        #[test]
        fn silences_a_column_carrying_all_universal_metadata() {
            let mut skips = Vec::new();
            let text = "column C\n".to_string()
                + &[
                    "dataType",
                    "formatString",
                    "summarizeBy",
                    "sourceColumn",
                    "dataCategory",
                    "isNameInferred",
                    "isDataTypeInferred",
                    "isUnique",
                    "isDefaultImage",
                    "isAvailableInMdx",
                    "keepUniqueRows",
                    "lineageTag",
                    "tableDetailPosition",
                ]
                .iter()
                .map(|key| format!("\t{key}: x\n"))
                .collect::<String>()
                + "\tvariation V\n\t\tdefaultHierarchy: H\n\t\tisDefault\n\tshowAsVariationsOnly\n";
            let node = map_one(&text, "column");
            let column = map_column(&node, Path::new("t"), &mut skips);

            assert!(skips.is_empty(), "metadata keys must be silent: {skips:?}");
            // The child scan still finds modeled keys among the noise.
            assert!(key_at(&node, "dataType").value == NodeValue::Inline("x".to_string()));
            // The variation is no longer ignore-list noise: it is modeled, and
            // its children are consumed by the variation mapper, not the list.
            let variation = &column.variations[0];
            assert!(variation.is_default);
            assert_eq!(
                variation
                    .default_hierarchy
                    .as_ref()
                    .map(|h| h.hierarchy.as_str()),
                Some("H")
            );
        }

        /// The database metadata Fabric exports on every item (`id`,
        /// `compatibilityMode`, `language`) must ride the ignore list
        /// silently — they are metadata, not drift, and under the issue #60
        /// clean-ingest bar a spurious skip notice would suppress every
        /// broken-visual finding on an otherwise healthy model.
        #[test]
        fn database_metadata_keys_are_silent() {
            for key in ["compatibilityLevel", "compatibilityMode", "id", "language"] {
                let node = map_one(&format!("{key}: x"), key);
                assert!(is_ignored(&node), "{key} must be on the ignore list");
            }
        }
    }
}
