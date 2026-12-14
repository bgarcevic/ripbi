//! Fabric apps as report consumers.
//!
//! Fabric and Rayfin manifests identify the project and its semantic models.
//! Rayfin traces DAX arguments to their semantic-model connectors. Apps with
//! only a Fabric manifest use the literal lexer below for possible bindings.

mod agent;
mod archive;
mod bundle;
pub use agent::is_data_agent;
mod rayfin;
mod snapshot;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use super::{Ingested, SkipKind, SkipNotice};
use crate::Result;
use crate::report::{CodeLiteral, ReportModel};

/// Project markers relative to the app root.
const RAYFIN_MANIFEST: &str = "rayfin/rayfin.yml";
const DEPLOYED: &str = "rayfin.yml";
const MANIFESTS: [&str; 2] = ["fabric.yaml", "fabric.yml"];

/// Source extensions read for literals.
const EXTENSIONS: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// Folders that never hold the app's own runtime source: dependencies,
/// build output, and test suites. Dot-folders (`.git`, `.agents`, …) are
/// skipped too — agent skill kits there carry their own example queries.
const SKIPPED_DIRS: [&str; 7] = [
    "node_modules",
    "dist",
    "build",
    "out",
    "coverage",
    "__tests__",
    "__mocks__",
];

/// Fabric or Rayfin manifest, or a Python project containing a snapshot consumer.
pub(super) fn is_app(path: &Path) -> bool {
    path.is_dir()
        && (MANIFESTS.iter().any(|name| path.join(name).is_file())
            || path.join(RAYFIN_MANIFEST).is_file()
            || path.join(DEPLOYED).is_file()
            || ((path.join("pyproject.toml").is_file() || path.join("package.json").is_file())
                && project_snapshot(path).detected()))
}

/// One declared route. Keep its profile and workspace together with the item
/// so two profiles sharing a connector do not collapse into one destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConnection {
    /// Fabric profile name, absent on top-level or deployed connections.
    pub profile: Option<String>,
    /// Connector name used by the app.
    pub alias: String,
    /// Owning workspace GUID when known.
    pub workspace_id: Option<String>,
    /// Semantic model GUID when known.
    pub item_id: Option<String>,
}

/// Models from project manifests and traced snapshot destinations.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppModels {
    /// Per-profile destinations before deduplication.
    pub connections: Vec<AppConnection>,
    /// The distinct Fabric model keys and Rayfin semantic-model connector names.
    pub aliases: Vec<String>,
    /// The `itemId` GUIDs under those keys, lowercased and deduplicated.
    /// Placeholders (the nil GUID, `${…}` substitutions, anything not
    /// GUID-shaped) are left out: they name no model.
    pub item_ids: Vec<String>,
    /// Real service IDs attached to each model alias, across profiles.
    pub ids_by_alias: BTreeMap<String, Vec<String>>,
}

/// Reads the models the app manifests name. Missing, unreadable, or
/// unexpected YAML yields what could be read — never an error: pairing
/// treats an empty result as unresolved.
pub(super) fn models(path: &Path) -> AppModels {
    if is_data_agent(path) {
        return agent::catalog(path);
    }
    let mut models = declared_models(path, Profiles::All);
    project_snapshot(path).catalog(&mut models);
    models
}

fn project_snapshot(path: &Path) -> snapshot::Snapshot {
    let mut python = Vec::new();
    let mut files = Vec::new();
    if collect_sources(path, &mut files, &mut HashSet::new(), &mut python).is_ok() {
        trace_snapshots(path, &python, &files)
    } else {
        snapshot::Snapshot::default()
    }
}

fn trace_snapshots(root: &Path, python: &[PathBuf], files: &[PathBuf]) -> snapshot::Snapshot {
    let mut snapshot = snapshot::trace(root, python);
    rayfin::node_snapshot::trace(root, files, &mut snapshot);
    snapshot.finish_caches();
    snapshot
}

enum Profiles<'a> {
    All,
    Active,
    ServiceId(&'a str),
}

fn declared_models(path: &Path, profiles: Profiles<'_>) -> AppModels {
    let text = MANIFESTS
        .iter()
        .find_map(|name| fs::read_to_string(path.join(name)).ok())
        .unwrap_or_default();
    let mut found = manifest_models(&text, profiles);
    for file in [DEPLOYED, RAYFIN_MANIFEST] {
        if let Ok(text) = fs::read_to_string(path.join(file)) {
            add_connectors(&text, &mut found);
        }
    }
    found
}

/// Rayfin uses either a map keyed by connector name or a list of named connectors.
fn add_connectors(text: &str, found: &mut AppModels) {
    use serde_json::Value;

    let Ok(manifest) = serde_saphyr::from_str::<Value>(text) else {
        return;
    };
    let mut add = |alias: Option<&str>, connector: &Value| {
        let kind = connector.get("connector").or_else(|| connector.get("type"));
        if kind.and_then(Value::as_str) != Some("fabric-semanticmodel") {
            return;
        }
        if let Some(alias) = alias.filter(|name| !name.is_empty())
            && !found.aliases.iter().any(|existing| existing == alias)
        {
            found.aliases.push(alias.to_owned());
        }
        if let Some(name) = alias {
            found.connection(None, name, &connector["config"]);
        } else if let Some(id) = connector.pointer("/config/itemId").and_then(Value::as_str) {
            found.add_item_id(None, id);
        }
    };
    match manifest.get("connectors") {
        Some(Value::Object(connectors)) => {
            for (name, connector) in connectors {
                add(Some(name), connector);
            }
        }
        Some(Value::Array(connectors)) => {
            for connector in connectors {
                add(connector.get("name").and_then(Value::as_str), connector);
            }
        }
        _ => {}
    }
}

impl AppModels {
    /// Read only the connector declarations in a deployed rayfin.yml.
    #[must_use]
    pub fn from_rayfin_manifest(text: &str) -> Self {
        let mut models = Self::default();
        add_connectors(text, &mut models);
        models
    }

    fn connection(&mut self, profile: Option<&str>, alias: &str, config: &serde_json::Value) {
        let guid = |key: &str| {
            config
                .get(key)
                .and_then(|v| v.as_str())
                .filter(|s| is_guid(s))
                .map(str::to_ascii_lowercase)
        };
        let item_id = guid("itemId");
        if let Some(id) = &item_id {
            self.add_item_id(Some(alias), id);
        }
        if !self.aliases.iter().any(|a| a == alias) {
            self.aliases.push(alias.into());
        }
        self.connections.push(AppConnection {
            profile: profile.map(str::to_owned),
            alias: alias.into(),
            workspace_id: guid("workspaceId"),
            item_id,
        });
    }

    fn add_item_id(&mut self, alias: Option<&str>, value: &str) {
        if is_guid(value) {
            let id = value.to_ascii_lowercase();
            if let Some(alias) = alias {
                let ids = self.ids_by_alias.entry(alias.into()).or_default();
                if !ids.contains(&id) {
                    ids.push(id.clone());
                }
            }
            if !self.item_ids.contains(&id) {
                self.item_ids.push(id);
            }
        }
    }
}

fn semantic_models(
    section: &serde_json::Value,
) -> Option<&serde_json::Map<String, serde_json::Value>> {
    section.get("semanticModels")?.as_object()
}

/// Discovery needs every deployment. A fetched model can select a different
/// environment from the active profile in the local checkout.
impl Profiles<'_> {
    fn select<'a>(&self, doc: &'a serde_json::Value) -> Option<&'a str> {
        let profiles = doc.get("profiles")?.as_object()?;
        match self {
            Self::All => None,
            Self::Active => {
                let name = doc.get("activeProfile")?.as_str()?;
                profiles.contains_key(name).then_some(name)
            }
            Self::ServiceId(id) => {
                let mut matching = profiles.iter().filter_map(|(name, section)| {
                    semantic_models(section)?
                        .values()
                        .any(|config| {
                            config["itemId"]
                                .as_str()
                                .is_some_and(|item| item.eq_ignore_ascii_case(id))
                        })
                        .then_some(name.as_str())
                });
                let name = matching.next()?;
                matching.next().is_none().then_some(name)
            }
        }
    }
}

fn manifest_models(text: &str, scope: Profiles<'_>) -> AppModels {
    let Ok(doc) = serde_saphyr::from_str::<serde_json::Value>(text) else {
        return block_models(text);
    };
    let selected = scope.select(&doc);
    // The tolerant walk preserves declaration order but loses profile identity.
    // Use it only when collecting all candidates, including ambiguous ones.
    let mut found = if selected.is_none() {
        block_models(text)
    } else {
        AppModels::default()
    };
    let mut read = |profile: Option<&str>, section: &serde_json::Value| {
        if let Some(models) = semantic_models(section) {
            for (alias, config) in models {
                found.connection(profile, alias, config);
            }
        }
    };
    read(None, &doc);
    if let Some(profiles) = doc.get("profiles").and_then(|v| v.as_object()) {
        for (name, section) in profiles {
            if selected.is_none_or(|active| active == name) {
                read(Some(name), section);
            }
        }
    }
    found
}

/// Recover aliases and item IDs from block mappings even in partial YAML.
fn block_models(text: &str) -> AppModels {
    let mut found = AppModels::default();
    // The open keys, innermost last, with their indentation.
    let mut stack: Vec<(usize, String)> = Vec::new();
    for raw in text.lines() {
        let line = strip_comment(raw);
        let content = line.trim_start();
        if content.is_empty() || content.starts_with("---") {
            continue;
        }
        let mut indent = line.len() - content.len();
        let content = match content.strip_prefix("- ") {
            Some(rest) => {
                indent += 2;
                rest.trim_start()
            }
            None => content,
        };
        let Some((key, value)) = content.split_once(':') else {
            continue;
        };
        let key = unquote(key.trim());
        let value = unquote(value.trim());
        while stack.last().is_some_and(|(open, _)| *open >= indent) {
            stack.pop();
        }
        let parent = stack.last().map(|(_, key)| key.as_str());
        let grandparent = stack
            .len()
            .checked_sub(2)
            .map(|index| stack[index].1.as_str());
        if parent.is_some_and(|parent| parent.eq_ignore_ascii_case("semanticModels"))
            && !found.aliases.iter().any(|alias| alias == key)
        {
            found.aliases.push(key.to_string());
        }
        if grandparent.is_some_and(|key| key.eq_ignore_ascii_case("semanticModels"))
            && key.eq_ignore_ascii_case("itemId")
        {
            found.add_item_id(parent, value);
        }
        if value.is_empty() {
            stack.push((indent, key.to_string()));
        }
    }
    found
}

/// `line` without a trailing `# comment` outside quotes.
fn strip_comment(line: &str) -> &str {
    let mut quote = None;
    let mut previous = ' ';
    for (index, c) in line.char_indices() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' && previous.is_whitespace() => return &line[..index],
            None => {}
        }
        previous = c;
    }
    line
}

fn unquote(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .or_else(|| {
            value
                .strip_prefix('\'')
                .and_then(|rest| rest.strip_suffix('\''))
        })
        .unwrap_or(value)
}

/// A real item GUID: `8-4-4-4-12` hex digits, not the nil GUID templates
/// ship as a placeholder.
fn is_guid(value: &str) -> bool {
    let groups: Vec<&str> = value.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(group, len)| group.len() == len && group.chars().all(|c| c.is_ascii_hexdigit()))
        && value.chars().any(|c| c != '0' && c != '-')
}

/// Collects frontend bindings and snapshot queries for the selected model.
pub(super) fn load(
    path: &Path,
    names: &[&str],
    service_id: Option<&str>,
    explicit_pair: bool,
) -> Result<Ingested<ReportModel>> {
    if is_data_agent(path) {
        return Ok(agent::load(path, names, service_id, explicit_pair));
    }
    let mut skips = Vec::new();
    let mut files = Vec::new();
    let mut dax_files = HashSet::new();
    let mut python = Vec::new();
    collect_sources(path, &mut files, &mut dax_files, &mut python)?;
    let built_only = files.is_empty()
        && (path.join(DEPLOYED).is_file()
            || path.join(RAYFIN_MANIFEST).is_file()
            || MANIFESTS.iter().any(|name| path.join(name).is_file()));
    if built_only {
        for dir in ["dist", "build", "out"] {
            let dir = path.join(dir);
            if dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                collect_sources(&dir, &mut files, &mut dax_files, &mut Vec::new())?;
            }
        }
    }
    let snapshot = trace_snapshots(path, &python, &files);
    let catalog = declared_models(
        path,
        service_id.map_or(Profiles::Active, Profiles::ServiceId),
    );
    let queries = snapshot.for_model(path, names, service_id, &catalog, &mut skips);
    let deployed = path.join(DEPLOYED).is_file();
    let rayfin = deployed || path.join(RAYFIN_MANIFEST).is_file();
    let mut sources = Vec::new();
    let mut imported = BTreeSet::new();
    if deployed {
        archive::read(path, &mut sources, &mut skips);
    }
    if !rayfin && !MANIFESTS.iter().any(|name| path.join(name).is_file()) {
        files.clear();
    }
    if files.is_empty() && sources.is_empty() && !snapshot.detected() && skips.is_empty() {
        skips.push(SkipNotice {
            path: path.to_owned(),
            location: None,
            kind: SkipKind::NotAnalyzed,
            detail: "no readable app scripts were found".into(),
        });
    }
    files.sort();
    let mut code = Vec::new();
    for file in &files {
        let relative = relative_name(path, file);
        let text = match fs::read_to_string(file) {
            Ok(text) => text,
            Err(error) => {
                skips.push(SkipNotice {
                    path: file.clone(),
                    location: None,
                    kind: SkipKind::MalformedValue,
                    detail: format!("source file could not be read as UTF-8: {error}"),
                });
                continue;
            }
        };
        if rayfin {
            sources.push((relative, text));
            continue;
        }
        if snapshot.node_sources.contains(&relative) {
            continue;
        }
        let mut imports = Vec::new();
        code.extend(literals(&text, &relative, &mut imports));
        sources.push((relative.clone(), text));
        for (line, specifier) in imports {
            let query = import_path(&relative, &specifier).map(|p| path.join(p));
            if let Some(query) = query.filter(|p| dax_files.contains(p)) {
                imported.insert(query);
            } else {
                skips.push(SkipNotice {
                    path: file.clone(),
                    location: Some(format!("line {line}")),
                    kind: SkipKind::NotAnalyzed,
                    detail: format!(
                        "DAX import '{specifier}?raw' could not be resolved inside the app"
                    ),
                });
            }
        }
    }
    bundle::expand(path, &mut sources, &mut skips);
    // Bundled code can hide the SDK call behind a generated wrapper. Keep
    // complete DAX literals as candidates when no call can be identified.
    for (file, source) in &sources {
        if (deployed || file.starts_with("mapped/") || built_only && rayfin)
            && source.to_ascii_lowercase().contains("evaluate")
        {
            code.extend(
                literals(source, file, &mut vec![])
                    .into_iter()
                    .filter(|lit| snapshot::is_dax(&lit.text))
                    .map(|mut lit| {
                        lit.uncertain = true;
                        lit
                    }),
            );
        }
    }
    let routes = rayfin::trace(
        path,
        sources,
        &dax_files,
        &mut skips,
        (!rayfin).then_some(&mut code),
    );
    if rayfin || !routes.is_empty() {
        // Once calls are traceable, raw imports and unrelated labels are not bindings.
        if !routes.is_empty() {
            code.clear();
            imported.clear();
        }
        let fold = |s: &str| {
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        };
        let names: Vec<_> = names.iter().map(|name| fold(name)).collect();
        let mut matched = HashSet::new();
        if let Some(id) = service_id {
            matched.extend(catalog.ids_by_alias.iter().filter_map(|(alias, ids)| {
                ids.iter()
                    .any(|value| value.eq_ignore_ascii_case(id))
                    .then_some(alias.as_str())
            }));
        }
        if matched.is_empty() {
            let mut candidates = catalog.aliases.iter().filter(|alias| {
                (service_id.is_none() || !catalog.ids_by_alias.contains_key(*alias))
                    && (names.contains(&fold(alias))
                        || explicit_pair && catalog.aliases.len() == 1 && !snapshot.detected())
            });
            if let Some(alias) = candidates.next()
                && candidates.next().is_none()
            {
                matched.insert(alias);
            }
        }
        if matched.is_empty()
            && explicit_pair
            && service_id.is_some()
            && !catalog.item_ids.is_empty()
            && queries.is_empty()
        {
            skips.push(SkipNotice {
                path: path.to_owned(),
                location: None,
                kind: SkipKind::NotAnalyzed,
                detail: "the selected model ID conflicts with the configured app destinations"
                    .into(),
            });
        }
        if routes.is_empty()
            && !snapshot.detected()
            && (deployed || !catalog.aliases.is_empty() || !dax_files.is_empty())
            && skips.is_empty()
        {
            skips.push(SkipNotice {
                path: path.to_owned(),
                location: None,
                kind: SkipKind::NotAnalyzed,
                detail: "no semantic-model connector call or supported snapshot query was traced"
                    .into(),
            });
        }
        for (alias, evidence) in routes {
            if matched.contains(alias.as_str()) {
                let ambiguous = catalog
                    .ids_by_alias
                    .get(&alias)
                    .is_some_and(|ids| ids.len() > 1);
                if ambiguous {
                    skips.push(SkipNotice {
                        path:path.to_owned(),
                        location:None,
                        kind:SkipKind::NotAnalyzed,
                        detail:format!("connector '{alias}' has conflicting model IDs across configurations; retained candidate references"),
                    });
                }
                code.extend(evidence.queries.into_iter().map(|mut q| {
                    q.uncertain |= ambiguous;
                    q
                }));
                skips.extend(evidence.skips);
            } else if !catalog.aliases.contains(&alias)
                || matched.is_empty()
                    && !(service_id.is_some() && catalog.ids_by_alias.contains_key(&alias))
            {
                // A plausible route must protect its dependencies, even when
                // no single model can be inferred for the call.
                if alias.is_empty()
                    || names.contains(&fold(&alias))
                    || explicit_pair && queries.is_empty()
                {
                    code.extend(evidence.queries.into_iter().map(|mut q| {
                        q.uncertain = true;
                        q
                    }));
                }
                skips.extend(evidence.skips);
                skips.push(SkipNotice {
                    path: path.to_owned(),
                    location: None,
                    kind: SkipKind::NotAnalyzed,
                    detail: if alias.is_empty() {
                        "the semantic-model connector is dynamic; retained static query candidates"
                            .into()
                    } else {
                        format!(
                            "could not pair semantic-model connector '{alias}' with a local model"
                        )
                    },
                });
            }
        }
    }
    if !rayfin
        && (catalog.aliases.len() > 1 || catalog.item_ids.len() > 1)
        && (!imported.is_empty() || code.iter().any(|q| q.connector.is_none()))
    {
        for literal in &mut code {
            literal.uncertain |= literal.connector.is_none();
        }
        skips.push(SkipNotice {
            path:path.to_owned(),
            location:None,
            kind:SkipKind::NotAnalyzed,
            detail:"multiple semantic models and no query-specific connector; retained candidate literals".into(),
        });
    }
    for query in imported {
        match fs::read_to_string(&query) {
            Ok(text) => code.push(CodeLiteral {
                inferred: false,
                schema_table: false,
                uncertain: catalog.aliases.len() > 1 || catalog.item_ids.len() > 1,
                file: relative_name(path, &query),
                line: 1,
                text,
                whole: false,
                connector: None,
            }),
            Err(error) => skips.push(SkipNotice {
                path: query,
                location: None,
                kind: SkipKind::MalformedValue,
                detail: format!("DAX query could not be read: {error}"),
            }),
        }
    }
    code.sort_by(|a, b| {
        (&a.file, a.line, &a.connector, &a.text).cmp(&(&b.file, b.line, &b.connector, &b.text))
    });
    code.dedup();
    let value = ReportModel {
        kind: crate::report::ReportKind::FabricApp,
        name: app_name(path),
        code,
        queries,
        ..Default::default()
    };
    Ok(Ingested { value, skips })
}

fn relative_name(root: &Path, file: &Path) -> String {
    file.strip_prefix(root)
        .unwrap_or(file)
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Resolve relative module specifiers lexically, then look them up only among
/// files the app walk actually saw (excluding symlinks and skipped folders).
fn import_path(importer: &str, specifier: &str) -> Option<PathBuf> {
    if !specifier.starts_with("./") && !specifier.starts_with("../") {
        return None;
    }
    let mut path = Path::new(importer).parent()?.to_owned();
    for component in Path::new(specifier).components() {
        match component {
            Component::Normal(name) => path.push(name),
            Component::CurDir => {}
            Component::ParentDir if path.pop() => {}
            _ => return None,
        }
    }
    Some(path)
}

fn collect_sources(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    dax_files: &mut HashSet<PathBuf>,
    python: &mut Vec<PathBuf>,
) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if !name.starts_with('.')
                && !SKIPPED_DIRS.contains(&name.as_ref())
                && !matches!(name.as_ref(), "__pycache__" | "site-packages" | "venv")
                && !path.join("pyvenv.cfg").is_file()
            {
                collect_sources(&path, out, dax_files, python)?;
            }
        } else if kind.is_file()
            && name.ends_with(".py")
            && !name.starts_with("test_")
            && !name.ends_with("_test.py")
        {
            python.push(path);
        } else if kind.is_file() && is_source(&name) {
            out.push(path);
        } else if kind.is_file() && name.ends_with(".dax") {
            dax_files.insert(path);
        }
    }
    Ok(())
}

/// A runtime source file: a JS/TS extension, not a declaration file or a
/// test.
fn is_source(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some((stem, extension)) = lower.rsplit_once('.') else {
        return false;
    };
    EXTENSIONS.contains(&extension)
        && !stem.ends_with(".d")
        && !stem.ends_with(".test")
        && !stem.ends_with(".spec")
}

/// The app's name: Rayfin's `rayfin/rayfin.yml` `name:`, else `package.json`
/// `name`, else the folder name.
fn app_name(path: &Path) -> Option<String> {
    let rayfin = fs::read_to_string(path.join(RAYFIN_MANIFEST))
        .or_else(|_| fs::read_to_string(path.join(DEPLOYED)))
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                let value = line.strip_prefix("name:")?.trim();
                let value = value.trim_matches(|c| c == '"' || c == '\'');
                (!value.is_empty()).then(|| value.to_string())
            })
        });
    let package = || {
        let text = fs::read_to_string(path.join("package.json")).ok()?;
        let json: serde_json::Value = serde_json::from_str(&text).ok()?;
        json.get("name")?.as_str().map(str::to_string)
    };
    let folder = || {
        let canonical = fs::canonicalize(path).ok();
        canonical
            .as_deref()
            .unwrap_or(path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    };
    rayfin.or_else(package).or_else(folder)
}

/// Every string literal in one JavaScript/TypeScript source, in file order.
///
/// Quoted strings yield one literal each; a template literal yields one per
/// text run between `${…}` interpolations (whose code is lexed in turn), and
/// only an interpolation-free template is [`whole`](CodeLiteral::whole).
/// Comments and regular-expression literals are skipped. Empty runs are
/// dropped.
fn literals(source: &str, file: &str, imports: &mut Vec<(usize, String)>) -> Vec<CodeLiteral> {
    let mut lexer = Lexer {
        bytes: source.as_bytes(),
        source,
        file,
        i: 0,
        line: 1,
        out: Vec::new(),
    };
    lexer.run(imports);
    lexer.out
}

struct Lexer<'a> {
    bytes: &'a [u8],
    source: &'a str,
    file: &'a str,
    i: usize,
    line: usize,
    out: Vec<CodeLiteral>,
}

impl Lexer<'_> {
    fn run(&mut self, imports: &mut Vec<(usize, String)>) {
        // Brace depth inside each open `${…}`, innermost last.
        let mut interpolations: Vec<usize> = Vec::new();
        // Whether a `/` here starts a regular expression rather than dividing.
        let mut regex_ok = true;
        let mut after_from = false;
        while let Some(&byte) = self.bytes.get(self.i) {
            let trivia = byte.is_ascii_whitespace()
                || (byte == b'/' && matches!(self.bytes.get(self.i + 1), Some(b'/' | b'*')));
            let module_specifier = after_from;
            if !trivia {
                after_from = false;
            }
            match byte {
                b'\n' => {
                    self.line += 1;
                    self.i += 1;
                }
                b'/' if self.bytes.get(self.i + 1) == Some(&b'/') => {
                    while self.bytes.get(self.i).is_some_and(|&b| b != b'\n') {
                        self.i += 1;
                    }
                }
                b'/' if self.bytes.get(self.i + 1) == Some(&b'*') => {
                    let end = self.source[self.i + 2..]
                        .find("*/")
                        .map_or(self.bytes.len(), |end| self.i + 2 + end + 2);
                    self.advance_to(end);
                }
                b'/' if regex_ok => {
                    self.regex();
                    regex_ok = false;
                }
                b'\'' | b'"' => {
                    let position = self.out.len();
                    self.quoted(byte);
                    if module_specifier
                        && let Some(literal) = self.out.get(position)
                        && let Some(path) = literal
                            .text
                            .strip_suffix("?raw")
                            .filter(|p| p.ends_with(".dax"))
                    {
                        imports.push((literal.line, path.to_owned()));
                    }
                    regex_ok = false;
                }
                b'`' => {
                    self.i += 1;
                    if self.template(true) {
                        interpolations.push(0);
                        regex_ok = true;
                    } else {
                        regex_ok = false;
                    }
                }
                b'{' => {
                    if let Some(depth) = interpolations.last_mut() {
                        *depth += 1;
                    }
                    self.i += 1;
                    regex_ok = true;
                }
                b'}' => {
                    self.i += 1;
                    match interpolations.last_mut() {
                        Some(0) => {
                            interpolations.pop();
                            if self.template(false) {
                                interpolations.push(0);
                                regex_ok = true;
                            } else {
                                regex_ok = false;
                            }
                        }
                        Some(depth) => {
                            *depth -= 1;
                            regex_ok = true;
                        }
                        None => regex_ok = true,
                    }
                }
                b')' | b']' => {
                    self.i += 1;
                    regex_ok = false;
                }
                b if b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80 => {
                    let start = self.i;
                    while self.bytes.get(self.i).is_some_and(|&b| {
                        b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
                    }) {
                        self.i += 1;
                    }
                    let word = &self.source[start..self.i];
                    after_from = word == "from";
                    regex_ok = matches!(
                        word,
                        "return"
                            | "typeof"
                            | "case"
                            | "in"
                            | "of"
                            | "new"
                            | "delete"
                            | "void"
                            | "throw"
                            | "instanceof"
                            | "yield"
                            | "await"
                            | "else"
                            | "do"
                    );
                }
                b if b.is_ascii_whitespace() => self.i += 1,
                _ => {
                    self.i += 1;
                    regex_ok = true;
                }
            }
        }
    }

    /// Moves to `end`, counting the line breaks passed.
    fn advance_to(&mut self, end: usize) {
        let end = end.min(self.bytes.len());
        self.line += self.bytes[self.i..end]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
        self.i = end;
    }

    /// A `'…'` or `"…"` string starting at `self.i`. An unterminated string
    /// ends at the line break and yields nothing.
    fn quoted(&mut self, quote: u8) {
        let line = self.line;
        self.i += 1;
        let mut text = String::new();
        loop {
            match self.bytes.get(self.i) {
                None | Some(b'\n') => return,
                Some(&b) if b == quote => {
                    self.i += 1;
                    self.push(line, text, true);
                    return;
                }
                Some(b'\\') => self.escape(&mut text),
                Some(_) => self.char_into(&mut text),
            }
        }
    }

    /// One template text run, starting just after a backtick (`open`) or
    /// after an interpolation's closing brace. Returns whether it stopped at
    /// a `${`, leaving the lexer inside an interpolation.
    fn template(&mut self, open: bool) -> bool {
        let line = self.line;
        let mut text = String::new();
        loop {
            match self.bytes.get(self.i) {
                None => {
                    self.push(line, text, false);
                    return false;
                }
                Some(b'`') => {
                    self.i += 1;
                    self.push(line, text, open);
                    return false;
                }
                Some(b'$') if self.bytes.get(self.i + 1) == Some(&b'{') => {
                    self.i += 2;
                    self.push(line, text, false);
                    return true;
                }
                Some(b'\\') => self.escape(&mut text),
                Some(b'\n') => {
                    self.line += 1;
                    self.i += 1;
                    text.push('\n');
                }
                Some(_) => self.char_into(&mut text),
            }
        }
    }

    /// A regular-expression literal starting at `self.i`. One that does not
    /// close on its line was a division after all: only the `/` is consumed.
    fn regex(&mut self) {
        let mut j = self.i + 1;
        let mut class = false;
        loop {
            match self.bytes.get(j) {
                None | Some(b'\n') => {
                    self.i += 1;
                    return;
                }
                Some(b'\\') => j += 2,
                Some(b'[') => {
                    class = true;
                    j += 1;
                }
                Some(b']') => {
                    class = false;
                    j += 1;
                }
                Some(b'/') if !class => break,
                Some(_) => j += 1,
            }
        }
        j += 1;
        while self.bytes.get(j).is_some_and(u8::is_ascii_alphabetic) {
            j += 1;
        }
        self.i = j;
    }

    /// Decodes the escape sequence at `self.i` (a backslash) into `text`.
    fn escape(&mut self, text: &mut String) {
        self.i += 1;
        let Some(&b) = self.bytes.get(self.i) else {
            return;
        };
        let simple = match b {
            b'n' => Some('\n'),
            b't' => Some('\t'),
            b'r' => Some('\r'),
            b'b' => Some('\u{8}'),
            b'f' => Some('\u{c}'),
            b'v' => Some('\u{b}'),
            b'0' if !self.bytes.get(self.i + 1).is_some_and(u8::is_ascii_digit) => Some('\0'),
            _ => None,
        };
        if let Some(c) = simple {
            text.push(c);
            self.i += 1;
            return;
        }
        match b {
            // A line continuation contributes nothing.
            b'\n' => {
                self.line += 1;
                self.i += 1;
            }
            b'\r' => {
                self.i += 1;
                if self.bytes.get(self.i) == Some(&b'\n') {
                    self.line += 1;
                    self.i += 1;
                }
            }
            b'x' => self.hex(text, 1, 2),
            b'u' if self.bytes.get(self.i + 1) == Some(&b'{') => {
                let close = self.source[self.i..].find('}').map(|p| self.i + p);
                let code = close
                    .and_then(|close| u32::from_str_radix(&self.source[self.i + 2..close], 16).ok())
                    .and_then(char::from_u32);
                match (code, close) {
                    (Some(c), Some(close)) => {
                        text.push(c);
                        self.i = close + 1;
                    }
                    _ => self.char_into(text),
                }
            }
            b'u' => self.hex(text, 1, 4),
            _ => self.char_into(text),
        }
    }

    /// A fixed-width hex escape: `width` digits after `skip` bytes. A
    /// malformed one is kept as its letter, as browsers did before ES2018.
    fn hex(&mut self, text: &mut String, skip: usize, width: usize) {
        let start = self.i + skip;
        let code = self
            .source
            .get(start..start + width)
            .and_then(|digits| u32::from_str_radix(digits, 16).ok())
            .and_then(char::from_u32);
        match code {
            Some(c) => {
                text.push(c);
                self.i = start + width;
            }
            None => self.char_into(text),
        }
    }

    /// Copies the character at `self.i` into `text`.
    fn char_into(&mut self, text: &mut String) {
        let c = self.source[self.i..].chars().next().unwrap_or('\u{fffd}');
        text.push(c);
        self.i += c.len_utf8().max(1);
    }

    fn push(&mut self, line: usize, text: String, whole: bool) {
        if !text.is_empty() {
            self.out.push(CodeLiteral {
                inferred: false,
                schema_table: false,
                uncertain: false,
                file: self.file.to_string(),
                line,
                text,
                whole,
                connector: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AppModels, Profiles, literals, manifest_models};

    #[test]
    fn manifest_models_span_profiles_and_skip_placeholder_ids() {
        let yaml = "\
activeProfile: DEV # the local one
profiles:
  DEV:
    semanticModels:
      sales:
        workspaceId: 00000000-0000-0000-0000-000000000000
        itemId: 00000000-0000-0000-0000-000000000000
  TEST:
    semanticModels:
      sales:
        itemId: '${SALES_ITEM_ID}'
      \"hr\":
        itemId: 11111111-2222-3333-4444-555555555555
  PROD:
    semanticModels:
      sales:
        workspaceId: aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee
        itemId: ABCDEF01-2345-6789-ABCD-EF0123456789
";
        let models = manifest_models(yaml, Profiles::All);
        assert_eq!(models.aliases, ["sales", "hr"]);
        assert_eq!(
            models.ids_by_alias["sales"],
            ["abcdef01-2345-6789-abcd-ef0123456789"]
        );
        assert_eq!(
            models.ids_by_alias["hr"],
            ["11111111-2222-3333-4444-555555555555"]
        );
        assert_eq!(models.item_ids.len(), 2);
        let prod = models
            .connections
            .iter()
            .find(|c| c.profile.as_deref() == Some("PROD"))
            .unwrap();
        assert_eq!(prod.alias, "sales");
        assert_eq!(
            prod.workspace_id.as_deref(),
            Some("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee")
        );
    }

    #[test]
    fn manifest_models_read_a_top_level_section() {
        let yaml = "semanticModels:\n  finance:\n    itemId: 11111111-2222-3333-4444-555555555555\nother:\n  semantic: x\n";
        let found = manifest_models(yaml, Profiles::All);
        assert_eq!(found.aliases, ["finance"]);
        assert_eq!(found.item_ids, ["11111111-2222-3333-4444-555555555555"]);
    }

    #[test]
    fn rayfin_connectors_merge_with_fabric_profiles_and_only_pair_semantic_models() {
        let mut models = manifest_models("semanticModels:\n  sales: {}", Profiles::All);
        super::add_connectors(
            r#"
connectors:
  sales:
    connector: fabric-semanticmodel
    config: {itemId: ABCDEF01-2345-6789-ABCD-EF0123456789}
  orders:
    connector: sql
    config: {itemId: 11111111-2222-3333-4444-555555555555}
"#,
            &mut models,
        );
        super::add_connectors(
            r#"
connectors:
  - name: transitModel
    config:
      itemId: 00000000-0000-0000-0000-000000000000
    type: fabric-semanticmodel
  - name: storage
    type: storage
"#,
            &mut models,
        );
        assert_eq!(models.aliases, ["sales", "transitModel"]);
        assert_eq!(models.item_ids, ["abcdef01-2345-6789-abcd-ef0123456789"]);
    }

    #[test]
    fn manifest_without_models_reads_empty() {
        assert_eq!(
            manifest_models("name: app\n", Profiles::All),
            AppModels::default()
        );
        assert_eq!(manifest_models("", Profiles::All), AppModels::default());
    }

    fn texts(source: &str) -> Vec<(String, bool)> {
        literals(source, "a.ts", &mut Vec::new())
            .into_iter()
            .map(|literal| (literal.text, literal.whole))
            .collect()
    }

    #[test]
    fn quoted_strings_decode_escapes() {
        assert_eq!(
            texts(r#"const a = 'P&L Rows'; const b = "it\"s"; const c = 'Bob\'s!';"#),
            [
                ("P&L Rows".to_string(), true),
                ("it\"s".to_string(), true),
                ("Bob's!".to_string(), true),
            ]
        );
    }

    #[test]
    fn templates_split_at_interpolations() {
        let source = "const q = `EVALUATE ${t}[${c}]`; const w = `'Sales'[Amount]`;";
        assert_eq!(
            texts(source),
            [
                ("EVALUATE ".to_string(), false),
                ("[".to_string(), false),
                ("]".to_string(), false),
                ("'Sales'[Amount]".to_string(), true),
            ]
        );
    }

    #[test]
    fn interpolations_lex_their_own_strings_and_nested_templates() {
        let source = "`a${ f({ k: 'X' }) }b${ `in${y}ner` }c`";
        assert_eq!(
            texts(source),
            [
                ("a".to_string(), false),
                ("X".to_string(), true),
                ("b".to_string(), false),
                ("in".to_string(), false),
                ("ner".to_string(), false),
                ("c".to_string(), false),
            ]
        );
    }

    #[test]
    fn comments_and_regexes_are_skipped() {
        let source = "// 'Date'[Month]\n/* [Total] */ s.replace(/'/g, \"''\"); x = a / b / 'c';";
        assert_eq!(
            texts(source),
            [("''".to_string(), true), ("c".to_string(), true)]
        );
    }

    #[test]
    fn an_unterminated_quote_ends_at_the_line_break() {
        let source = "<p>Don't panic</p>\nconst t = 'Sales';";
        let found = literals(source, "a.tsx", &mut Vec::new());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text, "Sales");
        assert_eq!(found[0].line, 2);
    }

    #[test]
    fn lines_count_through_multiline_templates() {
        let source = "const q = `EVALUATE\n  'T'[C]`;\nconst n = 'N';";
        let found = literals(source, "a.ts", &mut Vec::new());
        assert_eq!(found[0].line, 1);
        assert_eq!(found[1].line, 3);
    }
}
