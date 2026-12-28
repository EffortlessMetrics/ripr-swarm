//! Shows that an assertion tells the two versions of an object's method apart
//! (#21708).
//!
//! The readers that find an assertion blind follow a plain function, so a
//! method is credited beyond its object only with this proof: the assertion
//! gets its expected value from one version and another value from the other.
//!
//! The file reader below was made to withhold credit. Its facts about arrays
//! and objects do not follow an inner object that is handed on, so a run that
//! reads one from the module or the test proves nothing here.

use super::*;

/// Assertions read in one file.
const MAX_SEEN: usize = 1_000;

/// The name of the method as a function. Under its own name, `isNaN(..)` in the
/// module would call a method `isNaN` instead of the global.
const AS_FUNCTION: &str = "method$as$function";

/// A file that ends with the method as a function,
/// `function method$as$function(a) { .. }` for `code(a) { .. }`, and the place
/// of its changed text.
struct Source {
    text: String,
    changed: Range<u32>,
}

/// The versions of a method that an assertion has to tell apart.
pub(in super::super) struct MethodVersions {
    file: PathBuf,
    name: String,
    new: Source,
    /// The new file with the old line, and the old file when more changed: a
    /// line can differ where the whole edit does not.
    old: Vec<Source>,
}

impl MethodVersions {
    /// `old_file` has the old text of the file and of the method, when the
    /// line is not the only change in the file.
    pub(in super::super) fn read(
        method: &TypeScriptOwner,
        source: &str,
        line: usize,
        (new_line, old_line): (&str, &str),
        old_file: Option<(&str, &str)>,
    ) -> Option<Self> {
        let name = method.name.as_str();
        let text = method.source_text.as_deref()?;
        let at = line.checked_sub(method.start_line)?;
        let lines: Vec<&str> = text.lines().collect();
        let is_last = at + 1 == lines.len();
        // The comma behind the last line belongs to the object.
        let own = |line: &str| {
            let line = line.trim();
            let line = line.strip_suffix(',').filter(|_| is_last).unwrap_or(line);
            line.to_string()
        };
        let (new_line, old_line) = (own(new_line), own(old_line));
        if lines.get(at)?.trim() != new_line {
            return None;
        }
        let with_line = |line: &str| {
            let mut lines = lines.clone();
            *lines.get_mut(at)? = line;
            as_function(source, name, &lines.join("\n"))
        };
        let mut old = vec![with_line(&old_line)?];
        if let Some((source, text)) = old_file {
            old.push(as_function(source, name, text)?);
        }
        Some(Self {
            file: method.file.clone(),
            name: name.to_string(),
            new: as_function(source, name, text)?,
            old,
        })
    }
}

fn as_function(source: &str, name: &str, method: &str) -> Option<Source> {
    let rest = method.strip_prefix(name)?;
    if !rest.trim_start().starts_with(['(', '<']) {
        return None;
    }
    if source.contains(AS_FUNCTION) {
        return None;
    }
    let mut text = format!("{source}\nfunction {AS_FUNCTION}");
    let start = u32::try_from(text.len()).ok()?;
    text.push_str(rest);
    let end = u32::try_from(text.len()).ok()?;
    Some(Source {
        text,
        changed: start..end,
    })
}

/// Whether one of the exact assertions in `file` holds on one version and not
/// on the other. `expected` has the expected text of each.
pub(in super::super) fn change_is_seen(
    method: MethodVersions,
    file: ObservingFile,
    expected: Vec<String>,
) -> bool {
    let sources = || method.old.iter().chain([&method.new]);
    if file.source.len() > MAX_SOURCE || sources().any(|source| source.text.len() > MAX_SOURCE) {
        return false;
    }
    let path = method.file.clone();
    let source = method.new.text.clone();
    parse_on_worker(&path, &source, move |path, _, allocator| {
        budget::start();
        // A test calls it by its own name.
        let name: &str = allocator.alloc_str(&method.name);
        let read = |source: &Source| {
            let version =
                Version::read(path, &source.text, AS_FUNCTION, &source.changed, allocator)?;
            Some(Version { name, ..version })
        };
        let mut old: Vec<Version<'_>> = method.old.iter().map(read).collect::<Option<_>>()?;
        let mut new = read(&method.new)?;
        let test = test_scope::TestFile::read(&file, &method.name, allocator)?;
        let mut tells = |observed: &Observed, expected: &Observed| {
            let after = test.value(observed, &mut new, allocator)?;
            let expected = test.value(expected, &mut new, allocator)?;
            let mut known = after.same(&expected);
            let mut simple = !after.has_identity();
            for old in &mut old {
                let before = test.value(observed, old, allocator)?;
                simple &= !before.has_identity()
                    && !before.same(&after)
                    && before.strictly_equals(&after) == Some(false);
                known |= before.same(&expected);
            }
            Some(simple && known)
        };
        let seen = file
            .observed
            .iter()
            .zip(expected)
            .take(MAX_SEEN)
            .any(|(observed, expected)| {
                let expected = Observed {
                    text: expected,
                    start: observed.start,
                    by_content: observed.by_content,
                };
                tells(observed, &expected) == Some(true)
            });
        let plain = old
            .iter()
            .chain([&new])
            .all(|version| version.run.shared.is_empty());
        Some(seen && plain && budget::is_left())
    })
    .ok()
    .flatten()
        == Some(true)
}
