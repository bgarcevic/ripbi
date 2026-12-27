//! Pairwise overlap of the distinct DAX measure expressions in local models.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ripbi_core::{ObjectId, TabularDatabase, dax::fingerprint};
use serde::Serialize;

use crate::{output::SkipNoticeOut, scan::skip_notice_out};

/// Similarity evidence in input order. Expression indices are local to this run.
#[derive(Debug, Serialize)]
pub struct Comparison {
    schema_version: u8,
    /// One representative DAX body per distinct fingerprint.
    pub expressions: Vec<String>,
    /// Inputs, including those that could not be read.
    pub models: Vec<Model>,
    /// Every unordered pair of readable inputs.
    pub pairs: Vec<Pair>,
}

/// The measures that contributed to a model's score.
#[derive(Debug, Serialize)]
pub struct Model {
    /// Path as supplied by the caller.
    pub path: PathBuf,
    /// Total number of tables.
    pub tables: usize,
    /// Total number of model measures, including skipped measures.
    pub measures: usize,
    /// Expression index to the names of all measures sharing it.
    pub groups: BTreeMap<usize, Vec<String>>,
    /// Measures with empty or incomplete expressions.
    pub excluded: Vec<String>,
    /// Coverage notices from ingestion.
    pub skips: Vec<SkipNoticeOut>,
    /// Why the input was excluded from comparisons.
    pub error: Option<String>,
}

/// Jaccard similarity over distinct expressions, with the underlying counts.
#[derive(Debug, Serialize)]
pub struct Pair {
    /// Index of the first input in the comparison.
    pub left: usize,
    /// Index of the second input.
    pub right: usize,
    /// Indices of expressions present in both inputs.
    pub matched: Vec<usize>,
    /// Number of expressions present in either input.
    pub union: usize,
    /// Fraction shared, or no score if both sets are empty.
    pub score: Option<f64>,
}

/// Compare each local model with every other readable model. Reuse the
/// duplicate detector's tokenization without imposing its minimum length.
pub fn compare(cwd: &Path, paths: &[PathBuf]) -> Comparison {
    let mut result = Comparison {
        schema_version: 1,
        expressions: Vec::new(),
        models: Vec::new(),
        pairs: Vec::new(),
    };
    let mut indices = BTreeMap::new();
    for path in paths {
        let mut model = Model {
            path: path.clone(),
            tables: 0,
            measures: 0,
            groups: BTreeMap::new(),
            excluded: Vec::new(),
            skips: Vec::new(),
            error: None,
        };
        match crate::model_input::load(cwd, Some(path), true, &mut ()) {
            Ok((_, loaded)) => {
                model.skips = loaded.skips.iter().map(skip_notice_out).collect();
                model.index(&loaded.value, &mut indices, &mut result.expressions);
            }
            Err(error) => model.error = Some(error.to_string()),
        }
        result.models.push(model);
    }
    for (left, first) in result.models.iter().enumerate() {
        if first.error.is_some() {
            continue;
        }
        for (right, second) in result.models.iter().enumerate().skip(left + 1) {
            if second.error.is_some() {
                continue;
            }
            let matched: Vec<_> = second
                .groups
                .keys()
                .filter(|key| first.groups.contains_key(*key))
                .copied()
                .collect();
            let union = first.groups.len() + second.groups.len() - matched.len();
            result.pairs.push(Pair {
                left,
                right,
                score: if union == 0 {
                    None
                } else {
                    Some(matched.len() as f64 / union as f64)
                },
                matched,
                union,
            });
        }
    }
    result
}

impl Model {
    fn index(
        &mut self,
        db: &TabularDatabase,
        indices: &mut BTreeMap<String, usize>,
        expressions: &mut Vec<String>,
    ) {
        self.tables = db.tables.len();
        for table in &db.tables {
            self.measures += table.measures.len();
            for measure in &table.measures {
                let name = ObjectId::Measure {
                    table: table.name.as_str().into(),
                    measure: measure.name.as_str().into(),
                }
                .to_string();
                let (key, tokens) = fingerprint(&measure.expression);
                if measure.incomplete_expression || tokens == 0 {
                    self.excluded.push(name);
                    continue;
                }
                let index = *indices.entry(key).or_insert_with(|| {
                    expressions.push(measure.expression.clone());
                    expressions.len() - 1
                });
                self.groups.entry(index).or_default().push(name);
            }
        }
        self.excluded.sort();
        for members in self.groups.values_mut() {
            members.sort();
        }
    }
}
