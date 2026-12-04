//! Source-owned TOM properties used by the best practice catalogs.
use super::TabularDatabase;
use crate::identity::fold_name;
use serde_json::Value;
use std::path::PathBuf;

/// A TOM object together with its original source and authored lint metadata.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BpaObject {
    /// TOM object kind, for example Table or Measure.
    pub kind: String,
    /// Parent within this kind's namespace.
    pub parent: Option<String>,
    /// Original object name.
    pub name: String,
    /// Scalar TOM properties. An explicit null represents an unreadable value.
    pub properties: Value,
    /// Rules suppressed at this exact object.
    pub ignores: Vec<String>,
    /// File containing this object.
    pub path: PathBuf,
    /// One-based TMDL declaration line.
    pub line: Option<usize>,
    /// JSON pointer for TMSL input.
    pub pointer: Option<String>,
}

impl BpaObject {
    /// Text property, when readable.
    pub fn text(&self, key: &str) -> Option<&str> {
        self.properties.get(key)?.as_str()
    }
    /// Boolean property, when readable.
    pub fn boolean(&self, key: &str) -> Option<bool> {
        self.properties.get(key)?.as_bool()
    }
    /// Integer property, when readable.
    pub fn integer(&self, key: &str) -> Option<i64> {
        self.properties.get(key)?.as_i64()
    }
    /// Authored annotation value.
    pub fn annotation(&self, key: &str) -> Option<&str> {
        self.properties.get("annotations")?.get(key)?.as_str()
    }
}

impl TabularDatabase {
    /// Metadata for a TOM object, compared case-insensitively.
    pub fn bpa_object(&self, kind: &str, parent: Option<&str>, name: &str) -> Option<&BpaObject> {
        self.bpa_objects.get(&(
            fold_name(kind),
            fold_name(parent.unwrap_or_default()),
            fold_name(name),
        ))
    }
    /// IDs suppressed on this object, independent of model-level annotations.
    pub fn bpa_ignores(&self, kind: &str, parent: Option<&str>, name: &str) -> &[String] {
        self.bpa_object(kind, parent, name)
            .map_or(&[], |o| o.ignores.as_slice())
    }
    pub(crate) fn insert_bpa_object(&mut self, obj: BpaObject) {
        self.bpa_objects.insert(
            (
                fold_name(&obj.kind),
                fold_name(obj.parent.as_deref().unwrap_or_default()),
                fold_name(&obj.name),
            ),
            obj,
        );
    }
}
