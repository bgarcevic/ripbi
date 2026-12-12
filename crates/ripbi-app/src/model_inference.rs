//! Attribute unconnected queries against local model metadata. A complete
//! match is evidence for review, never a confirmed execution or a broken field.
use crate::discover;
use ripbi_core::{
    ModelIndex, ReportModel, TabularDatabase,
    dax::{self, RawRef},
    ingest::{self, Ingested, SkipKind, SkipNotice},
};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

fn evaluate(text: &str) -> bool {
    text.split_whitespace()
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case("evaluate"))
}

fn candidate(text: &str) -> bool {
    text.contains('[') || evaluate(text)
}

fn fits(index: &ModelIndex, text: &str) -> bool {
    let mut matched = false;
    for raw in dax::references(text) {
        let exists = match raw {
            RawRef::Field {
                table: Some(t),
                name,
                ..
            } => {
                let t = dax::unescape_name(t);
                let name = dax::unescape_name(name);
                index.resolve_column(&t, &name).is_some()
                    || index.resolve_hierarchy(&t, &name).is_some()
                    || index
                        .resolve_unqualified(&name, None)
                        .measure
                        .is_some_and(|m| index.resolve_table(&t).is_some_and(|h| h.0 == m.table))
            }
            RawRef::Field {
                table: None, name, ..
            } => {
                let name = dax::unescape_name(name);
                index.resolve_unqualified(&name, None).measure.is_some()
                    || !index.resolve_columns(&name).is_empty()
            }
            RawRef::Table { name, span }
                if text[span.clone()].starts_with('\'')
                    || text[..span.start].trim().eq_ignore_ascii_case("evaluate") =>
            {
                index.resolve_table(&dax::unescape_name(name)).is_some()
            }
            _ => continue,
        };
        if !exists {
            return false;
        }
        matched = true;
    }
    matched
}

fn siblings(root: &Path) -> impl Iterator<Item = PathBuf> {
    root.parent()
        .and_then(|p| fs::read_dir(p).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_type().is_ok_and(|t| t.is_dir())
                && e.file_name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with(".semanticmodel")
        })
        .map(|e| e.path())
}

fn catalog(paths: impl Iterator<Item = PathBuf>, target: &Path) -> Option<Vec<ModelIndex>> {
    let mut others = vec![];
    let mut seen = BTreeSet::from([discover::canonical_key(target)]);
    for path in paths {
        let item = discover::resolve_model(&path).ok()?.item_root;
        if !seen.insert(discover::canonical_key(&item)) {
            continue;
        }
        let data = ingest::semantic_model(&item).ok()?;
        if !data.skips.is_empty() {
            return None;
        }
        others.push(ModelIndex::build(&data.value));
    }
    Some(others)
}

/// A manifest with no model bindings can still supply an exact, unique
/// match. Do not guess from a label or attach it to every sibling.
pub(super) fn discover_match(app: &Path, target: &Path) -> bool {
    let Ok(input) = ingest::report(app) else {
        return false;
    };
    if !input
        .value
        .code
        .iter()
        .any(|q| q.connector.is_none() && candidate(&q.text))
    {
        return false;
    }
    let Ok(db) = ingest::semantic_model(target) else {
        return false;
    };
    if !db.skips.is_empty() {
        return false;
    }
    let Some(others) = catalog(siblings(target), target) else {
        return false;
    };
    let index = ModelIndex::build(&db.value);
    input.value.code.iter().any(|q| {
        q.connector.is_none()
            && candidate(&q.text)
            && fits(&index, &q.text)
            && !others.iter().any(|i| fits(i, &q.text))
    })
}

pub(super) fn attribute(
    app: &Path,
    root: &Path,
    db: &Ingested<TabularDatabase>,
    mapped: &[PathBuf],
    assigned: bool,
    input: &mut Ingested<ReportModel>,
) {
    if !input
        .value
        .code
        .iter()
        .any(|q| q.connector.is_none() && candidate(&q.text))
    {
        return;
    }
    let models = ingest::fabric_app_models(app);
    let unpaired = models.aliases.is_empty() && models.item_ids.is_empty() && mapped.is_empty();
    if (assigned || !unpaired)
        && mapped.len() <= 1
        && models.aliases.len() <= 1
        && !input
            .value
            .code
            .iter()
            .any(|q| q.connector.is_none() && q.uncertain)
    {
        return;
    }
    let candidates = if !db.skips.is_empty() {
        None
    } else if !mapped.is_empty() {
        catalog(mapped.iter().cloned(), root)
    } else if unpaired {
        catalog(siblings(root), root)
    } else if models.aliases.is_empty()
        || models.ids_by_alias.values().any(|ids| ids.len() > 1)
        || models
            .item_ids
            .iter()
            .any(|id| !models.ids_by_alias.values().any(|ids| ids.contains(id)))
    {
        // IDs without aliases and aliases with conflicting profiles cannot
        // supply a complete set of local destinations.
        None
    } else {
        let local: Vec<_> = siblings(root)
            .filter_map(|path| discover::resolve_model(&path).ok())
            .collect();
        let paths: Option<Vec<_>> = models
            .aliases
            .iter()
            .map(|alias| {
                let mut candidates = local.iter().filter(|m| {
                    if let Some(id) = discover::fetched_model_id(&m.item_root)
                        && let Some(ids) = models.ids_by_alias.get(alias)
                    {
                        return ids.iter().any(|other| other.eq_ignore_ascii_case(&id));
                    }
                    discover::app_name_matches(m, alias)
                });
                let one = candidates.next()?;
                candidates.next().is_none().then(|| one.item_root.clone())
            })
            .collect();
        paths
            .filter(|paths| {
                paths
                    .iter()
                    .any(|p| discover::canonical_key(p) == discover::canonical_key(root))
            })
            .and_then(|paths| catalog(paths.into_iter(), root))
    };
    let index = ModelIndex::build(&db.value);
    let mut inferred = 0;
    input.value.code.retain_mut(|q| {
        if q.connector.is_some() || !candidate(&q.text) {
            return true;
        }
        q.uncertain = true;
        let Some(others) = &candidates else {
            return true;
        };
        let here = fits(&index, &q.text);
        let elsewhere = others.iter().filter(|i| fits(i, &q.text)).take(2).count();
        if here && elsewhere == 0 {
            q.inferred = true;
            inferred += 1;
        }
        // Negative evidence is safe only within a declared, fully readable
        // inventory and a complete expression. Partial matches stay visible.
        here || elsewhere != 1 || unpaired || q.text.contains('\u{fffc}') || !evaluate(&q.text)
    });
    if unpaired && !assigned && inferred > 0 {
        let detail = format!(
            "inferred {inferred} query binding(s) from local metadata only. Verify the model in ripbi.toml [apps]"
        );
        input.skips.push(SkipNotice {
            path: app.into(),
            location: None,
            kind: SkipKind::NotAnalyzed,
            detail,
        });
    }
}
