//! Calendar column assignments and the individual periods they identify.

/// A named TOM calendar attached to a model table.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Calendar {
    /// Calendar name as authored.
    pub name: String,
    /// All bound columns, including associated and time-related columns, for reachability.
    pub columns: Vec<String>,
    /// TOM time units with a primary column, independent of display names.
    pub primary_time_units: Vec<String>,
}

/// TOM TimeUnit enumeration, in its metadata.sqlitedb numeric order.
const TIME_UNITS: [&str; 22] = [
    "unknown",
    "year",
    "semester",
    "semesterOfYear",
    "quarter",
    "quarterOfYear",
    "quarterOfSemester",
    "month",
    "monthOfYear",
    "monthOfSemester",
    "monthOfQuarter",
    "week",
    "weekOfYear",
    "weekOfSemester",
    "weekOfQuarter",
    "weekOfMonth",
    "date",
    "dayOfYear",
    "dayOfSemester",
    "dayOfQuarter",
    "dayOfMonth",
    "dayOfWeek",
];

/// Finest usable category for a weekly operation. An unreadable assignment
/// leaves the verdict to the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WeeklyGrain {
    Unknown,
    NoWeek,
    Week,
    UniqueDay,
    PrimaryDate,
}

impl Calendar {
    pub(crate) fn time_unit_name(code: i64) -> &'static str {
        usize::try_from(code)
            .ok()
            .and_then(|i| TIME_UNITS.get(i))
            .copied()
            .unwrap_or("unknown")
    }

    pub(crate) fn weekly_grain(&self) -> WeeklyGrain {
        if self
            .primary_time_units
            .iter()
            .any(|u| !TIME_UNITS[1..].iter().any(|v| u.eq_ignore_ascii_case(v)))
        {
            return WeeklyGrain::Unknown;
        }
        let has = |unit: &str| {
            self.primary_time_units
                .iter()
                .any(|u| u.eq_ignore_ascii_case(unit))
        };
        // A complete, finer parent also disambiguates a partial category.
        // For example, a complete Month anchors Week of Quarter or Week of Year.
        // Date sits below Week and cannot supply its missing parent.
        let year = has("year");
        let semester = has("semester") || (has("semesterOfYear") && year);
        let quarter = has("quarter")
            || (has("quarterOfYear") && (year || semester))
            || (has("quarterOfSemester") && semester);
        let month = has("month")
            || (has("monthOfYear") && (year || semester || quarter))
            || (has("monthOfSemester") && (semester || quarter))
            || (has("monthOfQuarter") && quarter);
        let week = has("week")
            || (has("weekOfYear") && (year || semester || quarter || month))
            || (has("weekOfSemester") && (semester || quarter || month))
            || (has("weekOfQuarter") && (quarter || month))
            || (has("weekOfMonth") && month);
        if !week {
            WeeklyGrain::NoWeek
        } else if has("date") {
            WeeklyGrain::PrimaryDate
        } else if [
            "dayOfWeek",
            "dayOfMonth",
            "dayOfQuarter",
            "dayOfSemester",
            "dayOfYear",
        ]
        .iter()
        .any(|unit| has(unit))
        {
            WeeklyGrain::UniqueDay
        } else {
            WeeklyGrain::Week
        }
    }
}
