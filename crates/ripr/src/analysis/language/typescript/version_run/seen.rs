//! Shows that an assertion tells the two versions of an object's method apart
//! (#21708).
//!
//! The readers that find an assertion blind follow a plain function, so a
//! method is credited beyond its object only with this proof: the assertion
//! gets its expected value from one version and another value from the other.

use super::*;

/// The method before and after the change, as a function at the end of its
/// file: `code(a) { .. }` becomes `function code(a) { .. }`. The rest of the
/// file is the new one in both, so the line alone makes the difference.
pub(in super::super) fn method_versions(
    method: &TypeScriptOwner,
    source: &str,
    line: usize,
    new_line: &str,
    old_line: &str,
) -> Option<OwnerVersions> {
    let text = method.source_text.as_deref()?;
    let at = line.checked_sub(method.start_line)?;
    let lines: Vec<&str> = text.lines().collect();
    let is_last = at + 1 == lines.len();
    // The comma behind the last line belongs to the object.
    let own = |line: &str| {
        let line = line.trim();
        let line = if is_last {
            line.strip_suffix(',').unwrap_or(line)
        } else {
            line
        };
        line.to_string()
    };
    let (new_line, old_line) = (own(new_line), own(old_line));
    let named = text
        .strip_prefix(method.name.as_str())
        .is_some_and(|rest| rest.trim_start().starts_with(['(', '<']));
    if !named || lines.get(at)?.trim() != new_line {
        return None;
    }
    let version = |changed: &str| {
        let mut whole = format!("{source}\nfunction ");
        let mut range = None;
        for (index, line) in lines.iter().enumerate() {
            let start = whole.len();
            whole.push_str(if index == at { changed } else { line });
            if index == at {
                range = Some(u32::try_from(start).ok()?..u32::try_from(whole.len()).ok()?);
            }
            whole.push('\n');
        }
        Some((whole, range?))
    };
    let (old_source, old_line) = version(&old_line)?;
    let (new_source, new_line) = version(&new_line)?;
    Some(OwnerVersions {
        file: method.file.clone(),
        name: method.name.clone(),
        old_source,
        new_source,
        old_line,
        new_line,
    })
}

/// Whether one of the exact assertions in `file` holds on one version and not
/// on the other. `expected` has the expected text of each.
pub(in super::super) fn change_is_seen(
    owner: OwnerVersions,
    file: ObservingFile,
    expected: Vec<String>,
) -> bool {
    if file.observed.len() > MAX_ASSERTIONS
        || owner.new_source.len() > MAX_SOURCE
        || file.source.len() > MAX_SOURCE
    {
        return false;
    }
    let path = owner.file.clone();
    let source = owner.new_source.clone();
    parse_on_worker(&path, &source, move |path, _, allocator| {
        budget::start();
        let read = |source: &str, line: &Range<u32>| {
            Version::read(path, source, &owner.name, line, allocator)
        };
        let mut old = read(&owner.old_source, &owner.old_line)?;
        let mut new = read(&owner.new_source, &owner.new_line)?;
        let test = test_scope::TestFile::read(&file, &owner.name, allocator)?;
        let seen = file
            .observed
            .iter()
            .zip(expected)
            .any(|(observed, expected)| {
                let expected = Observed {
                    text: expected,
                    start: observed.start,
                    by_content: observed.by_content,
                };
                let mut tells = || {
                    let before = test.value(observed, &mut old, allocator)?;
                    let after = test.value(observed, &mut new, allocator)?;
                    let expected = test.value(&expected, &mut new, allocator)?;
                    let simple = [&before, &after, &expected]
                        .iter()
                        .all(|value| !value.has_identity());
                    Some(
                        simple
                            && (after.same(&expected) || before.same(&expected))
                            && !before.same(&after)
                            && before.strictly_equals(&after) == Some(false),
                    )
                };
                tells() == Some(true)
            });
        test.leaves_alone(&new.run.shared)?;
        Some(seen && budget::is_left() && new.keeps_shared() && old.keeps_shared())
    })
    .ok()
    .flatten()
        == Some(true)
}
