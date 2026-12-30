#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::{MENTION_READS, Mentions, Modules, is_test_file, mark_other_uses, used_otherwise};
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::language::python::admission::mentions_word;
use crate::analysis::language::python::module_parse::uncached_module_parses;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const F: &str = "def f(n):\n    return n\n";

/// Whether `source` at `file` uses `f` of `owner_file` otherwise, beside the
/// other `files` of the workspace.
fn otherwise_beside(
    (owner_file, files): (&str, &[(&str, &str)]),
    file: &str,
    source: &str,
    raises_are_read: bool,
) -> Result<bool, String> {
    let mut sources: HashMap<PathBuf, String> = files
        .iter()
        .map(|(file, source)| (PathBuf::from(file), (*source).to_string()))
        .collect();
    sources.insert(PathBuf::from(owner_file), F.to_string());
    sources.insert(PathBuf::from(file), source.to_string());
    let owners = extract_owners(Path::new(owner_file), F);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "f")
        .ok_or("the owner file must define f")?;
    let file = Path::new(file);
    // A run reads tests from test files only.
    let tests = if is_test_file(file) {
        extract_tests(file, source)
    } else {
        Vec::new()
    };
    let names: HashSet<&str> = tests.iter().map(|test| test.name.as_str()).collect();
    Ok(used_otherwise(
        file,
        source,
        owner,
        &tests,
        Some(&names).filter(|names| !names.is_empty()),
        &Modules::of(&sources),
        raises_are_read,
    ))
}

/// [`otherwise_beside`] with `f` in the module the source imports.
fn otherwise(file: &str, source: &str) -> Result<bool, String> {
    otherwise_with(file, source, false)
}

fn otherwise_with(file: &str, source: &str, raises_are_read: bool) -> Result<bool, String> {
    let owner_file = if source.contains("pkg.core") {
        "pkg/core.py"
    } else if source.contains("core") {
        "core.py"
    } else {
        "lib.py"
    };
    otherwise_beside((owner_file, &[]), file, source, raises_are_read)
}

#[test]
fn a_function_handed_on_is_used_otherwise() -> Result<(), String> {
    for source in [
        "from lib import f\nREG = {\"f\": f}\n",
        "from lib import f\n\ndef run(n, fn=f):\n    return fn(n)\n",
        "from lib import f\n\ndef run(ns):\n    return list(map(f, ns))\n",
        "import core\n\ndef run(ns):\n    return list(map(core.f, ns))\n",
        "from lib import f as go\n",
        "from lib import f\n\nclass Box:\n    @property\n    def low(self):\n        return f(0)\n",
        "from lib import f\n\ndef make():\n    def inner(n):\n        return f(n)\n    return inner\n",
        "from lib import f\n\ndef make():\n    return lambda n: f(n)\n",
        "from lib import f\nLOW = f(0)\n",
        "from lib import f\n\nclass Box:\n    def low(self):\n        return f(0)\n",
        "import pkg.core\n\nCALLS = [pkg.core.f]\n",
        "import pkg.core\nLOW = pkg.core.f(0)\n",
        "import pkg.core\n\ndef run(n):\n    return pkg.core.f(n)\n",
        "import core\n\ndef run(n):\n    return getattr(core, \"f\")(n)\n",
        "from core import *\n\ndef run(n):\n    return globals()[\"f\"](n)\n",
        "from lib import f\n\n@f\ndef run():\n    pass\n",
        "from lib import f\n\ndef test_low():\n    assert f(0)\n",
        "def broken(:\n    f\n",
    ] {
        assert!(otherwise("other.py", source)?, "{source}");
    }
    Ok(())
}

#[test]
fn a_plain_import_or_call_is_followed() -> Result<(), String> {
    for source in [
        "from lib import f\n__all__ = [\"f\"]\n",
        "from lib import f\n\ndef run(n):\n    return f(n - 1)\n",
        "import core\n\ndef run(n):\n    return core.f(n)\n",
        "# f\n\nclass Box:\n    def low(self):\n        return self.f\n",
        "def run(f):\n    return map(f, [1])\n",
    ] {
        assert!(!otherwise("other.py", source)?, "{source}");
    }
    Ok(())
}

#[test]
fn a_test_file_that_holds_the_function_may_call_it_by_another_name() -> Result<(), String> {
    let import = "import pytest\nfrom lib import f\n\n\n";
    for (source, wanted) in [
        (
            "@pytest.mark.parametrize(\"g\", [f])\ndef test_f(g):\n    assert g(0) == 1\n",
            true,
        ),
        ("G = f\n\n\ndef test_f():\n    assert G(0) == 1\n", true),
        (
            "def test_f():\n    for g in (f,):\n        assert g(0) == 1\n",
            true,
        ),
        ("def test_f():\n    assert vars(lib)[\"f\"](0) == 1\n", true),
        (
            "def test_f():\n    assert import_module(\"lib\").f(0) == 1\n",
            true,
        ),
        ("def test_f():\n    assert f(0) == 1\n", false),
    ] {
        let source = format!("{import}{source}");
        assert_eq!(otherwise("tests/test_f.py", &source)?, wanted, "{source}");
    }
    // Another file's own `f`.
    let own = "def test_g():\n    f = 3\n    assert f == 3\n";
    assert!(!otherwise("tests/test_g.py", own)?);
    Ok(())
}

/// `raises(Error, f, ...)` hands the function only to pytest, which one rule
/// may rely on. The others keep every such use.
#[test]
fn a_raises_call_is_a_use_unless_the_rule_reads_it() -> Result<(), String> {
    let import = "import pytest\nfrom lib import f\n\n\n";
    for (source, wanted) in [
        // The callable form of `raises` hands the function only to pytest.
        (
            "def test_f():\n    pytest.raises(TypeError, f, 'a')\n    assert f(0) == 1\n",
            false,
        ),
        // Without a direct call the file may be related to no test.
        (
            "def test_f():\n    pytest.raises(TypeError, f, 'a')\n",
            true,
        ),
        (
            "def test_f():\n    pytest.raises(TypeError, f, f)\n    assert f(0) == 1\n",
            true,
        ),
        (
            "def test_f():\n    [pytest.raises(TypeError, f, 'a')]\n    assert f(0) == 1\n",
            true,
        ),
        // A nested function, or code that never runs, relates the test to nothing.
        (
            "def test_r():\n    def go():\n        pytest.raises(TypeError, f, 'a')\n    go()\n\n\ndef test_f():\n    assert f(0) == 1\n",
            true,
        ),
        (
            "def test_r():\n    class Box:\n        def go(self):\n            pytest.raises(TypeError, f, 'a')\n    Box().go()\n\n\ndef test_f():\n    assert f(0) == 1\n",
            true,
        ),
        (
            "def test_r():\n    pytest.skip('x')\n    pytest.raises(TypeError, f, 'a')\n\n\ndef test_f():\n    assert f(0) == 1\n",
            true,
        ),
        (
            "def test_r():\n    if False:\n        pytest.raises(TypeError, f, 'a')\n\n\ndef test_f():\n    assert f(0) == 1\n",
            true,
        ),
        (
            "def test_r():\n    return\n    pytest.raises(TypeError, f, 'a')\n\n\ndef test_f():\n    assert f(0) == 1\n",
            true,
        ),
        (
            "def chk():\n    pytest.raises(TypeError, f, 'a')\n\n\ndef test_f():\n    chk()\n    assert f(0) == 1\n",
            true,
        ),
    ] {
        let source = format!("{import}{source}");
        let file = "tests/test_f.py";
        assert_eq!(otherwise_with(file, &source, true)?, wanted, "{source}");
        assert!(otherwise(file, &source)?, "{source}");
    }
    Ok(())
}

#[test]
fn a_test_nobody_collects_may_run_in_a_subclass() -> Result<(), String> {
    let file = "tests/test_base.py";
    let source = "from lib import f\n\n\nclass Base:\n    def test_low(self):\n        assert f(0)\n\n\ndef test_f():\n    assert f(1)\n";
    assert!(otherwise(file, source)?);
    let collected = source.replace("class Base", "class TestBase");
    assert!(!otherwise(file, &collected)?);
    Ok(())
}

#[test]
fn a_helper_file_without_tests_calls_the_function_for_other_files() -> Result<(), String> {
    for (source, wanted) in [
        (
            "from lib import f\n\n\ndef chk(n):\n    return f(n)\n",
            true,
        ),
        ("import lib\n\n\ndef chk(n):\n    return lib.f(n)\n", true),
        (
            "from lib import f\n\n\nclass Base:\n    def chk(self, n):\n        assert f(n)\n",
            true,
        ),
        // The file's own `f`, and a file that only imports the function.
        (
            "def f(n):\n    return n\n\n\ndef chk(n):\n    return f(n)\n",
            false,
        ),
        ("from lib import f\n", false),
        // Under a name that the tests of other files import.
        ("from lib import f as go\n", true),
    ] {
        assert_eq!(otherwise("tests/util.py", source)?, wanted, "{source}");
    }
    Ok(())
}

#[test]
fn a_name_a_test_file_gives_the_function_counts_as_the_function() -> Result<(), String> {
    for (body, wanted) in [
        ("    assert list(map(go, [0])) == [1]\n", true),
        ("    g = go\n    assert g(0) == 1\n", true),
        // The rows read a call under the other name.
        ("    assert go(0) == 1\n", false),
    ] {
        let source = format!("from lib import f as go\n\n\ndef test_f():\n{body}");
        assert_eq!(otherwise("tests/test_f.py", &source)?, wanted, "{source}");
    }
    let table = "import pytest\nfrom lib import f as go\n\n\n@pytest.mark.parametrize(\"g\", [go])\ndef test_f(g):\n    assert g(0) == 1\n";
    assert!(otherwise("tests/test_f.py", table)?);
    Ok(())
}

#[test]
fn another_modules_function_of_the_same_name_is_no_use() -> Result<(), String> {
    let other = ("other.py", F);
    let package = ("pkg/__init__.py", "from core import f\n");
    let aliased = "import f as go\n";
    let table = "import f\n\nREG = [f]\n";
    for (files, module, wanted) in [
        (vec![other], "other", false),
        (vec![], "numpy", false),
        (vec![], "core", true),
        // The package hands the function on, or a namesake of it.
        (vec![package], "pkg", true),
        (
            vec![("pkg/__init__.py", "from core import *\n")],
            "pkg",
            true,
        ),
        (
            vec![
                ("pkg/__init__.py", "from .other import f\n"),
                ("pkg/other.py", F),
            ],
            "pkg",
            false,
        ),
        (
            vec![
                ("pkg/__init__.py", "from .loop import f\n"),
                ("pkg/loop.py", "from pkg import f\n"),
            ],
            "pkg",
            false,
        ),
    ] {
        for rest in [aliased, table] {
            let source = format!("from {module} {rest}");
            assert_eq!(
                otherwise_beside(("core.py", &files), "report.py", &source, false)?,
                wanted,
                "{source} beside {files:?}"
            );
        }
    }
    // The file's own `f`.
    let own = "def f(n):\n    return n\n\n\nREG = [f]\n";
    assert!(!otherwise("report.py", own)?);
    Ok(())
}

fn line_at(line: usize) -> ChangedLine {
    ChangedLine {
        line,
        text: "    return 1".to_string(),
        new_side_line: line,
    }
}

/// Names of the functions of `lib.py` marked after a change of its `added`
/// and `removed` lines.
fn marked(
    lib: &str,
    rest: &[(String, String)],
    (added, removed): (&[usize], &[usize]),
) -> Vec<String> {
    let file = PathBuf::from("lib.py");
    let mut sources: HashMap<PathBuf, String> = rest
        .iter()
        .map(|(file, source)| (PathBuf::from(file), source.clone()))
        .collect();
    sources.insert(file.clone(), lib.to_string());
    let changed = ChangedFile {
        path: file.clone(),
        added_lines: added.iter().copied().map(line_at).collect(),
        removed_lines: removed.iter().copied().map(line_at).collect(),
    };
    let mut owners = extract_owners(&file, lib);
    mark_other_uses(&mut owners, std::iter::once(&changed), &sources, &[]);
    owners
        .iter()
        .filter(|owner| owner.used_otherwise)
        .map(|owner| owner.name.clone())
        .collect()
}

/// More modules than the parse memo holds, and many changed functions they
/// all mention: each module is parsed about once, not once a function
/// (#21962).
#[test]
fn many_functions_read_a_large_workspace_once() -> Result<(), String> {
    let names: Vec<String> = (0..12).map(|at| format!("job{at}")).collect();
    let lib: String = names
        .iter()
        .map(|name| format!("def {name}(n):\n    return n\n"))
        .collect();
    let words = names.join(" ");
    let mut rest: Vec<(String, String)> = (0..300)
        .map(|at| {
            (
                format!("m{at}.py"),
                format!("# {words}\ndef own{at}(a):\n    return a\n"),
            )
        })
        .collect();
    rest.push((
        "table.py".to_string(),
        "from lib import job3\nTABLE = [job3]\n".to_string(),
    ));
    let lines: Vec<usize> = (1..=lib.lines().count()).collect();
    // The files are parsed on the pool's workers and counted per thread, so
    // one worker sees them all.
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .map_err(|error| format!("start a pool of one worker: {error}"))?;
    let (names, parses) = pool.install(|| {
        let before = uncached_module_parses();
        let names = marked(&lib, &rest, (&lines, &[]));
        (names, uncached_module_parses() - before)
    });
    assert_eq!(names, ["job3"]);
    assert!(
        (300..=310).contains(&parses),
        "302 files for 12 functions took {parses} parses"
    );
    Ok(())
}

/// A function is asked about where a finding can belong to it: it holds a
/// changed line, or a removed line stood just below its end.
#[test]
fn only_a_function_with_changed_lines_is_asked_about() {
    let lib =
        "@wrap\ndef one(n):\n    return n\n\n\ndef two(n):\n    return n\n\n# end\nLIMIT = 3\n";
    let rest = [(
        "table.py".to_string(),
        "from lib import one, two\nTABLE = [one, two]\n".to_string(),
    )];
    let none: &[usize] = &[];
    let both: &[&str] = &["one", "two"];
    for (added, removed, wanted) in [
        (&[3][..], none, &both[..1]),
        (&[1], none, &both[..1]),
        (&[7], none, &both[1..]),
        (&[3, 7], none, both),
        (&[10], none, &[]),
        (none, &[3], &both[..1]),
        // The end of `one`, then the end of `two` across a comment.
        (none, &[4], &both[..1]),
        (none, &[10], &both[1..]),
        (none, &[7], both),
        (none, none, &[]),
    ] {
        assert_eq!(
            marked(lib, &rest, (added, removed)),
            wanted,
            "added {added:?}, removed {removed:?}"
        );
    }
}

/// One read of each file finds what a search per name finds.
#[test]
fn mentions_agree_with_a_search_per_name() {
    let names = HashSet::from(["f", "go", "_f", "caf\u{e9}", "cafe\u{301}"]);
    let texts = [
        "f(1)",
        "ff f_ _f 1f",
        "x.go",
        "f\u{e9} caf\u{e9}",
        "cafe\u{301}()",
        "cafe\u{301}s",
        "",
        "# go,f",
    ];
    let sources: HashMap<PathBuf, String> = texts
        .iter()
        .enumerate()
        .map(|(index, text)| (PathBuf::from(format!("m{index}.py")), (*text).to_string()))
        .collect();
    let mentions = Mentions::of(&names, &sources);
    for name in &names {
        let mut found: Vec<&Path> = mentions.naming(name).collect();
        let mut expected: Vec<&Path> = sources
            .iter()
            .filter(|(_, source)| mentions_word(source, name))
            .map(|(file, _)| file.as_path())
            .collect();
        found.sort_unstable();
        expected.sort_unstable();
        assert!(!expected.is_empty(), "{name}");
        assert_eq!(found, expected, "{name}");
    }
}

/// A changed file with many functions reads each workspace file once.
#[test]
fn many_functions_read_each_file_once() {
    let core =
        "def f(n):\n    return n\n\n\ndef g(n):\n    return n\n\n\ndef h(n):\n    return n\n";
    let sources: HashMap<PathBuf, String> = [
        ("core.py", core),
        ("reg.py", "from core import g\nREG = {\"g\": g}\n"),
        (
            "app.py",
            "from core import f\n\n\ndef run():\n    return f(1)\n",
        ),
    ]
    .into_iter()
    .map(|(file, source)| (PathBuf::from(file), source.to_string()))
    .collect();
    let mut owners = extract_owners(Path::new("core.py"), core);
    let before = MENTION_READS.with(std::cell::Cell::get);
    let parses_before = uncached_module_parses();
    let changed = ChangedFile {
        path: PathBuf::from("core.py"),
        added_lines: (1..=core.lines().count()).map(line_at).collect(),
        removed_lines: Vec::new(),
    };
    mark_other_uses(&mut owners, std::iter::once(&changed), &sources, &[]);
    assert_eq!(
        MENTION_READS.with(std::cell::Cell::get) - before,
        sources.len()
    );
    // The files are parsed on the workers, not one after another here.
    assert_eq!(uncached_module_parses(), parses_before);
    let used: Vec<&str> = owners
        .iter()
        .filter(|owner| owner.used_otherwise)
        .map(|owner| owner.name.as_str())
        .collect();
    assert_eq!(used, ["g"]);
}
