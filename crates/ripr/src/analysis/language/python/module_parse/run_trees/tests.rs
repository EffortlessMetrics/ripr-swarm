//! One run parses a file once, whichever of its threads and steps ask.

use super::super::parse_module_shared;
use super::*;
use crate::analysis::language::python::bool_oracle::{
    mark_repair_blocked_by_runtime_rewrite, mark_replaced_method_owners,
};
use crate::analysis::language::python::owners_tests::extract_owners;
use crate::analysis::language::python::reexports::apply_package_reexports;
use std::path::PathBuf;

/// `text` made long enough to be kept.
fn kept(text: &str) -> String {
    format!("{text}# {}\n", "-".repeat(SMALLEST_KEPT_TEXT))
}

fn active() -> Result<Arc<RunTrees>, String> {
    CURRENT
        .with(|current| current.borrow().clone())
        .ok_or_else(|| "no run is active".to_string())
}

/// The tree a new thread gets for `source`, inside the hand-off if there is one.
fn on_another_thread(handoff: Option<&Handoff>, source: &str) -> Result<SharedModuleParse, String> {
    let parse = || parse_module_shared(Path::new("m.py"), source);
    std::thread::scope(|scope| {
        scope
            .spawn(|| match handoff {
                Some(handoff) => handoff.run(parse),
                None => parse(),
            })
            .join()
    })
    .map_err(|_panic| "the parse panicked".to_string())
}

#[test]
fn threads_of_one_run_share_one_tree() -> Result<(), String> {
    let source = kept("X = 1\n");
    let _run = RunTrees::begin();
    let own = parse_module_shared(Path::new("m.py"), &source)?;
    let handoff = Handoff::from_this_thread();
    let handed = on_another_thread(Some(&handoff), &source)??;
    assert!(Arc::ptr_eq(&own, &handed));
    // A thread outside the run reads the same module with its own parse.
    let outside = on_another_thread(None, &source)??;
    assert!(!Arc::ptr_eq(&own, &outside));
    assert_eq!(own, outside);
    Ok(())
}

#[test]
fn a_run_does_not_see_the_trees_of_another() -> Result<(), String> {
    let source = kept("X = 2\n");
    let parse = || parse_module_shared(Path::new("m.py"), &source);
    let first = RunTrees::begin();
    let one = parse()?;
    let ended = first.end().ok_or("the first run had no store")?;
    assert_eq!(ended.parsed.load(Ordering::Relaxed), 1);
    assert!(active().is_err());
    let _second = RunTrees::begin();
    let two = parse()?;
    assert!(!Arc::ptr_eq(&one, &two));
    assert_eq!(one, two);
    Ok(())
}

#[test]
fn a_syntax_error_and_a_short_text_answer_as_without_a_run() -> Result<(), String> {
    let broken = kept("def broken(:\n");
    let short = "X = 3\n";
    let ask = |source: &str| parse_module_shared(Path::new("m.py"), source);
    let (plain_broken, plain_short) = (ask(&broken), ask(short));
    let _run = RunTrees::begin();
    assert!(plain_broken.is_err());
    assert_eq!(ask(&broken), plain_broken);
    assert_eq!(ask(&broken), plain_broken);
    assert_eq!(ask(short), plain_short);
    // The refusal is kept like a tree; the short text is left to the memo.
    let trees = active()?;
    assert_eq!(trees.asked.load(Ordering::Relaxed), 2);
    assert_eq!(trees.parsed.load(Ordering::Relaxed), 1);
    Ok(())
}

#[test]
fn a_full_store_keeps_what_it_has_and_takes_no_more() -> Result<(), String> {
    let trees = RunTrees::default();
    let text = |index: usize| format!("{index:09}{}", "x".repeat(MEMO_TEXT_BYTES - 9));
    let fits = KEPT_SOURCE_BYTES / MEMO_TEXT_BYTES;
    for index in 0..fits {
        assert!(trees.slot(&text(index)).is_some(), "text {index}");
    }
    assert!(trees.slot(&text(fits)).is_none());
    assert!(trees.slot(&text(0)).is_some());
    Ok(())
}

/// The steps that read many files run one after another over one workspace.
/// Each asks the run's store from its workers, and no file is parsed twice.
#[test]
fn the_steps_of_a_run_parse_each_file_once() -> Result<(), String> {
    let core = kept(
        "import app.api\nimport app.reg\n\n\ndef f(n):\n    return n\n\n\nclass Shop:\n    def is_open(self):\n        return True\n",
    );
    let sources: HashMap<PathBuf, String> = [
        ("app/__init__.py", kept("from . import api\n")),
        ("app/core.py", core),
        ("app/api.py", kept("from app.core import f\nY = 1\n")),
        (
            "app/reg.py",
            kept("from app.core import f\nREG = {\"f\": f}\n"),
        ),
    ]
    .into_iter()
    .map(|(file, source)| (PathBuf::from(file), source))
    .collect();
    let mut files: Vec<PathBuf> = sources.keys().cloned().collect();
    files.sort();
    let mut owners = Vec::new();
    for file in &files {
        owners.extend(extract_owners(file, &sources[file]));
    }
    let read = |file: &Path| sources.get(file).map(String::as_str);
    let core = Path::new("app/core.py");

    let _run = RunTrees::begin();
    let trees = active()?;
    let mut asked_before = 0;
    let mut asked_by = |step: &str| {
        let asked = trees.asked.load(Ordering::Relaxed);
        assert!(asked > asked_before, "{step} did not ask the run's store");
        asked_before = asked;
    };
    apply_package_reexports(&mut owners, read, &|_| None, None, &files);
    asked_by("re-exports");
    mark_replaced_method_owners(&mut owners, |file| file == core, read);
    asked_by("replaced methods");
    mark_repair_blocked_by_runtime_rewrite(&mut owners, |file| file == core, &read);
    asked_by("runtime rewrites");
    assert_eq!(trees.parsed.load(Ordering::Relaxed), files.len());
    // The steps did follow the files.
    let f = owners
        .iter()
        .find(|owner| owner.name == "f")
        .ok_or("no owner `f`")?;
    assert!(f.reexport_modules.iter().any(|module| module == "app.api"));
    Ok(())
}
