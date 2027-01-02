//! A test that calls a public method on an object it does not build itself
//! (#23565).
//!
//! ```python
//! @pytest.fixture
//! def table():
//!     return Table(3)
//!
//! def test_width(table):
//!     assert table.width() == 4      # `width` runs `self._padding()`
//! ```
//!
//! The related-test graph knows this test for `width`. A change in `_padding`
//! is then behind an entry that a test runs, so ripr cannot tell whether the
//! test would notice it, as with any caller (`caller_reach.rs`). The object may come from a fixture, a helper method or a
//! class attribute; the file that writes it must import the owner's class.

use super::{
    has_named_reach_witness, import_provenanced_class_locals, method_graph,
    method_reaches_owner_from_another_method, owner_class_name, reaches_owner,
    relation_calls_the_owner, same_class_methods,
};
use crate::analysis::language::python::caller_reach::CallerReach;
use crate::analysis::language::python::related_tests::{
    import_source_module_matches_owner, owner_class_locals, related_test_relation,
};
use crate::analysis::language::python::row_reach::contains_word;
use crate::analysis::language::python::{PythonOwner, PythonTest};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// The first test, by file and line, that is related to a method of the owner's
/// class whose calls through `self` lead to `owner`. A test that builds the
/// object itself keeps the witness of the bounded route.
pub(in super::super) fn related_entry_reach(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    tests: &[PythonTest],
    sources: Option<&HashMap<PathBuf, String>>,
) -> Option<CallerReach> {
    let class = owner_class_name(owner)?;
    if !method_reaches_owner_from_another_method(owner, owners)
        || has_named_reach_witness(owner, owners, tests)
    {
        return None;
    }
    let methods = same_class_methods(owner, owners);
    let graph = method_graph(&methods);
    let mut entries: Vec<&PythonOwner> = methods
        .iter()
        .copied()
        .filter(|method| {
            method.name != owner.name && reaches_owner(&method.name, &owner.name, &graph)
        })
        .collect();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    let mut found: Vec<(&PythonTest, &PythonOwner)> = tests
        .iter()
        .filter_map(|test| {
            let entry = entries.iter().find(|entry| {
                test.body_text.contains(&format!(".{}(", entry.name))
                    && related_test_relation(test, entry).is_some_and(relation_calls_the_owner)
            })?;
            (brings_the_class(test, owner, class)
                && super::super::test_activation::never_runs(test).is_none())
            .then_some((test, *entry))
        })
        .collect();
    if found.is_empty() {
        return None;
    }
    found.sort_by(|(left, _), (right, _)| {
        (&left.file, left.line, &left.name).cmp(&(&right.file, right.line, &right.name))
    });
    let steps: Vec<&str> = (entries.iter().copied().chain([owner]))
        .map(|step| step.name.as_str())
        .collect();
    let others = sources.map_or_else(BTreeSet::new, |sources| {
        classes_with_a_step(sources, &steps, (&owner.file, class))
    });
    found
        .into_iter()
        .find(|(test, _)| !replaces_a_step(test, &steps, &others))
        .map(|(test, entry)| CallerReach {
            caller: entry.qualified_name.clone(),
            test_file: test.file.clone(),
        })
}

/// Whether the file of the test, or of a fixture it asks for, imports the class
/// from the owner's module. A method name alone does not say whose it is.
fn brings_the_class(test: &PythonTest, owner: &PythonOwner, class: &str) -> bool {
    !import_provenanced_class_locals(test, owner, class).is_empty()
        || !owner_class_locals(test, owner, class).is_empty()
        || test.fixture_defs.iter().any(|fixture| {
            fixture.imports.iter().any(|import| {
                import.imported == class
                    && import_source_module_matches_owner(import, owner, &fixture.file)
            })
        })
}

/// Whether the test, or a class it names, has a method of its own under the
/// name of one of the `steps`: `class Sub(Parser)` with its own `_split`, or
/// `monkeypatch.setattr(Parser, "_split", ..)`. The changed code then need not
/// run.
fn replaces_a_step(test: &PythonTest, steps: &[&str], others: &BTreeSet<&str>) -> bool {
    let fixtures = test.fixture_defs.iter().map(|it| it.body_text.as_str());
    [test.body_text.as_str()]
        .into_iter()
        .chain(fixtures)
        .any(|text| {
            others.iter().any(|class| contains_word(text, class))
                || steps.iter().any(|name| {
                    [
                        format!("def {name}("),
                        format!(".{name} ="),
                        format!("\"{name}\""),
                        format!("'{name}'"),
                    ]
                    .iter()
                    .any(|form| text.contains(form.as_str()))
                })
        })
}

/// The classes of the project, apart from the `owner` class, that define a
/// method under the name of one of the `steps`, and the classes below them.
/// Read by indentation: a class too many only withholds a test's name.
fn classes_with_a_step<'a>(
    sources: &'a HashMap<PathBuf, String>,
    steps: &[&str],
    owner: (&Path, &str),
) -> BTreeSet<&'a str> {
    let mut named = BTreeSet::new();
    let mut derived: Vec<(&str, &str)> = Vec::new();
    for (file, source) in sources {
        let mut open: Vec<(usize, &str)> = Vec::new();
        for line in source.lines().filter(|line| !line.trim().is_empty()) {
            let text = line.trim_start();
            let depth = line.len() - text.len();
            while open.last().is_some_and(|(outer, _)| depth <= *outer) {
                open.pop();
            }
            if let Some(header) = text.strip_prefix("class ") {
                let (name, bases) = header.split_at(word_len(header));
                derived.push((name, bases));
                open.push((depth, name));
            } else if let Some(method) = text
                .strip_prefix("async ")
                .unwrap_or(text)
                .strip_prefix("def ")
                && let Some((_, class)) = open.last()
                && steps.contains(&&method[..word_len(method)])
                && (file.as_path(), *class) != owner
            {
                named.insert(*class);
            }
        }
    }
    loop {
        let before = named.len();
        for (name, bases) in &derived {
            if named.iter().any(|base| contains_word(bases, base)) {
                named.insert(*name);
            }
        }
        if named.len() == before {
            return named;
        }
    }
}

fn word_len(text: &str) -> usize {
    text.find(|c: char| !c.is_alphanumeric() && c != '_')
        .unwrap_or(text.len())
}

#[cfg(test)]
mod tests;
