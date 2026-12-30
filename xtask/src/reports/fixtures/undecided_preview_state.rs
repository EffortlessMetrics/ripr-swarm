//! Golden migration for the `State:` line of an undecided preview finding
//! (#21212).
//!
//! `Start here` says that ripr cannot tell whether tests would notice the
//! change when the leading Python, TypeScript or JavaScript finding has an
//! unknown class. About 140 goldens, and more in queued pull requests, hold the
//! older short line. A plain entry of `wording_migrations` cannot carry this:
//! goldens of decided findings hold the same old line and keep it. This rule
//! reads the class that the golden itself prints under `Static exposure:`.
//!
//! Draining: as in `wording_migrations`, a later sweep blesses the goldens that
//! still carry the old line and deletes this file.

const OLD_STATE: &str = "  State: preview language, advisory only";
const NEW_STATE: &str = "  State: ripr cannot tell from reading the code whether tests would notice this (preview language, advisory only)";
const UNKNOWN_CLASS: &str = "  Static exposure: unknown (";

/// Whether `expected` matches `actual` only through this rule, the tables of
/// `wording_migrations`, or both.
pub(super) fn matches_after_migration(surface: &str, expected: &str, actual: &str) -> bool {
    let migrated = migrate(surface, expected);
    migrated.as_deref() == Some(actual)
        || super::wording_migrations::matches_after_migration(
            surface,
            migrated.as_deref().unwrap_or(expected),
            actual,
        )
}

/// `expected` with the new `State:` line, for a `human.txt` golden whose one
/// old line stands above an unknown class. `None` leaves the golden as it is.
fn migrate(surface: &str, expected: &str) -> Option<String> {
    if surface != "human.txt" || expected.lines().filter(|line| *line == OLD_STATE).count() != 1 {
        return None;
    }
    let class = expected
        .lines()
        .skip_while(|line| *line != OLD_STATE)
        .find(|line| line.starts_with("  Static exposure: "))?;
    class
        .starts_with(UNKNOWN_CLASS)
        .then(|| expected.replacen(OLD_STATE, NEW_STATE, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golden(state: &str, class: &str) -> String {
        format!(
            "Start here:\n{state}\n  File: a.py:1\n  Static exposure: {class} (severity: note)\n"
        )
    }

    #[test]
    fn only_an_unknown_class_takes_the_new_state_line() {
        assert_eq!(
            migrate("human.txt", &golden(OLD_STATE, "unknown")),
            Some(golden(NEW_STATE, "unknown"))
        );
        for class in ["weak", "exposed", "no path", "unrevealed"] {
            assert_eq!(migrate("human.txt", &golden(OLD_STATE, class)), None);
        }
        assert_eq!(migrate("human.txt", &golden(NEW_STATE, "unknown")), None);
        assert_eq!(migrate("check.json", &golden(OLD_STATE, "unknown")), None);
        assert!(matches_after_migration(
            "human.txt",
            &golden(OLD_STATE, "unknown"),
            &golden(NEW_STATE, "unknown")
        ));
        assert!(!matches_after_migration(
            "human.txt",
            &golden(OLD_STATE, "weak"),
            &golden(NEW_STATE, "weak")
        ));
        let twice = golden(OLD_STATE, "unknown").repeat(2);
        assert_eq!(migrate("human.txt", &twice), None);
    }
}
