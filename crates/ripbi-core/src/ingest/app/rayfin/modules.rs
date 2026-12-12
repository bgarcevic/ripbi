//! Static CommonJS and numeric module factories in bundled scripts.
//! Module IDs are scoped to one module table. Never resolve a free-form
//! require argument, run a module, or follow a reference outside the inputs.
use super::{Program, Site, function};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Modules<'a> {
    values: HashMap<(Site<'a>, String, String), Option<Site<'a>>>,
}

impl<'a> Program<'a> {
    pub(super) fn property(&self, site: Site<'a>) -> Option<&'a str> {
        if let Some(key) = site.field("property") {
            return Some(self.text(key));
        }
        let key = site.field("index")?;
        matches!(key.kind(), "string" | "number").then(|| self.text(key).trim_matches(['\'', '"']))
    }
    fn factory(&self, at: Site<'a>) -> Option<(Site<'a>, &'a str, Site<'a>)> {
        let owner = at.parents().find(|f| function(*f))?;
        let pair = owner.parents().next().filter(|n| n.kind() == "pair")?;
        let id = self.text(pair.field("key")?).trim_matches(['\'', '"']);
        Some((pair.parents().next()?, id, owner.field("parameters")?))
    }
    fn record(&mut self, scope: Site<'a>, id: &str, key: &str, value: Site<'a>) {
        self.bundled
            .values
            .entry((scope, id.into(), key.into()))
            .and_modify(|v| *v = None)
            .or_insert(Some(value));
    }
    pub(super) fn index_export(&mut self, s: Site<'a>, root: Site<'a>) {
        let Some((left, right)) = s.field("left").zip(s.field("right")) else {
            return;
        };
        if let Some((scope, id, params)) = self.factory(s) {
            if let Some(object) = left.field("object")
                && let Some(key) = self.property(left)
                && params
                    .child(1)
                    .is_some_and(|p| self.text(p) == self.text(object))
            {
                self.record(scope, id, key, right);
            }
        } else if !s.parents().any(function) {
            if self.text(left) == "module.exports" {
                self.record(root, "", "default", right);
            } else if let Some(object) = left.field("object")
                && matches!(self.text(object), "exports" | "module.exports")
                && let Some(key) = self.property(left)
            {
                self.record(root, "", key, right);
            }
        }
    }
    pub(super) fn index_getters(&mut self, s: Site<'a>) {
        let Some(f) = s.field("function") else { return };
        if self.property(f) != Some("d") {
            return;
        }
        let Some((scope, id, params)) = self.factory(s) else {
            return;
        };
        let Some(exports) = s.arg(1).filter(|n| n.kind() == "object") else {
            return;
        };
        if !params
            .child(2)
            .zip(f.field("object"))
            .is_some_and(|(a, b)| self.text(a) == self.text(b))
            || !params
                .child(1)
                .zip(s.arg(0))
                .is_some_and(|(a, b)| self.text(a) == self.text(b))
        {
            return;
        }
        for item in exports.children() {
            if let Some((key, body)) = item
                .field("key")
                .zip(item.field("value").and_then(|v| v.field("body")))
            {
                self.record(scope, id, self.text(key).trim_matches(['\'', '"']), body);
            }
        }
    }
    pub(super) fn required(&self, call: Site<'a>, key: Option<&str>) -> Option<(Site<'a>, bool)> {
        let f = call.field("function")?;
        let arg = call
            .arg(0)
            .filter(|s| matches!(s.kind(), "string" | "number"))?;
        let spec = self.text(arg).trim_matches(['\'', '"']);
        let (scope, id) = if self.text(f) == "require" && self.lookup(f, "require").is_none() {
            let path = self.module_path(call, spec)?;
            let module = *self.files.get(&path)?;
            (
                Site {
                    module,
                    node: self.modules[module].tree.root_node(),
                },
                "",
            )
        } else {
            let (scope, _, params) = self.factory(call)?;
            if self.text(params.child(2)?) != self.text(f) {
                return None;
            }
            (scope, spec)
        };
        let get = |name: &str| {
            self.bundled
                .values
                .get(&(scope, id.into(), name.into()))
                .copied()
                .flatten()
        };
        if let Some(name) = key
            && let Some(value) = get(name)
        {
            return Some((value, true));
        }
        Some((get("default")?, false))
    }
    pub(super) fn module_function(&self, name: Site<'a>) -> Option<Site<'a>> {
        let expr = self.unwrap(name);
        let expr = if expr.kind() == "sequence_expression" {
            expr.children().next_back()?
        } else {
            expr
        };
        let (call, key) = if let Some(obj) = expr.field("object") {
            (self.unwrap(obj), Some(self.property(expr)?))
        } else {
            (expr, None)
        };
        let (mut value, consumed) = self.required(call, key)?;
        if let Some(name) = key.filter(|_| !consumed) {
            value = self
                .unwrap(value)
                .children()
                .find(|v| v.field("key").is_some_and(|k| self.text(k) == name))?
                .field("value")?;
        }
        let value = self.unwrap(value);
        function(value).then_some(value)
    }
}
