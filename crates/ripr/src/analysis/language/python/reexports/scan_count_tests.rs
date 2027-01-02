#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A source is scanned once, however many names and methods ask about it.

use super::{LAZY_BINDS_ONCE, SOURCE_SCANS, apply_package_reexports};
use crate::analysis::language::python::module_parse::uncached_module_parses;
use crate::analysis::language::python::owners_tests::extract_owners;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Scans of a run over `app.core`, which defines `count` functions and one
/// class with `count` methods, all imported by `app.api`.
fn scans(count: usize) -> Result<usize, String> {
    let mut core = String::new();
    let mut names = Vec::new();
    for index in 0..count {
        write!(core, "def f{index}(n):\n    return n\n\n\n").map_err(|err| err.to_string())?;
        names.push(format!("f{index}"));
    }
    core.push_str("class Money:\n");
    for index in 0..count {
        write!(core, "    def m{index}(self):\n        return {index}\n\n")
            .map_err(|err| err.to_string())?;
    }
    let api = format!("from app.core import Money, {}\n", names.join(", "));
    let sources = BTreeMap::from([
        (PathBuf::from("app/__init__.py"), "from . import api\n"),
        (PathBuf::from("app/core.py"), core.as_str()),
        (PathBuf::from("app/api.py"), api.as_str()),
    ]);
    let mut owners = Vec::new();
    for (file, source) in &sources {
        owners.extend(extract_owners(file, source));
    }
    let files: Vec<PathBuf> = sources.keys().cloned().collect();
    let before = SOURCE_SCANS.with(std::cell::Cell::get);
    apply_package_reexports(
        &mut owners,
        |file: &Path| sources.get(file).copied(),
        &|_| None,
        None,
        &files,
    );
    let scans = SOURCE_SCANS.with(std::cell::Cell::get) - before;
    // The run did follow every name and every method to `app.api`.
    let followed = owners
        .iter()
        .filter(|owner| {
            let modules = if owner.class_path.is_empty() {
                &owner.reexport_modules
            } else {
                &owner.class_reexport_modules
            };
            modules.iter().any(|module| module == "app.api")
        })
        .count();
    assert_eq!(followed, 2 * count + 1);
    Ok(scans)
}

#[test]
fn a_source_is_scanned_once_for_all_its_names_and_methods() -> Result<(), String> {
    let few = scans(1)?;
    assert!(few > 0, "the counter must see the scans");
    assert_eq!(scans(12)?, few);
    Ok(())
}

/// Twelve modules import one function. The owner loop needs the statements of
/// each and finds them parsed by the workers.
#[test]
fn the_exporters_of_a_name_are_parsed_ahead_on_the_workers() -> Result<(), String> {
    let core = "def f(n):\n    return n\n";
    let mut sources = BTreeMap::from([(PathBuf::from("app/core.py"), core)]);
    for index in 0..12 {
        sources.insert(
            PathBuf::from(format!("app/m{index}.py")),
            "from app.core import f\n",
        );
    }
    let mut owners = Vec::new();
    for (file, source) in &sources {
        owners.extend(extract_owners(file, source));
    }
    let files: Vec<PathBuf> = sources.keys().cloned().collect();
    // A new thread: this one's parse memo already holds every file.
    let (owners, parses) = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                apply_package_reexports(
                    &mut owners,
                    |file: &Path| sources.get(file).copied(),
                    &|_| None,
                    None,
                    &files,
                );
                (owners, uncached_module_parses())
            })
            .join()
    })
    .map_err(|_panic| "the pass panicked".to_string())?;
    // At most the function's own file, whatever the number of exporters.
    assert!(
        parses <= 1,
        "the calling thread parsed {parses} files itself"
    );
    let modules = owners
        .iter()
        .find(|owner| owner.name == "f")
        .map(|owner| owner.reexport_modules.len());
    assert_eq!(modules, Some(12));
    Ok(())
}

/// A plain module imports names that `__all__` leaves out and private ones.
/// The owner loop finds each answered instead of parsing the files itself.
#[test]
fn names_outside_all_are_answered_before_the_owner_loop() -> Result<(), String> {
    let core = "__all__ = [\"listed\"]\n\n\ndef listed(n):\n    return n\n\n\ndef unlisted(n):\n    return n\n\n\ndef _private(n):\n    return n\n";
    let api = "from app.core import listed, unlisted, _private\n";
    let sources = BTreeMap::from([
        (PathBuf::from("app/__init__.py"), ""),
        (PathBuf::from("app/core.py"), core),
        (PathBuf::from("app/api.py"), api),
    ]);
    let mut owners = Vec::new();
    for (file, source) in &sources {
        owners.extend(extract_owners(file, source));
    }
    let files: Vec<PathBuf> = sources.keys().cloned().collect();
    let before = LAZY_BINDS_ONCE.with(std::cell::Cell::get);
    apply_package_reexports(
        &mut owners,
        |file: &Path| sources.get(file).copied(),
        &|_| None,
        None,
        &files,
    );
    assert_eq!(LAZY_BINDS_ONCE.with(std::cell::Cell::get), before);
    for name in ["listed", "unlisted", "_private"] {
        let owner = owners
            .iter()
            .find(|owner| owner.name == name)
            .ok_or_else(|| format!("no owner {name}"))?;
        assert!(
            owner
                .reexport_modules
                .iter()
                .any(|module| module == "app.api"),
            "{name}: {:?}",
            owner.reexport_modules
        );
    }
    Ok(())
}
