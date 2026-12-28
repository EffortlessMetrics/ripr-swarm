#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #20251: which renames of a private Python name are established.

use super::super::super::private_rename::tests::line_by_line_diff;
use super::super::bounded_read::{CappedReadError, CappedWorkspaceSources};
use super::*;
use crate::analysis::diff::reconstruct_old_source;

/// Lines read as rename-only when `before` has `from` respelled to `to`
/// throughout. `others` are the workspace's other Python files.
fn renamed(before: &str, from: &str, to: &str, others: &[(&str, &str)]) -> BTreeSet<usize> {
    let after = before.replace(from, to);
    lines(before, &after, others, Vec::new())
}

fn lines(
    before: &str,
    after: &str,
    others: &[(&str, &str)],
    limits: Vec<(std::path::PathBuf, CappedReadError)>,
) -> BTreeSet<usize> {
    lines_under(Path::new("no-such-root"), before, after, others, limits)
}

fn lines_under(
    root: &Path,
    before: &str,
    after: &str,
    others: &[(&str, &str)],
    limits: Vec<(std::path::PathBuf, CappedReadError)>,
) -> BTreeSet<usize> {
    let changed = line_by_line_diff("pkg/mod.py", before, after);
    let mut sources = others
        .iter()
        .map(|(path, text)| ((*path).into(), (*text).to_owned()))
        .collect::<std::collections::HashMap<std::path::PathBuf, String>>();
    sources.insert(changed.path.clone(), after.to_owned());
    let workspace = CappedWorkspaceSources {
        sources,
        limits,
        io_failures: Vec::new(),
        consumed: Default::default(),
    };
    let old = reconstruct_old_source(after, &changed);
    assert!(old.is_some(), "{before}");
    private_rename_lines(
        root,
        &changed,
        &changed.aligned_counterparts(),
        &workspace,
        old.as_deref(),
    )
}

const CALLED: &str = "\
def _old(value):
    return value + 1


def use(value):
    if _old(value):
        return _old(value) * _old(2)
    return 0
";

/// #22323: adjacent literals that join into a longer word must not block rename.
#[test]
fn adjacent_strings_that_only_substring_the_name_are_rename_only() {
    let before = "\
_old = 10
T = ('see user_'
     'older entries')
def use(v):
    return v > _old
";
    assert_eq!(renamed(before, "_old", "_new", &[]), BTreeSet::from([1, 5]));
    let before_it = "\
_it = 3
Q = 'SELECT max_' 'items FROM t'
def pick(v):
    return v + _it
";
    assert_eq!(
        renamed(before_it, "_it", "_new", &[]),
        BTreeSet::from([1, 4])
    );
}

/// A non-ASCII name inside an f-string in a parameter annotation or type alias
/// still keeps the rename probed (#22323 item 2).
#[test]
fn non_ascii_in_read_annotation_surfaces_stays_probed() {
    let before = "\
_old = 1

def h(a: f'{_\u{fb01}ld}'):
    return _old
";
    assert!(renamed(before, "_old", "_new", &[]).is_empty());
    let before_type = "\
_old = 1
type Row = f'{_\u{fb01}ld}'
x = _old
";
    assert!(renamed(&before_type, "_old", "_new", &[]).is_empty());
}

#[test]
fn a_private_function_and_its_calls_are_rename_only() {
    assert_eq!(
        renamed(CALLED, "_old", "_new", &[]),
        BTreeSet::from([1, 6, 7])
    );
}

#[test]
fn a_private_constant_and_its_reads_are_rename_only() {
    let before =
        "_OLD = {'a': 1}\n\n\ndef use(key):\n    return _OLD[key] if key in _OLD else len(_OLD)\n";
    assert_eq!(renamed(before, "_OLD", "_NEW", &[]), BTreeSet::from([1, 5]));
}

/// A default, a type hint and an f-string's `{..}` read the name's value,
/// not its spelling.
#[test]
fn reads_in_headers_and_f_strings_are_rename_only() {
    let before = "\
_old = 1
def use(a=_old, b=(_old, 2), *c: _old):
    return f'{_old!r:>{_old}} {len(str(_old))}'
def _fmt(value):
    return f'{value}'
text = f'{_fmt(1)} and {_fmt(2)}'
key = sorted([2], key=lambda n: n + _old)
";
    assert_eq!(
        renamed(before, "_old", "_new", &[]),
        BTreeSet::from([1, 2, 3, 7])
    );
    assert_eq!(
        renamed(before, "_fmt", "_show", &[]),
        BTreeSet::from([4, 6])
    );
}

#[test]
fn annotated_constants_and_operators_are_rename_only() {
    let before = "_old: int = 2\nx = 3 * _old ** _old\ny = getattr(x, 'real', f(*_old))\n";
    assert_eq!(
        renamed(before, "_old", "_new", &[]),
        BTreeSet::from([1, 2, 3])
    );
}

/// The import alone hides nothing: only an annotation keeps its text.
#[test]
fn reads_beside_postponed_annotations_are_rename_only() {
    let before = "\
from __future__ import annotations
_old = 1
def use(v: int = _old) -> int:
    return v + _old
PAIR = ('_', 'old')
TEXT = 'a' f'{_old}' 'b' f'{_old}'
";
    assert_eq!(
        renamed(before, "_old", "_new", &[]),
        BTreeSet::from([2, 3, 4, 6])
    );
}

/// The link may lead to a pipe or a device, so it is not opened.
#[cfg(unix)]
#[test]
fn a_symlinked_stub_stays_probed_unread() -> Result<(), String> {
    let root = tempfile::tempdir().map_err(|error| error.to_string())?;
    let plain = root.path().join("other.pyi");
    std::fs::write(&plain, "x: int\n").map_err(|error| error.to_string())?;
    let file = Path::new("mod.py");
    assert!(!named_beside_the_code(root.path(), file, "_old"));
    std::os::unix::fs::symlink(&plain, root.path().join("mod.pyi"))
        .map_err(|error| error.to_string())?;
    assert!(named_beside_the_code(root.path(), file, "_old"));
    Ok(())
}

/// An installed script or a stub names the function outside any `.py` file.
#[test]
fn a_name_in_packaging_or_a_stub_stays_probed() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-private-rename-{}", std::process::id()));
    let package = root.join("pkg");
    std::fs::create_dir_all(&package).map_err(|error| error.to_string())?;
    let file = Path::new("pkg/mod.py");
    let mut read = vec![named_beside_the_code(&root, file, "_old")];
    for (path, text) in [
        (
            "pyproject.toml",
            "[project.scripts]\nx = \"pkg.mod:_old\"\n",
        ),
        ("pkg/mod.pyi", "def _old() -> int: ...\n"),
    ] {
        std::fs::write(root.join(path), text).map_err(|error| error.to_string())?;
        read.push(named_beside_the_code(&root, file, "_old"));
        read.push(named_beside_the_code(&root, file, "_other"));
        let after = CALLED.replace("_old", "_new");
        read.push(!lines_under(&root, CALLED, &after, &[], Vec::new()).is_empty());
        std::fs::remove_file(root.join(path)).map_err(|error| error.to_string())?;
    }
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    assert_eq!(read, [false, true, false, false, true, false, false]);
    Ok(())
}

/// A line that also changes something else keeps its probe, and does not
/// stop the others from being read as the rename they are.
#[test]
fn a_line_that_changes_more_than_the_name_stays_probed() {
    let after = CALLED
        .replace("_old", "_new")
        .replace("* _new(2)", "* _new(3)");
    assert_eq!(
        lines(CALLED, &after, &[], Vec::new()),
        BTreeSet::from([1, 6])
    );
    // A changed default sits on the declaration line, so nothing proves the
    // rename there.
    let after = CALLED
        .replace("_old", "_new")
        .replace("(value):\n    return value", "(value=1):\n    return value");
    assert!(lines(CALLED, &after, &[], Vec::new()).is_empty());
}

#[test]
fn a_name_whose_spelling_may_be_read_stays_probed() {
    let cases = [
        (
            "a decorated function",
            "@register\ndef _old():\n    return 1\n\n\nx = _old()\n",
        ),
        ("a class", "class _old:\n    pass\n\n\nx = _old()\n"),
        (
            "a function passed as a value",
            "def _old(v):\n    return v\n\n\nx = map(_old, [1])\n",
        ),
        (
            "an attribute",
            "_old = 1\n\n\ndef use(o):\n    return o._old + _old\n",
        ),
        (
            "a keyword argument",
            "_old = 1\n\n\ndef use(f):\n    return f(_old=_old)\n",
        ),
        (
            "a parameter",
            "_old = 1\n\n\ndef use(_old):\n    return _old\n",
        ),
        (
            "a parameter with a default",
            "_old = 1\n\n\ndef use(a, _old=2):\n    return _old\n",
        ),
        ("a lambda parameter", "_old = 1\nf = lambda _old: _old\n"),
        (
            "a later parameter",
            "_old = 1\n\n\ndef use(a, *, _old):\n    return _old\n",
        ),
        (
            "a later lambda parameter",
            "_old = 1\nf = lambda a, _old: _old\n",
        ),
        (
            "a function passed to an f-string",
            "def _old():\n    return 1\n\n\nx = f'{_old}' + _old()\n",
        ),
        (
            "a keyword inside an f-string",
            "_old = 1\nx = f'{g(_old=_old)}'\n",
        ),
        (
            "__name__ inside an f-string",
            "def _old():\n    return 1\n\n\nx = _old()\ny = f'{h.__name__}'\n",
        ),
        ("a string", "_old = 1\n__all__ = ['_old']\nx = _old\n"),
        (
            "strings that join into the name",
            "_old = 1\n__all__ = ['_' 'old']\nx = _old\n",
        ),
        (
            "escaped adjacent strings that join into the name",
            "_old = 1\n__all__ = ('\\n_' 'old').split()\nx = _old\n",
        ),
        (
            "strings that join over a comment in a lambda default",
            "_old = 1\nf = lambda a=(\n    '_'  # half\n    'old'\n): a\nx = _old\n",
        ),
        (
            "an f-string that joins in a guard",
            "_old = 1\nmatch _old:\n    case x if x == '_' f'old':\n        pass\n",
        ),
        (
            "strings that join in a pattern",
            "_old = 1\nmatch _old:\n    case '_' 'old':\n        pass\n",
        ),
        (
            "an identifier Python normalizes inside an f-string",
            "_old = 1\nx = _old\ny = f'{_\u{fb01}x}'\n",
        ),
        (
            "a postponed parameter annotation",
            "from __future__ import annotations\n_old = int\n\n\ndef use(v: _old):\n    return _old(v)\n",
        ),
        (
            "a postponed return annotation",
            "from __future__ import annotations\n_old = int\n\n\nasync def use(v) -> list[_old]:\n    return _old(v)\n",
        ),
        (
            "a postponed star annotation",
            "from __future__ import annotations\n_old = int\n\n\ndef use(*v: _old):\n    return _old(v)\n",
        ),
        (
            "a postponed field annotation",
            "from __future__ import annotations\n_old = int\n\n\nclass Row:\n    v: _old = _old(1)\n",
        ),
        (
            "an identifier Python normalizes",
            "_old = 1\nx = _old\ny = _\u{fb01}x\n",
        ),
        ("an f-string", "_old = 1\nx = f'{_old=}'\n"),
        ("an f-string after a word", "_old = 1\nx = f'v{_old=}'\n"),
        ("a joined f-string", "_old = 1\nx = 'a' f'{_old=}' 'b'\n"),
        ("globals()", "_old = 1\nx = _old\ny = globals()\n"),
        (
            "a computed getattr",
            "def _old():\n    return 1\n\n\nx = getattr(me, '_' + name)()\n",
        ),
        (
            "an f-string getattr",
            "_old = 1\nx = getattr(me, f'_{name}')\n",
        ),
        ("getattr passed along", "_old = 1\nx = map(getattr, a, b)\n"),
        ("a star import", "_old = 1\nfrom m import *\nx = _old\n"),
        ("a function's globals", "_old = 1\nx = f.__globals__[n]\n"),
        ("a frame's globals", "_old = 1\nx = f.f_globals[n]\n"),
        (
            "a module's __dict__",
            "_old = 1\nx = me.__dict__['_' + name]\n",
        ),
        (
            "star parameters",
            "_old = 1\n\n\ndef use(*_old):\n    return _old\n",
        ),
        ("eval", "_old = 1\nx = _old\ny = eval(z)\n"),
        (
            "__name__ of a function",
            "def _old():\n    return 1\n\n\nx = _old() + f.__name__\n",
        ),
        ("two bindings", "_old = 1\n_old = 2\nx = _old\n"),
        (
            "a loop variable",
            "_old = 1\nfor _old in items:\n    print(_old)\n",
        ),
        ("an imported name", "from m import _old\nx = _old\n"),
        (
            "an import on an `if` line",
            "_old = 1\nif fast: from m import _old\nx = _old\n",
        ),
        (
            "an import on a `try` line",
            "_old = 1\ntry: from m import a, _old\nexcept E: pass\nx = _old\n",
        ),
        (
            "an imported module on an `if` line",
            "_old = 1\nif fast: from _old import a\nx = _old\n",
        ),
        (
            "a function its own file never uses",
            "def _old():\n    return 1\n",
        ),
        ("a value its own file never uses", "_old = 1\n"),
        (
            "a global statement",
            "_old = 1\n\n\ndef use():\n    global _old\n    return _old\n",
        ),
        ("a deleted name", "_old = 1\nx = _old\ndel _old\n"),
        ("a walrus", "_old = 1\nx = [_old := 2, _old]\n"),
        (
            "a method",
            "class Case:\n    def _old(self):\n        return 1\n",
        ),
        (
            "a nested function",
            "def f():\n    def _old():\n        return 1\n    return _old()\n",
        ),
        (
            "an except name",
            "_old = 1\ntry:\n    f()\nexcept E as _old:\n    pass\n",
        ),
    ];
    let quiet = cases
        .into_iter()
        .map(|(case, before)| (case, renamed(before, "_old", "_new", &[])))
        .filter(|(_, lines)| !lines.is_empty())
        .collect::<Vec<_>>();
    assert_eq!(quiet, Vec::new());
}

#[test]
fn a_public_or_dunder_name_stays_probed() {
    for (from, to) in [("_old", "new"), ("_old", "__new"), ("_old", "_")] {
        assert!(renamed(CALLED, from, to, &[]).is_empty(), "{from} -> {to}");
    }
    let public = CALLED.replace("_old", "old");
    assert!(renamed(&public, "old", "_new", &[]).is_empty());
}

#[test]
fn a_name_that_existed_or_still_exists_stays_probed() {
    let existed = format!("{CALLED}\n\ndef _new(value):\n    return value\n");
    assert!(renamed(&existed, "_old", "_new", &[]).is_empty());
    let after = format!("{}\n# _old\n", CALLED.replace("_old", "_new"));
    let before = format!("{CALLED}\n# _old\n");
    assert!(lines(&before, &after, &[], Vec::new()).is_empty());
}

/// Another file that spells the old name may import it or patch it by name,
/// one that spells the new name may patch what did not exist before, and a
/// file that was not read may do either.
#[test]
fn a_name_another_file_may_use_stays_probed() {
    for other in [
        "from pkg.mod import _old\n",
        "patch('pkg.mod._old')\n",
        "import pkg.mod\npkg.mod._new = stub\n",
    ] {
        let others = [("tests/test_mod.py", other)];
        assert!(
            renamed(CALLED, "_old", "_new", &others).is_empty(),
            "{other}"
        );
    }
    let unrelated = [("tests/test_mod.py", "from pkg.mod import use\n")];
    assert!(!renamed(CALLED, "_old", "_new", &unrelated).is_empty());
    let unread = vec![("big.py".into(), CappedReadError::OverFileLimit { limit: 1 })];
    let after = CALLED.replace("_old", "_new");
    assert!(lines(CALLED, &after, &[], unread).is_empty());
}
