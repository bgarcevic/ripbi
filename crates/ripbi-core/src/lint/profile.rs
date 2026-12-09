use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

/// Cumulative selection of bundled rules. Individual policy overrides apply afterwards.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    /// The original three low-noise model and report checks.
    Minimal,
    /// Common correctness and maintainability checks.
    #[default]
    #[serde(alias = "default")]
    Essential,
    /// Every bundled rule, including formatting conventions and budgets.
    #[serde(alias = "strict")]
    Full,
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Minimal => "minimal",
            Self::Essential => "essential",
            Self::Full => "full",
        })
    }
}

impl FromStr for Profile {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "minimal" => Ok(Self::Minimal),
            "essential" | "default" => Ok(Self::Essential),
            "full" | "strict" => Ok(Self::Full),
            _ => Err(format!(
                "unknown profile '{value}' (choose minimal, essential or full)"
            )),
        }
    }
}
