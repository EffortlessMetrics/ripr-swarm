//! What the files of a workspace say about its unrun test methods, read in one
//! pass: who mentions a class or method, and who may run a method without
//! writing its name.

use super::super::PythonHiddenCode;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Names of a file that may replace how a test method is run, or that looks
/// for coroutine tests in order to await them.
const RUNNER_NAMES: [&str; 6] = [
    "_callTestMethod",
    "getTestCaseNames",
    "iscoroutinefunction",
    "isgeneratorfunction",
    "pytest_pycollect_makeitem",
    "pytest_pyfunc_call",
];

/// The same in a file that names a test framework. Library code uses these on
/// its own values.
const TEST_RUNNER_NAMES: [&str; 9] = [
    "CoroutineType",
    "__subclasses__",
    "getmembers",
    "isasyncgen",
    "isawaitable",
    "iscoroutine",
    "isgenerator",
    "load_tests",
    "pytest_runtest_call",
];

/// Names that look a method up by a computed name.
const LOOKUP_NAMES: [&str; 12] = [
    "__dict__",
    "__getattribute__",
    "_testMethodName",
    "attrgetter",
    "dir",
    "eval",
    "exec",
    "getattr_static",
    "globals",
    "locals",
    "methodcaller",
    "vars",
];

#[derive(Default)]
pub(super) struct Mentions<'s> {
    /// Whether the project may await what a test method returns.
    pub(super) runner_replaced: bool,
    used_methods: HashSet<&'s str>,
    /// Files that mention a class at all.
    class_files: HashMap<&'s str, BTreeSet<&'s Path>>,
    /// Files whose code mentions a class outside its own statement.
    class_code: HashMap<&'s str, BTreeSet<&'s Path>>,
    lookup_files: BTreeSet<&'s Path>,
}

impl<'s> Mentions<'s> {
    pub(super) fn read(
        sources: &'s HashMap<PathBuf, String>,
        classes: &HashSet<&str>,
        methods: &HashSet<&str>,
    ) -> Self {
        let mut found = Self::default();
        for (path, text) in sources {
            let tests = ["unittest", "pytest", "TestCase"]
                .iter()
                .any(|name| text.contains(name));
            let mut hidden: Option<PythonHiddenCode<'_>> = None;
            let (mut computes, mut names_the_test) = (false, false);
            for (at, word) in words(text) {
                let (before, after) = (&text[..at], &text[at + word.len()..]);
                if methods.contains(word) && !follows_keyword(before, "def") {
                    found.used_methods.insert(word);
                }
                if classes.contains(word) {
                    found.class_files.entry(word).or_default().insert(path);
                    // `"FetchTest"` alone in quotes may be looked up.
                    let quoted = before.ends_with(['"', '\'']) && after.starts_with(['"', '\'']);
                    if quoted
                        || !follows_keyword(before, "class")
                            && !hidden
                                .get_or_insert_with(|| PythonHiddenCode::new(text))
                                .hides(at)
                    {
                        found.class_code.entry(word).or_default().insert(path);
                    }
                }
                found.runner_replaced |= RUNNER_NAMES.contains(&word)
                    || (tests && TEST_RUNNER_NAMES.contains(&word))
                    || (word.ends_with("TestCase") && changes_a_run_member(after))
                    // `item.obj = wrapper` in a pytest hook.
                    || (tests && word == "obj" && before.ends_with('.') && is_assigned(after));
                let computed = word == "getattr" && computes_the_name(after);
                computes |= computed;
                names_the_test |= word == "_testMethodName";
                if LOOKUP_NAMES.contains(&word)
                    || computed
                    || (word.starts_with("test") && starts_a_name(before, after))
                {
                    found.lookup_files.insert(path);
                }
            }
            // `getattr(case, case._testMethodName)()` in a runner of its own.
            found.runner_replaced |= computes && names_the_test;
        }
        found
    }

    /// Whether anything but the class statement itself names the class: code
    /// of its own file, or any text of another file.
    pub(super) fn class_elsewhere(&self, file: &Path, class: &str) -> bool {
        self.class_files
            .get(class)
            .is_some_and(|files| files.iter().any(|other| *other != file))
            || self
                .class_code
                .get(class)
                .is_some_and(|files| files.contains(file))
    }

    /// Whether any file mentions `method` outside a `def` of that name.
    pub(super) fn method_used(&self, method: &str) -> bool {
        self.used_methods.contains(method)
    }

    pub(super) fn looks_up_methods(&self, file: &Path) -> bool {
        self.lookup_files.contains(file)
    }

    /// Whether a `conftest.py` beside or above `file` looks methods up.
    pub(super) fn looked_up_above(&self, file: &Path) -> bool {
        self.lookup_files.iter().any(|other| {
            other.file_name().is_some_and(|name| name == "conftest.py")
                && other.parent().is_some_and(|dir| file.starts_with(dir))
        })
    }
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii()
}

/// Every run of identifier characters in `text`, with its offset.
fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut at = 0;
    text.as_bytes()
        .chunk_by(|left, right| is_word_byte(*left) == is_word_byte(*right))
        .filter_map(move |run| {
            let start = at;
            at += run.len();
            run.first()
                .is_some_and(|byte| is_word_byte(*byte))
                .then(|| text.get(start..at).map(|word| (start, word)))
                .flatten()
        })
}

fn follows_keyword(before: &str, keyword: &str) -> bool {
    let trimmed = before.trim_end_matches([' ', '\t']);
    trimmed.len() < before.len()
        && trimmed.strip_suffix(keyword).is_some_and(|rest| {
            rest.as_bytes()
                .last()
                .is_none_or(|byte| !is_word_byte(*byte))
        })
}

fn is_assigned(after: &str) -> bool {
    after
        .trim_start_matches([' ', '\t'])
        .strip_prefix('=')
        .is_some_and(|rest| !rest.starts_with('='))
}

/// Whether the text after `TestCase` binds the name again or replaces a member
/// that runs the test: `TestCase = Other`, `TestCase.run = run`,
/// `setattr(TestCase, "run", run)`.
fn changes_a_run_member(after: &str) -> bool {
    const MEMBERS: [&str; 4] = ["run", "debug", "__call__", "_call"];
    let is_member = |text: &str| MEMBERS.iter().any(|member| text.starts_with(member));
    let after = after.trim_start_matches([' ', '\t']);
    if is_assigned(after) {
        return true;
    }
    if let Some(rest) = after.strip_prefix('.') {
        return is_member(rest);
    }
    after
        .strip_prefix(',')
        .and_then(|rest| rest.trim_start().strip_prefix(['"', '\'']))
        .is_some_and(is_member)
}

/// Whether the second argument of the `getattr` call that `after` goes on with
/// is anything but a plain string.
fn computes_the_name(after: &str) -> bool {
    after
        .split_once(',')
        .is_none_or(|(_, name)| !name.trim_start().starts_with(['"', '\'']))
}

/// Whether a quoted word is the start of a method name built or searched for
/// here: `"test_" + name`, `f"test_{name}"`, `.startswith("test")`.
fn starts_a_name(before: &str, after: &str) -> bool {
    let Some(head) = before.strip_suffix(['"', '\'']) else {
        return false;
    };
    let rest = after.trim_start_matches(['"', '\'']).trim_start();
    after.starts_with(['{', '%'])
        || (after.starts_with(['"', '\'']) && rest.starts_with(['+', '%']))
        || head
            .trim_end_matches(['f', 'r', '(', ' '])
            .ends_with("startswith")
}
