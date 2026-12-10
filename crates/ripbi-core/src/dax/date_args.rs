//! Enum arguments in DAX date functions, indexed from zero.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DateFunction {
    DateAdd,
    DateDiff,
    DatesInPeriod,
    ParallelPeriod,
}

impl DateFunction {
    pub(super) fn named(name: &str) -> Option<Self> {
        [
            ("DATEADD", Self::DateAdd),
            ("DATEDIFF", Self::DateDiff),
            ("DATESINPERIOD", Self::DatesInPeriod),
            ("PARALLELPERIOD", Self::ParallelPeriod),
        ]
        .into_iter()
        .find(|(n, _)| name.eq_ignore_ascii_case(n))
        .map(|(_, f)| f)
    }

    pub(super) fn interval_position(self) -> usize {
        match self {
            Self::DatesInPeriod => 3,
            _ => 2,
        }
    }

    pub(super) fn is_enum_literal(self, position: usize, word: &str) -> bool {
        let values: &[&str] = if position == self.interval_position() {
            match self {
                Self::DateDiff => &[
                    "SECOND", "MINUTE", "HOUR", "DAY", "WEEK", "MONTH", "QUARTER", "YEAR",
                ],
                Self::ParallelPeriod => &["WEEK", "MONTH", "QUARTER", "YEAR"],
                Self::DateAdd | Self::DatesInPeriod => &["DAY", "WEEK", "MONTH", "QUARTER", "YEAR"],
            }
        } else {
            match (self, position) {
                (Self::DateAdd, 3) => &["EXTENDING", "PRECISE", "ENDALIGNED"],
                (Self::DateAdd, 4) => &["BLANKS", "ANCHORED"],
                (Self::DatesInPeriod, 4) => &["PRECISE", "ENDALIGNED"],
                _ => return false,
            }
        };
        values.iter().any(|value| word.eq_ignore_ascii_case(value))
    }
}
