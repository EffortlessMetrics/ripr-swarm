#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::super::owners_tests::{extract_owners, extract_tests};
use super::sole_element_index;
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

/// Reads the edit of the one line of `source` that holds `EDIT`.
fn read(source: &str, old: &str, new: &str) -> Result<Option<String>, String> {
    let source = source.replace("EDIT", new);
    let (line, new_line) = source
        .lines()
        .enumerate()
        .find(|(_, text)| text.contains(new))
        .ok_or("the edited line must be in the source")?;
    let old_line = new_line.replace(new, old);
    Ok(sole_element_index(&old_line, new_line, line + 1, &source))
}

#[test]
fn the_index_of_a_one_element_list_reads_the_same_element() -> Result<(), String> {
    for source in [
        "def f(items):\n    names = [str(i) for i in items]\n    if len(names) == 1:\n        return EDIT\n    return None\n",
        "def f(items):\n    names: list[str] = []\n    for i in items:\n        names.append(i)\n    if 1 == len(names):\n        return EDIT\n    return None\n",
        "class Page:\n    def f(self, items):\n        names = [i for i in items]\n        if self.on and len(names) == 1:\n            # the only one\n            self.out.update(EDIT)\n        return self.out\n",
        "def f(items):\n    names = [i for i in items]\n    if not names:\n        return None\n    elif len(names) == 1:\n        out = wrap(\n            EDIT,\n            deep=True,\n        )\n        return out\n    return names\n",
        "def f(items):\n    names = [i for i in items]\n    if names.sort() is None and len(names) == 1 and items and not items == 3:\n        return EDIT\n",
        "def outer(items):\n    def f():\n        names = [i for i in items]\n        if len(names) == 1:\n            return EDIT\n        return None\n    return f()\n",
    ] {
        for (old, new) in [
            ("names[0]", "names[-1]"),
            ("names[-1]", "names[0]"),
            ("names[0]", "names[ -1]"),
        ] {
            assert_eq!(
                read(source, old, new)?.as_deref(),
                Some("names"),
                "{old} -> {new}\n{source}"
            );
        }
    }
    Ok(())
}

#[test]
fn an_index_that_may_read_another_element_is_left_alone() -> Result<(), String> {
    for source in [
        // Another length, or no length.
        "def f(items):\n    names = [i for i in items]\n    if len(names) == 2:\n        return EDIT\n",
        "def f(items):\n    names = [i for i in items]\n    if len(names) >= 1:\n        return EDIT\n",
        "def f(items):\n    names = [i for i in items]\n    if len(items) == 1:\n        return EDIT\n",
        "def f(items):\n    names = [i for i in items]\n    if len(names) == 1 or items:\n        return EDIT\n",
        "def f(items):\n    names = [i for i in items]\n    if len(names) == 1:\n        return None\n    else:\n        return EDIT\n",
        "def f(items):\n    names = [i for i in items]\n    return EDIT\n",
        // Not a list the function builds.
        "def f(names):\n    if len(names) == 1:\n        return EDIT\n",
        "def f(items):\n    names = {i: i for i in items}\n    if len(names) == 1:\n        return EDIT\n",
        "def f(items):\n    names = load(items)\n    if len(names) == 1:\n        return EDIT\n",
        "names = []\n\n\ndef f(items):\n    if len(names) == 1:\n        return EDIT\n",
        // A second binding, or another scope that can change the list.
        "def f(items):\n    names = [i for i in items]\n    if items:\n        names = load(items)\n    if len(names) == 1:\n        return EDIT\n",
        "def f(items):\n    names = [i for i in items]\n    def grow():\n        names.append(1)\n    if len(names) == 1:\n        return EDIT\n",
        "def f(items):\n    names = [i for i in items]\n    grow = lambda: names.append(1)\n    if len(names) == 1:\n        return EDIT\n",
        "def f(items):\n    global names\n    names = [i for i in items]\n    if len(names) == 1:\n        return EDIT\n",
        // The list may change between the guard and the read.
        "def f(items):\n    names = [i for i in items]\n    if len(names) == 1:\n        names.append(2)\n        return EDIT\n",
        "def f(items):\n    names = [i for i in items]\n    if len(names) == 1:\n        return (names.append(2), EDIT)\n",
        "def f(items):\n    names = [i for i in items]\n    seen = names\n    if len(names) == 1:\n        return (seen.append(2), EDIT)\n",
        "def f(items):\n    names = [i for i in items]\n    seen = names\n    if len(names) == 1:\n        return EDIT if seen.append(2) is None else 0\n",
        // A condition after the length test may change it too.
        "def f(items):\n    names = [i for i in items]\n    if len(names) == 1 and names.append(2) is None:\n        return EDIT\n",
        "def f(items):\n    names = [i for i in items]\n    seen = names\n    if len(names) == 1 and seen.append(2) is None:\n        return EDIT\n",
        "def f(items):\n    names = [i for i in items]\n    if (len(names) == 1 and items) and names.append(2) is None:\n        return EDIT\n",
        // A store, not a read.
        "def f(items):\n    names = [i for i in items]\n    if len(names) == 1:\n        EDIT = 3\n    return names\n",
        // Another `len`.
        "def f(items, len=lambda q: 1):\n    names = [i for i in items]\n    if len(names) == 1:\n        return EDIT\n",
        "def f(items):\n    len = lambda q: 1\n    names = [i for i in items]\n    if len(names) == 1:\n        return EDIT\n",
        "def f(items):\n    def len(q): return 1\n    names = [i for i in items]\n    if len(names) == 1:\n        return EDIT\n",
        "def f(items):\n    names = [i for i in items]\n    for len in [lambda q: 1]:\n        if len(names) == 1:\n            return EDIT\n",
        "def len(x):\n    return 1\n\n\ndef f(items):\n    names = [i for i in items]\n    if len(names) == 1:\n        return EDIT\n",
    ] {
        assert_eq!(read(source, "names[0]", "names[-1]")?, None, "{source}");
    }
    Ok(())
}

#[test]
fn an_edit_of_anything_else_is_left_alone() -> Result<(), String> {
    let source = "def f(items):\n    names = [i for i in items]\n    if len(names) == 1:\n        return EDIT\n    return None\n";
    for (old, new) in [
        ("names[0]", "names[-2]"),
        ("names[0]", "names[1]"),
        ("names[1]", "names[-1]"),
        ("names[0] + 1", "names[-1]"),
        ("names[0]", "names[-1] + 1"),
        ("items[0]", "items[-1]"),
        ("names[0]", "names[-1:]"),
    ] {
        assert_eq!(read(source, old, new)?, None, "{old} -> {new}");
    }
    Ok(())
}

fn classify(length: usize) -> Result<Finding, String> {
    let source = format!(
        "def join(items):\n    names = [str(i) for i in items]\n    if len(names) == {length}:\n        return names[-1]\n    return \", \".join(names)\n"
    );
    let owners = extract_owners(Path::new("src/m.py"), &source);
    let tests = extract_tests(
        Path::new("tests/test_m.py"),
        "from src.m import join\n\n\ndef test_join():\n    assert join([7]) == \"7\"\n    assert join([7, 8]) == \"7\"\n",
    );
    classify_change_with_context(
        Path::new("src/m.py"),
        4,
        "        return names[-1]",
        Some("        return names[0]"),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(&source),
    )
    .ok_or_else(|| "the changed return must produce a finding".to_string())
}

#[test]
fn the_edit_earns_no_credit_and_asks_for_no_test() -> Result<(), String> {
    let finding = classify(1)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(
        finding
            .missing
            .iter()
            .any(|text| text.contains("read the same element")),
        "{:?}",
        finding.missing
    );
    // Control: with two elements the index matters.
    assert_eq!(classify(2)?.class, ExposureClass::Exposed);
    Ok(())
}
