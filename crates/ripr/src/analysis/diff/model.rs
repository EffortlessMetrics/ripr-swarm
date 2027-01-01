use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

// Counts producer visits and indexed lookup calls for the focused work tests.
// Comparisons inside the standard library's ordered collections are excluded.
#[cfg(test)]
thread_local! {
    static RUN_WORK: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}
macro_rules! run_work {
    () => {
        #[cfg(test)]
        RUN_WORK.with(|counter| counter.update(|count| count.map(|n| n + 1)));
    };
}

#[derive(Clone, Debug, Default)]
pub struct ChangedFile {
    pub path: PathBuf,
    pub added_lines: Vec<ChangedLine>,
    pub removed_lines: Vec<ChangedLine>,
}

/// A line that was added or removed in a diff hunk.
///
/// For **added** lines, `line` is the new-file line number and `new_side_line`
/// is always equal to `line`.
///
/// For **removed** lines, `line` is the OLD-file line number (the coordinate
/// recorded by the parser's old-side counter). `new_side_line` is the
/// corresponding position in the NEW file — i.e. the parser's `new_line`
/// counter at the moment the removed line was encountered. When `line ==
/// new_side_line` the two coordinate systems agree (no accumulated net delta
/// above this hunk). When they diverge, using `line` to index into the new
/// file would point at the wrong location.
///
/// Always use `new_side_line` to form a `SourceLocation` that targets the
/// new file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedLine {
    /// Old-side line number for removed lines; new-side line number for added
    /// lines. Use `new_side_line` for any location that must point into the
    /// new (on-disk) file.
    pub line: usize,
    pub text: String,
    /// New-file line number. For added lines this equals `line`. For removed
    /// lines this is the new-side position at the moment the parser saw the
    /// `-` prefix — it may differ from `line` when an earlier hunk shifted the
    /// coordinate systems.
    pub new_side_line: usize,
}

#[cfg(test)]
thread_local! {
    static REPLACEMENT_RUN_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl ChangedFile {
    /// Times this thread has built a file's replacement runs, the pass under
    /// every positional pairing map.
    #[cfg(test)]
    pub(crate) fn replacement_run_builds() -> usize {
        REPLACEMENT_RUN_BUILDS.with(std::cell::Cell::get)
    }

    /// The removed line this added line replaced, paired by position inside
    /// one replacement block. See [`Self::replacement_counterparts`]; a
    /// caller visiting every added line of a file should build that map once
    /// instead.
    pub(crate) fn replaced_line_counterpart(
        &self,
        added_new_side_line: usize,
    ) -> Option<&ChangedLine> {
        if self.removed_lines.is_empty() {
            return None;
        }
        self.replacement_counterparts()
            .get(&added_new_side_line)
            .copied()
    }

    /// Every added line's positional counterpart, keyed by the added line's
    /// new-side line. The diff parser gives every removed line of a block the
    /// new-side coordinate where the block's added run starts, so the k-th
    /// added line pairs with the k-th removed line when both runs have the
    /// same length. Unequal runs pair nothing, and neither does a run that a
    /// removed line interrupts (`-a -b +x -c +y`): a guessed pairing could
    /// compare an added line against the wrong old line.
    ///
    /// Built in one pass over the file's lines, so a large added block costs
    /// O(n log n), not a scan per line.
    pub(crate) fn replacement_counterparts(&self) -> BTreeMap<usize, &ChangedLine> {
        let mut pairs = BTreeMap::new();
        for run in self.replacement_runs() {
            if run.interrupted || run.removed.len() != run.len() {
                continue;
            }
            for (offset, line) in run.removed.iter().enumerate() {
                pairs.insert(run.start + offset, *line);
            }
        }
        pairs
    }

    /// Replacement blocks whose removed and added runs differ in length and
    /// that no removed line interrupts, as the added run's new-side lines and
    /// its removed lines. [`Self::replacement_counterparts`] pairs nothing in
    /// such a block; a caller that judges the block as a whole (a rewrap of
    /// one statement) reads it here.
    pub(crate) fn uneven_replacement_blocks(&self) -> Vec<(Vec<usize>, Vec<&ChangedLine>)> {
        self.replacement_runs()
            .into_iter()
            .filter(|run| !run.interrupted && run.removed.len() != run.len())
            .map(|run| ((run.start..=run.end).collect(), run.removed))
            .collect()
    }

    /// Every added line's counterpart for a caller that compares an added
    /// line with the old line it replaced, keyed by the added line's
    /// new-side line. An even block pairs by position, as
    /// [`Self::replacement_counterparts`] does. An uneven block pairs by
    /// content (see [`align_by_content`]), so an inserted or deleted line
    /// beside an edit cannot shift the pairing. When content pairs the
    /// run's first added line with nothing, it keeps the same-coordinate
    /// match with the block's first removed line unless another removed
    /// line matches it better: that is the line the coordinate match always
    /// gave it, so a tie never loses a guard that fired before. A run that a
    /// removed line interrupts (`-a -b +x -c +y`) keeps the same-coordinate
    /// match, the first removed line recorded at each added line's own
    /// coordinate.
    /// How many added and removed diff lines touch `start..=end` by new-side
    /// line number.
    pub(crate) fn diff_touch_counts_in_new_side_range(
        &self,
        start: usize,
        end: usize,
    ) -> (usize, usize) {
        let in_range =
            |line: &ChangedLine| line.new_side_line >= start && line.new_side_line <= end;
        let added = self
            .added_lines
            .iter()
            .filter(|line| in_range(line))
            .count();
        let removed = self
            .removed_lines
            .iter()
            .filter(|line| in_range(line))
            .count();
        (added, removed)
    }

    /// Exactly one added and one removed line inside the range — a
    /// single-line replacement within it (#22314).
    pub(crate) fn sole_line_replacement_in_new_side_range(&self, start: usize, end: usize) -> bool {
        let (added, removed) = self.diff_touch_counts_in_new_side_range(start, end);
        added == 1 && removed == 1
    }

    pub(crate) fn aligned_counterparts(&self) -> BTreeMap<usize, &ChangedLine> {
        let mut pairs = BTreeMap::new();
        let added_at: BTreeMap<usize, &ChangedLine> = self
            .added_lines
            .iter()
            .map(|line| (line.new_side_line, line))
            .collect();
        for run in self.replacement_runs() {
            if run.interrupted {
                for (new_side_line, removed) in run.removed_by_coordinate {
                    if let Some(first) = removed.first() {
                        pairs.insert(new_side_line, *first);
                    }
                }
            } else if run.removed.len() == run.len() {
                for (offset, line) in run.removed.iter().enumerate() {
                    pairs.insert(run.start + offset, *line);
                }
            } else {
                let added: Vec<&ChangedLine> = (run.start..=run.end)
                    .filter_map(|new_side_line| added_at.get(&new_side_line).copied())
                    .collect();
                for (removed_index, added_index) in align_by_content(&run.removed, &added) {
                    pairs.insert(added[added_index].new_side_line, run.removed[removed_index]);
                }
                if let (Some(first_added), Some(first_removed)) =
                    (added.first(), run.removed.first())
                    && !pairs.contains_key(&first_added.new_side_line)
                    && !pairs
                        .values()
                        .any(|paired| std::ptr::eq(*paired, *first_removed))
                {
                    // Each line is tokenized once here, so a very long added
                    // line beside many removed lines costs one scan of each.
                    let first_key = line_key(first_added);
                    let coordinate_score = key_similarity(&line_key(first_removed), &first_key);
                    let better_elsewhere = run.removed.iter().skip(1).any(|other| {
                        key_similarity(&line_key(other), &first_key) > coordinate_score
                    });
                    if !better_elsewhere {
                        pairs.insert(first_added.new_side_line, *first_removed);
                    }
                }
            }
        }
        pairs
    }

    /// New-side lines of every contiguous added run in which each line is
    /// `quiet`. Such a run carries no behavior, so a removed line recorded
    /// against it was deleted rather than replaced: the adapters drop these
    /// lines from [`Self::aligned_counterparts`] so the removed line keeps
    /// its own base-side record.
    #[cfg(any(test, feature = "lang-python", feature = "lang-typescript"))]
    pub(crate) fn added_lines_in_quiet_runs(
        &self,
        quiet: impl Fn(&ChangedLine) -> bool,
    ) -> BTreeSet<usize> {
        let mut added: Vec<&ChangedLine> = self.added_lines.iter().collect();
        added.sort_by_key(|line| line.line);
        let mut lines = BTreeSet::new();
        let mut start = 0;
        while start < added.len() {
            let mut end = start + 1;
            while end < added.len() && added[end - 1].line.checked_add(1) == Some(added[end].line) {
                end += 1;
            }
            let run = &added[start..end];
            if run.iter().all(|line| quiet(line)) {
                lines.extend(run.iter().map(|line| line.line));
            }
            start = end;
        }
        lines
    }

    /// Added lines whose trimmed text is byte-identical to one removed line of
    /// the same replacement run, as `(added new-side line, removed old-side
    /// line)`. Git reports an unchanged or moved line inside a rewritten block
    /// as both removed and added; it is not an edit. Fail-closed: the text must
    /// occur exactly once among the run's added lines and exactly once among
    /// the removed lines recorded in it, so a repeated line never pairs by
    /// guess, and a blank line never pairs.
    pub(crate) fn identical_replacement_lines(&self) -> Vec<(usize, usize)> {
        let added_at: BTreeMap<usize, &ChangedLine> = self
            .added_lines
            .iter()
            .map(|line| (line.new_side_line, line))
            .collect();
        let mut pairs = Vec::new();
        for run in self.replacement_runs() {
            let removed: Vec<&ChangedLine> = run
                .removed_by_coordinate
                .iter()
                .flat_map(|(_, lines)| lines.iter().copied())
                .collect();
            let added: Vec<&ChangedLine> = (run.start..=run.end)
                .filter_map(|line| added_at.get(&line).copied())
                .collect();
            // (added position, removed position, new-side line, old line)
            let mut candidates: Vec<(usize, usize, usize, usize)> = Vec::new();
            for (added_position, line) in added.iter().enumerate() {
                let text = line.text.trim();
                // Punctuation-only lines (`}`, `);`) carry no identity.
                if !text.chars().any(char::is_alphanumeric) {
                    continue;
                }
                // Continuation lines (`.unwrap_or_default();`, `&& ok`, `?`)
                // take their meaning from the previous statement, so a move
                // between statements changes behavior without changing text.
                if text.starts_with(['.', '?', '&', '|', '+', '-', '*', '/', '=', '<', '>']) {
                    continue;
                }
                // Leading whitespace is kept: inside a multiline string it is
                // content, so a re-indented string line is an edit.
                let exact = line.text.trim_end_matches('\r');
                let added_count = added
                    .iter()
                    .filter(|l| l.text.trim_end_matches('\r') == exact)
                    .count();
                let mut matches = removed
                    .iter()
                    .enumerate()
                    .filter(|(_, l)| l.text.trim_end_matches('\r') == exact);
                let (1, Some((removed_position, old)), None) =
                    (added_count, matches.next(), matches.next())
                else {
                    continue;
                };
                // The same text under a different opener is a different
                // construct (`Packet {` field vs `where` bound).
                if enclosing_opener(&added, added_position)
                    == enclosing_opener(&removed, removed_position)
                {
                    candidates.push((
                        added_position,
                        removed_position,
                        line.new_side_line,
                        old.line,
                    ));
                }
            }
            // A comment or string boundary in the run can turn a live line
            // into prose (or back) without changing its text, and the text
            // alone cannot say which side of the boundary it sits on.
            let crosses_prose = |text: &str| {
                text.contains("/*")
                    || text.contains("*/")
                    || text.chars().filter(|&c| c == '"').count() % 2 == 1
            };
            if added.iter().any(|l| crosses_prose(&l.text))
                || removed.iter().any(|l| crosses_prose(&l.text))
            {
                continue;
            }
            // Fail-closed: a reorder (`validate; commit` -> `commit; validate`,
            // swapped arguments) is an edit, so every pair must keep its order.
            if candidates.windows(2).any(|w| w[0].1 >= w[1].1) {
                continue;
            }
            // A line that opens or closes a block and has no counterpart moves
            // a boundary, so an identical neighbour may now sit in another block.
            let paired_added: BTreeSet<usize> = candidates.iter().map(|c| c.0).collect();
            let paired_removed: BTreeSet<usize> = candidates.iter().map(|c| c.1).collect();
            let unbalanced = |text: &str| {
                text.chars().fold(0i32, |net, c| match c {
                    '{' | '(' | '[' => net + 1,
                    '}' | ')' | ']' => net - 1,
                    _ => net,
                }) != 0
            };
            if added
                .iter()
                .enumerate()
                .any(|(i, l)| !paired_added.contains(&i) && unbalanced(&l.text))
                || removed
                    .iter()
                    .enumerate()
                    .any(|(i, l)| !paired_removed.contains(&i) && unbalanced(&l.text))
            {
                continue;
            }
            // An identical call that crosses an edited statement changed its
            // order relative to that statement (`update(1); report();` ->
            // `report(); update(2);`), so unpaired removed lines before a pair
            // with unpaired added lines after it (or the reverse) is an edit.
            let unpaired = |paired: &BTreeSet<usize>, range: std::ops::Range<usize>| {
                range.filter(|i| !paired.contains(i)).count()
            };
            // Statements, call arguments and match arms are order-sensitive;
            // only a `field: value,` line may move within its literal.
            if candidates.iter().any(|c| {
                if is_field_line(added[c.0].text.trim()) {
                    return false;
                }
                let removed_before = unpaired(&paired_removed, 0..c.1);
                let removed_after = unpaired(&paired_removed, c.1 + 1..removed.len());
                let added_before = unpaired(&paired_added, 0..c.0);
                let added_after = unpaired(&paired_added, c.0 + 1..added.len());
                (removed_before > 0 && added_after > 0) || (removed_after > 0 && added_before > 0)
            }) {
                continue;
            }
            pairs.extend(candidates.iter().map(|c| (c.2, c.3)));
        }
        pairs
    }

    /// Added `return R;` statements that replace a removed `None => return R,`
    /// arm of a `match` rewritten as `let ... else` (clippy
    /// `manual_let_else`), as `(added new-side line, removed old-side line)`.
    ///
    /// `let x = match e { Some(x) => x, None => return R, }` and
    /// `let Some(x) = e else { return R; }` run the same diverging statement:
    /// the text differs only by the `None =>` arm head and the trailing
    /// `,`/`;`. The pairing holds only when the scrutinee is the same on both
    /// sides, so a changed scrutinee keeps both probes. Fail-closed: the
    /// added pattern must be the `Some(...)` success pattern (a `let None =
    /// ... else` rewrite diverges on the opposite variant, so it never
    /// pairs), the removed arm must be a single-line `None => return ...`
    /// arm, the added line a bare `return ...;` statement, the added
    /// statement must be the first added line after its `let ... else`
    /// opener, the removed `match` opener must sit on the same replaced line
    /// as the added opener (so a neighbouring function's arm never pairs),
    /// and each text must occur exactly once in the window, so a repeated or
    /// edited statement never pairs by guess.
    pub(crate) fn let_else_diverging_pairs(&self) -> Vec<(usize, usize)> {
        /// How far above an added `return` its `let ... else` opener and the
        /// removed `match` opener may sit. A `manual_let_else` rewrite keeps
        /// the opener and the diverging statement within a few lines; a
        /// longer gap is not the same rewrite.
        const WINDOW: usize = 8;
        let mut pairs = Vec::new();
        for added in &self.added_lines {
            let Some(added_expr) = bare_return_statement(&added.text) else {
                continue;
            };
            // The added statement must be the first added line after its
            // opener: a second statement in the `else` block is not the
            // one-statement rewrite this pairing describes.
            let Some(opener) = self
                .added_lines
                .iter()
                .filter(|line| line.new_side_line < added.new_side_line)
                .max_by_key(|line| line.new_side_line)
            else {
                continue;
            };
            if added.new_side_line - opener.new_side_line > WINDOW {
                continue;
            }
            let Some(scrutinee) = let_else_scrutinee(&opener.text) else {
                continue;
            };
            // The refutable pattern must be the `Some(...)` success pattern:
            // `let None = e else` diverges on `Some`, the opposite variant
            // from the removed `None => return` arm, so pairing it would
            // silence a real behaviour change.
            let Some(pattern) = let_else_pattern(&opener.text) else {
                continue;
            };
            if !(pattern.starts_with("Some(") && pattern.ends_with(')')) {
                continue;
            }
            let Some(match_opener) = self
                .removed_lines
                .iter()
                .filter(|line| {
                    line.new_side_line == opener.new_side_line
                        && added.new_side_line - line.new_side_line <= WINDOW
                })
                .filter(|line| match_scrutinee(&line.text).is_some_and(|s| s == scrutinee))
                .max_by_key(|line| line.new_side_line)
            else {
                continue;
            };
            let mut matched = None;
            let mut arm_count = 0;
            for arm in self.removed_lines.iter().filter(|line| {
                line.line > match_opener.line
                    && line.new_side_line <= added.new_side_line
                    && added.new_side_line - line.new_side_line <= WINDOW
            }) {
                if none_arm_return(&arm.text).is_some_and(|expr| expr == added_expr) {
                    arm_count += 1;
                    matched = Some(arm);
                }
            }
            if arm_count != 1 {
                continue;
            }
            let Some(arm) = matched else {
                continue;
            };
            let added_count = self
                .added_lines
                .iter()
                .filter(|line| {
                    line.new_side_line <= added.new_side_line
                        && added.new_side_line - line.new_side_line <= WINDOW
                        && bare_return_statement(&line.text).is_some_and(|expr| expr == added_expr)
                })
                .count();
            if added_count != 1 {
                continue;
            }
            pairs.push((added.new_side_line, arm.line));
        }
        pairs
    }

    /// The file's contiguous added runs that have removed lines recorded at
    /// their start. The diff parser gives every removed line of a block the
    /// new-side coordinate where the block's added run starts.
    fn replacement_runs(&self) -> Vec<ReplacementRun<'_>> {
        let mut runs = Vec::new();
        #[cfg(test)]
        REPLACEMENT_RUN_BUILDS.with(|count| count.set(count.get() + 1));
        if self.removed_lines.is_empty() {
            return runs;
        }
        let mut removed_at: BTreeMap<usize, Vec<&ChangedLine>> = BTreeMap::new();
        for line in &self.removed_lines {
            removed_at.entry(line.new_side_line).or_default().push(line);
        }
        let added: BTreeSet<usize> = self
            .added_lines
            .iter()
            .map(|line| line.new_side_line)
            .collect();
        let mut lines = added.iter().copied().peekable();
        while let Some(start) = lines.next() {
            let mut end = start;
            while lines.next_if(|&next| next == end + 1).is_some() {
                end += 1;
            }
            // A run that starts with a pure insertion (`+a -b +c`) still
            // holds a replacement: `b` is recorded at `c`'s coordinate. It
            // counts as interrupted, so each added line keeps the removed
            // line recorded at its own coordinate.
            let removed = removed_at.remove(&start).unwrap_or_default();
            let later: Vec<(usize, Vec<&ChangedLine>)> = removed_at
                .range(start + 1..end + 1)
                .map(|(line, removed)| (*line, removed.clone()))
                .collect();
            if removed.is_empty() && later.is_empty() {
                continue;
            }
            let mut removed_by_coordinate = Vec::new();
            if !removed.is_empty() {
                removed_by_coordinate.push((start, removed.clone()));
            }
            let interrupted = !later.is_empty();
            removed_by_coordinate.extend(later);
            runs.push(ReplacementRun {
                start,
                end,
                removed,
                interrupted,
                removed_by_coordinate,
            });
        }
        runs
    }

    /// Map from each added new-side line to the start of its contiguous run.
    /// Built in one pass over the file's added coordinates, so a caller
    /// visiting every added line costs O(n log n), not a scan of every added
    /// line at every step of the run.
    pub(crate) fn added_run_starts(&self) -> BTreeMap<usize, usize> {
        let added: BTreeSet<usize> = self
            .added_lines
            .iter()
            .map(|line| {
                run_work!();
                line.new_side_line
            })
            .collect();
        let mut starts = BTreeMap::new();
        let mut lines = added.iter().copied().peekable();
        while let Some(start) = lines.next() {
            let mut end = start;
            run_work!();
            starts.insert(start, start);
            while lines.next_if(|&next| next == end + 1).is_some() {
                end += 1;
                run_work!();
                starts.insert(end, start);
            }
        }
        starts
    }

    /// The new-side line where the contiguous added run holding this line
    /// starts. Callers visiting every added line of a file should build
    /// [`Self::added_run_starts`] once and use [`Self::added_run_start_from`].
    #[cfg(test)]
    pub(crate) fn added_run_start(&self, added_new_side_line: usize) -> usize {
        Self::added_run_start_from(&self.added_run_starts(), added_new_side_line)
    }

    /// Look up a run start in a map from [`Self::added_run_starts`]. A line
    /// that is not itself added still walks back through an immediately
    /// preceding contiguous run, matching the previous per-step scan.
    pub(crate) fn added_run_start_from(
        starts: &BTreeMap<usize, usize>,
        added_new_side_line: usize,
    ) -> usize {
        run_work!();
        starts
            .get(&added_new_side_line)
            .copied()
            .or_else(|| {
                added_new_side_line
                    .checked_sub(1)
                    .and_then(|previous| starts.get(&previous).copied())
            })
            .unwrap_or(added_new_side_line)
    }
}

/// The pattern of a `let <pattern> = <scrutinee> else {` opener.
fn let_else_pattern(text: &str) -> Option<&str> {
    let text = text.trim();
    let rest = text.strip_prefix("let ")?;
    let body = rest.strip_suffix(" else {")?;
    let (pattern, _) = body.split_once(" = ")?;
    let pattern = pattern.trim();
    (!pattern.is_empty()).then_some(pattern)
}

/// The scrutinee of a `let <pattern> = <scrutinee> else {` opener.
fn let_else_scrutinee(text: &str) -> Option<String> {
    let text = text.trim();
    let rest = text.strip_prefix("let ")?;
    let body = rest.strip_suffix(" else {")?;
    // A Rust pattern never contains ` = `, so the first one separates the
    // pattern from the scrutinee. Splitting on the last one would break a
    // scrutinee that holds ` = ` inside a string literal.
    let (_, scrutinee) = body.split_once(" = ")?;
    let scrutinee = scrutinee.trim();
    (!scrutinee.is_empty()).then(|| scrutinee.to_string())
}

/// The scrutinee of a `let <binding> = match <scrutinee> {` opener.
fn match_scrutinee(text: &str) -> Option<String> {
    let text = text.trim();
    let rest = text.strip_prefix("let ")?;
    let body = rest.strip_suffix(" {")?;
    let (_, scrutinee) = body.split_once(" = match ")?;
    let scrutinee = scrutinee.trim();
    (!scrutinee.is_empty()).then(|| scrutinee.to_string())
}

/// The expression of a bare `return ...;` statement, without the `;`.
fn bare_return_statement(text: &str) -> Option<String> {
    let text = text.trim();
    let statement = text.strip_suffix(';')?.trim();
    let rest = statement.strip_prefix("return")?;
    if !(rest.is_empty() || rest.starts_with(char::is_whitespace)) {
        return None;
    }
    statement
        .chars()
        .any(char::is_alphanumeric)
        .then(|| statement.to_string())
}

/// The expression of a single-line `None => return ... ,` match arm, without
/// the trailing `,`.
fn none_arm_return(text: &str) -> Option<String> {
    let text = text.trim();
    let rest = text.strip_prefix("None => ")?;
    let arm = rest.strip_suffix(',').map(str::trim)?;
    let after = arm.strip_prefix("return")?;
    if !(after.is_empty() || after.starts_with(char::is_whitespace)) {
        return None;
    }
    arm.chars()
        .any(char::is_alphanumeric)
        .then(|| arm.to_string())
}

/// `name: value,` struct-literal field line; the one kind of line that may
/// move within its literal without changing meaning.
fn is_field_line(text: &str) -> bool {
    let rest = text.trim_start_matches(|c: char| crate::analysis::is_name_letter(c) || c == '_');
    rest.len() < text.len() && rest.starts_with(": ") && text.ends_with(',')
}

/// The nearest earlier line of `lines` that opens a block or a bound list
/// (ends with `{`, `(` or `[`, or is a `where` clause), trimmed. Two equal
/// lines are only the same line when they sit under the same opener.
fn enclosing_opener<'a>(lines: &[&'a ChangedLine], position: usize) -> Option<&'a str> {
    lines[..position].iter().rev().find_map(|line| {
        let text = line.text.trim();
        (text.ends_with(['{', '(', '[']) || text == "where" || text.starts_with("where "))
            .then_some(text)
    })
}

/// One contiguous added run and the removed lines recorded inside it.
struct ReplacementRun<'a> {
    start: usize,
    end: usize,
    /// Removed lines recorded at `start`, in old-file order.
    removed: Vec<&'a ChangedLine>,
    /// A removed line is recorded past `start`, inside the run.
    interrupted: bool,
    /// Removed lines grouped by the coordinate they were recorded at.
    removed_by_coordinate: Vec<(usize, Vec<&'a ChangedLine>)>,
}

impl ReplacementRun<'_> {
    fn len(&self) -> usize {
        self.end - self.start + 1
    }
}

/// Blocks with more line pairs than this pair nothing by content.
const MAX_ALIGNED_CELLS: usize = 65_536;

/// Lines with more code tokens than this, such as a minified bundle line,
/// never pair by content, which bounds the work per pair of lines.
const MAX_ALIGNED_TOKENS: usize = 256;

/// Similarity, in thousandths, at or above which two lines may pair.
const ALIKE_THRESHOLD: u32 = 500;

/// Whether two lines are similar enough to read as one line edited: the
/// same text, or a Dice coefficient of at least one half over their word
/// tokens (identifiers, keywords and numbers). String literals and line
/// comments are left out, so a changed message or a reworded comment does
/// not hide that the code around it is the same.
#[cfg(any(test, feature = "lang-python", feature = "lang-typescript"))]
pub(crate) fn lines_look_alike(old: &str, new: &str) -> bool {
    line_similarity(old, new) >= ALIKE_THRESHOLD
}

#[cfg(any(test, feature = "lang-python", feature = "lang-typescript"))]
fn line_similarity(old: &str, new: &str) -> u32 {
    key_similarity(
        &(old.trim(), code_tokens(old)),
        &(new.trim(), code_tokens(new)),
    )
}

/// Similarity of two lines from their precomputed [`line_key`]s.
fn key_similarity(old: &(&str, Option<Vec<&str>>), new: &(&str, Option<Vec<&str>>)) -> u32 {
    if old.0 == new.0 {
        return 1000;
    }
    match (&old.1, &new.1) {
        (Some(old), Some(new)) => token_similarity(old, new),
        _ => 0,
    }
}

/// Dice coefficient, in thousandths, of two sorted token lists.
fn token_similarity(old: &[&str], new: &[&str]) -> u32 {
    let total = old.len() + new.len();
    if old.is_empty() || new.is_empty() {
        return 0;
    }
    let (mut i, mut j, mut shared) = (0, 0, 0usize);
    while i < old.len() && j < new.len() {
        match old[i].cmp(new[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
        }
    }
    u32::try_from(shared * 2000 / total).unwrap_or(0)
}

/// The sorted word tokens of one line, outside string literals and before
/// any `//` comment, or `None` past [`MAX_ALIGNED_TOKENS`].
fn code_tokens(line: &str) -> Option<Vec<&str>> {
    let mut tokens = Vec::new();
    let mut chars = line.char_indices().peekable();
    let mut token_start = None;
    while let Some((index, ch)) = chars.next() {
        let is_word = crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$';
        if is_word {
            token_start.get_or_insert(index);
            continue;
        }
        if let Some(start) = token_start.take() {
            tokens.push(&line[start..index]);
            if tokens.len() > MAX_ALIGNED_TOKENS {
                return None;
            }
        }
        if ch == '/' && chars.peek().is_some_and(|(_, next)| *next == '/') {
            break;
        }
        if matches!(ch, '"' | '\'' | '`') {
            let mut escaped = false;
            for (_, inner) in chars.by_ref() {
                if escaped {
                    escaped = false;
                } else if inner == '\\' {
                    escaped = true;
                } else if inner == ch {
                    break;
                }
            }
        }
    }
    if let Some(start) = token_start {
        tokens.push(&line[start..]);
    }
    if tokens.len() > MAX_ALIGNED_TOKENS {
        return None;
    }
    tokens.sort_unstable();
    Some(tokens)
}

/// A line's trimmed text and sorted code tokens, computed once per line.
fn line_key(line: &ChangedLine) -> (&str, Option<Vec<&str>>) {
    run_work!();
    (line.text.trim(), code_tokens(&line.text))
}

/// Pairs of (removed index, added index) inside one uneven block. A pair
/// holds two lines that look alike and are each other's single best match
/// among the block's lines; a tie pairs nothing, since choosing would be a
/// guess. Pairs that would cross (a later removed line paired with an
/// earlier added line) are dropped, because a replacement keeps order.
fn align_by_content(removed: &[&ChangedLine], added: &[&ChangedLine]) -> Vec<(usize, usize)> {
    let (rows, cols) = (removed.len(), added.len());
    if rows == 0 || cols == 0 || rows.saturating_mul(cols) > MAX_ALIGNED_CELLS {
        return Vec::new();
    }
    let removed_keys: Vec<_> = removed.iter().map(|line| line_key(line)).collect();
    let added_keys: Vec<_> = added.iter().map(|line| line_key(line)).collect();
    let similarity: Vec<Vec<u32>> = removed_keys
        .iter()
        .map(|old| {
            added_keys
                .iter()
                .map(|new| key_similarity(old, new))
                .collect()
        })
        .collect();
    let single_best = |scores: &mut dyn Iterator<Item = (usize, u32)>| {
        let mut best: Option<(usize, u32)> = None;
        let mut tied = false;
        for (index, score) in scores {
            match best {
                Some((_, top)) if score == top => tied = true,
                Some((_, top)) if score < top => {}
                _ => {
                    best = Some((index, score));
                    tied = false;
                }
            }
        }
        best.filter(|(_, score)| !tied && *score >= ALIKE_THRESHOLD)
            .map(|(index, _)| index)
    };
    let mut pairs = Vec::new();
    for (i, row) in similarity.iter().enumerate() {
        let Some(j) = single_best(&mut row.iter().copied().enumerate()) else {
            continue;
        };
        if single_best(&mut similarity.iter().map(|row| row[j]).enumerate()) == Some(i) {
            pairs.push((i, j));
        }
    }
    let crossing = |&(i, j): &(usize, usize), &(k, l): &(usize, usize)| (i < k) != (j < l);
    pairs
        .iter()
        .filter(|pair| {
            !pairs
                .iter()
                .any(|other| other != *pair && crossing(pair, other))
        })
        .copied()
        .collect()
}

#[cfg(test)]
mod tests;
