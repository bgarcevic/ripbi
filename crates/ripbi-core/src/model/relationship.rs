//! Cardinality and cross-filter settings shared by relationship ingestion and analysis.

/// Number of matching rows allowed at one end of a relationship.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cardinality {
    /// Each key occurs at most once.
    One,
    /// Keys may occur more than once.
    Many,
    /// Unrecognized source value.
    Unknown,
}

impl Cardinality {
    fn parse(value: Option<&str>, default: Self) -> Self {
        match value {
            None => default,
            Some(s) if s.eq_ignore_ascii_case("one") => Self::One,
            Some(s) if s.eq_ignore_ascii_case("many") => Self::Many,
            Some(_) => Self::Unknown,
        }
    }

    /// Compact notation for display beside a relationship endpoint.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::One => "1",
            Self::Many => "*",
            Self::Unknown => "?",
        }
    }
}

/// How a relationship propagates ordinary query filters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrossFilter {
    /// TOM's to table filters its from table.
    Single,
    /// Filters flow in either direction.
    Both,
    /// The engine chooses single or both.
    Automatic,
    /// Unrecognized source value.
    Unknown,
}

impl CrossFilter {
    /// Direction label for front ends.
    pub fn label(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Both => "both",
            Self::Automatic => "automatic",
            Self::Unknown => "unknown",
        }
    }
}

/// Relationship settings, oriented as declared in the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelationshipFiltering {
    /// Cardinality at the TOM from column.
    pub from: Cardinality,
    /// Cardinality at the TOM to column.
    pub to: Cardinality,
    /// Declared cross-filter behavior.
    pub cross_filter: CrossFilter,
}

impl Default for RelationshipFiltering {
    fn default() -> Self {
        Self {
            from: Cardinality::Many,
            to: Cardinality::One,
            cross_filter: CrossFilter::Single,
        }
    }
}

impl RelationshipFiltering {
    pub(crate) fn from_metadata(
        direction: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Self {
        Self {
            from: Cardinality::parse(from, Cardinality::Many),
            to: Cardinality::parse(to, Cardinality::One),
            cross_filter: match direction {
                None => CrossFilter::Single,
                Some(s) if s.eq_ignore_ascii_case("oneDirection") => CrossFilter::Single,
                Some(s) if s.eq_ignore_ascii_case("bothDirections") => CrossFilter::Both,
                Some(s) if s.eq_ignore_ascii_case("automatic") => CrossFilter::Automatic,
                Some(_) => CrossFilter::Unknown,
            },
        }
    }

    /// One-to-one relationships always propagate filters both ways.
    pub fn direction(self) -> CrossFilter {
        if self.from == Cardinality::One && self.to == Cardinality::One {
            CrossFilter::Both
        } else {
            self.cross_filter
        }
    }
}
