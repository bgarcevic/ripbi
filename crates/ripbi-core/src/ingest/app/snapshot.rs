//! Static Python snapshot consumers. Follow a builder invocation through local
//! functions to its HTTP request. Query text, destination and written documents
//! share the same call frame. No application code runs during ingestion.
mod batch;
mod eval;
pub(super) use batch::{Batch, fits_budget, is_dax, map_insert, scalar_interpolations};

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use tree_sitter::{Node, Parser, Tree};

use super::{AppModels, SkipKind, SkipNotice, is_guid};
use crate::report::ReportQuery;

#[derive(Default)]
pub(super) struct Snapshot {
    pub(super) node_sources: BTreeSet<String>,
    queries: BTreeSet<(String, String, String)>,
    models: BTreeMap<String, BTreeSet<String>>,
    cache_targets: BTreeMap<String, BTreeSet<String>>,
    notices: BTreeSet<(String, String, String)>,
}

impl Snapshot {
    pub(super) fn catalog(&self, out: &mut AppModels) {
        for target in self
            .queries
            .iter()
            .chain(&self.notices)
            .map(|(target, _, _)| target)
            .filter(|s| !s.is_empty())
        {
            if is_guid(target) {
                out.add_item_id(None, target);
            }
            for alias in self.names(target) {
                if !out.aliases.contains(&alias) {
                    out.aliases.push(alias.clone());
                }
                out.add_item_id(Some(&alias), target);
            }
        }
    }

    fn names(&self, target: &str) -> Vec<String> {
        if is_guid(target) {
            self.models
                .get(target)
                .into_iter()
                .flatten()
                .cloned()
                .collect()
        } else {
            vec![target.into()]
        }
    }

    pub(super) fn for_model(
        &self,
        root: &Path,
        names: &[&str],
        id: Option<&str>,
        catalog: &AppModels,
        skips: &mut Vec<SkipNotice>,
    ) -> Vec<ReportQuery> {
        let matches = |target: &str| {
            if is_guid(target)
                && let Some(id) = id
            {
                return target.eq_ignore_ascii_case(id);
            }
            self.names(target)
                .iter()
                .any(|alias| names.iter().any(|n| n.eq_ignore_ascii_case(alias)))
                || catalog.ids_by_alias.iter().any(|(alias, ids)| {
                    names.iter().any(|n| n.eq_ignore_ascii_case(alias))
                        && ids.iter().any(|i| i.eq_ignore_ascii_case(target))
                })
        };
        for (target, site, detail) in &self.notices {
            if target.is_empty() || matches(target) {
                skips.push(SkipNotice {
                    path: root.to_owned(),
                    location: Some(site.clone()),
                    kind: SkipKind::NotAnalyzed,
                    detail: detail.clone(),
                });
            }
        }
        let mut queries = vec![];
        for (target, site, text) in &self.queries {
            if matches(target) {
                queries.push(ReportQuery {
                    explicit_projection: true,
                    dataset: None,
                    connection: format!("executeQueries on {target} at {site}"),
                    text: text.clone(),
                });
            } else if is_guid(target)
                && id.is_none()
                && self.names(target).is_empty()
                && !catalog
                    .item_ids
                    .iter()
                    .any(|i| i.eq_ignore_ascii_case(target))
            {
                let detail =
                    format!("cannot pair executeQueries dataset {target} with the local model");
                if !skips.iter().any(|s| s.detail == detail) {
                    skips.push(SkipNotice {
                        path: root.into(),
                        location: Some(site.clone()),
                        kind: SkipKind::NotAnalyzed,
                        detail,
                    });
                }
            }
        }
        queries
    }

    /// Two independent entry points (possibly in different languages) can
    /// overwrite the same output mapping. Its shipped keys cannot distinguish them.
    pub(super) fn finish_caches(&mut self) {
        self.queries.retain(|(target, location, _)| {
            if self
                .cache_targets
                .get(location)
                .is_some_and(|targets| targets.len() != 1 || targets.contains(""))
            {
                self.notices.insert((
                    target.clone(),
                    location.clone(),
                    "snapshot output has multiple or unresolved dataset destinations".into(),
                ));
                false
            } else {
                true
            }
        });
    }

    pub(super) fn detected(&self) -> bool {
        !self.queries.is_empty() || !self.notices.is_empty()
    }
}

struct Module {
    path: PathBuf,
    source: String,
    tree: Tree,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Site<'a> {
    m: usize,
    n: Node<'a>,
}

impl<'a> Site<'a> {
    fn kind(self) -> &'a str {
        self.n.kind()
    }
    fn field(self, k: &str) -> Option<Self> {
        self.n.child_by_field_name(k).map(|n| Self { n, ..self })
    }
    fn children(self) -> impl Iterator<Item = Self> {
        (0..self.n.named_child_count())
            .filter_map(move |i| {
                self.n
                    .named_child(u32::try_from(i).ok()?)
                    .map(|n| Self { n, ..self })
            })
            .filter(|n| n.kind() != "comment")
    }
    fn first(self) -> Option<Self> {
        self.children().next()
    }
}

type Env = BTreeMap<String, Value>;

/// Abstract values needed at the two boundaries (HTTP and local JSON).
/// Unknown query keys have identity so a persisted key can be traced through
/// dictionary copies without treating arbitrary result labels as queries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Value {
    #[default]
    Unknown,
    Bool(bool),
    Text(String, String),
    Symbol(String),
    Path(PathBuf),
    File(PathBuf),
    Parents(PathBuf),
    Map(Env),
    Keyed(BTreeSet<String>),
    Seq(Vec<Value>),
    Instance(usize, String, Env),
    Request(String, Box<Value>),
    Serialized(Box<Value>),
    HttpClient,
}
impl Value {
    pub(super) fn string(&self) -> Option<&str> {
        if let Self::Text(s, _) = self {
            Some(s)
        } else {
            None
        }
    }
    pub(super) fn member(&self, key: &str) -> Value {
        match self {
            Self::Map(m) | Self::Instance(_, _, m) => m.get(key).cloned().unwrap_or_default(),
            Self::Symbol(s) => Self::Symbol(format!("{s}[{key}]")),
            _ => Self::Unknown,
        }
    }
}

struct Program<'a> {
    root: &'a Path,
    modules: &'a [Module],
    globals: HashMap<(usize, String), Site<'a>>,
    imports: HashMap<(usize, String), (usize, String)>,
    methods: HashMap<(usize, String, String), Site<'a>>,
    libraries: HashMap<(usize, String), String>,
    namespaces: HashMap<(usize, String), usize>,
}

impl<'a> Program<'a> {
    fn text(&self, s: Site<'a>) -> &'a str {
        &self.modules[s.m].source[s.n.byte_range()]
    }
    fn site(&self, s: Site) -> String {
        format!(
            "{}:{}",
            self.modules[s.m].path.display(),
            s.n.start_position().row + 1
        )
    }
    fn def(&self, m: usize, name: &str) -> Option<Site<'a>> {
        let mut key = if let Some((module, symbol)) = name.rsplit_once('.') {
            (
                *self.namespaces.get(&(m, module.into()))?,
                symbol.to_owned(),
            )
        } else {
            (m, name.to_owned())
        };
        for _ in 0..16 {
            if let Some(def) = self.globals.get(&key) {
                return Some(*def);
            }
            key = self.imports.get(&key)?.clone();
        }
        None
    }
    fn index_import(&mut self, stmt: Site<'a>) {
        let from = stmt.field("module_name");
        for entry in stmt.children().filter(|n| Some(*n) != from) {
            let item = entry.field("name").unwrap_or(entry);
            let name = self.text(item);
            let module = from.map_or(name, |f| self.text(f));
            let alias = entry.field("alias").map_or(name, |n| self.text(n));
            let suffix = PathBuf::from(module.trim_start_matches('.').replace('.', "/"))
                .with_extension("py");
            let mut base = self.modules[stmt.m].path.parent().unwrap_or(Path::new(""));
            for _ in 1..module.chars().take_while(|c| *c == '.').count() {
                base = base.parent().unwrap_or(base);
            }
            let local = base.join(&suffix);
            let module_index = self
                .modules
                .iter()
                .position(|f| f.path == local)
                .or_else(|| {
                    (!module.starts_with('.'))
                        .then(|| self.modules.iter().position(|f| f.path == suffix))
                        .flatten()
                });
            if let Some(i) = module_index {
                if from.is_some() {
                    self.imports
                        .insert((stmt.m, alias.into()), (i, name.into()));
                } else {
                    self.namespaces.insert((stmt.m, alias.into()), i);
                }
            } else {
                let qualified = if from.is_some() {
                    format!("{module}.{name}")
                } else {
                    module.into()
                };
                self.libraries.insert((stmt.m, alias.into()), qualified);
            }
        }
    }

    fn library(&self, m: usize, name: &str) -> Option<String> {
        // Match imported modules or functions, including Python aliases.
        let mut prefix = name;
        loop {
            if let Some(module) = self.libraries.get(&(m, prefix.into())) {
                return Some(format!("{module}{}", &name[prefix.len()..]));
            }
            prefix = prefix.rsplit_once('.')?.0;
        }
    }

    fn new(root: &'a Path, modules: &'a [Module]) -> Self {
        let mut p = Self {
            root,
            modules,
            globals: HashMap::new(),
            imports: HashMap::new(),
            methods: HashMap::new(),
            libraries: HashMap::new(),
            namespaces: HashMap::new(),
        };
        for (m, module) in modules.iter().enumerate() {
            let top = Site {
                m,
                n: module.tree.root_node(),
            };
            for node in top.children() {
                let s = if node.kind() == "expression_statement" {
                    node.first().unwrap_or(node)
                } else {
                    node
                };
                match s.kind() {
                    "class_definition" | "function_definition" => {
                        if let Some(name) = s.field("name") {
                            p.globals.insert((m, p.text(name).into()), s);
                            if s.kind() == "class_definition"
                                && let Some(body) = s.field("body")
                            {
                                for method in body
                                    .children()
                                    .filter(|n| n.kind() == "function_definition")
                                {
                                    if let Some(n) = method.field("name") {
                                        p.methods.insert(
                                            (m, p.text(name).into(), p.text(n).into()),
                                            method,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    "assignment" => {
                        if let (Some(k), Some(v)) = (s.field("left"), s.field("right")) {
                            p.globals.insert((m, p.text(k).into()), v);
                        }
                    }
                    "import_statement" | "import_from_statement" => p.index_import(s),
                    _ => {}
                }
            }
        }
        p
    }
}

pub(super) fn trace(root: &Path, python: &[PathBuf]) -> Snapshot {
    let mut result = Snapshot::default();
    let mut parser = Parser::new();
    if parser
        .set_language(&tree_sitter_python::LANGUAGE.into())
        .is_err()
    {
        return result;
    }
    let sources: Vec<_> = python
        .iter()
        .filter_map(|path| {
            Some((
                path.strip_prefix(root).ok()?.to_owned(),
                fs::read_to_string(path).ok()?,
            ))
        })
        .collect();
    if !sources.iter().any(|(_, s)| s.contains("executeQueries")) {
        return result;
    }
    let modules: Vec<_> = sources
        .into_iter()
        .filter_map(|(path, source)| {
            let tree = parser.parse(&source, None)?;
            Some(Module { path, source, tree })
        })
        .collect();
    let p = Program::new(root, &modules);
    // Only entry modules that transitively import a transport can issue a
    // request. The JSON writer itself can live in another helper module.
    let mut clients: BTreeSet<_> = modules
        .iter()
        .enumerate()
        .filter_map(|(i, m)| m.source.contains("executeQueries").then_some(i))
        .collect();
    loop {
        let previous = clients.len();
        for ((caller, _), (callee, _)) in &p.imports {
            if clients.contains(callee) {
                clients.insert(*caller);
            }
        }
        for ((caller, _), callee) in &p.namespaces {
            if clients.contains(callee) {
                clients.insert(*caller);
            }
        }
        if clients.len() == previous {
            break;
        }
    }
    for m in clients {
        let module = &modules[m];
        let mut run = eval::Run::new(&p, &mut result);
        run.module(Site {
            m,
            n: module.tree.root_node(),
        });
    }
    result
}
