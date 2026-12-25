//! Golden migration for #20297: the block of boundary cases.
//!
//! `check` gained a paragraph that names the boundary cases of the changed
//! comparisons. Its rows are per fixture, so an old golden states nothing they
//! could be rebuilt from, and re-blessing about 140 goldens would eject queued
//! fixture PRs (#19492). [`readings`] adds the actual output without that one
//! paragraph; the rest must then match the golden. A golden that carries the
//! block pins it. Until a sweep re-blesses the others, they accept any rows
//! under the exact heading. Check equivalence only, on `human.txt` only.
//!
//! Sweep: re-bless the goldens that lack the block and delete this module.

const HEADING: &str = "\n\nBoundary cases to test, if no test has them yet:\n";

/// `actual`, and `actual` without its block where a golden may lack it.
pub(super) fn readings(surface: &str, expected: &str, actual: &str) -> Vec<String> {
    let mut readings = vec![actual.to_string()];
    if surface == "human.txt" && !expected.contains(HEADING) {
        readings.extend(without(actual));
    }
    readings
}

/// `None` when there is no block, an empty one, or two of them.
fn without(actual: &str) -> Option<String> {
    let (before, rest) = actual.split_once(HEADING)?;
    let rows_len = rest
        .split_inclusive('\n')
        .take_while(|line| line.starts_with("  ") && !line.trim().is_empty())
        .map(str::len)
        .sum::<usize>();
    let after = rest.get(rows_len..)?;
    if rows_len == 0 || after.contains(HEADING) {
        return None;
    }
    // The block is a paragraph: one blank line above it and one below, unless
    // it ends the output.
    Some(match after.strip_prefix('\n') {
        Some(after) => format!("{before}\n\n{after}"),
        None if after.is_empty() => format!("{before}\n"),
        None => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{readings, without};

    const BLOCK: &str =
        "Boundary cases to test, if no test has them yet:\n  a.rs:1 `a == b`\n  note\n";

    #[test]
    fn a_golden_written_before_the_block_matches_the_rest() {
        for (old, new) in [
            (
                "More: x\n\nNote: y\n",
                format!("More: x\n\n{BLOCK}\nNote: y\n"),
            ),
            ("More: x\n\n", format!("More: x\n\n{BLOCK}\n")),
            ("More: x\n", format!("More: x\n\n{BLOCK}")),
        ] {
            assert_eq!(without(&new).as_deref(), Some(old));
            assert!(
                readings("human.txt", old, &new)
                    .iter()
                    .any(|text| text == old)
            );
            assert_eq!(readings("human-full.txt", old, &new), [new.clone()]);
            assert_eq!(readings("check.json", old, &new), [new]);
        }
    }

    #[test]
    fn a_pinned_an_empty_or_a_second_block_is_drift() {
        let new = format!("More: x\n\n{BLOCK}\nNote: y\n");
        let other = new.replace("a == b", "a == c");
        assert_eq!(readings("human.txt", &new, &other), [other.clone()]);
        assert_eq!(
            without(&format!("More: x\n\n{BLOCK}\n{BLOCK}\nNote\n")),
            None
        );
        let (heading, _) = BLOCK.split_once('\n').unwrap_or_default();
        assert_eq!(without(&format!("More: x\n\n{heading}\n\nNote\n")), None);
        assert_eq!(without("More: x\n\nNote: y\n"), None);
    }
}
