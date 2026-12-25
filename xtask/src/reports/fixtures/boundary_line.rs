//! Golden migration for #20297: the line that names the boundary case.
//!
//! The `check` digest gained one line that names the boundary case of the
//! selected finding. Its text is per fixture, so an old golden states nothing
//! it could be rebuilt from, and re-blessing every such golden at once would
//! eject queued fixture PRs (#19492). [`readings`] adds the actual output
//! without that one line; the rest must then match the golden. A golden that
//! carries the line pins it. Check equivalence only, on `human.txt` only.
//!
//! Sweep: re-bless the goldens that lack the line and delete this module.

const LABELS: [&str; 2] = ["\n  Case to check: `", "\n  Cases to check: `"];

fn carries_line(text: &str) -> bool {
    LABELS.iter().any(|label| text.contains(label))
}

/// `actual`, and `actual` without its line where a golden may lack it.
pub(super) fn readings(surface: &str, expected: &str, actual: &str) -> Vec<String> {
    let mut readings = vec![actual.to_string()];
    if surface == "human.txt" && !carries_line(expected) {
        readings.extend(without(actual));
    }
    readings
}

/// `None` when there is no line, or more than one.
fn without(actual: &str) -> Option<String> {
    let (before, rest) = LABELS.iter().find_map(|label| actual.split_once(label))?;
    let (_, mut after) = rest.split_once('\n')?;
    // A wrapped line continues with four spaces.
    while after.starts_with("    ") {
        (_, after) = after.split_once('\n')?;
    }
    let old = format!("{before}\n{after}");
    (!carries_line(&old)).then_some(old)
}

#[cfg(test)]
mod tests {
    use super::{readings, without};

    const OLD: &str = "  Next step: x\n    y\n  Evidence: z\n    - detail\n";

    fn with(line: &str) -> String {
        OLD.replace("  Evidence", &format!("{line}\n  Evidence"))
    }

    #[test]
    fn a_golden_written_before_the_line_matches_the_rest() {
        for new in [
            with("  Case to check: `a == b`; note"),
            with("  Cases to check: `a == b` and `a == c`; note\n    wrapped"),
        ] {
            assert_eq!(without(&new).as_deref(), Some(OLD));
            assert!(
                readings("human.txt", OLD, &new)
                    .iter()
                    .any(|text| text == OLD)
            );
            assert_eq!(readings("human-full.txt", OLD, &new), [new.clone()]);
            assert_eq!(readings("check.json", OLD, &new), [new]);
        }
    }

    #[test]
    fn a_pinned_or_a_second_line_is_drift() {
        let new = with("  Case to check: `a == b`; note");
        let other = new.replace("a == b", "a == c");
        assert_eq!(readings("human.txt", &new, &other), [other.clone()]);
        assert_eq!(
            without(&with(
                "  Case to check: `a == b`; note\n  Case to check: `a == c`; note"
            )),
            None
        );
        assert_eq!(without(OLD), None);
    }
}
