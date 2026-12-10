//! Shared fixture mutations for the CLI and desktop acceptance tests.
use std::fs;
use std::path::Path;

pub const MODEL: &str = "Refresh.SemanticModel";
pub const REPORT: &str = "Operations.Report";

#[derive(Clone, Copy)]
pub enum Check {
    ModelKey,
    DefaultLabel,
    PageRefresh,
}

impl Check {
    /// Remove only this use from a private copy of the enabled project.
    pub fn disable(self, root: &Path) {
        let table = root.join(MODEL).join("definition/tables/Orders.tmdl");
        match self {
            Self::ModelKey | Self::DefaultLabel => {
                let flag = match self {
                    Self::ModelKey => "\t\tisKey",
                    _ => "\t\tisDefaultLabel",
                };
                let source = fs::read_to_string(&table).unwrap();
                let mut remaining = String::new();
                let mut removed = 0;
                for line in source.split_inclusive('\n') {
                    if line.trim_end_matches(['\r', '\n']) == flag {
                        removed += 1;
                    } else {
                        remaining.push_str(line);
                    }
                }
                assert_eq!(removed, 1, "expected one designation");
                fs::write(table, remaining).unwrap();
            }
            Self::PageRefresh => {
                let path = root.join(REPORT).join("definition/pages/P1/page.json");
                let mut page: serde_json::Value =
                    serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                assert!(
                    page["objects"]
                        .as_object_mut()
                        .unwrap()
                        .remove("pageRefresh")
                        .is_some()
                );
                fs::write(path, serde_json::to_vec_pretty(&page).unwrap()).unwrap();
            }
        }
    }
}

pub fn copy_tree(source: &Path, destination: &Path) {
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let to = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            fs::create_dir(&to).unwrap();
            copy_tree(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), to).unwrap();
        }
    }
}
