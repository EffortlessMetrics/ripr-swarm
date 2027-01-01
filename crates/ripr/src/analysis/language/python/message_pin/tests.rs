#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::assertion_selection::PythonAssertionFocus;
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::probe_shape::classify_probe_shape;
use super::super::related_tests::related_test_candidates;
use super::*;
use crate::domain::ProbeFamily;

fn owner_from(source: &str) -> PythonOwner {
    let owners: Vec<_> = extract_owners(Path::new("subject.py"), source)
        .into_iter()
        .filter(|owner| owner.name == "check")
        .collect();
    assert_eq!(owners.len(), 1, "{source}");
    owners[0].clone()
}

const MULTILINE_RAISE_SUBJECT: &str = "def check(x):
    if x:
        raise ValueError(
            \"negative value: must be at most zero\"
        )
";

const MULTILINE_RAISE_SUBJECT_COMMA: &str = "def check(x):
    if x:
        raise ValueError(
            \"negative value: must be at most zero\",
        )
";

const IMPLICIT_CONCAT_SUBJECT: &str = "def check(x):
    if x:
        raise ValueError(
            \"negative value: must be at least zero\"
            \" suffix\"
        )
";

const TRAILING_ARG_SUBJECT: &str = "def check(x):
    if x:
        raise ValueError(
            \"negative value: must be at most zero\",
            1
        )
";

const KEYWORD_MESSAGE_SUBJECT: &str = "def check(x):
    if x:
        raise ValueError(
            msg=\"negative value: must be at most zero\"
        )
";

const RAISE_FROM_SUBJECT: &str = "def check(x):
    if x:
        raise ValueError(
            \"negative value: must be at most zero\"
        ) from err
";

const NON_RAISE_OPEN_SUBJECT: &str = "def check(x):
    if x:
        x = ValueError(
            \"negative value: must be at most zero\"
        )
";

const PYTEST_SHARED_MATCH: &str = "import pytest

from subject import check

def test_check():
    with pytest.raises(ValueError, match=\"negative value\"):
        check(True)
";

const PYTEST_DISTINGUISHING_MATCH: &str = "import pytest

from subject import check

def test_check():
    with pytest.raises(ValueError, match=\"must be at most\"):
        check(True)
";

fn literal(text: &str) -> Message {
    Message {
        text: text.to_string(),
        holes: Vec::new(),
    }
}

fn multiline_owner() -> (&'static str, PythonOwner) {
    (MULTILINE_RAISE_SUBJECT, owner_from(MULTILINE_RAISE_SUBJECT))
}

#[test]
fn multiline_raise_message_line_classifies_as_predicate() {
    let (family, _) = classify_probe_shape("    \"negative value: must be at most zero\"");
    assert_eq!(family, ProbeFamily::Predicate);
}

#[test]
fn changed_message_reads_multiline_raise_literal_with_and_without_trailing_comma() {
    let (source, owner) = multiline_owner();
    let old = "            \"negative value: must be at least zero\"";
    let new = "            \"negative value: must be at most zero\"";
    assert_eq!(
        changed_message(new, old, &owner, Some(source), 4),
        Some((
            "ValueError".to_string(),
            "negative value: must be at least zero".to_string(),
            "negative value: must be at most zero".to_string(),
        ))
    );
    let source_comma = MULTILINE_RAISE_SUBJECT_COMMA;
    let owner_comma = owner_from(source_comma);
    let old_comma = "            \"negative value: must be at least zero\",";
    let new_comma = "            \"negative value: must be at most zero\",";
    assert_eq!(
        changed_message(new_comma, old_comma, &owner_comma, Some(source_comma), 4),
        Some((
            "ValueError".to_string(),
            "negative value: must be at least zero".to_string(),
            "negative value: must be at most zero".to_string(),
        ))
    );
}

#[test]
fn changed_message_rejects_non_multiline_raise_literal_lines() {
    let (source, owner) = multiline_owner();
    let resolve = |new: &str, old: &str, line: usize, src: &str, own: &PythonOwner| {
        changed_message(new, old, own, Some(src), line)
    };
    let base_old = "            \"negative value: must be at least zero\"";
    let base_new = "            \"negative value: must be at most zero\"";
    for (new, old, line, src) in [
        (
            "            \"negative value: must be at most one\"",
            base_old,
            4,
            source,
        ),
        (
            "            b\"negative value: must be at most zero\"",
            base_old,
            4,
            source,
        ),
        (
            "            \"negative value: must be at least zero\"",
            "            \"negative value: must be at least\"",
            4,
            IMPLICIT_CONCAT_SUBJECT,
        ),
        (base_new, base_old, 4, TRAILING_ARG_SUBJECT),
        (base_new, base_old, 4, KEYWORD_MESSAGE_SUBJECT),
        (base_new, base_old, 4, RAISE_FROM_SUBJECT),
        (base_new, base_old, 4, NON_RAISE_OPEN_SUBJECT),
        (base_new, base_old, 99, source),
    ] {
        let own = owner_from(src);
        assert_eq!(resolve(new, old, line, src, &own), None, "{src}");
    }
    assert_eq!(
        changed_message(base_new, base_old, &owner, None, 4),
        None,
        "owner_source None"
    );
    assert_eq!(
        changed_message(base_new, base_old, &owner, Some(source), 3),
        None,
        "changed line is the opening raise"
    );
}

#[test]
fn python_message_pin_gap_reads_multiline_raise_literal_edit() {
    let subject = MULTILINE_RAISE_SUBJECT;
    let owner = owner_from(subject);
    let test_source = PYTEST_SHARED_MATCH;
    let tests = extract_tests(Path::new("tests/test_check.py"), test_source);
    let candidates = related_test_candidates(&owner, &tests);
    assert!(!candidates.is_empty());
    let old = "            \"negative value: must be at least zero\"";
    let new = "            \"negative value: must be at most zero\"";
    let focus = PythonAssertionFocus::for_change(classify_probe_shape(new).0, new, Some(old));
    let gap = python_message_pin_gap(
        new,
        Some(old),
        &owner,
        Some(subject),
        4,
        &candidates,
        &focus,
    );
    assert!(
        gap.as_ref().is_some_and(|gap| {
            gap.reason.contains("ValueError") && gap.reason.contains("negative value")
        }),
        "multiline message-only edit under shared match pattern"
    );
}

#[test]
fn python_message_pin_gap_fails_open_when_match_pattern_distinguishes_messages() {
    let subject = MULTILINE_RAISE_SUBJECT;
    let owner = owner_from(subject);
    let test_source = PYTEST_DISTINGUISHING_MATCH;
    let tests = extract_tests(Path::new("tests/test_check.py"), test_source);
    let candidates = related_test_candidates(&owner, &tests);
    let old = "            \"negative value: must be at least zero\"";
    let new = "            \"negative value: must be at most zero\"";
    let focus = PythonAssertionFocus::for_change(classify_probe_shape(new).0, new, Some(old));
    assert!(
        python_message_pin_gap(
            new,
            Some(old),
            &owner,
            Some(subject),
            4,
            &candidates,
            &focus,
        )
        .is_none()
    );
}

#[test]
fn pattern_matches_reads_literals_and_the_dot_wildcard() {
    assert!(pattern_matches(
        "negative value",
        "negative value: must be positive"
    ));
    assert!(pattern_matches("", "anything"));
    assert!(pattern_matches("a.c", "xxabcxx"));
    assert!(!pattern_matches("a.c", "ac"));
    assert!(!pattern_matches("must be at least", "must be at most zero"));
    // Regex syntax is not evaluated.
    for pattern in [
        "a|b", "^a", "a$", "a*", "a+", "a?", "a{2}", "[a]", "(a)", "\\d",
    ] {
        assert!(!pattern_matches(pattern, "a"), "{pattern}");
    }
}

fn str_is_message(prelude: &str, exception: &str) -> bool {
    let source = format!(
        "{prelude}\n\ndef check(x):\n    if x == 1:\n        raise {exception}(\"first\")\n    if x == 2:\n        raise {exception}(\"second\")\n"
    );
    builtin_str_is_message(&owner_from(&source), Some(&source), exception)
}

#[test]
fn a_plain_same_file_exception_class_keeps_its_message() {
    for prelude in [
        "class ParseError(ValueError):\n    pass",
        "class ParseError(ValueError):\n    \"\"\"A parse failure.\"\"\"",
        "class ParseError(Exception): ...",
        "class ParseError(BaseException):\n    pass",
        "class Base(RuntimeError):\n    pass\n\n\nclass ParseError(Base):\n    pass",
    ] {
        assert!(str_is_message(prelude, "ParseError"), "{prelude}");
    }
    assert!(str_is_message("", "ValueError"));
    assert!(str_is_message("", "BaseException"));
}

#[test]
fn a_builtin_class_keeps_its_message_in_a_module_that_writes_an_instance_dict() {
    // `self.__dict__` writes an instance, not the module (the cachetools
    // `__setstate__` and `__copy__`, rerun of 2027-01-01).
    const SETSTATE: &str =
        "class Box:\n    def __setstate__(self, state):\n        self.__dict__.update(state)";
    for prelude in [
        "class Box:\n    def __setstate__(self, state):\n        self.__dict__.update(state)",
        "class Box:\n    def __copy__(self):\n        cls = self.__class__\n        copy = cls.__new__(cls)\n        copy.__dict__.update(self.__dict__)\n        return copy\n\n    def deep(self):\n        import copy\n        return copy.deepcopy(self)",
        // A `lambda` that binds another name (the cachetools `__setstate__`).
        "class Box:\n    def __setstate__(self, state):\n        self.__dict__.update(state)\n        for link in sorted(self.links, key=lambda obj: obj.count):\n            link.insert(self.root)",
    ] {
        assert!(str_is_message(prelude, "ValueError"), "{prelude}");
    }
    for writer in [
        // Another writer can copy a replacement in without spelling the name.
        "import shim\n\nglobals().update(vars(shim))",
        "import compat\n\ncompat.install(globals())",
        "exec(PATCH)",
        "import sys\n\nsetattr(sys.modules[__name__], NAME, Other)",
        // A receiver that may be this module.
        "import shim\n\nshim.__dict__.update(names)",
        "def install(box, names):\n    box.__dict__.update(names)",
        "class Box:\n    def load(self, box, state):\n        box.self.__dict__.update(state)",
        "class Box:\n    def load(self, box, state):\n        box.__dict__.update(state)",
        "class Box:\n    def __setstate__(self, state):\n        self = me\n        self.__dict__.update(state)",
        "class Box:\n    def __setstate__(self, state):\n        if state is None:\n            self = me\n        self.__dict__.update(state)",
        "class Box:\n    def load(state):\n        global self\n        self.__dict__.update(state)",
        "class Box:\n    def __setstate__(self, state):\n        box = object()\n        box = me\n        box.__dict__.update(state)",
        "class Box:\n    def __setstate__(self, state):\n        box = me\n        box.__dict__.update(state)",
        "class Box:\n    def __setstate__(self, state):\n        box = (me)\n        box.__dict__.update(state)",
        "class Box:\n    def __setstate__(self, state):\n        box = me or object()\n        box.__dict__.update(state)",
        "class Box:\n    def __setstate__(self, state):\n        box = this()\n        box.__dict__.update(state)",
        "class Box:\n    def __setstate__(self, state):\n        box = pkgutil.resolve_name(__name__)\n        box.__dict__.update(state)",
        "class Box:\n    def __setstate__(self, state):\n        for box in [me]:\n            box.__dict__.update(state)",
        "class Box:\n    def __setstate__(self, state):\n        with holder() as box:\n            box.__dict__.update(state)",
        "class Box:\n    def __setstate__(self, state):\n        import mod as box\n        box.__dict__.update(state)",
        "class Box:\n    def __setstate__(self, state):\n        [box.__dict__.update(state) for box in [me]]",
        "class Box:\n    def __setstate__(self, state):\n        (lambda self: self.__dict__.update(state))(me)",
        "class Box:\n    def __setstate__(self, state):\n        [self.__dict__.update(state) for self in [me]]",
        "class Box:\n    def __setstate__(self, state):\n        if (self := me):\n            self.__dict__.update(state)",
        "class Box:\n    def __setstate__(self, state):\n        def inner(self):\n            self.__dict__.update(state)\n        inner(me)",
        "class Box:\n    def load(self, state, into=me):\n        into.__dict__.update(state)",
        "class Box:\n    @staticmethod\n    def load(self, state):\n        self.__dict__.update(state)",
        "class Box:\n    def __copy__(self):\n        copy = type(self)()\n        copy.__dict__.update(self.__dict__)\n        return copy",
        "class Box:\n    def __copy__(self):\n        made = self.__class__()\n        made.__dict__.update(self.__dict__)\n        return made",
        "class Box:\n    def __copy__(self):\n        global made\n        made = Box.__new__(Box)\n        made.__dict__.update(self.__dict__)",
        "class Box:\n    def load(target=me):\n        target.__dict__.update(names)",
        "class Box:\n    def load(self, state):\n        self.__dict__.update(state)\n\n    load = staticmethod(load)",
        "class Box:\n    def load(self, state):\n        self.__dict__.update(state)\n\n\nme.__class__ = Box",
        "class Box:\n    def load(self, state):\n        try:\n            self.__dict__.update(state)\n        except (self := me) and KeyError:\n            pass",
        // The spelling sits in a string or a comment, or the name is bound.
        "class Box:\n    def __setstate__(self, state):\n        getattr(self, \"__dict__\").update(state)",
        "class Box:\n    def __setstate__(self, state):\n        self.__dict__.update(state)  # like me.__dict__",
        "ValueError = Other",
        "from errors import *",
    ] {
        assert!(!str_is_message(writer, "ValueError"), "{writer}");
        let both = format!("{SETSTATE}\n\n\n{writer}");
        assert!(!str_is_message(&both, "ValueError"), "{both}");
    }
}

#[test]
fn an_exception_class_that_may_reshape_its_message_is_not_read() {
    for prelude in [
        // A method or attribute can reshape `str()`.
        "class ParseError(ValueError):\n    def __str__(self):\n        return \"parse: \" + self.args[0]",
        "class ParseError(ValueError):\n    code = 3",
        // `KeyError` quotes its argument, and so does its subclass.
        "class ParseError(KeyError):\n    pass",
        "class Base(KeyError):\n    pass\n\n\nclass ParseError(Base):\n    pass",
        // Several bases, an imported or dotted base, a keyword, a decorator.
        "class Mixin:\n    pass\n\n\nclass ParseError(Mixin, ValueError):\n    pass",
        "from errors import Base\n\n\nclass ParseError(Base):\n    pass",
        "import errors\n\n\nclass ParseError(errors.Base):\n    pass",
        "class ParseError(ValueError, metaclass=Meta):\n    pass",
        "@register\nclass ParseError(ValueError):\n    pass",
        // A second binding, a rebound builtin base, an imported class.
        "class ParseError(ValueError):\n    pass\n\n\nclass ParseError(TypeError):\n    pass",
        "class ParseError(ValueError):\n    pass\n\n\nParseError = wrap(ParseError)",
        // `__str__` assigned after the class body.
        "class ParseError(ValueError):\n    pass\n\n\nParseError.__str__ = render",
        "ValueError = Other\n\n\nclass ParseError(ValueError):\n    pass",
        "from errors import ParseError",
    ] {
        assert!(!str_is_message(prelude, "ParseError"), "{prelude}");
    }
}

#[test]
fn single_raise_message_reads_only_one_literal_argument() {
    assert_eq!(
        single_raise_message("    raise ValueError(\"bad\")"),
        Some(("ValueError".to_string(), literal("bad")))
    );
    assert_eq!(
        single_raise_message("    raise ValueError(f\"bad {x}\")"),
        Some((
            "ValueError".to_string(),
            Message {
                text: format!("bad {HOLE}"),
                holes: vec!["x!None:".to_string()],
            }
        ))
    );
    assert_eq!(
        single_raise_message("    raise ValueError(\"a\") from None"),
        Some(("ValueError".to_string(), literal("a")))
    );
    for line in [
        "raise ValueError",
        "raise ValueError(\"a\", \"b\")",
        "raise ValueError(f\"bad {x()}\")",
        "raise ValueError(msg)",
        "raise ValueError(\"a\") from err",
        "raise ValueError(\"a\", code=1)",
        "return ValueError(\"a\")",
    ] {
        assert_eq!(single_raise_message(line), None, "{line}");
    }
}

#[test]
fn changed_message_reads_raise_from_none_when_unchanged() {
    let source = "def check(fp):\n    raise TypeError(\"placeholder\") from None\n";
    let owner = owner_from(source);
    let old = "    raise TypeError(\"old\") from None";
    let new = "    raise TypeError(\"new\") from None";
    let change = changed_message(new, old, &owner, Some(source), 2);
    assert_eq!(
        change,
        Some((
            "TypeError".to_string(),
            "old".to_string(),
            "new".to_string()
        ))
    );
}

#[test]
fn python_message_pin_gap_vetoes_when_discriminating_membership_shares_a_test() {
    let subject = MULTILINE_RAISE_SUBJECT;
    let owner = owner_from(subject);
    let test_source = "import pytest\n\nfrom subject import check\n\ndef test_check():\n    with pytest.raises(ValueError, match=\"must be at most\") as exc:\n        check(True)\n    assert str(exc.value) in (\n        \"negative value: must be at most zero\",\n        \"negative value: must be at least zero\",\n    )\n";
    let tests = extract_tests(Path::new("tests/test_check.py"), test_source);
    let candidates = related_test_candidates(&owner, &tests);
    let old = "            \"negative value: must be at least zero\"";
    let new = "            \"negative value: must be at most zero\"";
    let focus = PythonAssertionFocus::for_change(classify_probe_shape(new).0, new, Some(old));
    assert!(
        python_message_pin_gap(
            new,
            Some(old),
            &owner,
            Some(subject),
            4,
            &candidates,
            &focus
        )
        .is_none(),
        "distinguishing match with permissive membership on the same test"
    );
}

#[test]
fn python_message_pin_gap_reports_when_only_membership_discriminates() {
    let subject = MULTILINE_RAISE_SUBJECT;
    let owner = owner_from(subject);
    let test_source = "import pytest\n\nfrom subject import check\n\ndef test_shared():\n    with pytest.raises(ValueError, match=\"negative value\"):\n        check(True)\n\ndef test_membership():\n    with pytest.raises(ValueError) as exc:\n        check(True)\n    assert str(exc.value) in (\n        \"negative value: must be at most zero\",\n        \"negative value: must be at least zero\",\n    )\n";
    let tests = extract_tests(Path::new("tests/test_check.py"), test_source);
    let candidates = related_test_candidates(&owner, &tests);
    let old = "            \"negative value: must be at least zero\"";
    let new = "            \"negative value: must be at most zero\"";
    let focus = PythonAssertionFocus::for_change(classify_probe_shape(new).0, new, Some(old));
    assert!(
        python_message_pin_gap(
            new,
            Some(old),
            &owner,
            Some(subject),
            4,
            &candidates,
            &focus
        )
        .is_some(),
        "shared match alone while another test only matches both messages in membership"
    );
}

#[test]
fn assigned_message_reads_only_one_name_and_literal() {
    assert_eq!(
        assigned_message("    msg = \"bad\""),
        Some(("msg".to_string(), literal("bad")))
    );
    assert_eq!(
        assigned_message("    msg = \"bad %s\" % x").map(|(_, message)| message.text),
        Some(format!("bad {HOLE}"))
    );
    for line in [
        "msg = bad",
        "msg = f\"bad {x[0]}\"",
        "a = b = \"bad\"",
        "self.msg = \"bad\"",
        "msg += \"bad\"",
        "msg: str = \"bad\"",
        "raise ValueError(\"bad\")",
    ] {
        assert_eq!(assigned_message(line), None, "{line}");
    }
}

#[test]
fn raised_through_local_resolves_only_a_single_raise_of_the_name() {
    let owner = |source: &str| {
        super::super::owners_tests::extract_owners(Path::new("src/subject.py"), source)
            .into_iter()
            .next()
    };
    let resolve = |source: &str| {
        let owner = owner(source)?;
        raised_through_local(&owner, source, 3, "msg")
    };
    assert_eq!(
        resolve("def f(arg):\n    if arg:\n        msg = \"a\"\n        raise KeyError(msg)\n"),
        Some("KeyError".to_string())
    );
    for source in [
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        raise KeyError(msg)\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        print(msg)\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        raise KeyError(msg + \"b\")\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        raise KeyError(msg=msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        vars()\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n    return msg\n",
        // A walrus, for-target, with-target, except-target or augmented
        // rebind adds a mention, so the name stays unresolved.
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        (msg := other())\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        for msg in items():\n            pass\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        with ctx() as msg:\n            pass\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        try:\n            go()\n        except Oops as msg:\n            pass\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        msg += \"b\"\n        raise KeyError(msg)\n",
        // A comment or string mention is counted too (fail closed).
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        # msg is shown to the user\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        note = \"see msg\"\n        raise KeyError(msg)\n",
    ] {
        assert_eq!(resolve(source), None, "{source}");
    }
}

#[test]
fn same_message_sibling_reads_version_conditional_owner_body() {
    let source = "import sys

if sys.version_info >= (3, 0):
    def check(x):
        if x < 0:
            raise ValueError(\"negative value: must be at most zero\")
        if x > 9:
            raise ValueError(\"negative value: must be at least zero\")
";
    let owner = owner_from(source);
    assert!(owner_has_same_message_sibling(
        &owner,
        Some(source),
        6,
        "ValueError",
        "negative value: must be at least zero"
    ));
}

#[test]
fn same_message_sibling_reads_a_chained_sibling_raise() {
    // `from None` / `from err` leave the raised type and message unchanged, so
    // a chained sibling still satisfies a stale `match=` pattern.
    for sibling in [
        "raise ValueError(\"negative value: must be at least zero\") from None",
        "raise ValueError(\"negative value: must be at least zero\") from err",
    ] {
        let source = format!(
            "def check(x, err=None):\n    if x < 0:\n        raise ValueError(\"negative value: must be at most zero\")\n    if x > 9:\n        {sibling}\n"
        );
        let owner = owner_from(&source);
        assert!(
            owner_has_same_message_sibling(
                &owner,
                Some(&source),
                3,
                "ValueError",
                "negative value: must be at least zero"
            ),
            "{source}"
        );
    }
    // A chained sibling with a different message is still no sibling.
    let source = "def check(x):\n    if x < 0:\n        raise ValueError(\"negative value: must be at most zero\")\n    if x > 9:\n        raise ValueError(\"too large\") from None\n";
    let owner = owner_from(source);
    assert!(!owner_has_same_message_sibling(
        &owner,
        Some(source),
        3,
        "ValueError",
        "negative value: must be at least zero"
    ));
}

#[test]
fn changed_raise_start_is_the_opening_line_of_a_multiline_raise() {
    let owner = owner_from(MULTILINE_RAISE_SUBJECT_COMMA);
    let old = "            \"negative value: must be at least zero\",";
    let new = "            \"negative value: must be at most zero\",";
    assert_eq!(
        changed_raise_start(new, old, &owner, Some(MULTILINE_RAISE_SUBJECT_COMMA), 4),
        Some(3)
    );
    let source = "def check(x):\n    raise ValueError(\"new\")\n";
    assert_eq!(
        changed_raise_start(
            "    raise ValueError(\"new\")",
            "    raise ValueError(\"old\")",
            &owner_from(source),
            Some(source),
            2
        ),
        Some(2)
    );
}

#[test]
fn owner_bound_to_local_reads_plain_owner_object_assignment() {
    let owner = owner_from("def check(x):\n    return x\n");
    assert!(owner_bound_to_local(
        &owner,
        "    helper = check\n    helper(10)\n"
    ));
    assert!(!owner_bound_to_local(&owner, "    check(10)\n"));
    assert!(!owner_bound_to_local(&owner, "    helper = check()\n"));
}

#[test]
fn literal_message_pattern_reads_both_assertion_forms() {
    assert_eq!(
        literal_message_pattern("pytest.raises(ValueError, match=\"bad\")"),
        Some("bad".to_string())
    );
    assert_eq!(
        literal_message_pattern("self.assertRaisesRegex(ValueError, 'bad', f, 1)"),
        Some("bad".to_string())
    );
    assert_eq!(
        literal_message_pattern("self.assertRaisesRegex(ValueError, expected_regex='bad')"),
        Some("bad".to_string())
    );
    for text in [
        "pytest.raises(ValueError)",
        "pytest.raises(ValueError, match=pattern)",
        "pytest.raises(ValueError, f, match=\"bad\")",
        "assert str(exc.value) == \"bad\"",
    ] {
        assert_eq!(literal_message_pattern(text), None, "{text}");
    }
}

#[test]
fn message_expr_reads_fstrings_and_literal_templates_with_plain_values() {
    let read = |source: &str| {
        let Ok(Mod::Module(module)) = parse_module_result(Path::new("<t>"), source) else {
            return None;
        };
        let [Stmt::Expr(expr)] = module.body.as_slice() else {
            return None;
        };
        message_expr(expr.value.as_ref())
    };
    let hole = |text: &str| text.replace('#', &HOLE.to_string());
    let text = |source: &str| read(source).map(|message| message.text);
    assert_eq!(text("f\"{v} is not valid\""), Some(hole("# is not valid")));
    assert_eq!(text("f\"a {self.x!r:>3} b\""), Some(hole("a # b")));
    assert_eq!(text("f\"{{v}} {v}\""), Some(hole("{v} #")));
    // The `=` debug form renders its own literal `x=` before the value.
    assert_eq!(text("f\"bad {x=}\""), Some(hole("bad x=#")));
    assert_eq!(text("\"%s is %d%%\" % (v, n)"), Some(hole("# is #%")));
    assert_eq!(text("\"%(name)s!\" % values"), Some(hole("#!")));
    assert_eq!(
        text("\"{} and {0:{w}}\".format(a, w=3)"),
        Some(hole("# and #"))
    );
    assert_eq!(text("\"{{}} {}\".format(a)"), Some(hole("{} #")));
    for unreadable in [
        "f\"{len(v)}\"",
        "f\"{v[0]}\"",
        "f\"{a + b}\"",
        "f\"{v:{w}}\"",
        "\"%s\" % f(v)",
        "\"%q\" % v",
        "\"%\" % v",
        "\"{\".format(v)",
        "\"}\".format(v)",
        "\"{}\".format(*args)",
        "\"{}\".format(**kw)",
        "\"{}\".join(v)",
        "name",
        "b\"bytes\"",
        "\"has \u{E000} already\"",
    ] {
        assert_eq!(read(unreadable), None, "{unreadable}");
    }
    let holes = |source: &str| read(source).map(|message| message.holes);
    assert_ne!(holes("f\"{v}\""), holes("f\"{v!r}\""));
    assert_ne!(holes("f\"{v}\""), holes("f\"{v:>3}\""));
    assert_ne!(holes("f\"{v}\""), holes("f\"{w}\""));
    assert_ne!(holes("\"%s\" % v"), holes("\"%r\" % v"));
    assert_eq!(holes("f\"a {v}\""), holes("f\"b {v}\""));
}

#[test]
fn changed_message_reads_an_interpolated_edit_only_when_its_values_are_unchanged() {
    let source = "def check(v):\n    raise ValueError(f\"{v} is not valid\")\n";
    let owner = owner_from(source);
    let old = "    raise ValueError(f\"{v} is not valid\")";
    assert_eq!(
        changed_message(
            "    raise ValueError(f\"{v} is not a valid\")",
            old,
            &owner,
            Some(source),
            2
        ),
        Some((
            "ValueError".to_string(),
            format!("{HOLE} is not valid"),
            format!("{HOLE} is not a valid"),
        ))
    );
    for new in [
        "    raise ValueError(f\"{v!r} is not a valid\")",
        "    raise ValueError(f\"{w} is not a valid\")",
        "    raise ValueError(f\"{v} is not a valid {v}\")",
        "    raise ValueError(\"v is not a valid\")",
    ] {
        assert_eq!(
            changed_message(new, old, &owner, Some(source), 2),
            None,
            "{new}"
        );
    }
}

#[test]
fn changed_message_reads_a_multiline_raise_message_that_closes_the_call() {
    let source = "def check(end):\n    if end:\n        raise ValueError(\n            f\"end must be -1 or nonnegative, got {end}\")\n";
    let owner = owner_from(source);
    let old = "            f\"end must be -1 or non-negative, got {end}\")";
    let new = "            f\"end must be -1 or nonnegative, got {end}\")";
    assert_eq!(
        changed_message(new, old, &owner, Some(source), 4),
        Some((
            "ValueError".to_string(),
            format!("end must be -1 or non-negative, got {HOLE}"),
            format!("end must be -1 or nonnegative, got {HOLE}"),
        ))
    );
    // The old line left its `)` to the next line: not the same shape.
    let split_old = "            f\"end must be -1 or non-negative, got {end}\"";
    assert_eq!(
        changed_message(new, split_old, &owner, Some(source), 4),
        None
    );
    assert_eq!(
        raise_message_line("            \"a {}\".format(end)"),
        Some((
            Message {
                text: format!("a {HOLE}"),
                holes: vec!["{}|end".to_string()],
            },
            false
        ))
    );
    for line in [
        "            f\"a {end}\", 1)",
        "            msg=f\"a {end}\")",
        "            f(\"a\"))",
    ] {
        assert_eq!(raise_message_line(line), None, "{line}");
    }
}

#[test]
fn pattern_reading_misses_text_only_when_no_match_can_cover_a_literal_character() {
    let hole = |text: &str| text.replace('#', &HOLE.to_string());
    assert_eq!(
        pattern_reading(
            "end must be -1",
            &hole("end must be -1 or non-negative, got #")
        ),
        PatternReading::Matches
    );
    assert_eq!(
        pattern_reading("maximum length", &hole("# is not valid version string")),
        PatternReading::MissesText
    );
    // A match may cover the value and the literal text: unknown.
    assert_eq!(
        pattern_reading("bad is not", &hole("# is not valid")),
        PatternReading::Unknown
    );
    assert_eq!(
        pattern_reading("not a", &hole("# is not a# valid")),
        PatternReading::Matches
    );
    assert_eq!(pattern_reading("x.y", &hole("x#")), PatternReading::Unknown);
    // Without values the reading is the plain literal match.
    assert_eq!(pattern_reading("abc", "xxabcxx"), PatternReading::Matches);
    assert_eq!(
        pattern_reading("abd", "xxabcxx"),
        PatternReading::MissesText
    );
    // The `.` wildcard never covers a literal newline.
    assert_eq!(
        pattern_reading("a.b", &hole("a\nb #")),
        PatternReading::MissesText
    );
}

/// A nested `def`, `class` or `lambda` binds names only in its own scope, so
/// the owner's raise still constructs the builtin it spells (#23255). One that
/// binds the class name in the owner's scope, or a `nonlocal` / `global` that
/// lets a nested scope rebind it, still refuses.
#[test]
fn a_nested_scope_leaves_the_raised_builtin_readable() {
    let read = |nested: &str| {
        let source = format!(
            "def check(x):\n    if x == 1:\n        raise ValueError(\"first\")\n{nested}\n    return x\n"
        );
        builtin_str_is_message(&owner_from(&source), Some(&source), "ValueError")
    };
    for nested in [
        "\n    def ret():\n        pass\n",
        "\n    def ret(ValueError):\n        return ValueError\n",
        "\n    class Inner:\n        ValueError = 3\n",
        "\n    key = lambda ValueError: ValueError\n",
    ] {
        assert!(read(nested), "{nested}");
    }
    for nested in [
        "\n    def ValueError():\n        pass\n",
        "\n    class ValueError(Exception):\n        pass\n",
        "\n    ValueError = TypeError\n",
        "\n    def ret():\n        global ValueError\n        ValueError = TypeError\n",
        "\n    y = 0\n\n    def ret():\n        nonlocal y\n        y = 1\n",
    ] {
        assert!(!read(nested), "{nested}");
    }
}
