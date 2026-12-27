//! Browse analyzed objects by usage or inspect the fields bound in reports.
use egui_extras::{Column, TableBuilder};
use std::collections::{BTreeSet, HashMap, HashSet};

use eframe::egui::{self, Align, Label, RichText, Sense, TextEdit};
use ripbi_app::deps::Explorer;
use ripbi_app::inventory::Metadata;
use ripbi_app::output::kind_of;
use ripbi_core::{BindingEdge, ObjectId};

use crate::lineage::short_name;

/// Compact rows for the detail panel, also indexed by the object list.
pub(crate) fn properties(settings: &Metadata) -> Vec<(&'static str, String)> {
    match settings {
        Metadata::Table { storage_modes } => vec![(
            "Storage mode",
            if storage_modes.is_empty() {
                "No partitions".into()
            } else {
                storage_modes.join(", ")
            },
        )],
        Metadata::Partition {
            source,
            mode,
            effective_mode,
        } => vec![
            ("Source", source.clone()),
            ("Declared mode", mode.clone()),
            ("Effective mode", effective_mode.clone()),
        ],
        Metadata::Relationship {
            active,
            from_cardinality,
            to_cardinality,
            cross_filter,
            security_filter,
            rely_on_referential_integrity,
            ..
        } => {
            let direction = |value: &str| match value {
                "single" => "Single direction".to_owned(),
                "both" => "Both directions".to_owned(),
                "none" => "None".to_owned(),
                "automatic" => "Automatic".to_owned(),
                _ => value.to_owned(),
            };
            vec![
                ("Status", if *active { "Active" } else { "Inactive" }.into()),
                (
                    "Cardinality",
                    format!(
                        "{} : {}",
                        from_cardinality.symbol(),
                        to_cardinality.symbol()
                    ),
                ),
                ("Cross-filter", direction(cross_filter.label())),
                ("RLS filter", direction(security_filter)),
                (
                    "Assume referential integrity",
                    if *rely_on_referential_integrity {
                        "Yes"
                    } else {
                        "No"
                    }
                    .into(),
                ),
            ]
        }
    }
}

/// What a click on an object row asks for.
pub enum Pick {
    Select(ObjectId),
    /// A double-click: straight to its lineage.
    Open(ObjectId),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Model,
    Reports,
}

/// A visual's place: report, page and visual indices.
type Site = (usize, usize, usize);

pub struct Inventory {
    default_mode: Option<String>,
    items: Vec<Item>,
    expanded: HashSet<ObjectId>,
    collapsed_matches: HashSet<ObjectId>,
    summaries: HashMap<ObjectId, String>,
    tables: BTreeSet<String>,
    kinds: BTreeSet<&'static str>,
    table: Option<String>,
    kind: Option<&'static str>,
    usage: Option<bool>,
    report_search: String,
    expanded_reports: HashSet<Branch>,
    collapsed_reports: HashSet<Branch>,
    pub selection_hidden: bool,
    reports: Vec<Report>,
    unused: HashSet<ObjectId>,
    visuals: usize,
    /// The visuals each object reaches, to drill down from a model object.
    reach: HashMap<ObjectId, Vec<Reach>>,
    mode: Mode,
    search: String,
    /// Open the list to this object and scroll it into view, once.
    reveal: Option<ObjectId>,
    /// Open the reports tree to this visual and scroll it into view, once.
    reveal_site: Option<Site>,
}

#[derive(Clone)]
struct Item {
    id: ObjectId,
    name: String,
    folded: String,
    settings: String,
    storage: String,
    kind: &'static str,
    unused: bool,
}

struct TreeRow<'a> {
    item: &'a Item,
    child: bool,
    open: Option<bool>,
    context: bool,
}

/// Count every member of the table, independent of the current search.
fn member_summary(members: &[Item]) -> String {
    [("column", "columns"), ("measure", "measures")]
        .into_iter()
        .filter_map(|(kind, plural)| {
            let mut total = 0;
            let mut unused = 0;
            for member in members.iter().filter(|item| item.kind == kind) {
                total += 1;
                unused += usize::from(member.unused);
            }
            let label = if total == 1 { kind } else { plural };
            (total > 0).then(|| format!("{unused}/{total} {label} unused"))
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn same_table(a: &Item, b: &Item) -> bool {
    a.id.owning_table() == b.id.owning_table()
}

fn set_open<T: Clone + Eq + std::hash::Hash>(
    expanded: &mut HashSet<T>,
    collapsed_matches: &mut HashSet<T>,
    filtered: bool,
    id: &T,
    open: bool,
) {
    let set = if filtered {
        collapsed_matches
    } else {
        expanded
    };
    if open != filtered {
        set.insert(id.clone());
    } else {
        set.remove(id);
    }
}

struct Report {
    name: String,
    pages: Vec<Page>,
}

struct Page {
    name: String,
    visuals: Vec<Visual>,
}

struct Visual {
    is_visual: bool,
    title: String,
    kind: String,
    folded: String,
    fields: Vec<Item>,
}

/// A visual an object reaches, and the bound field it reaches it through
/// when that is not the object itself.
struct Reach {
    site: Site,
    via: Option<ObjectId>,
}

impl Item {
    fn new(id: &ObjectId, unused: &HashSet<ObjectId>) -> Self {
        let name = short_name(id);
        Self {
            folded: name.to_lowercase(),
            settings: String::new(),
            storage: String::new(),
            kind: kind_of(id),
            unused: unused.contains(id),
            id: id.clone(),
            name,
        }
    }
}

/// Members sort by kind in this order, then by name.
fn rank(kind: &str) -> usize {
    [
        "table",
        "column",
        "measure",
        "hierarchy",
        "calculation_item",
        "partition",
    ]
    .iter()
    .position(|k| *k == kind)
    .unwrap_or(usize::MAX)
}

fn by_kind_then_name(a: &Item, b: &Item) -> std::cmp::Ordering {
    (rank(a.kind), &a.folded).cmp(&(rank(b.kind), &b.folded))
}

impl Inventory {
    /// Groups the graph's objects and bindings, and works out what each
    /// object reaches. Run it off the UI thread: it walks the whole graph.
    pub fn build(explorer: &Explorer) -> Self {
        let unused: HashSet<_> = explorer
            .graph()
            .unused_objects()
            .into_iter()
            .map(|o| o.id)
            .collect();
        let mut items = Vec::new();
        let mut tables = BTreeSet::new();
        let mut kinds = BTreeSet::new();
        for id in explorer.object_ids() {
            let mut item = Item::new(id, &unused);
            // Index settings separately so they never affect name ordering.
            if let Some(settings) = explorer.metadata.get(id) {
                item.storage = match settings {
                    Metadata::Table { storage_modes } => storage_modes.join(", "),
                    Metadata::Partition { effective_mode, .. } => effective_mode.clone(),
                    _ => String::new(),
                };
                for (_, value) in properties(settings) {
                    item.settings.push(' ');
                    item.settings.push_str(&value.to_lowercase());
                }
            }
            if let Some(table) = id.owning_table() {
                tables.insert(table.as_str().to_owned());
            }
            kinds.insert(item.kind);
            items.push(item);
        }
        items.sort_by(|a, b| {
            let owner = |item: &Item| item.id.owning_table().is_none();
            owner(a)
                .cmp(&owner(b))
                .then_with(|| a.id.owning_table().cmp(&b.id.owning_table()))
                .then_with(|| by_kind_then_name(a, b))
        });
        let summaries = items
            .chunk_by(same_table)
            .filter_map(|group| {
                let (table, members) = group.split_first()?;
                (table.kind == "table").then(|| (table.id.clone(), member_summary(members)))
            })
            .collect();
        let (reports, visuals) = reports(explorer, &unused);
        let mut reach = reach(&reports, explorer);
        for sites in reach.values_mut() {
            sites.sort_by_key(|site| site.via.is_some());
        }
        Self {
            default_mode: explorer.default_mode.clone(),
            tables,
            expanded: HashSet::new(),
            collapsed_matches: HashSet::new(),
            summaries,
            items,
            kinds,
            table: None,
            kind: None,
            usage: None,
            report_search: String::new(),
            expanded_reports: HashSet::new(),
            collapsed_reports: HashSet::new(),
            selection_hidden: false,
            reports,
            unused,
            visuals,
            reach,
            mode: Mode::Model,
            search: String::new(),

            reveal: None,
            reveal_site: None,
        }
    }

    pub fn unused_ids(&self) -> HashSet<String> {
        self.unused.iter().map(ToString::to_string).collect()
    }

    pub fn is_unused(&self, id: &ObjectId) -> bool {
        self.unused.contains(id)
    }

    fn reset(&mut self) {
        self.usage = None;
        self.table = None;
        self.kind = None;
        self.search.clear();
    }

    pub fn reveal(&mut self, id: &ObjectId) {
        self.mode = Mode::Model;
        self.reset();
        self.reveal = Some(id.clone());
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, selected: Option<&ObjectId>) -> Option<Pick> {
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.mode, Mode::Model, "Objects");
            ui.selectable_value(&mut self.mode, Mode::Reports, "Report fields");
            if let Some(mode) = &self.default_mode {
                ui.small(format!(
                    "{} · Default mode {mode}",
                    crate::count_label(self.tables.len(), "table")
                ));
            }
        });
        self.selection_hidden = false;
        if self.mode == Mode::Reports {
            return self.reports_ui(ui, selected);
        }
        let changed = self.filters_ui(ui);
        let previous_usage = self.usage;
        let needle = self.search.trim().to_lowercase();
        let matches = |item: &Item| {
            let owner = item.id.owning_table();
            self.kind.is_none_or(|k| k == item.kind)
                && self
                    .table
                    .as_ref()
                    .is_none_or(|t| owner.is_some_and(|o| o.as_str() == t))
                && (Filter { needle: &needle }.keeps(item, false)
                    || owner.is_some_and(|o| o.folded().contains(&needle)))
        };
        let mut total = 0;
        let mut unused = 0;
        for item in self.items.iter().filter(|item| matches(item)) {
            total += 1;
            unused += usize::from(item.unused);
        }
        let mut expand_all = None;
        ui.horizontal_wrapped(|ui| {
            for (choice, title, n) in [
                (None, "All", total),
                (Some(false), "Used", total - unused),
                (Some(true), "Unused", unused),
            ] {
                ui.selectable_value(&mut self.usage, choice, format!("{title} ({n})"));
            }
            if !self.tables.is_empty() {
                if ui.link("Expand all").clicked() {
                    expand_all = Some(true);
                }
                if ui.link("Collapse all").clicked() {
                    expand_all = Some(false);
                }
            }
        });
        ui.small("Usage reflects analyzed inputs only. Check external consumers before deleting.");
        let filtered = self.kind.is_some()
            || self.table.is_some()
            || self.usage.is_some()
            || !needle.is_empty();
        let changed = changed || previous_usage != self.usage;
        if changed {
            self.collapsed_matches.clear();
        }
        let visible =
            |item: &Item| matches(item) && self.usage.is_none_or(|unused| unused == item.unused);
        let mut rows = Vec::new();
        self.selection_hidden = selected.is_some();
        for group in self.items.chunk_by(same_table) {
            let (table, members) = match group {
                [table, rest @ ..] if table.kind == "table" => (Some(table), rest),
                _ => (None, group),
            };

            let mut show_members = true;
            if let Some(table) = table {
                let context = !visible(table);
                if !context && selected == Some(&table.id) {
                    self.selection_hidden = false;
                }
                let children = members.iter().any(&visible);
                if context && !children {
                    continue;
                }
                if let Some(open) = expand_all {
                    set_open(
                        &mut self.expanded,
                        &mut self.collapsed_matches,
                        filtered,
                        &table.id,
                        open,
                    );
                }
                if self
                    .reveal
                    .as_ref()
                    .is_some_and(|id| id.owning_table() == table.id.owning_table())
                {
                    self.expanded.insert(table.id.clone());
                }
                show_members = if filtered {
                    !self.collapsed_matches.contains(&table.id)
                } else {
                    self.expanded.contains(&table.id)
                };
                rows.push(TreeRow {
                    item: table,
                    child: false,
                    open: children.then_some(show_members),
                    context,
                });
            }
            for item in members.iter().filter(|item| visible(item)) {
                if selected == Some(&item.id) {
                    self.selection_hidden = false;
                }
                if show_members {
                    rows.push(TreeRow {
                        item,
                        child: table.is_some(),
                        open: None,
                        context: false,
                    });
                }
            }
        }
        if rows.is_empty() {
            ui.weak("No matching objects. Reset the filters to see all objects.");
            return None;
        }
        let width = ui.available_width();
        let reveal = self
            .reveal
            .take()
            .and_then(|id| rows.iter().position(|i| i.item.id == id));
        let mut pick = None;
        let mut toggle = None;
        tree_grid(ui, false, rows.len(), reveal, changed, |mut row| {
            let entry = &rows[row.index()];
            let item = entry.item;
            let mut arrow = false;
            let active = selected == Some(&item.id);
            row.set_selected(active);
            let mut select = |res: egui::Response| {
                if res.double_clicked() {
                    pick = Some(Pick::Open(item.id.clone()));
                } else if res.clicked() {
                    pick = Some(Pick::Select(item.id.clone()));
                }
            };
            row.col(|ui| {
                if entry.child {
                    ui.add_space(42.0);
                } else if let Some(open) = entry.open {
                    arrow = disclosure(ui, open, &item.name);
                }
                crate::type_icon::show(ui, item.kind);
                let mut title = RichText::new(&item.name);
                if item.kind == "table" {
                    title = title.strong();
                }
                if entry.context {
                    title = title.weak();
                }
                select(
                    ui.add(
                        egui::Button::selectable(active, title)
                            .frame(false)
                            .truncate(),
                    )
                    .on_hover_text(item.id.to_string()),
                );
            });
            if width >= 310.0 {
                row.col(|ui| {
                    ui.add(
                        Label::new(crate::label(item.kind))
                            .selectable(false)
                            .truncate(),
                    );
                });
            }
            if width >= 790.0 {
                row.col(|ui| {
                    ui.add(Label::new(&item.storage).selectable(false).truncate())
                        .on_hover_text(&item.storage);
                });
            }
            row.col(|ui| usage(ui, (!entry.context).then_some(item)));
            if width >= 495.0 {
                row.col(|ui| {
                    self.usage_cell(ui, item);
                });
            }
            if arrow {
                toggle = Some((&item.id, entry.open == Some(false)));
            } else {
                select(row.response());
                if matches!(&pick, Some(Pick::Select(id)) if id == &item.id)
                    && let Some(open) = entry.open
                {
                    toggle = Some((&item.id, !open));
                    if entry.context {
                        pick = None;
                    }
                }
            }
        });
        if let Some((id, open)) = toggle {
            set_open(
                &mut self.expanded,
                &mut self.collapsed_matches,
                filtered,
                id,
                open,
            );
            ui.ctx().request_repaint();
        }
        pick
    }

    fn filters_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let previous = (
            self.kind,
            self.table.clone(),
            self.usage,
            self.search.clone(),
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 28.0;
            ui.add(
                TextEdit::singleline(&mut self.search)
                    .hint_text("Find object, table or mode")
                    .desired_width(190.0),
            );
            {
                let picker = egui::ComboBox::from_id_salt("inventory-kind")
                    .selected_text(self.kind.map_or_else(|| "All types".into(), crate::label))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.kind, None, "All types");
                        for &kind in &self.kinds {
                            ui.selectable_value(&mut self.kind, Some(kind), crate::label(kind));
                        }
                    });
                ui.ctx().accesskit_node_builder(picker.response.id, |node| {
                    node.set_label("Object type")
                });
            }
            let picker = egui::ComboBox::from_id_salt("inventory-table")
                .selected_text(self.table.as_deref().unwrap_or("All tables"))
                .truncate()
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.table, None, "All tables");
                    for name in &self.tables {
                        ui.selectable_value(&mut self.table, Some(name.clone()), name);
                    }
                });
            ui.ctx()
                .accesskit_node_builder(picker.response.id, |node| node.set_label("Table filter"));
            if ui.button("Reset").clicked() {
                self.reset();
            }
        });
        previous
            != (
                self.kind,
                self.table.clone(),
                self.usage,
                self.search.clone(),
            )
    }

    fn usage_cell(&self, ui: &mut egui::Ui, item: &Item) {
        if let Some(summary) = self.summaries.get(&item.id) {
            ui.add(Label::new(summary).selectable(false).truncate())
                .on_hover_text(summary);
        } else if let Some(sites) = self.reach.get(&item.id).filter(|_| !item.unused) {
            let (r, p, v) = sites[0].site;
            let page = &self.reports[r].pages[p];
            let mut label = format!("{} / {}", page.name, page.visuals[v].title);
            if sites.len() > 1 {
                label.push_str(&format!(" +{}", sites.len() - 1));
            }
            ui.add(Label::new(label).selectable(false).truncate())
                .on_hover_ui(|ui| {
                    for site in sites.iter().take(5) {
                        let (r, p, v) = site.site;
                        let report = &self.reports[r];
                        let page = &report.pages[p];
                        ui.label(format!(
                            "{} / {} / {}",
                            report.name, page.name, page.visuals[v].title
                        ));
                    }
                });
        }
    }

    pub fn summary(&self, id: &ObjectId) -> Option<&str> {
        self.summaries
            .get(id)
            .map(String::as_str)
            .filter(|text| !text.is_empty())
    }

    pub fn via(&self, id: &ObjectId) -> Option<&ObjectId> {
        self.reach
            .get(id)?
            .iter()
            .find_map(|site| site.via.as_ref())
    }

    pub fn report_usage(&mut self, ui: &mut egui::Ui, id: &ObjectId) {
        let sites = self.reach.get(id).map_or(&[][..], Vec::as_slice);
        if sites.is_empty() {
            return;
        }
        ui.add_space(8.0);
        ui.strong(format!("Report usage ({})", sites.len()));
        let expanded = ui.make_persistent_id(("all-sites", id));
        let show_all = ui.data(|data| data.get_temp::<bool>(expanded).unwrap_or_default());
        for site in sites.iter().take(if show_all { sites.len() } else { 3 }) {
            let (r, p, v) = site.site;
            let report = &self.reports[r];
            let page = &report.pages[p];
            let visual = &page.visuals[v];
            if ui
                .link(format!(
                    "{} / {} / {}",
                    report.name, page.name, visual.title
                ))
                .clicked()
            {
                self.mode = Mode::Reports;
                self.report_search.clear();
                self.reveal_site = Some(site.site);
            }
            if let Some(via) = &site.via {
                ui.small(format!("Through {via}"));
            } else {
                ui.small("Direct reference");
            }
        }
        if sites.len() > 3
            && ui
                .link(if show_all {
                    "Show fewer visuals"
                } else {
                    "Show all visuals"
                })
                .clicked()
        {
            ui.data_mut(|data| data.insert_temp(expanded, !show_all));
        }
    }

    fn reports_ui(&mut self, ui: &mut egui::Ui, selected: Option<&ObjectId>) -> Option<Pick> {
        if self.reports.is_empty() {
            ui.weak("No report bindings were read");
            return None;
        }
        let mut changed = false;
        let mut expand = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 28.0;
            changed = ui
                .add(
                    TextEdit::singleline(&mut self.report_search)
                        .hint_text("Find a report, page, visual or field")
                        .desired_width(240.0),
                )
                .changed();
            if ui.button("Reset").clicked() {
                self.report_search.clear();
                changed = true;
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(count(self.visuals, "visual"));
            if ui.link("Expand all").clicked() {
                expand = Some(true);
            }
            if ui.link("Collapse all").clicked() {
                expand = Some(false);
            }
        });
        ui.small("Expand a report and page to see the fields each visual uses.");
        if changed {
            self.collapsed_reports.clear();
        }
        let needle = self.report_search.trim().to_lowercase();
        let filter = Filter { needle: &needle };
        let filtered = filter.active();
        let target = self.reveal_site.take();
        if let Some((r, p, v)) = target {
            self.expanded_reports.extend([
                Branch::Report(r),
                Branch::Page(r, p),
                Branch::Visual((r, p, v)),
            ]);
        }
        let mut open = |branch| {
            if let Some(value) = expand {
                set_open(
                    &mut self.expanded_reports,
                    &mut self.collapsed_reports,
                    filtered,
                    &branch,
                    value,
                );
            }
            if filtered {
                !self.collapsed_reports.contains(&branch)
            } else {
                self.expanded_reports.contains(&branch)
            }
        };
        let mut rows = Vec::new();
        let mut reveal = None;
        for (r, report) in self.reports.iter().enumerate() {
            let named_report = filter.names(&report.name.to_lowercase());
            let mut shown = Vec::new();
            for (p, page) in report.pages.iter().enumerate() {
                let named_page = named_report || filter.names(&page.name.to_lowercase());
                let mut visuals = Vec::new();
                for (v, visual) in page.visuals.iter().enumerate() {
                    let named = named_page
                        || filter.names(&visual.folded)
                        || filter.names(&visual.kind.to_lowercase());
                    let fields: Vec<_> = visual
                        .fields
                        .iter()
                        .filter(|item| {
                            filter.keeps(item, named)
                                || item
                                    .id
                                    .owning_table()
                                    .is_some_and(|t| filter.names(t.folded()))
                        })
                        .collect();
                    if !fields.is_empty() {
                        visuals.push((v, visual, fields));
                    }
                }
                if !visuals.is_empty() {
                    shown.push((p, page, visuals));
                }
            }
            if shown.is_empty() {
                continue;
            }
            let branch = Branch::Report(r);
            let report_open = open(branch);
            rows.push(ReportRow::Group(
                branch,
                report_open,
                &report.name,
                "report",
                count(shown.len(), "page"),
            ));
            for (p, page, visuals) in shown {
                let branch = Branch::Page(r, p);
                let page_open = open(branch);
                if report_open {
                    rows.push(ReportRow::Group(branch, page_open, &page.name, "page", {
                        let n = visuals
                            .iter()
                            .filter(|(_, visual, _)| visual.is_visual)
                            .count();
                        if n == visuals.len() {
                            count(n, "visual")
                        } else if n == 0 {
                            "Settings only".to_owned()
                        } else {
                            format!("{} · settings", count(n, "visual"))
                        }
                    }));
                }
                for (v, visual, fields) in visuals {
                    let site = (r, p, v);
                    let branch = Branch::Visual(site);
                    let visual_open = open(branch);
                    if !report_open || !page_open {
                        continue;
                    }
                    if target == Some(site) {
                        reveal = Some(rows.len());
                    }
                    let mut info = count(fields.len(), "field");
                    if !visual.kind.is_empty() && visual.kind != visual.title {
                        info = format!("{} · {info}", visual.kind);
                    }
                    rows.push(ReportRow::Group(
                        branch,
                        visual_open,
                        &visual.title,
                        if visual.is_visual {
                            "visual"
                        } else {
                            "settings"
                        },
                        info,
                    ));
                    if visual_open {
                        rows.extend(fields.into_iter().map(ReportRow::Field));
                    }
                }
            }
        }
        if rows.is_empty() {
            ui.weak("No matching report fields. Reset the search to see all fields.");
            return None;
        }
        let width = ui.available_width();
        let mut pick = None;
        let mut toggle = None;
        tree_grid(ui, true, rows.len(), reveal, changed, |mut row| {
            let entry = &rows[row.index()];
            let (depth, title, kind, item) = match entry {
                ReportRow::Group(branch, _, title, kind, _) => {
                    (branch.depth(), *title, *kind, None)
                }
                ReportRow::Field(item) => (3, item.name.as_str(), item.kind, Some(*item)),
            };
            let active = item.is_some_and(|i| selected == Some(&i.id));
            row.set_selected(active);
            let mut clicked = false;
            let mut double = false;
            row.col(|ui| {
                if depth > 0 {
                    let indent = if width < 550.0 { 12.0 } else { 20.0 };
                    let arrow_space = if item.is_some() { 22.0 } else { 0.0 };
                    ui.add_space(depth as f32 * indent + arrow_space);
                }
                if let ReportRow::Group(_, open, ..) = entry {
                    clicked = disclosure(ui, *open, title);
                }
                crate::type_icon::show(ui, kind);
                let mut text = RichText::new(title);
                if depth == 0 {
                    text = text.strong();
                }
                let response = ui
                    .add(
                        egui::Button::selectable(active, text)
                            .frame(false)
                            .truncate(),
                    )
                    .on_hover_text(item.map_or_else(|| title.to_owned(), |i| i.id.to_string()));
                clicked |= response.clicked();
                double = response.double_clicked();
            });
            if width >= 310.0 {
                row.col(|ui| {
                    ui.add(Label::new(crate::label(kind)).selectable(false).truncate());
                });
            }
            if width >= 790.0 {
                row.col(|ui| {
                    if let Some(table) = item.and_then(|i| i.id.owning_table()) {
                        ui.add(Label::new(table.as_str()).selectable(false).truncate())
                            .on_hover_text(table.as_str());
                    }
                });
            }
            row.col(|ui| {
                if item.is_some() {
                    usage(ui, item);
                }
            });
            if width >= 495.0 {
                row.col(|ui| {
                    let details = match entry {
                        ReportRow::Group(_, _, _, _, info) => info.clone(),
                        ReportRow::Field(field) if width < 790.0 => field.id.to_string(),
                        ReportRow::Field(_) => "Direct reference".to_owned(),
                    };
                    ui.add(Label::new(&details).selectable(false).truncate())
                        .on_hover_text(details);
                });
            }
            let response = row.response();
            if clicked || response.clicked() {
                match entry {
                    ReportRow::Group(branch, open, ..) => {
                        toggle = Some((*branch, !open));
                    }
                    ReportRow::Field(field) => {
                        pick = Some(if double || response.double_clicked() {
                            Pick::Open(field.id.clone())
                        } else {
                            Pick::Select(field.id.clone())
                        });
                    }
                }
            }
        });
        if let Some((branch, open)) = toggle {
            set_open(
                &mut self.expanded_reports,
                &mut self.collapsed_reports,
                filtered,
                &branch,
                open,
            );
            ui.ctx().request_repaint();
        }
        pick
    }
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum Branch {
    Report(usize),
    Page(usize, usize),
    Visual(Site),
}

impl Branch {
    fn depth(self) -> usize {
        match self {
            Self::Report(_) => 0,
            Self::Page(..) => 1,
            Self::Visual(_) => 2,
        }
    }
}

enum ReportRow<'a> {
    Group(Branch, bool, &'a str, &'static str, String),
    Field(&'a Item),
}

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

pub(crate) fn disclosure(ui: &mut egui::Ui, open: bool, name: &str) -> bool {
    let action = if open { "Collapse" } else { "Expand" };
    let label = format!("{action} {name}");
    let button = ui
        .add(
            egui::Button::new("")
                .frame_when_inactive(false)
                .min_size(egui::vec2(24.0, 22.0)),
        )
        .on_hover_text(&label);
    let openness = ui.ctx().animate_bool(button.id.with(name), open);
    let rotation = egui::emath::Rot2::from_angle(openness * std::f32::consts::FRAC_PI_2);
    let point = |x, y| button.rect.center() + rotation * egui::vec2(x, y);
    let stroke = egui::Stroke::new(1.5, ui.style().interact(&button).fg_stroke.color);
    ui.painter()
        .line_segment([point(-2.0, -4.0), point(2.0, 0.0)], stroke);
    ui.painter()
        .line_segment([point(2.0, 0.0), point(-2.0, 4.0)], stroke);
    ui.ctx()
        .accesskit_node_builder(button.id, |node| node.set_label(label));
    button.clicked()
}

fn usage(ui: &mut egui::Ui, item: Option<&Item>) {
    let text = match item {
        None => RichText::new("—").weak(),
        Some(item) if item.unused => RichText::new("Unused").color(ui.visuals().warn_fg_color),
        Some(_) => RichText::new("Used").strong(),
    };
    ui.add(Label::new(text).selectable(false));
}

fn tree_grid(
    ui: &mut egui::Ui,
    reports: bool,
    len: usize,
    reveal: Option<usize>,
    changed: bool,
    render: impl FnMut(egui_extras::TableRow<'_, '_>),
) {
    let width = ui.available_width();
    let height = ui.text_style_height(&egui::TextStyle::Body) + 12.0;
    let mut grid = TableBuilder::new(ui)
        .id_salt(if reports {
            "inventory-reports"
        } else {
            "inventory-list"
        })
        .sense(Sense::click() - Sense::FOCUSABLE)
        .cell_layout(egui::Layout::left_to_right(Align::Center))
        .column(Column::remainder().clip(true));
    let mut headers = vec![if reports { "Report" } else { "Model" }];
    for (min, title, size) in [
        (310.0, "Type", 84.0),
        (790.0, if reports { "Table" } else { "Storage" }, 88.0),
        (0.0, "Usage", 64.0),
        (
            495.0,
            if reports { "Details" } else { "Usage details" },
            (width * 0.39).min(325.0),
        ),
    ] {
        if width >= min {
            grid = grid.column(Column::exact(size).clip(true));
            headers.push(title);
        }
    }
    if let Some(index) = reveal {
        grid = grid.scroll_to_row(index, Some(Align::Center));
    } else if changed {
        grid = grid.scroll_to_row(0, Some(Align::TOP));
    }
    grid.header(height, |mut header| {
        for title in headers {
            header.col(|ui| {
                ui.strong(title);
            });
        }
    })
    .body(|body| body.rows(height, len, render));
}

/// The tree's filter for one frame.
struct Filter<'a> {
    needle: &'a str,
}

impl Filter<'_> {
    fn active(&self) -> bool {
        !self.needle.is_empty()
    }

    /// Whether a group's own name matches, keeping all of its members.
    fn names(&self, folded: &str) -> bool {
        !self.needle.is_empty() && folded.contains(self.needle)
    }

    fn keeps(&self, item: &Item, named: bool) -> bool {
        self.needle.is_empty()
            || named
            || item.folded.contains(self.needle)
            || item.kind.contains(self.needle)
            || item.settings.contains(self.needle)
    }
}

/// The reports' pages and visuals, in report order, from the live bindings
/// (bookmark state is left out); the second value counts the visuals.
fn reports(explorer: &Explorer, unused: &HashSet<ObjectId>) -> (Vec<Report>, usize) {
    let key = |name: &Option<ripbi_core::NameKey>| {
        name.as_ref()
            .map_or(String::new(), |name| name.folded().to_owned())
    };
    let mut reports: Vec<Report> = Vec::new();
    let mut report_at: HashMap<String, usize> = HashMap::new();
    let mut page_at: HashMap<(usize, String), usize> = HashMap::new();
    let mut visual_at: HashMap<(usize, usize, String), usize> = HashMap::new();
    let mut listed: HashSet<(usize, usize, usize, &ObjectId)> = HashSet::new();
    let mut visuals = 0;
    for (id, binding) in explorer.bindings() {
        if binding.bookmark.is_some() {
            continue;
        }
        let r = *report_at.entry(key(&binding.report)).or_insert_with(|| {
            reports.push(Report {
                name: report_name(binding),
                pages: Vec::new(),
            });
            reports.len() - 1
        });
        let pages = &mut reports[r].pages;
        let p = *page_at.entry((r, key(&binding.page))).or_insert_with(|| {
            pages.push(Page {
                name: page_name(binding),
                visuals: Vec::new(),
            });
            pages.len() - 1
        });
        let page = &mut pages[p];
        let v = *visual_at
            .entry((r, p, key(&binding.visual)))
            .or_insert_with(|| {
                let (title, kind) = visual_label(binding);
                visuals += usize::from(binding.visual.is_some());
                page.visuals.push(Visual {
                    is_visual: binding.visual.is_some(),
                    folded: title.to_lowercase(),
                    title,
                    kind,
                    fields: Vec::new(),
                });
                page.visuals.len() - 1
            });
        if listed.insert((r, p, v, id)) {
            page.visuals[v].fields.push(Item::new(id, unused));
        }
    }
    for visual in reports
        .iter_mut()
        .flat_map(|report| &mut report.pages)
        .flat_map(|page| &mut page.visuals)
    {
        visual.fields.sort_by(by_kind_then_name);
    }
    (reports, visuals)
}

/// For every object, the visuals whose bound fields use it, transitively:
/// a column reaches the visuals of every measure built on it.
fn reach(reports: &[Report], explorer: &Explorer) -> HashMap<ObjectId, Vec<Reach>> {
    // What each bound field uses, walked once per field.
    let mut upstream: HashMap<&ObjectId, Vec<&ObjectId>> = HashMap::new();
    let mut reach: HashMap<ObjectId, Vec<Reach>> = HashMap::new();
    let mut seen: HashSet<(&ObjectId, Site)> = HashSet::new();
    for (r, report) in reports.iter().enumerate() {
        for (p, page) in report.pages.iter().enumerate() {
            for (v, visual) in page.visuals.iter().enumerate() {
                let site = (r, p, v);
                // Direct bindings first, so an object bound here is never
                // listed as reaching it only through another field.
                for field in &visual.fields {
                    if seen.insert((&field.id, site)) {
                        reach
                            .entry(field.id.clone())
                            .or_default()
                            .push(Reach { site, via: None });
                    }
                }
                for field in &visual.fields {
                    let walked = upstream
                        .entry(&field.id)
                        .or_insert_with(|| explorer.graph().field_dependencies(&field.id));
                    for &object in walked.iter() {
                        if seen.insert((object, site)) {
                            reach.entry(object.clone()).or_default().push(Reach {
                                site,
                                via: Some(field.id.clone()),
                            });
                        }
                    }
                }
            }
        }
    }
    reach
}

fn report_name(binding: &BindingEdge) -> String {
    binding
        .report
        .as_ref()
        .map_or("Report".to_owned(), |report| report.as_str().to_owned())
}

fn page_name(binding: &BindingEdge) -> String {
    binding
        .labels
        .page
        .clone()
        .or_else(|| binding.page.as_ref().map(|page| page.as_str().to_owned()))
        .unwrap_or_else(|| "Report-level filters".to_owned())
}

/// The visual's title and type, or a filter group outside visuals.
fn visual_label(binding: &BindingEdge) -> (String, String) {
    let labels = &binding.labels;
    match &binding.visual {
        Some(visual) => (
            labels
                .visual_title
                .clone()
                .or_else(|| labels.visual_type.clone())
                .unwrap_or_else(|| visual.as_str().to_owned()),
            labels.visual_type.clone().unwrap_or_default(),
        ),
        None if binding.page.is_some() => ("Page settings".to_owned(), String::new()),
        None => ("Report filters".to_owned(), String::new()),
    }
}

/// Where a binding lives, in the words Power BI Desktop shows: the kind of
/// use, the visual's title or type, its page, and its report.
pub(crate) fn site_text(binding: &BindingEdge) -> String {
    if binding.kind == ripbi_core::BindingSite::PageRefreshChangeDetection {
        return binding.located().to_string();
    }
    let (title, _) = visual_label(binding);
    let mut text = format!("{} — {title}", binding.kind);
    if binding.visual.is_some() || binding.page.is_some() {
        text.push_str(&format!(" on {}", page_name(binding)));
    }
    if let Some(report) = &binding.report {
        text.push_str(&format!(" ({})", report.as_str()));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sample's inventory holds every graph object once, with its
    /// reports' visuals and the fields they bind; what a bound field uses
    /// reaches that field's visual through it.
    #[test]
    fn lists_every_object_and_what_reaches_each_visual() {
        let explorer = crate::lineage::tests::sample();
        let inventory = Inventory::build(&explorer);
        assert_eq!(inventory.items.len(), explorer.object_ids().count());
        assert!(inventory.visuals > 0);

        let (field, site) = inventory
            .reports
            .iter()
            .enumerate()
            .flat_map(|(r, report)| {
                report.pages.iter().enumerate().flat_map(move |(p, page)| {
                    page.visuals
                        .iter()
                        .enumerate()
                        .flat_map(move |(v, visual)| {
                            visual.fields.iter().map(move |field| (field, (r, p, v)))
                        })
                })
            })
            .find(|(field, _)| !explorer.graph().field_dependencies(&field.id).is_empty())
            .expect("a bound field that uses something");
        let direct = &inventory.reach[&field.id];
        assert!(
            direct
                .iter()
                .any(|reach| reach.site == site && reach.via.is_none())
        );
        let used = explorer.graph().field_dependencies(&field.id)[0];
        assert!(inventory.reach[used].iter().any(|reach| reach.site == site));
    }
}
