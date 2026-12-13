use super::*;
use Value as V;

type Args = (Vec<V>, Env);

pub(super) struct Run<'a, 'p> {
    p: &'p Program<'a>,
    out: &'p mut Snapshot,
    stack: Vec<Site<'a>>,
    fuel: usize,
    nesting: usize,
    returns: Vec<Vec<V>>,
    batch: Batch<'p>,
}

impl<'a, 'p> Run<'a, 'p> {
    pub(super) fn new(p: &'p Program<'a>, out: &'p mut Snapshot) -> Self {
        Self {
            p,
            out,
            stack: vec![],
            fuel: 200_000,
            nesting: 0,
            returns: Vec::new(),
            batch: Batch::new(p.root),
        }
    }

    pub(super) fn module(&mut self, top: Site<'a>) {
        self.block(top, &mut Env::new());
        self.batch
            .finish(self.out, &self.p.site(top), self.fuel == 0);
    }
    fn text(&self, s: Site) -> String {
        self.p.text(s).to_owned()
    }
    fn val(&mut self, s: Option<Site<'a>>, env: &Env) -> V {
        s.map(|s| self.eval(s, env)).unwrap_or_default()
    }
    fn tick(&mut self) -> bool {
        if self.fuel == 0 {
            false
        } else {
            self.fuel -= 1;
            true
        }
    }

    fn block(&mut self, s: Site<'a>, env: &mut Env) -> Option<V> {
        if self.nesting >= 96 {
            self.fuel = 0;
            return None;
        }
        self.nesting += 1;
        let result = self.statement(s, env);
        self.nesting -= 1;
        result
    }
    fn statement(&mut self, s: Site<'a>, env: &mut Env) -> Option<V> {
        if !self.tick() {
            return None;
        }
        match s.kind() {
            "module" | "block" => {
                for n in s.children() {
                    if let Some(v) = self.block(n, env) {
                        return Some(v);
                    }
                }
            }
            "class_definition"
            | "function_definition"
            | "decorated_definition"
            | "import_from_statement"
            | "import_statement"
            | "comment" => {}
            "return_statement" => {
                let v = self.val(s.first(), env);
                if let Some(returns) = self.returns.last_mut() {
                    returns.push(v.clone());
                }
                return Some(v);
            }
            "expression_statement" => {
                if let Some(n) = s.first() {
                    if n.kind() == "assignment" {
                        let v = self.val(n.field("right"), env);
                        if let Some(k) = n.field("left") {
                            self.assign(k, v, env);
                        }
                    } else {
                        self.eval(n, env);
                    }
                }
            }
            "for_statement" => {
                let items = self.val(s.field("right"), env);
                for v in self.iterations(items, s) {
                    if let Some(k) = s.field("left") {
                        self.assign(k, v, env);
                    }
                    if let Some(b) = s.field("body") {
                        self.block(b, env);
                    }
                }
            }
            "if_statement" => {
                let condition = s.field("condition").map(|n| self.p.text(n)).unwrap_or("");
                let condition = condition
                    .replace('\'', "\"")
                    .split_whitespace()
                    .collect::<String>();
                if matches!(condition.as_str(), "__name__==\"__main__\"" | "True") {
                    return s.field("consequence").and_then(|b| self.block(b, env));
                } else if matches!(condition.as_str(), "__name__!=\"__main__\"" | "False") {
                    return s.field("alternative").and_then(|b| self.block(b, env));
                } else {
                    let mut yes = env.clone();
                    if let Some(b) = s.field("consequence") {
                        self.block(b, &mut yes);
                    }
                    if let Some(b) = s.field("alternative") {
                        self.block(b, env);
                    }
                    for (key, value) in env.iter_mut() {
                        if yes.get(key) != Some(value) {
                            *value = V::Unknown;
                        }
                    }
                    for key in yes.into_keys() {
                        env.entry(key).or_default();
                    }
                }
            }
            "as_pattern" => {
                let v = self.val(s.first(), env);
                if let Some(alias) = s.field("alias").and_then(|n| n.first()) {
                    self.assign(alias, v, env);
                }
            }
            "with_statement" | "with_clause" | "with_item" | "try_statement" | "except_clause"
            | "else_clause" | "finally_clause" => {
                for n in s.children() {
                    if n.kind() == "call" {
                        self.eval(n, env);
                    } else {
                        self.block(n, env);
                    }
                }
            }
            _ => {}
        }
        None
    }

    fn iterations(&mut self, items: V, site: Site) -> Vec<V> {
        let mut vals = match items {
            V::Seq(v) => v,
            V::Map(m) => m
                .into_keys()
                .map(|k| V::Text(k, self.p.site(site)))
                .collect(),
            _ => vec![self.unknown(site)],
        };
        if vals.len() > 256 {
            self.out.notices.insert((
                String::new(),
                self.p.site(site),
                "snapshot loop exceeds static expansion limit".into(),
            ));
            vals.truncate(256);
        }
        vals
    }

    fn unknown(&self, s: Site) -> V {
        V::Symbol(format!(
            "{}@{}",
            self.p.site(s),
            self.stack
                .iter()
                .map(|n| n.n.start_byte().to_string())
                .collect::<Vec<_>>()
                .join(".")
        ))
    }
    fn assign(&mut self, k: Site<'a>, v: V, env: &mut Env) {
        match k.kind() {
            "identifier" => {
                env.insert(self.text(k), v);
            }
            "pattern_list" | "tuple_pattern" | "tuple" => {
                let seq = if let V::Seq(v) = v { v } else { vec![] };
                for (i, key) in k.children().enumerate() {
                    self.assign(key, seq.get(i).cloned().unwrap_or_default(), env);
                }
            }
            "attribute" => {
                if let (Some(o), Some(n)) = (k.field("object"), k.field("attribute"))
                    && let Some(V::Instance(_, _, fields)) = env.get_mut(self.p.text(o))
                {
                    fields.insert(self.text(n), v);
                }
            }
            "subscript" => {
                if let Some(o) = k.field("value") {
                    let key = self.val(k.field("subscript"), env);
                    if let Some(slot) = env.get_mut(self.p.text(o)) {
                        map_insert(slot, key, v);
                    }
                }
            }
            _ => {}
        }
    }

    fn eval(&mut self, s: Site<'a>, env: &Env) -> V {
        if self.nesting >= 96 {
            self.fuel = 0;
            return V::Unknown;
        }
        self.nesting += 1;
        let result = self.expression(s, env);
        self.nesting -= 1;
        // Python values can share subobjects. Our small abstract values are
        // copied between call frames, so bound nested containers before reuse.
        if matches!(result, V::Map(_) | V::Seq(_) | V::Instance(..))
            && !fits_budget(&result, &mut 65536)
        {
            self.fuel = 0;
            return V::Unknown;
        }
        result
    }
    fn expression(&mut self, s: Site<'a>, env: &Env) -> V {
        if !self.tick() || self.stack.len() > 40 {
            return V::Unknown;
        }
        let site = self.p.site(s);
        match s.kind() {
            "identifier" => {
                let name = self.p.text(s);
                if name == "__file__" {
                    return V::Path(self.p.modules[s.m].path.clone());
                }
                if let Some(v) = env.get(name) {
                    return v.clone();
                }
                if let Some(def) = self.p.def(s.m, name)
                    && !self.stack.contains(&def)
                    && !matches!(def.kind(), "class_definition" | "function_definition")
                {
                    self.stack.push(def);
                    let v = self.eval(def, &Env::new());
                    self.stack.pop();
                    return v;
                }
                V::Unknown
            }
            "string" => {
                let raw = self
                    .p
                    .text(s)
                    .split(['\'', '"'])
                    .next()
                    .is_some_and(|p| p.to_ascii_lowercase().contains('r'));
                let mut out = String::new();
                for n in s.children() {
                    match n.kind() {
                        "string_content" if raw => out.push_str(self.p.text(n)),
                        "string_content" => out.push_str(&decode_string(self.p.text(n))),
                        "interpolation" => {
                            let v = self.val(n.field("expression"), env);
                            out.push_str(v.string().unwrap_or("\u{fffc}"));
                        }
                        _ => {}
                    }
                }
                V::Text(out, site)
            }
            "concatenated_string" => {
                let mut out = String::new();
                for n in s.children() {
                    let v = self.eval(n, env);
                    let Some(text) = v.string() else {
                        return V::Unknown;
                    };
                    out.push_str(text);
                }
                V::Text(out, site)
            }
            "integer" => V::Text(self.text(s), site),
            "parenthesized_expression" => self.val(s.first(), env),
            // Defining a callback does not run its query. Only model its body at
            // an operation that actually applies the callback to its inputs.
            "lambda" => V::Unknown,
            "list_comprehension" | "dictionary_comprehension" => {
                let mut clauses = s.children().filter(|n| n.kind() == "for_in_clause");
                let Some(clause) = clauses.next() else {
                    return V::Unknown;
                };
                if clauses.next().is_some() {
                    return V::Unknown;
                }
                let (Some(left), Some(body)) = (clause.field("left"), s.field("body")) else {
                    return V::Unknown;
                };
                let inputs = self.val(clause.field("right"), env);
                let mut list = vec![];
                let mut map = V::Map(Env::new());
                for input in self.iterations(inputs, clause) {
                    let mut frame = env.clone();
                    self.assign(left, input, &mut frame);
                    if body.kind() == "pair" {
                        let key = self.val(body.field("key"), &frame);
                        let value = self.val(body.field("value"), &frame);
                        map_insert(&mut map, key, value);
                    } else {
                        list.push(self.eval(body, &frame));
                    }
                }
                if s.kind() == "list_comprehension" {
                    V::Seq(list)
                } else {
                    map
                }
            }
            "tuple" | "list" | "argument_list" => {
                V::Seq(s.children().map(|n| self.eval(n, env)).collect())
            }
            "dictionary" => {
                let mut map = Env::new();
                for n in s.children() {
                    if n.kind() == "dictionary_splat" {
                        if let V::Map(other) = self.val(n.first(), env) {
                            map.extend(other);
                        } else {
                            map.clear();
                        }
                    } else if let Some(key) = self.val(n.field("key"), env).string() {
                        map.insert(key.into(), self.val(n.field("value"), env));
                    }
                }
                V::Map(map)
            }
            "subscript" => {
                let obj = self.val(s.field("value"), env);
                let key = self.val(s.field("subscript"), env);
                match (obj, key.string()) {
                    (V::Parents(path), Some(i)) => i
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| path.ancestors().skip(1).nth(i))
                        .map(|p| V::Path(p.into()))
                        .unwrap_or_default(),
                    (V::Seq(v), Some(i)) => i
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| v.get(i))
                        .cloned()
                        .unwrap_or_default(),
                    (o, Some(k)) => o.member(k),
                    _ => V::Unknown,
                }
            }
            "attribute" => {
                let obj = self.val(s.field("object"), env);
                let name = s.field("attribute").map(|n| self.p.text(n)).unwrap_or("");
                match (obj, name) {
                    (V::Path(p), "parents") => V::Parents(p),
                    (V::Path(p), "parent") => {
                        p.parent().map(|p| V::Path(p.into())).unwrap_or_default()
                    }
                    (v, k) => v.member(k),
                }
            }
            "binary_operator" => {
                let l = self.val(s.field("left"), env);
                let r = self.val(s.field("right"), env);
                let op = s.field("operator").map(|n| self.p.text(n));
                match (op, l, r) {
                    (Some("/"), V::Path(p), V::Text(s, _)) => V::Path(p.join(s)),
                    (Some("+"), json @ V::Serialized(_), V::Text(s, _)) if s.trim().is_empty() => {
                        json
                    }
                    (Some("+"), V::Text(a, site), V::Text(b, _))
                        if a.len() + b.len() < 2_000_000 =>
                    {
                        V::Text(a + &b, site)
                    }
                    (Some("+"), V::Text(a, site), V::Unknown | V::Symbol(_)) => {
                        V::Text(a + "\u{fffc}", site)
                    }
                    (Some("+"), V::Unknown | V::Symbol(_), V::Text(b, site)) => {
                        V::Text(format!("\u{fffc}{b}"), site)
                    }
                    _ => V::Unknown,
                }
            }
            "call" => self.call(s, env),
            "as_pattern" | "keyword_argument" => self.val(s.first(), env),
            // Also visit nested calls in comprehensions, lambdas and subscripts.
            _ => {
                for n in s.children() {
                    self.eval(n, env);
                }
                V::Unknown
            }
        }
    }

    fn invoke(&mut self, def: Site<'a>, args: Args, instance: Option<V>, constructor: bool) -> V {
        if self.stack.contains(&def) || self.stack.len() > 40 || self.fuel == 0 {
            return V::Unknown;
        }
        let Some(params) = def.field("parameters") else {
            return V::Unknown;
        };
        let mut env = Env::new();
        let mut positional = instance.into_iter().chain(args.0);
        let mut self_name = None;
        for param in params.children() {
            let name = if param.kind() == "identifier" {
                Some(param)
            } else {
                param.field("name").or_else(|| param.first())
            };
            if let Some(n) = name {
                let name = self.text(n);
                if self_name.is_none() {
                    self_name = Some(name.clone());
                }
                let value = positional
                    .next()
                    .or_else(|| args.1.get(&name).cloned())
                    .unwrap_or_default();
                env.insert(name, value);
            }
        }
        self.stack.push(def);
        self.returns.push(vec![]);
        let result = def
            .field("body")
            .and_then(|b| self.block(b, &mut env))
            .unwrap_or_default();
        self.stack.pop();
        let returns = self.returns.pop().unwrap_or_default();
        if constructor {
            self_name.and_then(|n| env.remove(&n)).unwrap_or_default()
        } else if returns.iter().all(|v| v == &result) {
            result
        } else {
            V::Unknown
        }
    }

    fn call(&mut self, s: Site<'a>, env: &Env) -> V {
        let Some(f) = s.field("function") else {
            return V::Unknown;
        };
        let name = self.p.text(f);
        let mut args = vec![];
        let mut kw = Env::new();
        if let Some(list) = s.field("arguments") {
            for n in list.children() {
                if n.kind() == "keyword_argument" {
                    if let Some(key) = n.field("name") {
                        kw.insert(self.text(key), self.val(n.field("value"), env));
                    }
                } else {
                    args.push(self.eval(n, env));
                }
            }
        }
        let first = args.first().cloned().unwrap_or_default();
        let second = args.get(1).cloned().unwrap_or_default();
        let receiver = self.val(f.field("object"), env);
        let method = f.field("attribute").map(|n| self.p.text(n)).unwrap_or("");
        if (name == "map" || method == "map")
            && let Some(lambda) = s
                .field("arguments")
                .and_then(|n| n.first())
                .filter(|n| n.kind() == "lambda")
            && let (Some(params), Some(body)) = (lambda.field("parameters"), lambda.field("body"))
        {
            let Some(param) = params.first() else {
                return V::Unknown;
            };
            let mut list = vec![];
            for input in self.iterations(second, s) {
                let mut frame = env.clone();
                self.assign(param, input, &mut frame);
                list.push(self.eval(body, &frame));
            }
            return V::Seq(list);
        }
        if let V::Instance(m, class, _) = &receiver
            && let Some(def) = self.p.methods.get(&(*m, class.clone(), method.into()))
        {
            return self.invoke(*def, (args, kw), Some(receiver), false);
        }
        if let Some(def) = self.p.def(s.m, name) {
            if def.kind() == "function_definition" {
                return self.invoke(def, (args, kw), None, false);
            }
            if def.kind() == "class_definition"
                && let Some(n) = def.field("name")
            {
                let class = self.text(n);
                let instance = V::Instance(def.m, class.clone(), Env::new());
                if let Some(init) = self.p.methods.get(&(def.m, class, "__init__".into())) {
                    return self.invoke(*init, (args, kw), Some(instance), true);
                }
                return instance;
            }
        }
        let site = self.p.site(s);
        let base = name.split('.').next().unwrap_or(name);
        let library = if env.contains_key(base) {
            None
        } else {
            self.p.library(s.m, name)
        };
        match library
            .as_deref()
            .unwrap_or(if name == "open" { "open" } else { "" })
        {
            "pathlib.Path" => {
                return match first {
                    V::Text(p, _) => V::Path(p.into()),
                    v => v,
                };
            }
            "json.dumps" => return V::Serialized(Box::new(first)),
            "requests.Session" | "httpx.Client" => return V::HttpClient,
            "json.load" => {
                if let V::Path(path) = first {
                    return self.batch.load_json(self.out, &path);
                }
            }
            "json.loads" => {
                if let V::Serialized(v) = first {
                    return *v;
                }
                if let V::File(path) = first {
                    return self.batch.load_json(self.out, &path);
                }
            }
            "open" => return first.string().map(|p| V::Path(p.into())).unwrap_or(first),
            "json.dump" => {
                if let V::Path(p) = second {
                    self.batch.writes.push((p, first));
                }
                return V::Unknown;
            }
            "os.replace" | "os.rename" => {
                if let (V::Path(a), V::Path(b)) = (first, second) {
                    self.batch.renames.insert(a, b);
                }
                return V::Unknown;
            }
            "urllib.request.Request" => {
                let url = kw
                    .get("url")
                    .unwrap_or(&first)
                    .string()
                    .unwrap_or("")
                    .into();
                let body = kw.remove("data").unwrap_or(second);
                if kw
                    .get("method")
                    .and_then(V::string)
                    .is_none_or(|m| m.eq_ignore_ascii_case("POST"))
                {
                    return V::Request(url, Box::new(body));
                }
                return V::Unknown;
            }
            "urllib.request.urlopen" => {
                if let V::Request(url, body) = first {
                    self.batch.submit(&url, &body, &site);
                    return V::Unknown;
                }
            }
            "requests.post" | "httpx.post" => {
                if let Some(url) = kw.get("url").unwrap_or(&first).string() {
                    self.batch.submit(
                        url,
                        kw.get("json").or_else(|| kw.get("data")).unwrap_or(&second),
                        &site,
                    );
                }
                return V::Unknown;
            }
            _ => {}
        }
        match (method, receiver) {
            ("post", V::HttpClient) => {
                if let Some(url) = kw.get("url").unwrap_or(&first).string() {
                    self.batch.submit(
                        url,
                        kw.get("json").or_else(|| kw.get("data")).unwrap_or(&second),
                        &site,
                    );
                }
                V::Unknown
            }
            ("resolve" | "absolute", p @ V::Path(_)) => p,
            ("with_suffix", V::Path(mut p)) => {
                if let Some(ext) = first.string().filter(|s| !s.contains(['/', '\\'])) {
                    p.set_extension(ext.trim_start_matches('.'));
                    V::Path(p)
                } else {
                    V::Unknown
                }
            }
            ("read_text", V::Path(p)) => V::File(p),
            ("write_text" | "write_bytes" | "write", V::Path(p)) => {
                if let V::Serialized(doc) = first {
                    self.batch.writes.push((p, *doc));
                }
                V::Unknown
            }
            ("replace" | "rename", V::Path(p)) => {
                if let V::Path(dest) = first {
                    self.batch.renames.insert(p, dest);
                }
                V::Unknown
            }
            ("items", V::Map(m)) => V::Seq(
                m.into_iter()
                    .map(|(k, v)| V::Seq(vec![V::Text(k, site.clone()), v]))
                    .collect(),
            ),
            ("values", V::Map(m)) => V::Seq(m.into_values().collect()),
            ("items", V::Keyed(keys)) => V::Seq(
                keys.into_iter()
                    .map(|k| V::Seq(vec![V::Symbol(k), V::Unknown]))
                    .collect(),
            ),
            ("get", v) => first.string().map(|k| v.member(k)).unwrap_or_default(),
            ("encode", v) => v,
            ("strip", v @ V::Symbol(_)) => v,
            ("strip", v) => self
                .batch
                .materialize(&v)
                .map(|(t, loc)| V::Text(t.trim().into(), loc))
                .unwrap_or_default(),
            ("replace", v @ V::Symbol(_))
                if first.string() == Some("\r\n") && second.string() == Some("\n") =>
            {
                v
            }
            ("replace", v) => {
                if let (Some((text, loc)), Some(from), Some(to)) =
                    (self.batch.materialize(&v), first.string(), second.string())
                {
                    let added = to
                        .len()
                        .saturating_sub(from.len())
                        .saturating_mul(text.matches(from).count());
                    if text.len().saturating_add(added) > 32 * 1024 * 1024 {
                        return V::Unknown;
                    }
                    return V::Text(text.replace(from, to), loc);
                }
                V::Unknown
            }
            _ => V::Unknown,
        }
    }
}

fn decode_string(text: &str) -> String {
    let mut chars = text.chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(c @ ('\'' | '"' | '\\')) => out.push(c),
            Some(c) => {
                out.push('\\');
                out.push(c);
            }
            None => out.push('\\'),
        }
    }
    out
}
