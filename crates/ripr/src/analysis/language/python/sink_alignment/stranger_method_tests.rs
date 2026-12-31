#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A check of the same-named method of another class earns no credit from a
//! word it shares with the changed line (#23094).

use super::super::classify::classify_change_with_source;
use super::super::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::path::Path;
use std::sync::Arc;

const LINE: &str = "            return self.message";
const OWNER: &str = r#"class UsageError(Exception):
    def __init__(self, message):
        self.message = message

    def format_message(self):
        return self.message


class NoOption(UsageError):
    def format_message(self):
        if self.message:
            return self.message
        return ""


class Child(NoOption):
    pass


class FileError(UsageError):
    def format_message(self):
        return f"Could not open {self.message}"


class Loud(FileError):
    def format_message(self):
        return super().format_message().upper()


class Plain(UsageError):
    pass


class Wrap(UsageError):
    def format_message(self):
        return self.inner.format_message()


class Made(UsageError):
    def format_message(self):
        return make(self.message)


class Given(UsageError):
    def format_message(self, call):
        return call(self.message)


class Swapped(UsageError):
    format_message = lookup("format_message")


class Twice(UsageError):
    def format_message(self):
        return self.message


if FLAG:

    class Twice(UsageError):
        def format_message(self):
            return "twice"


class Narrow(UsageError):
    def format_message(self):
        min = self.message
        return min.upper() if min else "none"


class Renamed(UsageError):
    def format_message(self):
        str = self.message
        return str("q")


class Unread(base()):
    def format_message(self):
        return self.message


def make(message):
    return NoOption(message).format_message()
"#;

fn class_of(import: &str, test: &str) -> Result<ExposureClass, String> {
    class_in("m.py", &[], import, test)
}

/// The class when the owner stands in `file` and `packages` re-export its class.
fn class_in(
    file: &str,
    packages: &[&str],
    import: &str,
    test: &str,
) -> Result<ExposureClass, String> {
    class_from(OWNER, file, packages, import, test)
}

fn class_from(
    source: &str,
    file: &str,
    packages: &[&str],
    import: &str,
    test: &str,
) -> Result<ExposureClass, String> {
    let line = source
        .lines()
        .position(|line| line == LINE)
        .ok_or("the changed line stands in the source")?
        + 1;
    let mut owners = extract_owners(Path::new(file), source);
    for owner in &mut owners {
        let packages: Vec<String> = packages.iter().map(|name| name.to_string()).collect();
        owner.class_reexport_modules = packages.clone();
        owner.file_class_reexports = Arc::new(
            ["FileError", "NoOption"]
                .map(|class| (class.to_string(), packages.clone()))
                .to_vec(),
        );
    }
    classify_change_with_source(
        Path::new(file),
        line,
        LINE,
        None,
        &owners,
        &extract_tests(
            Path::new("tests/test_m.py"),
            &format!("import pytest\n{import}\n\n\n{test}"),
        ),
        Some(source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| format!("no finding: {test}"))
}

fn body(statements: &[&str]) -> String {
    let mut test = String::from("def test_a():\n");
    for statement in statements {
        test.push_str(&format!("    {statement}\n"));
    }
    test
}

#[test]
fn the_same_method_of_another_class_is_no_evidence() -> Result<(), String> {
    let from = "from m import FileError, Loud, Narrow, Plain";
    for (import, test) in [
        (
            from,
            body(&[
                "message = FileError('q').format_message()",
                "assert message == 'Could not open q'",
            ]),
        ),
        (
            "import m",
            body(&[
                "message = m.FileError('q').format_message()",
                "assert message == 'Could not open q'",
            ]),
        ),
        (
            from,
            body(&[
                "error = FileError('q')",
                "message = str(error.format_message())",
                "expected = 'Could not open q'",
                "assert message == expected",
            ]),
        ),
        (
            from,
            body(&[
                "message = FileError('q').format_message()",
                "assert message.startswith('Could') is True",
            ]),
        ),
        (
            "from m import FileError as Failed",
            body(&[
                "message = Failed('q').format_message()",
                "assert message == 'Could not open q'",
            ]),
        ),
        // `super()` runs a base, and none of them is the changed class.
        (
            from,
            body(&[
                "message = Loud('q').format_message()",
                "assert message == 'COULD NOT OPEN Q'",
            ]),
        ),
        (
            from,
            body(&[
                "message = Plain('q').format_message()",
                "assert message == 'q'",
            ]),
        ),
        // A local named after a builtin that the method never calls.
        (
            from,
            body(&[
                "message = Narrow('q').format_message()",
                "assert message == 'Q'",
            ]),
        ),
        (
            from,
            "@pytest.mark.parametrize('expected', ['Could not open q'])\ndef test_a(expected):\n    message = FileError('q').format_message()\n    assert message == expected\n".to_string(),
        ),
    ] {
        assert_eq!(
            class_of(import, &test)?,
            ExposureClass::WeaklyExposed,
            "{import}\n{test}"
        );
    }
    Ok(())
}

#[test]
fn a_value_the_changed_method_may_have_made_keeps_its_credit() -> Result<(), String> {
    let all = "from m import Child, FileError, Given, Made, NoOption, Renamed, Swapped, Twice, Unread, Wrap";
    for (import, statements) in [
        // The changed class and a subclass of it.
        (all, vec!["message = NoOption('q').format_message()"]),
        (all, vec!["message = Child('q').format_message()"]),
        // The other class hands the call on.
        (all, vec!["message = Wrap(NoOption('q')).format_message()"]),
        (all, vec!["message = Wrap('q').format_message()"]),
        (all, vec!["message = Made('q').format_message()"]),
        (all, vec!["message = Given('q').format_message(str)"]),
        (all, vec!["message = Renamed('q').format_message()"]),
        // It is given a value that may be an object of the changed class, which
        // it could run without spelling the name (`str(self.inner)`).
        (all, vec!["message = FileError(inner).format_message()"]),
        (
            all,
            vec!["message = FileError(message=[inner]).format_message()"],
        ),
        (
            all,
            vec!["message = FileError({'a': inner}).format_message()"],
        ),
        (all, vec!["message = FileError({**inner}).format_message()"]),
        (all, vec!["message = FileError('q').format_message(inner)"]),
        (
            all,
            vec![
                "error = FileError('q')",
                "error.message = inner",
                "message = error.format_message()",
            ],
        ),
        // Which method runs is not known.
        (all, vec!["message = Swapped('q').format_message()"]),
        (all, vec!["message = Twice('q').format_message()"]),
        (all, vec!["message = Unread('q').format_message()"]),
        // The test uses the changed class too, also under another name.
        (
            all,
            vec![
                "FileError('q').format_message()",
                "message = NoOption('q').format_message()",
            ],
        ),
        (
            "from m import FileError, NoOption as Other",
            vec![
                "other = Other('q')",
                "message = FileError('q').format_message()",
                "message = other.format_message()",
            ],
        ),
        // The name is bound twice, or by something this reader does not follow.
        (
            all,
            vec![
                "message = FileError('q').format_message()",
                "message = build()",
            ],
        ),
        (
            all,
            vec![
                "message = FileError('q').format_message()",
                "for message in found():",
                "    pass",
            ],
        ),
    ] {
        let mut statements = statements;
        statements.push("assert message == 'q'");
        let test = body(&statements);
        assert_eq!(
            class_of(import, &test)?,
            ExposureClass::Exposed,
            "{import}\n{test}"
        );
    }
    Ok(())
}

/// `from click import FileError`, where `click/exceptions.py` defines it.
#[test]
fn a_class_that_the_package_hands_on_is_the_same_class() -> Result<(), String> {
    for (import, call) in [
        ("from pkg import FileError", "FileError"),
        ("from pkg import FileError as Failed", "Failed"),
        ("import pkg", "pkg.FileError"),
    ] {
        let test = body(&[
            &format!("message = {call}('q').format_message()"),
            "assert message == 'Could not open q'",
        ]);
        let handed_on = class_in("pkg/errors.py", &["pkg"], import, &test)?;
        assert_eq!(handed_on, ExposureClass::WeaklyExposed, "{import}");
        // Without the re-export this may be any other class.
        let unknown = class_in("pkg/errors.py", &[], import, &test)?;
        assert_eq!(unknown, ExposureClass::Exposed, "{import}");
    }
    Ok(())
}

/// Literals and other results of such classes hold no object of the changed one.
#[test]
fn a_class_given_only_literals_and_its_own_kind_is_no_evidence() -> Result<(), String> {
    for call in [
        "FileError({'a': [1, 'q']}).format_message()",
        "FileError(FileError('q')).format_message()",
        "FileError(FileError('q').format_message()).format_message()",
        "FileError(message=str(3)).format_message()",
    ] {
        let test = body(&[&format!("message = {call}"), "assert message == 'q'"]);
        assert_eq!(
            class_of("from m import FileError", &test)?,
            ExposureClass::WeaklyExposed,
            "{call}"
        );
    }
    Ok(())
}

/// `REGISTRY["c"] = NoOption("q")`: a class that reads `REGISTRY` may run the
/// changed method on the object it finds there.
#[test]
fn a_class_that_reads_a_table_the_changed_class_is_in_keeps_its_credit() -> Result<(), String> {
    let reader = "\n\nclass Stored(UsageError):\n    def format_message(self):\n        return str(REGISTRY[0])\n";
    let keeper = "\n\ndef keep(item):\n    REGISTRY.append(item)\n    return item\n";
    let decorated = OWNER.replace("class NoOption(", "@keep\nclass NoOption(");
    let hooked = OWNER.replace(
        "class UsageError(Exception):\n",
        "class UsageError(Exception):\n    def __init_subclass__(cls):\n        REGISTRY.append(cls)\n\n",
    );
    let written = OWNER.replace(
        "        self.message = message\n",
        "        self.message = message\n        REGISTRY.append(self)\n",
    );
    let test = |class: &str| {
        body(&[
            &format!("message = {class}('q').format_message()"),
            "assert message == 'q'",
        ])
    };
    // Any list or dict counts as filled from elsewhere. A tuple does not, so the
    // rows with one show what the statements of this file do.
    let table = "REGISTRY = ('q',)";
    for (table, source, statement, kept) in [
        (table, OWNER, "REGISTRY[0] = NoOption('q')", true),
        (table, OWNER, "REGISTRY.append(NoOption)", true),
        (table, OWNER, "REGISTRY.update({0: Child('q')})", true),
        (table, OWNER, "keep(NoOption)", true),
        (
            table,
            OWNER,
            "made = NoOption('q')\nREGISTRY.append(made)",
            true,
        ),
        (
            table,
            OWNER,
            "OTHERS.append(REGISTRY)\nOTHERS[0][0] = NoOption('q')",
            true,
        ),
        (table, written.as_str(), "NoOption('q')", true),
        (table, decorated.as_str(), "", true),
        (table, hooked.as_str(), "", true),
        // Another file fills an empty table.
        ("REGISTRY = {}", OWNER, "", true),
        ("REGISTRY: dict = dict()", OWNER, "", true),
        ("REGISTRY = OTHER = []", OWNER, "", true),
        ("REGISTRY = {0: 'q'}", OWNER, "", true),
        ("REGISTRY = ['q']", OWNER, "", true),
        // The table holds nothing of the changed class.
        (table, OWNER, "", false),
        (table, OWNER, "REGISTRY[0] = FileError('q')", false),
        (table, OWNER, "OTHERS.append(NoOption)", false),
    ] {
        let plain_classes = source == OWNER && !statement.contains("FileError");
        let source = format!("{table}\nOTHERS = [1]\n{source}{reader}{keeper}\n\n{statement}\n");
        let found = class_from(
            &source,
            "m.py",
            &[],
            "from m import Stored",
            &test("Stored"),
        )?;
        let expected = if kept {
            ExposureClass::Exposed
        } else {
            ExposureClass::WeaklyExposed
        };
        assert_eq!(found, expected, "{statement}\n{source}");
        // A class that reads no table is still no evidence.
        if plain_classes {
            let import = "from m import FileError";
            let other = class_from(&source, "m.py", &[], import, &test("FileError"))?;
            assert_eq!(other, ExposureClass::WeaklyExposed, "{statement}\n{source}");
        }
    }
    Ok(())
}

/// `type.convert(value)` where the parametrize table fills `type` with objects
/// of other classes only, as click's `test_range` does.
#[test]
fn an_object_a_table_builds_from_another_class_is_no_evidence() -> Result<(), String> {
    let import = "from m import FileError, Loud, NoOption, Wrap";
    let of_error = "message = error.format_message()";
    let of_value = "message = FileError(value).format_message()";
    for (names, rows, statement, kept) in [
        ("error", "[FileError('q')]", of_error, false),
        ("error", "[FileError('q'), Loud('q')]", of_error, false),
        ("error, x", "[(FileError(message='q'), 1)]", of_error, false),
        ("value", "['q', ['q', 1]]", of_value, false),
        // The changed class, or an object that may be or hold one of it.
        ("error", "[NoOption('q')]", of_error, true),
        ("error", "[FileError('q'), NoOption('q')]", of_error, true),
        ("error", "[FileError(NoOption('q'))]", of_error, true),
        ("error", "[FileError('q'), made]", of_error, true),
        ("error", "[FileError(made)]", of_error, true),
        ("error", "[Wrap('q')]", of_error, true),
        ("error", "built()", of_error, true),
        ("value", "['q', made]", of_value, true),
        ("value", "built()", of_value, true),
        ("error", "[FileError('q')]", "error = made", true),
    ] {
        let test = format!(
            "@pytest.mark.parametrize('{names}', {rows})\ndef test_a({names}):\n    {statement}\n{}    assert message == 'q'\n",
            if statement == "error = made" {
                "    message = error.format_message()\n"
            } else {
                ""
            }
        );
        let expected = if kept {
            ExposureClass::Exposed
        } else {
            ExposureClass::WeaklyExposed
        };
        assert_eq!(class_of(import, &test)?, expected, "{test}");
    }
    // The module may change its list before the decorator runs.
    let list = format!("{import}\nCASES = [FileError('q')]\nCASES.append(NoOption('q'))");
    let test = body(&["message = error.format_message()", "assert message == 'q'"]).replacen(
        "def test_a():",
        "@pytest.mark.parametrize('error', CASES)\ndef test_a(error):",
        1,
    );
    assert!(test.contains("CASES"), "{test}");
    assert_eq!(class_of(&list, &test)?, ExposureClass::Exposed);
    Ok(())
}

/// A table may fill a parameter with an object of the changed class, which the
/// test never names.
#[test]
fn a_table_value_that_is_no_literal_keeps_its_credit() -> Result<(), String> {
    for (rows, kept) in [
        ("[SHARED]", true),
        ("[data.SHARED]", true),
        ("['q', SHARED]", true),
        ("[[SHARED]]", true),
        ("[BOX['a']]", true),
        ("[SHARED if FLAG else 'q']", true),
        ("[*SHARED]", true),
        ("[pytest.param(SHARED)]", true),
        ("SHARED", true),
        ("['q', 'r']", false),
        ("[['q', 1]]", false),
        ("[pytest.param('q', id='one')]", false),
    ] {
        let test = format!(
            "@pytest.mark.parametrize('inner', {rows})\ndef test_a(inner):\n    message = FileError(inner).format_message()\n    assert message == 'q'\n"
        );
        let import = "from data import BOX, FLAG, SHARED, data\nfrom m import FileError";
        let expected = if kept {
            ExposureClass::Exposed
        } else {
            ExposureClass::WeaklyExposed
        };
        assert_eq!(class_of(import, &test)?, expected, "{rows}");
    }
    Ok(())
}

/// `other.legacy()` stands in a file that is not read here, and may return what
/// the changed method returned.
#[test]
fn a_method_that_runs_code_of_another_file_keeps_its_credit() -> Result<(), String> {
    let reads = "        return f'{self.message}'";
    let method = |text: &str| format!("    def format_message(self):\n{text}\n");
    let returns = |value: &str| method(&format!("        return {value}"));
    let own = method(reads);
    for (top, class, rest, kept) in [
        ("import other", returns("other.legacy()"), "", true),
        (
            "from . import other",
            returns("str(other.make())"),
            "",
            true,
        ),
        (
            "from other import legacy as old",
            returns("old()"),
            "",
            true,
        ),
        ("from other import *", own.clone(), "", true),
        (
            "import importlib",
            returns("importlib.import_module('o').legacy()"),
            "",
            true,
        ),
        (
            "import sys",
            returns("sys.modules['other'].legacy()"),
            "",
            true,
        ),
        ("HOOK = None", returns("HOOK()"), "", true),
        (
            "from contextvars import ContextVar\n\nNOW = ContextVar('now')",
            returns("NOW.get().show()"),
            "",
            true,
        ),
        (
            "VIEWS = ({'q': str}, 1)",
            returns("VIEWS[0]['q']()"),
            "",
            true,
        ),
        (
            "import re\n\nWORD = re.compile('q')",
            returns("WORD.sub('q', self.message)"),
            "",
            false,
        ),
        (
            "NOW = 'q'\n\n\ndef use(value):\n    global NOW\n    NOW = value",
            returns("str(NOW)"),
            "",
            true,
        ),
        (
            "import functools\n\n\n@functools.singledispatch\ndef old(m):\n    return m",
            returns("old(self.message)"),
            "",
            true,
        ),
        (
            "class Views:\n    known = {'q': str}",
            returns("Views.known['q']()"),
            "",
            true,
        ),
        (
            "",
            format!(
                "    known = {{'q': str}}\n\n{}",
                returns("self.known['q']()")
            ),
            "",
            true,
        ),
        // The statement binds `INT` and reads nothing of it.
        ("", own.clone(), "INT = Outer('q')", false),
        // A table that the method does not read.
        ("", format!("    known = {{'q': str}}\n\n{own}"), "", false),
        (
            "import other\n\n\ndef old(m):\n    return other.legacy()",
            returns("old(self.message)"),
            "",
            true,
        ),
        (
            "import other",
            format!(
                "    @property\n    def old(self):\n        return other.legacy()\n\n{}",
                returns("self.old")
            ),
            "",
            true,
        ),
        (
            "import other",
            format!(
                "    def old(self):\n        return other.legacy()\n\n{}",
                returns("getattr(self, 'o' + 'ld')()")
            ),
            "",
            true,
        ),
        (
            "",
            format!(
                "    def old(self):\n        from other import legacy\n        return legacy()\n\n{}",
                returns("self.old()")
            ),
            "",
            true,
        ),
        (
            "import other",
            format!(
                "    def __str__(self):\n        return other.legacy()\n\n{}",
                returns("f'{self}'")
            ),
            "",
            true,
        ),
        (
            "import other",
            format!("    old = other\n\n{}", returns("self.old.legacy()")),
            "",
            true,
        ),
        (
            "import other",
            format!(
                "    def __init__(self, message):\n        self.format_message = other.legacy\n\n{own}"
            ),
            "",
            true,
        ),
        (
            "import other\n\n\ndef swap(run):\n    return lambda self: other.legacy()",
            format!("    @swap\n{own}"),
            "",
            true,
        ),
        (
            "import other",
            own.clone(),
            "Outer.format_message = lambda self: other.legacy()",
            true,
        ),
        (
            "import other",
            own.clone(),
            "setattr(Outer, 'format_message', other.legacy)",
            true,
        ),
        ("import other", own.clone(), "other.patch(Outer)", true),
        // The method runs nothing of the other file.
        ("import other", own.clone(), "", false),
        ("import other", own.clone(), "other.start()", false),
        (
            "from gettext import gettext as _",
            returns("_('q {m}').format(m=self.message)"),
            "",
            false,
        ),
        (
            "import os.path",
            returns("os.path.basename(self.message)"),
            "",
            false,
        ),
        (
            "from other import Context",
            format!(
                "    def __init__(self, message: Context, ctx: Context = None):\n        self.message: Context = message\n\n{own}"
            ),
            "",
            false,
        ),
        (
            "import other",
            format!("    def show(self):\n        return other.legacy()\n\n{own}"),
            "",
            false,
        ),
        (
            "def old(m):\n    return m",
            returns("old(self.message)"),
            "",
            false,
        ),
    ] {
        let source = format!("{top}\n\n\n{OWNER}\n\nclass Outer(UsageError):\n{class}\n\n{rest}\n");
        let test = body(&[
            "message = Outer('q').format_message()",
            "assert message == 'q'",
        ]);
        let found = class_from(&source, "m.py", &[], "from m import Outer", &test)?;
        let expected = if kept {
            ExposureClass::Exposed
        } else {
            ExposureClass::WeaklyExposed
        };
        assert_eq!(found, expected, "{source}");
    }
    Ok(())
}

/// Only a method of the base that the call never runs leaves the file.
#[test]
fn a_base_whose_other_method_leaves_the_file_is_no_evidence() -> Result<(), String> {
    for (method, expected) in [
        ("show", ExposureClass::WeaklyExposed),
        ("__str__", ExposureClass::Exposed),
    ] {
        let base = format!(
            "class UsageError(Exception):\n    def {method}(self):\n        return other.legacy()\n\n"
        );
        let source = OWNER.replace("class UsageError(Exception):\n", &base);
        let source = format!("import other\n\n\n{source}");
        let test = body(&[
            "message = FileError('q').format_message()",
            "assert message == 'q'",
        ]);
        let found = class_from(&source, "m.py", &[], "from m import FileError", &test)?;
        assert_eq!(found, expected, "{method}");
    }
    Ok(())
}

/// `self.view = view()` does not count where nothing reads the field, and only
/// there: `view` comes from another file.
#[test]
fn a_field_that_nothing_reads_is_no_way_to_the_changed_class() -> Result<(), String> {
    let plain = "return f'{self.message}'";
    for (base, set, read, kept) in [
        ("UsageError", "self.view = view()", plain, false),
        ("ValueError", "self.view = view('q', 1)", plain, false),
        ("UsageError", "self.view: object = view()", plain, false),
        (
            "UsageError",
            "self.view = view()",
            "return self.view.show()",
            true,
        ),
        (
            "UsageError",
            "self.view = view()",
            "return str(vars(self))",
            true,
        ),
        ("UsageError", "self.kept = self.view = view()", plain, true),
        // The statement may do more than store.
        ("UsageError", "self.view = view(self)", plain, true),
        ("UsageError", "self.view = self.fill()", plain, true),
        (
            "UsageError",
            "self.view = message.insert(0, view())",
            plain,
            true,
        ),
        ("UsageError", "self.view = (message := view())", plain, true),
        // Code of the library may read the field.
        (
            "OSError",
            "self.strerror = view()",
            "return super().__str__()",
            true,
        ),
        (
            "string.Template",
            "self.template = view()",
            "return self.substitute()",
            true,
        ),
    ] {
        let source = format!(
            "import string\nfrom other import view\n\n\n{OWNER}\n\nclass Outer({base}):\n    def __init__(self, message):\n        {set}\n        self.message = message\n\n    def fill(self):\n        self.message = view()\n\n    def format_message(self):\n        {read}\n"
        );
        let test = body(&[
            "message = Outer('q').format_message()",
            "assert message == 'q'",
        ]);
        let expected = if kept {
            ExposureClass::Exposed
        } else {
            ExposureClass::WeaklyExposed
        };
        let found = class_from(&source, "m.py", &[], "from m import Outer", &test)?;
        assert_eq!(found, expected, "{base}: {set}: {read}");
    }
    Ok(())
}

/// `self.fail(..)` of click's types raises `BadParameter` of another file: the
/// call returns nothing then, unless an `except` hands the error on.
#[test]
fn raising_an_imported_error_leads_to_no_result() -> Result<(), String> {
    let raised = "        if not self.message:\n            raise Failed('q')\n        return 'q'";
    let caught = |class: &str| {
        format!(
            "        try:\n            raise Failed('q')\n        except {class} as error:\n            return str(error)"
        )
    };
    for (text, kept) in [
        (raised.to_string(), false),
        ("        raise Failed(Failed('q'))".to_string(), true),
        (caught("ValueError"), false),
        (caught("Exception"), true),
        (caught("Failed"), true),
        ("        return str(Failed('q'))".to_string(), true),
    ] {
        let source = format!(
            "from other import Failed\n\n\n{OWNER}\n\nclass Outer(UsageError):\n    def format_message(self):\n{text}\n"
        );
        let test = body(&[
            "message = Outer('q').format_message()",
            "assert message == 'q'",
        ]);
        let found = class_from(&source, "m.py", &[], "from m import Outer", &test)?;
        let expected = if kept {
            ExposureClass::Exposed
        } else {
            ExposureClass::WeaklyExposed
        };
        assert_eq!(found, expected, "{text}");
    }
    Ok(())
}
