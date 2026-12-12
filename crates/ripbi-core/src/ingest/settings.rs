//! TOM settings shared by the text and catalog readers.
use crate::model::{PartitionMode, SecurityFilter};

impl PartitionMode {
    pub(super) fn from_metadata(value: &str) -> Self {
        match value {
            s if s.eq_ignore_ascii_case("import") => Self::Import,
            s if s.eq_ignore_ascii_case("directQuery") => Self::DirectQuery,
            s if s.eq_ignore_ascii_case("default") => Self::Default,
            s if s.eq_ignore_ascii_case("push") => Self::Push,
            s if s.eq_ignore_ascii_case("dual") => Self::Dual,
            s if s.eq_ignore_ascii_case("directLake") => Self::DirectLake,
            _ => Self::Other(value.to_owned()),
        }
    }
}

impl SecurityFilter {
    pub(super) fn from_metadata(value: &str) -> Self {
        match value {
            s if s.eq_ignore_ascii_case("oneDirection") => Self::Single,
            s if s.eq_ignore_ascii_case("bothDirections") => Self::Both,
            s if s.eq_ignore_ascii_case("none") => Self::None,
            _ => Self::Other(value.to_owned()),
        }
    }
}
