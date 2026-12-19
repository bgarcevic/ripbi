//! Static SemPy and Execute Queries extraction. Parse Python, never import
//! or execute it. Only literal values and straight-line local aliases flow.
use std::collections::BTreeMap;

use tree_sitter::{Node, Parser};

/// One query call. Missing targets and partial expressions are significant
/// coverage gaps, even if a literal fragment still names a real field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    /// Model GUID or name supplied to the call.
    pub model: Option<String>,
    /// Optional workspace GUID or name.
    pub workspace: Option<String>,
    /// Statically recovered DAX. Never persist raw query bodies.
    pub dax: Option<String>,
    /// An argument or expression was dynamic.
    pub dynamic: bool,
    /// 1-based position in the definition.
    pub line: usize,
}

type Environment<'a> = BTreeMap<String, Node<'a>>;

fn text<'a>(node: Node<'_>, src: &'a str) -> &'a str {
    src.get(node.byte_range()).unwrap_or_default()
}

fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|n| n.kind() != "comment")
        .collect()
}

fn resolve<'a>(mut node: Node<'a>, src: &str, env: &Environment<'a>) -> Option<Node<'a>> {
    for _ in 0..12 {
        match node.kind() {
            "identifier" => {
                let value = *env.get(text(node, src))?;
                if value.start_byte() >= node.start_byte() {
                    return None;
                }
                node = value;
            }
            "parenthesized_expression" => node = node.named_child(0)?,
            _ => return Some(node),
        }
    }
    None
}

fn value(
    node: Node<'_>,
    src: &str,
    env: &Environment<'_>,
    budget: &mut usize,
) -> Option<(String, bool)> {
    *budget = budget.checked_sub(1)?;
    let node = resolve(node, src, env)?;
    match node.kind() {
        "string" => {
            let code = text(node, src);
            let start = code.find(['\'', '"'])?;
            let quote = code.as_bytes()[start] as char;
            let rest = &code[start..];
            let length = if rest.starts_with(&quote.to_string().repeat(3)) {
                3
            } else {
                1
            };
            let raw = rest.get(length..rest.len().checked_sub(length)?)?;
            let prefix = code[..start].to_lowercase();
            if prefix.contains('b') || node.has_error() {
                return None;
            }
            let literal = if prefix.contains('r') {
                raw.to_owned()
            } else {
                raw.replace("\\\"", "\"")
                    .replace("\\'", "'")
                    .replace("\\n", "\n")
                    .replace("\\t", "\t")
            };
            let dynamic = prefix.contains('f') && raw.contains('{');
            Some((literal, dynamic))
        }
        "binary_operator" | "concatenated_string" => {
            if node.kind() == "binary_operator"
                && text(node.child_by_field_name("operator")?, src) != "+"
            {
                return None;
            }
            let mut out = String::new();
            let mut dynamic = false;
            for child in children(node) {
                if let Some((part, partial)) = value(child, src, env, budget) {
                    if out.len() + part.len() > 1_048_576 {
                        return None;
                    }
                    out.push_str(&part);
                    dynamic |= partial;
                } else {
                    dynamic = true;
                    out.push(' ');
                }
            }
            Some((out, dynamic))
        }
        _ => None,
    }
}

fn literal(node: Option<Node<'_>>, src: &str, env: &Environment<'_>) -> Option<String> {
    let (value, dynamic) = value(node?, src, env, &mut 64)?;
    (!dynamic && !value.is_empty()).then_some(value)
}

fn argument<'a>(args: &[Node<'a>], position: usize, names: &[&str], src: &str) -> Option<Node<'a>> {
    for arg in args {
        if arg.kind() == "keyword_argument"
            && names.contains(&text(arg.child_by_field_name("name")?, src))
        {
            return arg.child_by_field_name("value");
        }
    }
    args.get(position)
        .copied()
        .filter(|n| n.kind() != "keyword_argument")
}

fn property<'a>(node: Node<'a>, key: &str, src: &str, env: &Environment<'a>) -> Option<Node<'a>> {
    let node = resolve(node, src, env)?;
    if node.kind() != "dictionary" {
        return None;
    }
    children(node).iter().find_map(|pair| {
        if literal(pair.child_by_field_name("key"), src, env)?.as_str() != key {
            return None;
        }
        pair.child_by_field_name("value")
    })
}

fn call<'a>(node: Node<'a>, src: &str, env: &Environment<'a>, out: &mut Vec<Query>) {
    let Some(function) = node.child_by_field_name("function") else {
        return;
    };
    let name = text(function, src).rsplit('.').next().unwrap_or_default();
    let Some(args) = node.child_by_field_name("arguments").map(children) else {
        return;
    };
    let arg = |i, keys: &[&str]| argument(&args, i, keys, src);
    let mut q = Query {
        line: node.start_position().row + 1,
        ..Query::default()
    };
    match name {
        "evaluate_dax" | "execute_queries" | "executeQueries" | "evaluate_measure"
        | "read_table" => {
            q.model = literal(
                arg(
                    0,
                    &[
                        "dataset",
                        "dataset_id",
                        "datasetId",
                        "semantic_model",
                        "model",
                    ],
                ),
                src,
                env,
            );
            let workspace = arg(usize::MAX, &["workspace", "workspace_id", "workspaceId"]);
            q.workspace = literal(workspace, src, env);
            q.dynamic = workspace.is_some() && q.workspace.is_none();
            if name == "read_table" {
                if let Some(table) = literal(arg(1, &["table", "table_name"]), src, env) {
                    let table = table.replace('\'', "''");
                    let mut dax = format!("EVALUATE '{table}'");
                    if let Some(cols) = arg(2, &["columns"]) {
                        let columns = resolve(cols, src, env)
                            .filter(|n| n.kind() == "list")
                            .and_then(|n| {
                                children(n)
                                    .into_iter()
                                    .map(|n| literal(Some(n), src, env))
                                    .collect::<Option<Vec<_>>>()
                            });
                        if let Some(columns) = columns.filter(|v| !v.is_empty()) {
                            let fields = columns
                                .iter()
                                .enumerate()
                                .map(|(i, c)| {
                                    format!("\"c{i}\", '{table}'[{}]", c.replace(']', "]]"))
                                })
                                .collect::<Vec<_>>()
                                .join(", ");
                            dax = format!("EVALUATE ROW({fields})");
                        } else {
                            q.dynamic = true;
                        }
                    }
                    q.dax = Some(dax);
                }
            } else if name == "evaluate_measure" {
                q.dax = literal(arg(1, &["measure", "measure_name"]), src, env)
                    .map(|m| format!("EVALUATE ROW(\"v\", [{}])", m.replace(']', "]]")));
            } else if let Some((dax, partial)) =
                arg(1, &["dax_string", "dax", "query", "query_text"])
                    .and_then(|n| value(n, src, env, &mut 64))
            {
                q.dax = Some(dax);
                q.dynamic |= partial;
            }
        }
        "post" | "request" => {
            let url = arg(usize::from(name == "request"), &["url"])
                .and_then(|n| value(n, src, env, &mut 64));
            let Some((url, dynamic)) =
                url.filter(|(url, _)| url.to_lowercase().contains("/executequeries"))
            else {
                return;
            };
            let parts: Vec<_> = url.split('/').collect();
            let segment = |name: &str| {
                parts
                    .windows(2)
                    .find(|p| p[0].eq_ignore_ascii_case(name))
                    .map(|p| p[1].to_owned())
                    .filter(|s| !s.trim().is_empty() && !s.contains('{'))
            };
            q.workspace = segment("groups");
            q.model = segment("datasets");
            q.dynamic = dynamic;
            if let Some(queries) = arg(usize::MAX, &["json", "data"])
                .and_then(|n| property(n, "queries", src, env))
                .and_then(|n| resolve(n, src, env))
                .filter(|n| n.kind() == "list")
            {
                for entry in children(queries) {
                    let mut row = q.clone();
                    if let Some((dax, partial)) =
                        property(entry, "query", src, env).and_then(|n| value(n, src, env, &mut 64))
                    {
                        row.dax = Some(dax);
                        row.dynamic |= partial;
                    }
                    row.dynamic |= row.model.is_none() || row.dax.is_none();
                    out.push(row);
                }
                if queries.named_child_count() > 0 {
                    return;
                }
            }
        }
        _ => return,
    }
    q.dynamic |= q.model.is_none() || q.dax.is_none();
    out.push(q);
}

/// Extract query calls and report incomplete parsing. Unsupported dynamic
/// calls never become confirmed field use.
#[must_use]
pub fn queries(src: &str) -> (Vec<Query>, bool) {
    let mut parser = Parser::new();
    if parser
        .set_language(&tree_sitter_python::LANGUAGE.into())
        .is_err()
    {
        return (Vec::new(), true);
    }
    let Some(tree) = parser.parse(src, None) else {
        return (Vec::new(), true);
    };
    let mut results = Vec::new();
    let mut env = Environment::new();
    let root = tree.root_node();
    // Functions and classes have independent bindings. A value assigned on
    // just one branch cannot safely be carried into the next statement.
    enum Event<'a> {
        Visit(Node<'a>),
        Restore(Environment<'a>),
    }
    let mut pending = vec![Event::Visit(root)];
    while let Some(event) = pending.pop() {
        let node = match event {
            Event::Restore(previous) => {
                env = previous;
                continue;
            }
            Event::Visit(node) => node,
        };
        match node.kind() {
            "assignment" | "augmented_assignment" => {
                if let (Some(left), Some(right)) = (
                    node.child_by_field_name("left"),
                    node.child_by_field_name("right"),
                ) && left.kind() == "identifier"
                {
                    let key = text(left, src).to_owned();
                    if node.kind() == "assignment"
                        && node.parent().and_then(|p| p.parent()).is_some_and(|p| {
                            p.kind() == "module"
                                || (p.kind() == "block"
                                    && p.parent().is_some_and(|n| {
                                        matches!(
                                            n.kind(),
                                            "function_definition" | "class_definition"
                                        )
                                    }))
                        })
                    {
                        env.insert(key, right);
                    } else {
                        env.remove(&key);
                    }
                }
            }
            "function_definition" | "class_definition" | "lambda" => {
                pending.push(Event::Restore(std::mem::take(&mut env)));
            }
            "for_statement" | "for_in_clause" | "named_expression" => {
                if let Some(name) = node
                    .child_by_field_name("left")
                    .or_else(|| node.child_by_field_name("name"))
                {
                    env.remove(text(name, src));
                }
            }
            "call" => call(node, src, &env, &mut results),
            _ => {}
        }
        pending.extend(children(node).into_iter().rev().map(Event::Visit));
    }
    (results, root.has_error())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unrelated_scopes_and_conditional_assignments_are_never_static_destinations() {
        let (calls, err) = queries(
            r#"
name = 'root'
def first():
    name = 'local'
    fabric.evaluate_measure(name,'M')
def second(name):
    fabric.evaluate_measure(name,'M')
fabric.evaluate_measure(name,'M')
if unknown:
    name = 'other'
fabric.evaluate_measure(name,'M')
"#,
        );
        assert!(!err);
        assert_eq!(calls.len(), 4);
        assert_eq!(calls[0].model.as_deref(), Some("local"));
        assert!(calls[1].dynamic);
        assert_eq!(calls[2].model.as_deref(), Some("root"));
        assert!(calls[3].dynamic);
    }

    #[test]
    fn sempy_and_rest_literals_and_dynamic_targets_are_distinct() {
        let (calls, err) = queries(
            r#"
# fabric.evaluate_dax("not code","[Fake]")
name = "Mini"
dax = "EVALUATE ROW(\"v\", " + "[Sales])"
fabric.evaluate_dax(dataset=name, dax_string=dax, workspace="Data")
fabric.evaluate_dax(model_id, f"EVALUATE ROW('x', [Maybe] + {number})")
requests.post("https://api.powerbi.com/v1.0/myorg/groups/w/datasets/m/executeQueries",json={"queries":[{"query":dax}]})
"#,
        );
        assert!(!err);
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].model.as_deref(), Some("Mini"));
        assert!(!calls[0].dynamic);
        assert!(calls[1].dynamic);
        assert_eq!(calls[2].model.as_deref(), Some("m"));
        assert_eq!(calls[2].workspace.as_deref(), Some("w"));
        assert_eq!(calls[0].dax, calls[2].dax);
    }
}
