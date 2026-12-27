//! Trace backwards from semantic-model calls. Caller frames keep the connector
//! and the query from the same invocation of a shared hook or factory.
mod modules;
pub(super) mod node_snapshot;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use tree_sitter::{Node, Parser, Tree};

use super::snapshot::{is_dax, scalar_interpolations};
use super::{CodeLiteral, SkipKind, SkipNotice, import_path, relative_name};

struct Module {
    path: String,
    source: String,
    tree: Tree,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Site<'a> {
    module: usize,
    node: Node<'a>,
}

impl<'a> Site<'a> {
    fn at(self, node: Node<'a>) -> Self {
        Self { node, ..self }
    }
    fn field(self, name: &str) -> Option<Self> {
        self.node.child_by_field_name(name).map(|n| self.at(n))
    }
    fn child(self, index: usize) -> Option<Self> {
        self.node
            .named_child(u32::try_from(index).ok()?)
            .map(|n| self.at(n))
    }
    fn children(self) -> impl DoubleEndedIterator<Item = Self> {
        (0..self.node.named_child_count()).filter_map(move |i| self.child(i))
    }
    fn parents(self) -> impl Iterator<Item = Self> {
        std::iter::successors(self.node.parent(), |n| n.parent()).map(move |n| self.at(n))
    }
    fn kind(self) -> &'a str {
        self.node.kind()
    }
    fn arg(self, index: usize) -> Option<Self> {
        self.field("arguments")?
            .children()
            .filter(|n| n.kind() != "comment")
            .nth(index)
    }
}

fn function(s: Site<'_>) -> bool {
    matches!(
        s.kind(),
        "function_declaration" | "function_expression" | "arrow_function" | "method_definition"
    )
}

/// A single direct assignment under an if in the declaring block
/// leaves just two alternatives. Other mutations stay opaque.
fn conditional_assignment<'a>(scope: Site<'a>, target: Site<'a>) -> Option<Site<'a>> {
    let mut parents = target.parents();
    let assign = parents.next()?;
    if assign.kind() != "assignment_expression"
        || assign.field("left")? != target
        || parents.next()?.kind() != "expression_statement"
    {
        return None;
    }
    let branch = parents.next()?;
    if branch.kind() != "if_statement" || parents.next()? != scope {
        return None;
    }
    assign.field("right")
}

#[derive(Clone)]
enum Definition<'a> {
    Expr(Site<'a>, Vec<String>),
    Parameter(Site<'a>, usize, Vec<String>),
    Conditional(Site<'a>, Site<'a>),
    Import(PathBuf, String),
    Opaque,
}

#[derive(Default)]
struct Exports<'a> {
    names: HashMap<String, Definition<'a>>,
    stars: Vec<PathBuf>,
}

/// Read literal TypeScript path mappings using the same grammar as the app,
/// so comments and trailing commas in tsconfig are accepted.
fn aliases(root: &Path) -> Vec<(String, Vec<String>)> {
    let Some(config) = ["tsconfig.app.json", "tsconfig.json"]
        .into_iter()
        .find_map(|file| fs::read_to_string(root.join(file)).ok())
    else {
        return vec![];
    };
    let text = format!("const config = {config}");
    let mut parser = Parser::new();
    if parser
        .set_language(&tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into())
        .is_err()
    {
        return vec![];
    }
    let Some(tree) = parser.parse(&text, None) else {
        return vec![];
    };
    fn prop<'a>(object: Site<'a>, text: &str, name: &str) -> Option<Site<'a>> {
        object
            .children()
            .find(|p| {
                p.field("key")
                    .is_some_and(|k| text[k.node.byte_range()].trim_matches('"') == name)
            })
            .and_then(|p| p.field("value"))
    }
    let root = Site {
        module: 0,
        node: tree.root_node(),
    };
    let Some(options) = root
        .child(0)
        .and_then(|n| n.child(0))
        .and_then(|n| n.field("value"))
        .and_then(|n| prop(n, &text, "compilerOptions"))
    else {
        return vec![];
    };
    let base = prop(options, &text, "baseUrl")
        .map_or(".", |n| text[n.node.byte_range()].trim_matches('"'));
    let mut aliases = vec![];
    if let Some(paths) = prop(options, &text, "paths") {
        for pair in paths.children() {
            if let (Some(key), Some(values)) = (pair.field("key"), pair.field("value")) {
                let key = text[key.node.byte_range()].trim_matches('"').to_owned();
                let targets = values
                    .children()
                    .filter(|n| n.kind() == "string")
                    .map(|n| format!("./{base}/{}", text[n.node.byte_range()].trim_matches('"')))
                    .collect();
                aliases.push((key, targets));
            }
        }
    }
    aliases.sort_by_key(|(key, _)| std::cmp::Reverse(key.trim_end_matches('*').len()));
    aliases
}

struct Program<'a> {
    bundled: modules::Modules<'a>,
    modules: &'a [Module],
    files: HashMap<PathBuf, usize>,
    defs: HashMap<(Site<'a>, String), Definition<'a>>,
    /// Callback defaults are alternatives, never unconditional assignments.
    defaults: HashMap<(Site<'a>, String), Site<'a>>,
    exports: Vec<Exports<'a>>,
    returns: HashMap<Site<'a>, Vec<Site<'a>>>,
    calls: Vec<Site<'a>>,
    callbacks: Vec<Site<'a>>,
    callers: HashMap<Site<'a>, Vec<Site<'a>>>,
    raw: &'a HashMap<PathBuf, PathBuf>,
    aliases: Vec<(String, Vec<String>)>,
}

impl<'a> Program<'a> {
    fn text(&self, site: Site<'a>) -> &'a str {
        &self.modules[site.module].source[site.node.byte_range()]
    }
    fn module_path(&self, from: Site<'a>, spec: &str) -> Option<PathBuf> {
        if let Some(path) = import_path(&self.modules[from.module].path, spec) {
            return self.resolve_file(path);
        }
        for (alias, targets) in &self.aliases {
            let tail = match alias.strip_suffix('*') {
                Some(prefix) => spec.strip_prefix(prefix),
                None if alias == spec => Some(""),
                _ => None,
            };
            if let Some(tail) = tail {
                return targets
                    .iter()
                    .filter_map(|target| import_path("tsconfig.json", &target.replace('*', tail)))
                    .find_map(|p| self.resolve_file(p));
            }
        }
        None
    }

    fn resolve_file(&self, path: PathBuf) -> Option<PathBuf> {
        if self.files.contains_key(&path) || self.raw.contains_key(&path) {
            return Some(path);
        }
        for ext in super::EXTENSIONS {
            for candidate in [
                PathBuf::from(format!("{}.{ext}", path.display())),
                path.join(format!("index.{ext}")),
            ] {
                if self.files.contains_key(&candidate) {
                    return Some(candidate);
                }
            }
        }
        None
    }
    fn lookup(&self, at: Site<'a>, name: &str) -> Option<&Definition<'a>> {
        at.parents()
            .find_map(|scope| self.defs.get(&(scope, name.to_owned())))
    }
    fn exported(
        &self,
        path: &Path,
        name: &str,
        visited: &mut HashSet<usize>,
    ) -> Option<Definition<'a>> {
        let i = *self.files.get(path)?;
        if visited.len() == 64 || !visited.insert(i) {
            return None;
        }
        let exports = &self.exports[i];
        if let Some(def) = exports.names.get(name) {
            return Some(def.clone());
        }
        let mut hits = exports
            .stars
            .iter()
            .filter_map(|p| self.exported(p, name, visited));
        let first = hits.next()?;
        hits.next().is_none().then_some(first)
    }
    fn symbol(&self, at: Site<'a>) -> Option<Definition<'a>> {
        let mut def = self.lookup(at, self.text(at))?.clone();
        for _ in 0..48 {
            match &def {
                Definition::Import(path, name) if self.files.contains_key(path) => {
                    def = self.exported(path, name, &mut HashSet::new())?;
                }
                Definition::Expr(expr, keys) if keys.is_empty() && expr.kind() == "identifier" => {
                    def = self.lookup(*expr, self.text(*expr))?.clone();
                }
                _ => return Some(def),
            }
        }
        None
    }
    fn callee(&self, call: Site<'a>) -> Option<Site<'a>> {
        let name = call.field("function")?;
        if function(name) {
            return Some(name);
        }
        if name.kind() == "identifier"
            && let Some(Definition::Expr(expr, keys)) = self.symbol(name)
            && keys.is_empty()
            && function(expr)
        {
            return Some(expr);
        }
        self.module_function(name)
    }

    fn new(
        modules: &'a [Module],
        raw: &'a HashMap<PathBuf, PathBuf>,
        aliases: Vec<(String, Vec<String>)>,
    ) -> Self {
        let mut p = Self {
            modules,
            bundled: Default::default(),
            raw,
            aliases,
            files: HashMap::new(),
            defs: HashMap::new(),
            defaults: HashMap::new(),
            exports: (0..modules.len()).map(|_| Exports::default()).collect(),
            returns: HashMap::new(),
            calls: Vec::new(),
            callbacks: Vec::new(),
            callers: HashMap::new(),
        };
        for (i, m) in modules.iter().enumerate() {
            p.files.insert(PathBuf::from(&m.path), i);
        }
        let mut writes = vec![];
        for (i, m) in modules.iter().enumerate() {
            let root = Site {
                module: i,
                node: m.tree.root_node(),
            };
            let mut work = vec![root];
            while let Some(s) = work.pop() {
                p.index(s, root);
                if matches!(
                    s.kind(),
                    "assignment_expression"
                        | "augmented_assignment_expression"
                        | "update_expression"
                ) && let Some(mut target) = s.field("left").or_else(|| s.field("argument"))
                {
                    while let Some(object) = target.field("object") {
                        target = object;
                    }
                    writes.push(target);
                }
                work.extend(s.children());
            }
        }
        // Retain a local initializer only when we can also trace the one
        // conditional write. A subsequent write invalidates both alternatives.
        for write in writes {
            let name = p.text(write).to_owned();
            for scope in write.parents() {
                if let Some(slot) = p.defs.get_mut(&(scope, name.clone())) {
                    *slot = match slot {
                        Definition::Expr(initial, keys)
                            if keys.is_empty() && scope.kind() == "statement_block" =>
                        {
                            conditional_assignment(scope, write)
                                .map_or(Definition::Opaque, |other| {
                                    Definition::Conditional(*initial, other)
                                })
                        }
                        _ => Definition::Opaque,
                    };
                    if scope.kind() == "program"
                        && p.exports[scope.module].names.contains_key(&name)
                    {
                        p.exports[scope.module]
                            .names
                            .insert(name, Definition::Opaque);
                    }
                    break;
                }
            }
        }
        for &call in &p.calls {
            if let Some(f) = p.callee(call) {
                p.callers.entry(f).or_default().push(call);
            } else if let Some(name) = call.field("function")
                && name.kind() == "identifier"
                && matches!(p.symbol(name), Some(Definition::Parameter(..)))
            {
                p.callbacks.push(call);
            }
        }
        p
    }

    fn index(&mut self, s: Site<'a>, root: Site<'a>) {
        if function(s) {
            if s.kind() == "function_declaration"
                && let Some(n) = s.field("name")
            {
                self.declare(s, n, Definition::Expr(s, vec![]));
            }
            if let Some(params) = s.field("parameters") {
                for (i, p) in params
                    .children()
                    .filter(|p| p.kind() != "comment")
                    .enumerate()
                {
                    if let Some(pattern) = p.field("pattern").or_else(|| p.field("name")) {
                        self.pattern(s, pattern, Definition::Parameter(s, i, vec![]));
                    }
                }
            } else if let Some(param) = s.field("parameter") {
                self.pattern(s, param, Definition::Parameter(s, 0, vec![]));
            }
            if let Some(body) = s.field("body")
                && body.kind() != "statement_block"
            {
                self.returns.entry(s).or_default().push(body);
            }
        }
        match s.kind() {
            "return_statement" => {
                if let Some(f) = s.parents().find(|p| function(*p))
                    && let Some(expr) = s.child(0)
                {
                    self.returns.entry(f).or_default().push(expr);
                }
            }
            "assignment_expression" => self.index_export(s, root),
            "call_expression" => {
                self.index_getters(s);
                self.calls.push(s)
            }
            "variable_declarator" => {
                if let (Some(name), Some(value)) = (s.field("name"), s.field("value")) {
                    self.declare(s, name, Definition::Expr(value, vec![]));
                }
            }
            "import_statement" | "export_statement" => self.link_module(s, root),
            _ => {}
        }
    }
    fn declare(&mut self, s: Site<'a>, pattern: Site<'a>, def: Definition<'a>) {
        let Some(scope) = s
            .parents()
            .find(|p| matches!(p.kind(), "statement_block" | "program") || function(*p))
        else {
            return;
        };
        self.pattern(scope, pattern, def.clone());
        if scope.kind() == "program"
            && s.parents()
                .take_while(|p| *p != scope)
                .any(|p| p.kind() == "export_statement")
        {
            let name = self.text(pattern).to_owned();
            self.exports[s.module].names.insert(name, def);
        }
    }
    fn pattern(&mut self, scope: Site<'a>, pat: Site<'a>, def: Definition<'a>) {
        if pat.kind() == "array_pattern" && matches!(def, Definition::Parameter(_, 0, _)) {
            // In an entries iterator the second tuple component carries the
            // value. Resolve the receiver only after all imports are indexed.
            if let Some(value) = pat
                .node
                .child(3)
                .map(|node| pat.at(node))
                .filter(|n| n.kind() == "identifier")
                && let Some(method) = scope
                    .parents()
                    .nth(1)
                    .and_then(|call| call.field("function"))
                && method
                    .field("property")
                    .is_some_and(|p| matches!(self.text(p), "map" | "forEach" | "flatMap"))
                && let Some(object) = method.field("object")
            {
                self.defs.insert(
                    (scope, self.text(value).into()),
                    Definition::Expr(object, vec![ENTRY_VALUES.into()]),
                );
            }
        } else if pat.kind() == "object_pattern" {
            for field in pat.children() {
                if field.kind() == "object_assignment_pattern"
                    && let (Some(name), Some(value)) = (field.field("left"), field.field("right"))
                {
                    self.defaults
                        .insert((scope, self.text(name).to_owned()), value);
                    let mut d = def.clone();
                    if let Definition::Parameter(_, _, keys) = &mut d {
                        keys.push(self.text(name).to_owned());
                        self.defs.insert((scope, self.text(name).to_owned()), d);
                    }
                    continue;
                }
                let key = field.field("key").unwrap_or(field);
                let name = field.field("value").unwrap_or(field);
                let mut d = def.clone();
                match &mut d {
                    Definition::Expr(_, keys) | Definition::Parameter(_, _, keys) => {
                        keys.push(self.text(key).to_owned())
                    }
                    _ => continue,
                }
                self.defs.insert((scope, self.text(name).to_owned()), d);
            }
        } else {
            self.defs.insert((scope, self.text(pat).to_owned()), def);
        }
    }
    fn link_module(&mut self, s: Site<'a>, root: Site<'a>) {
        let spec = s
            .field("source")
            .map(|n| self.text(n).trim_matches(['\'', '"']));
        let path = spec.and_then(|v| {
            let path = self.module_path(s, v.strip_suffix("?raw").unwrap_or(v))?;
            (!self.raw.contains_key(&path) || v.ends_with(".dax?raw")).then_some(path)
        });
        if s.kind() == "import_statement" {
            let Some(path) = path else { return };
            let Some(clause) = s.children().find(|n| n.kind() == "import_clause") else {
                return;
            };
            for child in clause.children() {
                if child.kind() == "identifier" {
                    self.defs.insert(
                        (root, self.text(child).into()),
                        Definition::Import(path.clone(), "default".into()),
                    );
                }
                for entry in child.children().filter(|n| n.kind() == "import_specifier") {
                    if let Some(name) = entry.field("name") {
                        let local = entry.field("alias").unwrap_or(name);
                        self.defs.insert(
                            (root, self.text(local).into()),
                            Definition::Import(path.clone(), self.text(name).into()),
                        );
                    }
                }
            }
        } else if let Some(clause) = s.children().find(|n| n.kind() == "export_clause") {
            for e in clause.children() {
                if let Some(n) = e.field("name") {
                    let def = match (&path, spec) {
                        (Some(p), _) => Definition::Import(p.clone(), self.text(n).into()),
                        (None, None) => Definition::Expr(n, vec![]),
                        _ => continue,
                    };
                    let name = self.text(e.field("alias").unwrap_or(n)).into();
                    self.exports[s.module].names.insert(name, def);
                }
            }
        } else if let Some(path) = path {
            self.exports[s.module].stars.push(path);
        } else if s.node.child(1).is_some_and(|n| n.kind() == "default")
            && let Some(value) = s.field("value").or_else(|| s.field("declaration"))
        {
            self.exports[s.module]
                .names
                .insert("default".into(), Definition::Expr(value, vec![]));
        }
    }
}

// A projection used only to follow a connector handle through the same
// bindings and caller frames as its query argument.
const CONNECTOR_HANDLE: &str = "\0connector";
const ENTRY_VALUES: &str = "\0entries";
const ENTRY_FIELDS: &str = "\0entry_fields";
const OBJECT_VALUES: &str = "\0values";

#[derive(Clone, Copy)]
struct Sink<'a> {
    call: Site<'a>,
    receiver: Site<'a>,
    query: Site<'a>,
    object_argument: bool,
}
#[derive(Clone, Copy)]
enum Arguments<'a> {
    Call(Site<'a>),
    MapItem(Site<'a>),
}

type Frames<'a> = Vec<(Site<'a>, Arguments<'a>)>;

// Keep unresolved numbers distinct from arbitrary template holes until
// the entire query is available. Even a number can form part of a field name.
const NUMERIC_SLOT: char = '\u{fffb}';

fn unresolved(text: &str) -> bool {
    use crate::dax::{TokenKind, tokenize};
    if !scalar_interpolations(text) {
        return true;
    }
    if !text.contains(NUMERIC_SLOT) {
        return false;
    }
    // A row constructor or DATE takes scalars. Other functions may
    // require a table argument, even between two commas.
    let tokens = tokenize(text);
    let mut scalar_context = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::OpenBrace => scalar_context.push(true),
            TokenKind::OpenParen => {
                scalar_context.push(i > 0 && tokens[i - 1].text.eq_ignore_ascii_case("DATE"))
            }
            TokenKind::CloseBrace | TokenKind::CloseParen => {
                scalar_context.pop();
            }
            TokenKind::String | TokenKind::Comment | TokenKind::DateTime => continue,
            _ => {}
        }
        if !token.text.contains(NUMERIC_SLOT) {
            continue;
        }
        let Some([before, _, after]) = i.checked_sub(1).and_then(|start| tokens.get(start..=i + 1))
        else {
            return true;
        };
        if token.kind != TokenKind::Unknown
            || scalar_context.last() != Some(&true)
            || !matches!(
                before.kind,
                TokenKind::OpenBrace | TokenKind::OpenParen | TokenKind::Comma
            )
            || !matches!(
                after.kind,
                TokenKind::CloseBrace | TokenKind::CloseParen | TokenKind::Comma
            )
        {
            return true;
        }
    }
    false
}

enum CallbackBinding {
    Default,
    PossibleOverride,
    Positional,
}

#[derive(Default)]
struct Values {
    texts: Vec<CodeLiteral>,
    /// Missing alternatives, independent of holes in the texts we did trace.
    incomplete: bool,
}
impl Values {
    fn unknown() -> Self {
        Self {
            incomplete: true,
            ..Self::default()
        }
    }
    fn single(&self) -> Option<&str> {
        match self.texts.as_slice() {
            [literal] if !self.incomplete && !literal.text.contains([NUMERIC_SLOT, '\u{fffc}']) => {
                Some(&literal.text)
            }
            _ => None,
        }
    }

    /// Keep a bounded set of static alternatives. Runtime holes are
    /// deliberately opaque to the DAX binder.
    fn append(&mut self, suffix: &Self) {
        let mut parts: Vec<_> = suffix.texts.iter().map(|lit| lit.text.as_str()).collect();
        if parts.is_empty() {
            parts.push("\u{fffc}");
        }
        // An unknown substitution has an explicit hole above. Check its
        // DAX context after composition. Missing alternatives stay incomplete.
        self.incomplete |= suffix.incomplete && !suffix.texts.is_empty();
        let mut result = Vec::new();
        let mut remaining = 1024 * 1024usize;
        for prefix in &self.texts {
            for part in &parts {
                let Some(left) = remaining.checked_sub(prefix.text.len() + part.len()) else {
                    *self = Self::unknown();
                    return;
                };
                if result.len() >= 32 {
                    *self = Self::unknown();
                    return;
                }
                remaining = left;
                let mut value = prefix.clone();
                value.text.push_str(part);
                result.push(value);
            }
        }
        self.texts = result;
    }

    fn extend(&mut self, other: Self) {
        self.texts.extend(other.texts);
        self.incomplete |= other.incomplete;
    }
}

impl<'a> Program<'a> {
    fn unwrap(&self, mut s: Site<'a>) -> Site<'a> {
        for _ in 0..40 {
            match s.kind() {
                "as_expression"
                | "parenthesized_expression"
                | "non_null_expression"
                | "await_expression"
                | "satisfies_expression" => {
                    let Some(child) = s.child(0) else { break };
                    s = child;
                }
                "identifier" => match self.symbol(s) {
                    Some(Definition::Expr(value, keys)) if keys.is_empty() => s = value,
                    _ => break,
                },
                _ => break,
            }
        }
        s
    }
    fn sink(&self, call: Site<'a>) -> Option<Sink<'a>> {
        let method = call.field("function")?;
        let name = self.property(method)?;
        let receiver = self.unwrap(method.field("object")?);
        if name != "executeQuery" && !(name == "query" && self.is_semantic_model_call(receiver)) {
            return None;
        }
        Some(Sink {
            call,
            receiver,
            query: call.arg(0)?,
            object_argument: name == "executeQuery",
        })
    }
    fn is_semantic_model_call(&self, receiver: Site<'a>) -> bool {
        receiver.kind() == "call_expression"
            && receiver.field("function").and_then(|f| self.property(f)) == Some("semanticModel")
    }

    fn literal(&self, s: Site<'a>, text: String) -> CodeLiteral {
        CodeLiteral {
            inferred: false,
            schema_table: false,
            uncertain: false,
            file: self.modules[s.module].path.clone(),
            line: s.node.start_position().row + 1,
            whole: false,
            text,
            connector: None,
        }
    }

    /// Missing function arguments request a caller frame. Both halves of the
    /// sink are then reevaluated in that same frame, including through wrappers.
    fn eval(
        &self,
        s: Site<'a>,
        keys: &[String],
        frames: &Frames<'a>,
        steps: &mut usize,
        depth: usize,
        interpolation: bool,
    ) -> Result<Values, Site<'a>> {
        if *steps == 0 || depth > 64 {
            return Ok(Values::unknown());
        }
        *steps -= 1;
        let ev =
            |n, k: &[String], steps: &mut usize| self.eval(n, k, frames, steps, depth + 1, false);
        let next = |value, mut prefix: Vec<String>, steps: &mut usize| {
            prefix.extend_from_slice(keys);
            self.eval(value, &prefix, frames, steps, depth + 1, interpolation)
        };
        if keys.first().is_some_and(|key| key == CONNECTOR_HANDLE) {
            if self.is_semantic_model_call(s)
                && let Some(alias) = s.arg(0)
            {
                return ev(alias, &[], steps);
            }
            if let Some(base) = s.field("object")
                && self.property(self.unwrap(base)) == Some("connectors")
            {
                if let Some(alias) = s.field("index") {
                    return ev(alias, &[], steps);
                }
                if let Some(name) = s.field("property") {
                    return Ok(Values {
                        texts: vec![self.literal(name, self.text(name).into())],
                        incomplete: false,
                    });
                }
            }
        }
        match s.kind() {
            // Only coerce a number to text inside a template. A numeric
            // query argument or the operands of JS addition aren't strings.
            "number" if interpolation && keys.is_empty() => {
                if let Some(n) = self.integer(s) {
                    return Ok(Values {
                        texts: vec![self.literal(s, n.to_string())],
                        incomplete: false,
                    });
                }
                Ok(Values::unknown())
            }
            "identifier" | "shorthand_property_identifier" => match self.symbol(s) {
                Some(Definition::Expr(value, fields)) => next(value, fields, steps),
                Some(Definition::Conditional(initial, alternate)) if keys.is_empty() => {
                    let mut values = ev(initial, keys, steps)?;
                    values.extend(ev(alternate, keys, steps)?);
                    Ok(values)
                }
                Some(Definition::Parameter(owner, pos, fields)) => {
                    let Some((_, caller)) = frames.iter().rev().find(|(f, _)| *f == owner) else {
                        return Err(owner);
                    };
                    let arg = match *caller {
                        Arguments::Call(call) => call.arg(pos),
                        Arguments::MapItem(item) => (pos == 0).then_some(item),
                    };
                    if let Some(arg) = arg {
                        next(arg, fields, steps)
                    } else {
                        Ok(Values::unknown())
                    }
                }
                Some(Definition::Import(path, _)) if keys.is_empty() => {
                    let Some(text) = self
                        .raw
                        .get(&path)
                        .and_then(|path| fs::read_to_string(path).ok())
                    else {
                        return Ok(Values::unknown());
                    };
                    Ok(Values {
                        texts: vec![CodeLiteral {
                            inferred: false,
                            schema_table: false,
                            uncertain: false,
                            file: path.to_string_lossy().replace('\\', "/"),
                            line: 1,
                            text,
                            whole: false,
                            connector: None,
                        }],
                        incomplete: false,
                    })
                }
                _ => Ok(Values::unknown()),
            },
            "member_expression" | "subscript_expression" => {
                let Some(object) = s.field("object") else {
                    return Ok(Values::unknown());
                };
                let key = if let Some(key) = self.property(s) {
                    key.to_owned()
                } else if let Some(index) = s.field("index") {
                    match ev(index, &[], steps) {
                        Err(owner) if self.callers.contains_key(&owner) => return Err(owner),
                        Ok(v) => v.single().unwrap_or(OBJECT_VALUES).into(),
                        Err(_) => OBJECT_VALUES.into(),
                    }
                } else {
                    return Ok(Values::unknown());
                };
                next(object, vec![key], steps)
            }
            "array" if !keys.is_empty() => {
                let mut values = Values::unknown();
                if keys[0] == OBJECT_VALUES {
                    for item in s.children().take(256) {
                        if *steps == 0 {
                            break;
                        }
                        values.extend(ev(item, &keys[1..], steps)?);
                    }
                } else if let Ok(i) = keys[0].parse::<usize>()
                    && i < s.node.named_child_count()
                    && let Some(item) = s.child(i)
                {
                    return ev(item, &keys[1..], steps);
                }
                Ok(values)
            }
            "object" if !keys.is_empty() => {
                let (key, rest) = (&keys[0], &keys[1..]);
                if key == ENTRY_FIELDS || key == OBJECT_VALUES {
                    // Enumeration visits all known values. A dynamic lookup,
                    // missing member or spread still leaves incomplete coverage.
                    let mut values = Values::default();
                    for (i, field) in s.children().filter(|n| n.kind() != "comment").enumerate() {
                        if *steps == 0 || i >= 256 {
                            values.incomplete = true;
                            break;
                        }
                        if matches!(field.kind(), "pair" | "shorthand_property_identifier") {
                            values.extend(ev(field.field("value").unwrap_or(field), rest, steps)?);
                        } else {
                            values.incomplete = true;
                        }
                    }
                    if key == OBJECT_VALUES {
                        values.incomplete = true;
                        for literal in &mut values.texts {
                            literal.uncertain = true;
                        }
                    }
                    return Ok(values);
                }
                // Last property wins. A later spread can override an earlier value.
                for field in s.children().rev() {
                    if field.kind() == "spread_element" {
                        return Ok(Values::unknown());
                    }
                    let prop = field.field("key").unwrap_or(field);
                    if self.text(prop).trim_matches(['\'', '"']) == key {
                        return ev(field.field("value").unwrap_or(field), rest, steps);
                    }
                }
                Ok(Values::unknown())
            }
            "template_string"
                if keys.is_empty() && s.children().any(|c| c.kind() == "template_substitution") =>
            {
                let mut values = Values {
                    texts: vec![self.literal(s, String::new())],
                    incomplete: false,
                };
                for child in s.children() {
                    match child.kind() {
                        "string_fragment" => {
                            for lit in &mut values.texts {
                                lit.text.push_str(self.text(child));
                            }
                        }
                        "escape_sequence" => {
                            let quoted = format!("`{}`", self.text(child));
                            for lit in super::literals(&quoted, "", &mut vec![]) {
                                for value in &mut values.texts {
                                    value.text.push_str(&lit.text);
                                }
                            }
                        }
                        "template_substitution" => {
                            let replacement = match child.child(0) {
                                Some(n) => {
                                    match self.eval(n, &[], frames, steps, depth + 1, true) {
                                        Err(f) if !self.callers.contains_key(&f) => {
                                            Values::unknown()
                                        }
                                        other => other?,
                                    }
                                }
                                None => Values::unknown(),
                            };
                            if replacement.incomplete
                                && replacement.texts.is_empty()
                                && child.child(0).is_some_and(|expr| self.typed_number(expr))
                            {
                                for lit in &mut values.texts {
                                    lit.text.push(NUMERIC_SLOT);
                                }
                            } else {
                                values.append(&replacement);
                            }
                        }
                        _ => {}
                    }
                }
                Ok(values)
            }
            "string" | "template_string" if keys.is_empty() => {
                let mut values = Values::default();
                for lit in super::literals(self.text(s), "", &mut vec![]) {
                    values.texts.push(self.literal(s, lit.text));
                }
                Ok(values)
            }
            "binary_expression"
                if keys.is_empty()
                    && s.field("operator").is_some_and(|op| self.text(op) == "+") =>
            {
                let (Some(left), Some(right)) = (s.field("left"), s.field("right")) else {
                    return Ok(Values::unknown());
                };
                if interpolation
                    && let (Some(a), Some(b)) = (self.integer(left), self.integer(right))
                    && a + b < (1 << 53)
                {
                    return Ok(Values {
                        texts: vec![self.literal(s, (a + b).to_string())],
                        incomplete: false,
                    });
                }
                let left = ev(left, keys, steps)?;
                let right = ev(right, keys, steps)?;
                let mut values = Values {
                    texts: vec![self.literal(s, String::new())],
                    incomplete: false,
                };
                values.append(&left);
                values.append(&right);
                Ok(values)
            }
            "parenthesized_expression"
            | "as_expression"
            | "non_null_expression"
            | "await_expression"
            | "satisfies_expression" => match s.child(0) {
                Some(n) => self.eval(n, keys, frames, steps, depth + 1, interpolation),
                None => Ok(Values::unknown()),
            },
            "ternary_expression" => {
                let mut values = Values::default();
                for n in [s.field("consequence"), s.field("alternative")]
                    .into_iter()
                    .flatten()
                {
                    values.extend(ev(n, keys, steps)?);
                }
                Ok(values)
            }
            "call_expression" => {
                if let Some((value, consumed)) = self.required(s, keys.first().map(String::as_str))
                {
                    return ev(value, &keys[usize::from(consumed)..], steps);
                }
                if let Some(f) = self.callee(s) {
                    let mut nested = frames.clone();
                    nested.push((f, Arguments::Call(s)));
                    return self.result(f, keys, &nested, steps, depth + 1);
                }
                let Some(f) = s.field("function") else {
                    return Ok(Values::unknown());
                };
                if self.text(f) == "useMemo"
                    && let Some(callback) = s.arg(0).filter(|n| function(*n))
                {
                    return self.result(callback, keys, frames, steps, depth + 1);
                }
                if let (Some(prop), Some(receiver)) = (f.field("property"), f.field("object")) {
                    if keys.first().is_some_and(|k| k == ENTRY_VALUES) {
                        match self.text(prop) {
                            "filter" | "slice" => {
                                let mut values = ev(receiver, keys, steps)?;
                                // Selection changes which entries run, not their DAX.
                                // An opaque predicate could also rewrite the entries.
                                if self.text(prop) == "filter" && !self.simple_filter(s) {
                                    values.incomplete = true;
                                }
                                for literal in &mut values.texts {
                                    literal.uncertain = true;
                                }
                                return Ok(values);
                            }
                            "entries"
                                if self.text(receiver) == "Object"
                                    && self.lookup(receiver, "Object").is_none() =>
                            {
                                let Some(object) = s.arg(0) else {
                                    return Ok(Values::unknown());
                                };
                                let mut projection = keys.to_vec();
                                projection[0] = ENTRY_FIELDS.into();
                                return ev(object, &projection, steps);
                            }
                            _ => return Ok(Values::unknown()),
                        }
                    }
                    match self.text(prop) {
                        "join" if keys.is_empty() => {
                            return self.join_map(s, receiver, frames, steps, depth + 1);
                        }
                        "find" | "at" => return next(receiver, vec![OBJECT_VALUES.into()], steps),
                        "trim" => return ev(receiver, keys, steps),
                        "replace" | "replaceAll" if keys.is_empty() => {
                            let (Some(search), Some(replacement)) = (s.arg(0), s.arg(1)) else {
                                return Ok(Values::unknown());
                            };
                            let base = ev(receiver, keys, steps)?;
                            let from = ev(search, keys, steps)?;
                            let to = ev(replacement, keys, steps)?;
                            if let (Some(text), Some(from), Some(to)) =
                                (base.single(), from.single(), to.single())
                                && !to.contains('$')
                            {
                                // Avoid explosive growth from nested replacement chains.
                                let all = self.text(prop) == "replaceAll";
                                let count = if all { text.matches(from).count() } else { 1 };
                                if from.is_empty()
                                    || text.len().saturating_add(count.saturating_mul(to.len()))
                                        > 1024 * 1024
                                {
                                    return Ok(Values::unknown());
                                }
                                let text = if all {
                                    text.replace(from, to)
                                } else {
                                    text.replacen(from, to, 1)
                                };
                                return Ok(Values {
                                    texts: vec![self.literal(s, text)],
                                    incomplete: false,
                                });
                            }
                            return Ok(Values::unknown());
                        }
                        "reduce" => {
                            // A template helper folds replacements into a base query.
                            // An arbitrary reducer need not return its accumulator.
                            if let (Some(callback), Some(seed)) = (s.arg(0), s.arg(1))
                                && self.replaces_accumulator(callback)
                            {
                                let mut value = ev(seed, keys, steps)?;
                                value.incomplete = true;
                                return Ok(value);
                            }
                        }
                        _ => {}
                    }
                }
                Ok(Values::unknown())
            }
            _ => Ok(Values::unknown()),
        }
    }

    // Only plain decimal integers that round-trip through JS Number.
    fn integer(&self, expr: Site<'a>) -> Option<u64> {
        let n = self.unwrap(expr);
        let text = self.text(n);
        if n.kind() != "number" || (text != "0" && text.starts_with('0')) {
            return None;
        }
        text.parse().ok().filter(|&n| n < (1 << 53))
    }

    fn typed_number(&self, expr: Site<'a>) -> bool {
        let expr = self.unwrap(expr);
        let annotation = match expr.kind() {
            "identifier" => match self.symbol(expr) {
                Some(Definition::Parameter(owner, pos, keys)) if keys.is_empty() => owner
                    .field("parameters")
                    .and_then(|params| params.children().filter(|n| n.kind() != "comment").nth(pos))
                    .and_then(|param| param.field("type")),
                _ => None,
            },
            "call_expression" => self.callee(expr).and_then(|f| f.field("return_type")),
            _ => None,
        };
        annotation.is_some_and(|n| self.text(n).trim_start_matches(':').trim() == "number")
    }

    fn simple_filter(&self, call: Site<'a>) -> bool {
        let Some(body) = call.arg(0).and_then(|f| f.field("body")) else {
            return false;
        };
        body.kind() == "binary_expression"
            && body
                .field("operator")
                .is_some_and(|op| matches!(self.text(op), "===" | "!==" | "==" | "!="))
            && ["left", "right"].iter().all(|side| {
                body.field(side)
                    .is_some_and(|n| matches!(n.kind(), "identifier" | "string"))
            })
    }

    /// Map a literal array in order. Each callback receives just its own
    /// element, so repeated substitutions cannot mix different table names.
    fn join_map(
        &self,
        join: Site<'a>,
        receiver: Site<'a>,
        frames: &Frames<'a>,
        steps: &mut usize,
        depth: usize,
    ) -> Result<Values, Site<'a>> {
        let map = self.unwrap(receiver);
        let Some(method) = map
            .field("function")
            .filter(|f| self.property(*f) == Some("map"))
        else {
            return Ok(Values::unknown());
        };
        let Some(array) = method
            .field("object")
            .map(|o| self.unwrap(o))
            .filter(|n| n.kind() == "array")
        else {
            return Ok(Values::unknown());
        };
        let Some(callback) = map.arg(0).map(|f| self.unwrap(f)).filter(|f| {
            f.kind() == "arrow_function"
                && f.node.child(0).is_some_and(|n| n.kind() != "async")
                && f.field("body")
                    .is_some_and(|body| body.kind() != "statement_block")
        }) else {
            return Ok(Values::unknown());
        };
        let separator = if let Some(sep) = join.arg(0) {
            let value = self.eval(sep, &[], frames, steps, depth + 1, false)?;
            let Some(text) = value.single() else {
                return Ok(Values::unknown());
            };
            text.to_owned()
        } else {
            ",".into()
        };
        let mut text = String::new();
        let mut nested = frames.clone();
        let mut count = 0;
        let mut expect_item = true;
        for i in 0..array.node.child_count() {
            let Some(node) = array.node.child(i) else {
                continue;
            };
            match node.kind() {
                "[" | "]" | "comment" => continue,
                "," if !expect_item => {
                    expect_item = true;
                    continue;
                }
                "string" if expect_item && count < 256 && *steps > 0 => {}
                _ => return Ok(Values::unknown()),
            }
            nested.push((callback, Arguments::MapItem(array.at(node))));
            let value = self.result(callback, &[], &nested, steps, depth + 1)?;
            nested.pop();
            let Some(part) = value.single() else {
                return Ok(Values::unknown());
            };
            let sep = if count == 0 { "" } else { &separator };
            if text.len() + sep.len() + part.len() > 1024 * 1024 {
                return Ok(Values::unknown());
            }
            text.push_str(sep);
            text.push_str(part);
            count += 1;
            expect_item = false;
        }
        Ok(Values {
            texts: vec![self.literal(join, text)],
            incomplete: false,
        })
    }

    fn replaces_accumulator(&self, callback: Site<'a>) -> bool {
        let Some([result]) = self.returns.get(&callback).map(Vec::as_slice) else {
            return false;
        };
        let Some(method) = result.field("function") else {
            return false;
        };
        let Some(accumulator) = method.field("object").and_then(|o| self.symbol(o)) else {
            return false;
        };
        // This template replaces {{parameter}} slots. An arbitrary
        // search pattern could remove an existing field from the query.
        let slot = result.arg(0).is_some_and(|p| {
            let text = self.text(p);
            p.kind() == "template_string"
                && text.starts_with("`{{${")
                && text.ends_with("}}}`")
                && p.children()
                    .filter(|n| n.kind() == "template_substitution")
                    .count()
                    == 1
        });
        slot && method
            .field("property")
            .is_some_and(|p| matches!(self.text(p), "replace" | "replaceAll"))
            && matches!(accumulator, Definition::Parameter(owner, 0, keys) if owner == callback && keys.is_empty())
    }

    fn result(
        &self,
        f: Site<'a>,
        keys: &[String],
        frames: &Frames<'a>,
        steps: &mut usize,
        depth: usize,
    ) -> Result<Values, Site<'a>> {
        let Some(returns) = self.returns.get(&f) else {
            return Ok(Values::unknown());
        };
        let mut values = Values::default();
        for r in returns {
            values.extend(self.eval(*r, keys, frames, steps, depth + 1, false)?);
        }
        Ok(values)
    }

    /// A declared fallback gives a concrete path into the SDK. Keep it as
    /// candidate evidence if a caller can supply a different implementation.
    fn default_binding(
        &self,
        owner: Site<'a>,
        pos: usize,
        keys: &[String],
        target: Site<'a>,
        steps: &mut usize,
    ) -> Option<CallbackBinding> {
        let [key] = keys else { return None };
        let &value = self.defaults.get(&(owner, key.clone()))?;
        if self.unwrap(value) != target {
            return None;
        }
        for caller in self.callers.get(&owner).into_iter().flatten() {
            *steps = steps.saturating_sub(1);
            if *steps == 0 {
                return None;
            }
            let Some(props) = caller.arg(pos) else {
                continue;
            };
            let props = self.unwrap(props);
            *steps = steps.saturating_sub(props.node.named_child_count());
            if *steps == 0 || props.kind() != "object" {
                return Some(CallbackBinding::PossibleOverride);
            }
            for field in props.children() {
                let name = field.field("key").unwrap_or(field);
                if field.kind() == "spread_element"
                    || name.kind() == "computed_property_name"
                    || self.text(name).trim_matches(['\'', '"']) == key
                        && self.unwrap(field.field("value").unwrap_or(field)) != target
                {
                    return Some(CallbackBinding::PossibleOverride);
                }
            }
        }
        Some(CallbackBinding::Default)
    }

    /// Keep a helper's arguments paired with the callback it received.
    fn callback_frames(
        &self,
        target: Site<'a>,
        steps: &mut usize,
    ) -> Vec<(Frames<'a>, CallbackBinding)> {
        let mut paths = Vec::new();
        for &call in &self.callbacks {
            if *steps == 0 || paths.len() >= 4096 {
                break;
            }
            *steps -= 1;
            let Some(name) = call.field("function").filter(|n| n.kind() == "identifier") else {
                continue;
            };
            let Some(Definition::Parameter(owner, pos, keys)) = self.symbol(name) else {
                continue;
            };
            if !keys.is_empty() {
                if let Some(binding) = self.default_binding(owner, pos, &keys, target, steps) {
                    paths.push((vec![(target, Arguments::Call(call))], binding));
                }
                continue;
            }
            for &caller in self.callers.get(&owner).into_iter().flatten() {
                if *steps == 0 || paths.len() >= 4096 {
                    break;
                }
                *steps -= 1;
                let Some(arg) = caller.arg(pos) else { continue };
                let arg = self.unwrap(arg);
                let binding = if arg == target {
                    CallbackBinding::Positional
                } else if arg.kind() == "identifier"
                    && let Some(Definition::Parameter(scope, index, fields)) = self.symbol(arg)
                    && let Some(binding) =
                        self.default_binding(scope, index, &fields, target, steps)
                {
                    binding
                } else {
                    continue;
                };
                paths.push((
                    vec![
                        (owner, Arguments::Call(caller)),
                        (target, Arguments::Call(call)),
                    ],
                    binding,
                ));
            }
        }
        paths
    }

    fn resolve_sink(
        &self,
        s: Sink<'a>,
        frames: &Frames<'a>,
        steps: &mut usize,
    ) -> Result<(String, Values), Site<'a>> {
        let route = self.eval(
            s.receiver,
            &[CONNECTOR_HANDLE.into()],
            frames,
            steps,
            0,
            false,
        )?;
        // An unknown receiver still provides candidate DAX, never a confirmed route.
        let alias = route.single().unwrap_or_default();
        let keys = if s.object_argument {
            vec!["query".into()]
        } else {
            vec![]
        };
        Ok((
            alias.to_owned(),
            self.eval(s.query, &keys, frames, steps, 0, false)?,
        ))
    }
}

#[derive(Default)]
pub(super) struct Evidence {
    pub(super) queries: Vec<CodeLiteral>,
    pub(super) skips: Vec<SkipNotice>,
}
type Routes = BTreeMap<String, Evidence>;

pub(super) fn trace(
    root: &Path,
    sources: Vec<(String, String)>,
    dax: &HashSet<PathBuf>,
    skips: &mut Vec<SkipNotice>,
    fallback: Option<&mut Vec<CodeLiteral>>,
) -> Routes {
    let mut routes = Routes::new();
    if fallback.is_none()
        && !sources
            .iter()
            .any(|(_, s)| s.contains("executeQuery") || s.contains("semanticModel"))
    {
        return routes;
    }
    let modules = parse_modules(root, sources, skips);
    let raw = dax
        .iter()
        .map(|path| (PathBuf::from(relative_name(root, path)), path.clone()))
        .collect();
    let program = Program::new(&modules, &raw, aliases(root));
    if let Some(code) = fallback
        && !program
            .calls
            .iter()
            .any(|call| program.sink(*call).is_some())
    {
        program.composed_queries(code, root, skips);
    }
    for sink in program.calls.iter().filter_map(|c| program.sink(*c)) {
        let mut work = vec![(Frames::new(), false)];
        let mut steps = 100_000;
        let mut incomplete = false;
        let mut partial = BTreeSet::new();
        while let Some((frames, possible)) = work.pop() {
            if steps == 0 {
                incomplete = true;
                break;
            }
            steps -= 1;
            match program.resolve_sink(sink, &frames, &mut steps) {
                Ok((alias, values)) => {
                    if values.incomplete {
                        partial.insert(alias.clone());
                    }
                    let group = routes.entry(alias.clone()).or_default();
                    for mut lit in values.texts {
                        // Preserve the resolvable fields of partial queries, but
                        // do not diagnose dynamic identifiers as broken names.
                        let dynamic = unresolved(&lit.text);
                        if dynamic {
                            partial.insert(alias.clone());
                        }
                        lit.uncertain |=
                            possible || alias.is_empty() || values.incomplete || dynamic;
                        lit.connector = (!alias.is_empty()).then(|| alias.clone());
                        group.queries.push(lit);
                    }
                }
                Err(f) => {
                    if frames.len() >= 40 || frames.iter().any(|(owner, _)| *owner == f) {
                        incomplete = true;
                        continue;
                    }
                    if let Some(callers) = program.callers.get(&f) {
                        for &call in callers {
                            if work.len() >= 4096 {
                                incomplete = true;
                                break;
                            }
                            let mut next = frames.clone();
                            next.push((f, Arguments::Call(call)));
                            work.push((next, possible));
                        }
                    }
                    // A direct call does not rule out a second path through a
                    // callback. A callback can be fully traced even though
                    // its execution at runtime remains conditional.
                    let paths = program.callback_frames(f, &mut steps);
                    incomplete |= paths.is_empty() && !program.callers.contains_key(&f);
                    incomplete |= paths.len() >= 4096;
                    for (path, binding) in paths {
                        incomplete |= matches!(binding, CallbackBinding::PossibleOverride);
                        if work.len() >= 4096 {
                            incomplete = true;
                            break;
                        }
                        if frames.len() + path.len() > 40
                            || path
                                .iter()
                                .any(|(owner, _)| frames.iter().any(|(prev, _)| prev == owner))
                        {
                            incomplete = true;
                            continue;
                        }
                        let mut next = frames.clone();
                        next.extend(path);
                        work.push((
                            next,
                            possible || !matches!(binding, CallbackBinding::Default),
                        ));
                    }
                    incomplete |= steps == 0;
                }
            }
        }
        let notice = |detail: String| SkipNotice {
            path: root.join(&modules[sink.call.module].path),
            location: Some(format!("line {}", sink.call.node.start_position().row + 1)),
            kind: SkipKind::NotAnalyzed,
            detail,
        };
        if incomplete {
            skips.push(notice(
                "could not resolve all callers or the connector name of this semantic-model call"
                    .into(),
            ));
        }
        for alias in partial {
            let item = notice(format!(
                "DAX passed to connector '{alias}' is partly dynamic; only statically traced text contributes usage"
            ));
            routes.entry(alias).or_default().skips.push(item);
        }
    }
    for evidence in routes.values_mut() {
        evidence
            .queries
            .sort_by(|a, b| (&a.file, a.line, &a.text).cmp(&(&b.file, b.line, &b.text)));
        evidence.queries.dedup();
    }
    routes
}

fn parse_modules(
    root: &Path,
    sources: Vec<(String, String)>,
    skips: &mut Vec<SkipNotice>,
) -> Vec<Module> {
    let mut modules = vec![];
    let mut parser = Parser::new();
    for (path, source) in sources {
        let grammar = if path.ends_with(".tsx") || path.ends_with(".jsx") {
            tree_sitter_typescript::LANGUAGE_TSX
        } else {
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT
        };
        let tree = parser
            .set_language(&grammar.into())
            .ok()
            .and_then(|()| parser.parse(&source, None));
        if tree.as_ref().is_none_or(|t| t.root_node().has_error())
            && (source.contains("executeQuery") || source.contains("semanticModel"))
        {
            skips.push(SkipNotice {
                path: root.join(&path),
                location: None,
                kind: SkipKind::NotAnalyzed,
                detail: "could not parse all source syntax around a possible semantic-model call"
                    .into(),
            });
        }
        let Some(tree) = tree else { continue };
        modules.push(Module { path, source, tree });
    }
    modules
}

impl Program<'_> {
    /// Fabric projects without a known connector API still expose query
    /// expressions. Evaluate complete expressions, never adjacent source lines.
    fn composed_queries(
        &self,
        code: &mut Vec<CodeLiteral>,
        root: &Path,
        skips: &mut Vec<SkipNotice>,
    ) {
        for (module, source) in self.modules.iter().enumerate() {
            let mut work = vec![Site {
                module,
                node: source.tree.root_node(),
            }];
            let mut steps = 100_000;
            while let Some(site) = work.pop() {
                if steps == 0 {
                    skips.push(SkipNotice {
                        path: root.join(&source.path),
                        location: None,
                        kind: SkipKind::NotAnalyzed,
                        detail: "app expression analysis reached its work limit".into(),
                    });
                    break;
                }
                work.extend(site.children());
                if !matches!(
                    site.kind(),
                    "binary_expression"
                        | "call_expression"
                        | "template_string"
                        | "ternary_expression"
                ) || site
                    .node
                    .parent()
                    .is_some_and(|p| p.kind() == "binary_expression")
                {
                    continue;
                }
                if site.kind() == "template_string"
                    && !site.children().any(|n| n.kind() == "template_substitution")
                {
                    continue;
                }
                if let Ok(values) = self.eval(site, &[], &vec![], &mut steps, 0, false) {
                    for mut lit in values.texts {
                        if !is_dax(&lit.text) || unresolved(&lit.text) {
                            continue;
                        }
                        lit.uncertain |= values.incomplete;
                        code.push(lit);
                    }
                }
            }
        }
    }
}
