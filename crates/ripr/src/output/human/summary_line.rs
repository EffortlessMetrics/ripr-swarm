//! The wording of the plain `Summary:` and `Counts:` lines (#20589).
//!
//! Both lines used to print every number on every run: four class buckets
//! whatever their value, then a `found` count equal to the behavior count and
//! a `0 suppressed by your settings`, then the same behavior and finding
//! counts again two lines lower. A number is printed here only when it says
//! something the rest of the header does not. The numbers themselves are the
//! caller's; nothing is counted or classified in this module.

/// The non-zero class buckets, in the caller's order, as `: a, b`; empty when
/// every bucket is zero. The bucket counts sum to the behaviors that are
/// neither suppressed nor withheld, so a bucket that is not named is zero.
pub(super) fn class_buckets(buckets: &[(usize, &str, String)]) -> String {
    let named: Vec<String> = buckets
        .iter()
        .filter(|(count, _, _)| *count > 0)
        .map(|(count, words, qualifier)| format!("{count} {words}{qualifier}"))
        .collect();
    if named.is_empty() {
        String::new()
    } else {
        format!(": {}", named.join(", "))
    }
}

/// The closing clause of the Summary. `N found, M suppressed by your
/// settings` prints only when it adds a number: something was suppressed, or
/// the listed findings are not one per checked behavior. On an all-clear run
/// the words `No test gap` always print.
pub(super) fn listed_clause(
    behaviors: usize,
    listed: usize,
    suppressed: usize,
    all_clear: bool,
) -> String {
    let adds_a_number = suppressed > 0 || listed != behaviors;
    match (all_clear, adds_a_number) {
        (true, true) => {
            format!(". No test gap: {listed} listed, {suppressed} suppressed by your settings")
        }
        (true, false) => ". No test gap".to_string(),
        (false, true) => format!(". {listed} found, {suppressed} suppressed by your settings"),
        (false, false) => String::new(),
    }
}

/// The plain `Counts:` line: the size of the diff ripr read. The candidate
/// line count is added when no behavior was checked, or when there are more
/// candidate lines than behaviors; otherwise the Summary above already
/// carries it (`on N candidate lines`, or one behavior per line).
pub(super) fn counts_line(
    changed_files: u64,
    changed_lines: u64,
    candidate_lines: u64,
    behaviors: u64,
) -> String {
    let mut line = format!(
        "  Counts: {}, {}",
        counted(changed_files, "changed file"),
        counted(changed_lines, "changed line")
    );
    if behaviors == 0 || candidate_lines > behaviors {
        line.push_str(&format!(", {}", counted(candidate_lines, "candidate line")));
    }
    line.push('\n');
    line
}

fn counted(count: u64, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests;
