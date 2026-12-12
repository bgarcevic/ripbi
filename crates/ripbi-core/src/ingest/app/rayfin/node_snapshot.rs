//! Evaluate the small part of a Node producer that connects a POST body and
//! its dataset to a written JSON document. All filesystem access goes through
//! the shared snapshot reader. No JavaScript or subprocesses execute.
use super::super::snapshot::{Batch, Snapshot, Value as V, fits_budget, map_insert};
use super::*;

type Env<'a> = HashMap<(Site<'a>, String), V>;

pub(in crate::ingest::app) fn trace(root: &Path, files: &[PathBuf], out: &mut Snapshot) {
    let sources: Vec<_> = files
        .iter()
        .filter_map(|p| {
            if p.metadata().ok()?.len() > 4 * 1024 * 1024 {
                return None;
            }
            Some((relative_name(root, p), fs::read_to_string(p).ok()?))
        })
        .collect();
    if !sources.iter().any(|(_, s)| s.contains("executeQueries"))
        || !sources.iter().any(|(_, s)| s.contains("writeFile"))
    {
        return;
    }
    let modules = parse_modules(root, sources, &mut vec![]);
    let raw = HashMap::new();
    let p = Program::new(&modules, &raw, aliases(root));
    let mut imports = HashMap::new();
    let mut entries = BTreeSet::new();
    let mut depends = vec![];
    for (i, m) in modules.iter().enumerate() {
        let top = Site {
            module: i,
            node: m.tree.root_node(),
        };
        if m.source.contains("executeQueries") {
            entries.insert(i);
        }
        for stmt in top.children().filter(|s| s.kind() == "import_statement") {
            let Some(name) = stmt.field("source") else {
                continue;
            };
            let spec = p.text(name).trim_matches(['\'', '"']);
            if let Some(path) = p.module_path(stmt, spec)
                && let Some(j) = p.files.get(&path)
            {
                depends.push((i, *j));
            }
            let lib = spec.strip_prefix("node:").unwrap_or(spec);
            let Some(clause) = stmt.children().find(|c| c.kind() == "import_clause") else {
                continue;
            };
            for c in clause.children() {
                if c.kind() == "identifier" {
                    imports.insert((i, p.text(c)), lib.to_string());
                } else if c.kind() == "namespace_import" {
                    if let Some(n) = c.child(0) {
                        imports.insert((i, p.text(n)), lib.to_string());
                    }
                } else {
                    for n in c.children() {
                        if let Some(orig) = n.field("name") {
                            imports.insert(
                                (i, p.text(n.field("alias").unwrap_or(orig))),
                                format!("{lib}.{}", p.text(orig)),
                            );
                        }
                    }
                }
            }
        }
    }
    loop {
        let len = entries.len();
        for &(from, to) in &depends {
            if entries.contains(&to) {
                entries.insert(from);
            }
        }
        if entries.len() == len {
            break;
        }
    }
    for i in entries {
        let top = Site {
            module: i,
            node: modules[i].tree.root_node(),
        };
        let mut run = Run {
            p: &p,
            out,
            batch: Batch::new(root),
            imports: &imports,
            fuel: 100_000,
            active: vec![],
            returns: Vec::new(),
            visited: BTreeSet::new(),
        };
        run.eval(top, &mut Env::new(), 0);
        if run.batch.has_producer() {
            run.out
                .node_sources
                .extend(run.visited.into_iter().map(|j| modules[j].path.clone()));
        }
        run.batch.finish(run.out, &modules[i].path, run.fuel == 0);
    }
}

struct Run<'a, 'p> {
    p: &'p Program<'a>,
    out: &'p mut Snapshot,
    batch: Batch<'p>,
    imports: &'p HashMap<(usize, &'a str), String>,
    fuel: usize,
    active: Vec<Site<'a>>,
    returns: Vec<Vec<V>>,
    visited: BTreeSet<usize>,
}

impl<'a> Run<'a, '_> {
    fn loc(&self, s: Site) -> String {
        format!(
            "{}:{}",
            self.p.modules[s.module].path,
            s.node.start_position().row + 1
        )
    }
    fn text(&self, s: Site, v: impl Into<String>) -> V {
        V::Text(v.into(), self.loc(s))
    }
    fn var(&self, s: Site<'a>, env: &Env<'a>) -> Option<V> {
        let name = self.p.text(s);
        for scope in s.parents() {
            let key = (scope, name.to_owned());
            if let Some(v) = env.get(&key) {
                return Some(v.clone());
            }
            if self.p.defs.contains_key(&key) {
                break;
            }
        }
        None
    }
    fn put(&self, s: Site<'a>, env: &mut Env<'a>, v: V) {
        let name = self.p.text(s);
        if let Some(scope) = s.parents().find(|q| {
            env.contains_key(&(*q, name.into())) || self.p.defs.contains_key(&(*q, name.into()))
        }) {
            env.insert((scope, name.into()), v);
        }
    }
    fn expr(&mut self, s: Option<Site<'a>>, env: &mut Env<'a>, depth: usize) -> V {
        s.map(|s| self.eval(s, env, depth)).unwrap_or_default()
    }
    fn eval(&mut self, s: Site<'a>, env: &mut Env<'a>, depth: usize) -> V {
        if depth >= 80 || self.fuel == 0 {
            self.fuel = 0;
            return V::Unknown;
        }
        self.fuel -= 1;
        self.visited.insert(s.module);
        let d = depth + 1;
        let v = match s.kind() {
            "program"
            | "statement_block"
            | "else_clause"
            | "expression_statement"
            | "lexical_declaration"
            | "variable_declaration"
            | "export_statement" => {
                let mut value = V::Unknown;
                for child in s.children() {
                    value = self.eval(child, env, d);
                    if child.kind() == "return_statement" {
                        break;
                    }
                }
                value
            }
            "variable_declarator" => {
                let v = self.expr(s.field("value"), env, d);
                if let Some(name) = s.field("name") {
                    self.put(name, env, v);
                }
                V::Unknown
            }
            "required_parameter"
            | "await_expression"
            | "parenthesized_expression"
            | "as_expression"
            | "satisfies_expression" => self.expr(s.child(0), env, d),
            "return_statement" => {
                let v = self.expr(s.child(0), env, d);
                if let Some(results) = self.returns.last_mut() {
                    results.push(v.clone());
                }
                v
            }
            "identifier" | "shorthand_property_identifier" => {
                if let Some(v) = self.var(s, env) {
                    v
                } else if let Some(Definition::Expr(expr, keys)) = self.p.symbol(s) {
                    let mut v = self.eval(expr, env, d);
                    for k in keys {
                        v = v.member(&k);
                    }
                    v
                } else if self.p.text(s) == "__dirname" {
                    V::Path(
                        Path::new(&self.p.modules[s.module].path)
                            .parent()
                            .unwrap_or(Path::new(""))
                            .into(),
                    )
                } else {
                    V::Unknown
                }
            }
            "true" | "false" => V::Bool(s.kind() == "true"),
            "new_expression"
                if s.field("constructor")
                    .is_some_and(|c| self.builtin(c).as_deref() == Some("URL")) =>
            {
                let part = self.expr(s.arg(0), env, d);
                let base = self.expr(s.arg(1), env, d);
                if let (Some(rel), V::Path(file)) = (part.string(), base)
                    && !rel.contains(':')
                    && !Path::new(rel).is_absolute()
                    && let Some(dir) = file.parent()
                {
                    V::Path(dir.join(rel))
                } else {
                    V::Unknown
                }
            }
            "string" => self.text(s, string_value(self.p.text(s))),
            "template_string" => {
                let mut buf = String::new();
                for child in s.children() {
                    match child.kind() {
                        "string_fragment" => buf.push_str(self.p.text(child)),
                        "escape_sequence" => {
                            buf.push_str(&string_value(&format!("`{}`", self.p.text(child))))
                        }
                        "template_substitution" => {
                            let v = self.expr(child.child(0), env, d);
                            match &v {
                                V::Path(p) => buf.push_str(&p.to_string_lossy()),
                                _ => buf.push_str(v.string().unwrap_or("\u{fffc}")),
                            }
                        }
                        _ => {}
                    }
                    if buf.len() > 1024 * 1024 {
                        return V::Unknown;
                    }
                }
                self.text(s, buf)
            }
            "member_expression" | "subscript_expression" => {
                if self.p.text(s) == "import.meta.url" {
                    return V::Path(self.p.modules[s.module].path.clone().into());
                }
                let v = self.expr(s.field("object"), env, d);
                if let Some(prop) = s.field("property") {
                    v.member(self.p.text(prop))
                } else {
                    self.expr(s.field("index"), env, d)
                        .string()
                        .map_or(V::Unknown, |key| v.member(key))
                }
            }
            "array" => V::Seq(
                s.children()
                    .take(256)
                    .map(|c| self.eval(c, env, d))
                    .collect(),
            ),
            "object" => {
                let mut m = BTreeMap::new();
                for child in s.children() {
                    match child.kind() {
                        "pair" => {
                            let Some(key) = child.field("key") else {
                                return V::Unknown;
                            };
                            let value = self.expr(child.field("value"), env, d);
                            if !matches!(key.kind(), "property_identifier" | "string") {
                                return V::Unknown;
                            }
                            m.insert(self.p.text(key).trim_matches(['\'', '"']).into(), value);
                        }
                        "shorthand_property_identifier" => {
                            m.insert(self.p.text(child).into(), self.eval(child, env, d));
                        }
                        "spread_element" => {
                            if let V::Map(fields) = self.expr(child.child(0), env, d) {
                                m.extend(fields)
                            } else {
                                return V::Unknown;
                            }
                        }
                        _ => {}
                    }
                }
                V::Map(m)
            }
            "binary_expression" => {
                let left = self.expr(s.field("left"), env, d);
                let op = s.field("operator").map(|n| self.p.text(n));
                if matches!(
                    (&left, op),
                    (V::Bool(false), Some("&&")) | (V::Bool(true), Some("||"))
                ) {
                    return left;
                }
                let right = self.expr(s.field("right"), env, d);
                match op {
                    Some("+") => {
                        let (a, b) = (
                            left.string().unwrap_or("\u{fffc}"),
                            right.string().unwrap_or("\u{fffc}"),
                        );
                        if a.len().saturating_add(b.len()) > 1024 * 1024 {
                            return V::Unknown;
                        }
                        self.text(s, format!("{a}{b}"))
                    }
                    Some("??" | "||")
                        if s.field("left")
                            .is_some_and(|n| self.p.text(n).starts_with("process.env.")) =>
                    {
                        right
                    }
                    Some("??" | "||")
                        if left == right || left.string().is_some_and(|s| !s.is_empty()) =>
                    {
                        left
                    }
                    _ => V::Unknown,
                }
            }
            "ternary_expression" | "if_statement" => {
                let test = self.expr(s.field("condition"), env, d);
                if let V::Bool(value) = test {
                    let field = if value { "consequence" } else { "alternative" };
                    return self.expr(s.field(field), env, d);
                }
                let mut other = env.clone();
                let yes = self.expr(s.field("consequence"), env, d);
                let no = self.expr(s.field("alternative"), &mut other, d);
                for (key, v) in env.iter_mut() {
                    if other.get(key) != Some(v) {
                        *v = V::Unknown;
                    }
                }
                if yes == no { yes } else { V::Unknown }
            }
            "for_in_statement" => {
                let collection = self.expr(s.field("right"), env, d);
                let elements = match collection {
                    V::Seq(items) => items,
                    _ => vec![V::Symbol(self.loc(s))],
                };
                if let (Some(key), Some(body)) = (s.field("left"), s.field("body")) {
                    for item in elements {
                        env.insert((s, self.p.text(key).into()), item);
                        self.eval(body, env, d);
                    }
                }
                V::Unknown
            }
            "for_statement" | "while_statement" | "do_statement" => {
                self.expr(s.field("body"), env, d)
            }
            "try_statement" => {
                let v = self.expr(s.field("body"), env, d);
                self.expr(s.field("finalizer"), env, d);
                v
            }
            "assignment_expression" => {
                let value = self.expr(s.field("right"), env, d);
                if let Some(lhs) = s.field("left") {
                    if lhs.kind() == "identifier" {
                        self.put(lhs, env, value);
                    } else if let (Some(obj), Some(ix)) = (lhs.field("object"), lhs.field("index"))
                        && obj.kind() == "identifier"
                    {
                        let key = self.eval(ix, env, d);
                        let mut map = self.var(obj, env).unwrap_or_default();
                        map_insert(&mut map, key, value);
                        self.put(obj, env, map);
                    }
                }
                V::Unknown
            }
            "call_expression" => self.call(s, env, d),
            _ => V::Unknown,
        };
        if fits_budget(&v, &mut 8192) {
            v
        } else {
            V::Unknown
        }
    }
    fn invoke(&mut self, func: Site<'a>, args: &[V], env: &mut Env<'a>, d: usize) -> V {
        if self.active.contains(&func) {
            return V::Unknown;
        }
        self.active.push(func);
        let mut local = env.clone();
        let params: Vec<_> = func
            .field("parameters")
            .map(|p| p.children().collect())
            .unwrap_or_else(|| func.field("parameter").into_iter().collect());
        for (i, param) in params.into_iter().enumerate() {
            let pat = param.field("pattern").unwrap_or(param);
            let v = args.get(i).cloned().unwrap_or_default();
            if pat.kind() == "object_pattern" {
                for field in pat.children() {
                    let name = field.field("value").unwrap_or(field);
                    local.insert(
                        (func, self.p.text(name).into()),
                        v.member(self.p.text(field.field("key").unwrap_or(field))),
                    );
                }
            } else {
                local.insert((func, self.p.text(pat).into()), v);
            }
        }
        let body = func.field("body");
        self.returns.push(Vec::new());
        let value = self.expr(body, &mut local, d);
        let returns = self.returns.pop().unwrap_or_default();
        let result = if body.is_some_and(|b| b.kind() == "statement_block") {
            let mut values = returns.into_iter();
            values
                .next()
                .filter(|first| values.all(|v| v == *first))
                .unwrap_or_default()
        } else {
            value
        };
        self.active.pop();
        for (key, v) in env.iter_mut() {
            if let Some(new) = local.remove(key) {
                *v = new;
            }
        }
        result
    }
    fn builtin(&self, f: Site<'a>) -> Option<String> {
        self.builtin_at(f, 0)
    }
    fn builtin_at(&self, f: Site<'a>, depth: usize) -> Option<String> {
        if depth >= 24 {
            return None;
        }
        match f.kind() {
            "identifier" => match self.p.lookup(f, self.p.text(f)) {
                None => self
                    .imports
                    .get(&(f.module, self.p.text(f)))
                    .cloned()
                    .or_else(|| {
                        matches!(self.p.text(f), "globalThis" | "fetch" | "JSON" | "URL")
                            .then(|| self.p.text(f).into())
                    }),
                Some(Definition::Expr(base, keys)) => {
                    let mut name = self.builtin_at(*base, depth + 1)?;
                    for key in keys {
                        name.push('.');
                        name.push_str(key);
                    }
                    Some(name)
                }
                _ => None,
            },
            "member_expression" => Some(format!(
                "{}.{}",
                self.builtin_at(f.field("object")?, depth + 1)?,
                self.p.text(f.field("property")?)
            )),
            "call_expression"
                if f.field("function").is_some_and(|n| {
                    self.p.text(n) == "require" && self.p.lookup(n, "require").is_none()
                }) =>
            {
                let name = f.arg(0).filter(|n| n.kind() == "string")?;
                Some(
                    self.p
                        .text(name)
                        .trim_matches(['\'', '"'])
                        .trim_start_matches("node:")
                        .into(),
                )
            }
            _ => None,
        }
    }
    fn call(&mut self, s: Site<'a>, env: &mut Env<'a>, d: usize) -> V {
        let Some(f) = s.field("function") else {
            return V::Unknown;
        };
        let recv = f.field("object").map(|obj| self.eval(obj, env, d));
        let args: Vec<_> = s
            .field("arguments")
            .into_iter()
            .flat_map(|a| a.children())
            .map(|n| self.eval(n, env, d))
            .collect();
        let first = args.first().unwrap_or(&V::Unknown);
        let second = args.get(1).unwrap_or(&V::Unknown);
        if let Some(func) = self.p.callee(s) {
            return self.invoke(func, &args, env, d);
        }
        if let Some(method) = f.field("property").map(|n| self.p.text(n))
            && matches!(method, "map" | "forEach")
            && let Some(callback) = s.arg(0).map(|n| self.p.unwrap(n)).filter(|n| function(*n))
            && let Some(V::Seq(items)) = recv.as_ref()
        {
            let values = items
                .iter()
                .map(|item| self.invoke(callback, std::slice::from_ref(item), env, d))
                .collect();
            return if method == "map" {
                V::Seq(values)
            } else {
                V::Unknown
            };
        }
        match self.builtin(f).as_deref() {
            Some("fetch" | "globalThis.fetch" | "node-fetch" | "undici.fetch") => {
                if let Some(url) = first.string()
                    && second
                        .member("method")
                        .string()
                        .is_some_and(|m| m.eq_ignore_ascii_case("POST"))
                {
                    self.batch.submit(url, &second.member("body"), &self.loc(s));
                }
            }
            Some("JSON.stringify") => return V::Serialized(Box::new(first.clone())),
            Some("JSON.parse") => {
                if let V::File(path) = first {
                    return self.batch.load_json(self.out, path);
                }
            }
            Some("fs.existsSync") => {
                return as_path(first)
                    .map(|p| V::Bool(self.batch.config_exists(p)))
                    .unwrap_or_default();
            }
            Some("url.fileURLToPath") => return first.clone(),
            Some("path.dirname") => {
                if let Some(path) = as_path(first).and_then(Path::parent) {
                    return V::Path(path.into());
                }
            }
            Some("path.resolve" | "path.join") => {
                let mut path = PathBuf::new();
                for a in &args {
                    let Some(p) = as_path(a) else {
                        return V::Unknown;
                    };
                    path.push(p);
                }
                return V::Path(path);
            }
            Some("fs.readFileSync" | "fs/promises.readFile" | "fs.promises.readFile") => {
                if let Some(path) = as_path(first) {
                    return V::File(path.into());
                }
            }
            Some(
                "fs.writeFile"
                | "fs.writeFileSync"
                | "fs/promises.writeFile"
                | "fs.promises.writeFile",
            ) => {
                if let (Some(path), V::Serialized(doc)) = (as_path(first), second) {
                    self.batch.writes.push((path.into(), *doc.clone()));
                }
            }
            Some("fs.renameSync" | "fs.rename" | "fs/promises.rename" | "fs.promises.rename") => {
                if let (Some(from), Some(to)) = (as_path(first), as_path(second)) {
                    self.batch.renames.insert(from.into(), to.into());
                }
            }
            _ => {}
        }
        // These normalizations preserve the identity of query keys.
        match (f.field("property").map(|p| self.p.text(p)), recv) {
            (Some("trim"), Some(V::File(p))) => self
                .batch
                .materialize(&V::File(p))
                .map(|(text, site)| V::Text(text.trim().into(), site))
                .unwrap_or_default(),
            (Some("trim"), Some(V::Text(t, origin))) => V::Text(t.trim().into(), origin),
            (Some("trim"), Some(sym @ V::Symbol(_))) => sym,
            (Some("replace" | "replaceAll"), Some(sym @ V::Symbol(_)))
                if s.arg(0).is_some_and(|n| self.p.text(n) == r"/\r\n/g")
                    && second.string() == Some("\n") =>
            {
                sym
            }
            _ => V::Unknown,
        }
    }
}

fn as_path(v: &V) -> Option<&Path> {
    match v {
        V::Path(p) => Some(p),
        V::Text(s, _) if !s.contains('\u{fffc}') => Some(Path::new(s)),
        _ => None,
    }
}

fn string_value(quoted: &str) -> String {
    super::super::literals(quoted, "", &mut vec![])
        .into_iter()
        .next()
        .map(|lit| lit.text)
        .unwrap_or_default()
}
