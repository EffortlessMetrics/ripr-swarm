#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #16009: a changed non-string class attribute is exposed only when a
//! related test reads the name or calls a class method that reads it.

use super::super::classify::classify_change_with_source;
use super::super::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

const CLOCK: &str = "class Clock:\n    _PER_YEAR = 13\n    _PER_DAY = 24\n\n    def __init__(self, hours):\n        self.hours = hours\n\n    def days(self):\n        return self.hours // self._PER_DAY\n\n    def years(self, months):\n        return months // self._PER_YEAR\n\n    def total(self, months):\n        return self.years(months) + 1\n";
const OLD_LINE: &str = "    _PER_YEAR = 12";
const NEW_LINE: &str = "    _PER_YEAR = 13";
const DAYS_TEST: &str =
    "from clock import Clock\n\n\ndef test_days():\n    assert Clock(48).days() == 2\n";

fn classify(source: &str, line: usize, tests: &str) -> Result<Finding, String> {
    classify_lines(source, line, OLD_LINE, NEW_LINE, tests)
}

fn classify_lines(
    source: &str,
    line: usize,
    old_line: &str,
    new_line: &str,
    tests: &str,
) -> Result<Finding, String> {
    let file = Path::new("clock.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_clock.py"), tests);
    classify_change_with_source(
        file,
        line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "class attribute change must produce a finding".to_string())
}

#[test]
fn class_attribute_value_unread_by_related_tests_is_weakly_exposed() -> Result<(), String> {
    let finding = classify(CLOCK, 2, DAYS_TEST)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let missing = finding
        .activation
        .missing_discriminators
        .iter()
        .find(|missing| missing.value == "class attribute `_PER_YEAR` value `13`")
        .ok_or_else(|| format!("missing discriminator expected: {finding:?}"))?;
    assert!(
        missing.reason.contains("(`total`, `years`)") && missing.reason.contains("`12` -> `13`"),
        "{}",
        missing.reason
    );
    Ok(())
}

#[test]
fn class_attribute_value_stays_exposed_when_a_test_reads_it() -> Result<(), String> {
    for tests in [
        // A direct reader.
        "from clock import Clock\n\n\ndef test_years():\n    assert Clock(1).years(24) == 2\n",
        // A same-class caller of a reader.
        "from clock import Clock\n\n\ndef test_total():\n    assert Clock(1).total(24) == 3\n",
        // The name itself, from a test that never builds the class.
        "from clock import Clock\n\n\ndef test_days():\n    assert Clock(48).days() == 2\n\n\ndef test_attr():\n    assert Clock._PER_YEAR == 12\n",
    ] {
        let finding = classify(CLOCK, 2, tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{tests}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn class_attribute_value_fails_open_when_readers_are_not_all_in_the_class() -> Result<(), String> {
    let cases = [
        // Read on construction.
        CLOCK.replace("self.hours = hours", "self.hours = hours * self._PER_YEAR"),
        // A derived class constant reads it outside any method.
        CLOCK.replace(
            "    _PER_DAY = 24\n",
            "    _PER_DAY = 24\n    _TWICE = _PER_YEAR * 2\n",
        ),
        // A dunder calls a reader.
        format!("{CLOCK}\n    def __str__(self):\n        return str(self.years(12))\n"),
        // A decorated class (dataclass-like fields).
        format!("@decorate\n{CLOCK}"),
        // A base class can hold more readers.
        CLOCK.replace("class Clock:", "class Clock(Base):"),
        // Same-file code calls a reader on an instance the test never names.
        format!("{CLOCK}\n\ndef yearly(clock):\n    return clock.years(36)\n"),
        // A class-body alias publishes a reader under another name.
        format!("{CLOCK}\n    annual = years\n"),
    ];
    for source in &cases {
        let line = if source.starts_with('@') { 3 } else { 2 };
        let finding = classify(source, line, DAYS_TEST)?;
        // Fail open: the earlier verdict stands, and this gate adds nothing.
        assert_ne!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{source}: {finding:?}"
        );
        assert!(
            !finding
                .activation
                .missing_discriminators
                .iter()
                .any(|missing| missing.value.starts_with("class attribute `_PER_YEAR`")),
            "{source}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn class_attribute_value_with_an_effectful_initializer_fails_open() -> Result<(), String> {
    // The initializer's call can change state `days` reads, so a test on
    // `days` may observe the edit without reading `_PER_YEAR`.
    let source = "REGISTRY = {}\n\n\nclass Clock:\n    _PER_YEAR = REGISTRY.setdefault(\"months\", 13)\n\n    def days(self):\n        return REGISTRY[\"months\"]\n\n    def years(self, months):\n        return months // self._PER_YEAR\n";
    let finding = classify_lines(
        source,
        5,
        "    _PER_YEAR = REGISTRY.setdefault(\"months\", 12)",
        "    _PER_YEAR = REGISTRY.setdefault(\"months\", 13)",
        "from clock import Clock\n\n\ndef test_days():\n    assert Clock().days() == 13\n",
    )?;
    assert!(
        !finding
            .activation
            .missing_discriminators
            .iter()
            .any(|missing| missing.value.starts_with("class attribute `_PER_YEAR`")),
        "{finding:?}"
    );
    Ok(())
}

const DELTA: &str = "class Delta:\n    def __init__(self, n):\n        self.n = n\n\n    def nonempty(self):\n        return self.n != 0\n\n    def empty(self):\n        return self.n == 0\n\n    __bool__ = empty\n";

fn classify_delta(tests: &str) -> Result<Finding, String> {
    let file = Path::new("delta.py");
    let owners = extract_owners(file, DELTA);
    let tests = extract_tests(Path::new("tests/test_delta.py"), tests);
    classify_change_with_source(
        file,
        11,
        "    __bool__ = empty",
        Some("    __bool__ = nonempty"),
        &owners,
        &tests,
        Some(DELTA),
    )
    .ok_or_else(|| "dunder binding change must produce a finding".to_string())
}

#[test]
fn a_dunder_binding_no_related_test_dispatches_through_is_a_dynamic_dispatch_limit()
-> Result<(), String> {
    // The strong `Delta(1).n == 1` builds the class but never goes through
    // `__bool__`; before the limit it read `exposed`.
    let finding =
        classify_delta("from delta import Delta\n\n\ndef test_n():\n    assert Delta(1).n == 1\n")?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert_eq!(
        finding.static_limit_kind,
        Some(crate::domain::StaticLimitKind::DynamicDispatch),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn a_dunder_binding_a_related_test_spells_keeps_its_reading() -> Result<(), String> {
    for tests in [
        // The truthiness builtin.
        "from delta import Delta\n\n\ndef test_bool():\n    assert bool(Delta(1)) is True\n",
        // The dunder by name.
        "from delta import Delta\n\n\ndef test_bool():\n    assert Delta(1).__bool__() is True\n",
    ] {
        let finding = classify_delta(tests)?;
        assert_eq!(finding.static_limit_kind, None, "{tests}: {finding:?}");
        assert_ne!(finding.class, ExposureClass::StaticUnknown, "{tests}");
    }
    Ok(())
}

#[test]
fn a_non_dunder_alias_is_not_read_as_dunder_dispatch() -> Result<(), String> {
    // `_PER_YEAR` goes through the value reader gate, never this limit.
    let finding = classify(CLOCK, 2, DAYS_TEST)?;
    assert_eq!(finding.static_limit_kind, None, "{finding:?}");
    Ok(())
}

fn classify_source_lines(
    source: &str,
    line: usize,
    old_line: &str,
    new_line: &str,
    tests: &str,
) -> Result<Finding, String> {
    let file = Path::new("delta.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_delta.py"), tests);
    classify_change_with_source(
        file,
        line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "the change must produce a finding".to_string())
}

fn names_dunder_binding_limit(finding: &Finding) -> bool {
    finding
        .evidence
        .iter()
        .any(|line| line.contains("class dunder binding"))
}

#[test]
fn a_dunder_binding_reads_only_for_a_class_body_rebinding() -> Result<(), String> {
    // A module-level dunder after the class is not a class binding, even
    // when the file's first owner starts at the class header.
    let source = format!("{DELTA}\n\n__version_info__ = (1, 3)\n");
    let line = source
        .lines()
        .position(|text| text.starts_with("__version_info__"))
        .map(|index| index + 1)
        .ok_or("fixture must hold the module dunder")?;
    let finding = classify_source_lines(
        &source,
        line,
        "__version_info__ = (1, 2)",
        "__version_info__ = (1, 3)",
        "from delta import Delta\n\n\ndef test_n():\n    assert Delta(1).n == 1\n",
    )?;
    assert!(!names_dunder_binding_limit(&finding), "{finding:?}");
    // `__slots__` of string names is not a plain value, so it is not read.
    let source = DELTA.replace("    __bool__ = empty\n", "    __slots__ = (\"n\", \"m\")\n");
    let finding = classify_source_lines(
        &source,
        11,
        "    __slots__ = (\"n\",)",
        "    __slots__ = (\"n\", \"m\")",
        "from delta import Delta\n\n\ndef test_n():\n    assert Delta(1).n == 1\n",
    )?;
    assert!(!names_dunder_binding_limit(&finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_dunder_binding_reads_its_protocol_and_not_implicit_truthiness() -> Result<(), String> {
    // `len(..)` is the protocol of `__len__`, so the test keeps its reading.
    let source = DELTA.replace("    __bool__ = empty\n", "    __len__ = empty\n");
    let finding = classify_source_lines(
        &source,
        11,
        "    __len__ = nonempty",
        "    __len__ = empty",
        "from delta import Delta\n\n\ndef test_len():\n    assert len(Delta(1)) == 0\n",
    )?;
    assert!(!names_dunder_binding_limit(&finding), "{finding:?}");
    // Implicit truthiness is not read as dispatch through `__bool__`, and a
    // look-alike call is not the builtin.
    for tests in [
        "from delta import Delta\n\n\ndef test_if():\n    if Delta(1):\n        assert Delta(1).n == 1\n",
        "from delta import Delta, isbool\n\n\ndef test_n():\n    assert isbool(Delta(1).n) is False\n",
    ] {
        let finding = classify_delta(tests)?;
        assert!(names_dunder_binding_limit(&finding), "{tests}: {finding:?}");
    }
    Ok(())
}

fn classify_binding(
    source: &str,
    old_line: Option<&str>,
    new_line: &str,
    tests: &str,
) -> Result<Finding, String> {
    let line = source
        .lines()
        .position(|text| text == new_line)
        .map(|index| index + 1)
        .ok_or("fixture must hold the changed binding")?;
    let file = Path::new("delta.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_delta.py"), tests);
    classify_change_with_source(
        file,
        line,
        new_line,
        old_line,
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "the binding change must produce a finding".to_string())
}

const N_TEST: &str = "from delta import Delta\n\n\ndef test_n():\n    assert Delta(1).n == 1\n";

#[test]
fn an_added_or_renamed_dunder_binding_is_a_dynamic_dispatch_limit() -> Result<(), String> {
    // dateutil 4448b02bd1: `__nonzero__ = __bool__` is a new line.
    let added = DELTA.replace(
        "    __bool__ = empty\n",
        "    __bool__ = empty\n    __nonzero__ = __bool__\n",
    );
    let finding = classify_binding(&added, None, "    __nonzero__ = __bool__", N_TEST)?;
    assert!(names_dunder_binding_limit(&finding), "{finding:?}");
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("added `__nonzero__ = __bool__`")),
        "{finding:?}"
    );
    // The issue's rename: `__bool__ = nonempty` became `__nonzero__ = empty`.
    let renamed = DELTA.replace("    __bool__ = empty\n", "    __nonzero__ = empty\n");
    let finding = classify_binding(
        &renamed,
        Some("    __bool__ = nonempty"),
        "    __nonzero__ = empty",
        N_TEST,
    )?;
    assert!(names_dunder_binding_limit(&finding), "{finding:?}");
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("`__bool__ = nonempty` -> `__nonzero__ = empty`")),
        "{finding:?}"
    );
    // An unchanged binding is not an edit this limit reads.
    let finding = classify_binding(
        DELTA,
        Some("    __bool__ = empty"),
        "    __bool__ = empty",
        N_TEST,
    )?;
    assert!(!names_dunder_binding_limit(&finding), "{finding:?}");
    Ok(())
}

#[test]
fn an_equality_dunder_binding_needs_its_name_not_any_comparison() -> Result<(), String> {
    // Every oracle test spells `==`; that compares `Delta(1).n`, not two
    // `Delta` values, so it does not show dispatch through `__eq__`.
    let source = DELTA.replace("    __bool__ = empty\n", "    __eq__ = empty\n");
    let finding = classify_binding(
        &source,
        Some("    __eq__ = nonempty"),
        "    __eq__ = empty",
        N_TEST,
    )?;
    assert!(names_dunder_binding_limit(&finding), "{finding:?}");
    // Spelling the dunder keeps the reading.
    let finding = classify_binding(
        &source,
        Some("    __eq__ = nonempty"),
        "    __eq__ = empty",
        "from delta import Delta\n\n\ndef test_eq():\n    assert Delta(1).__eq__(Delta(1)) == 0\n",
    )?;
    assert!(!names_dunder_binding_limit(&finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_dunder_binding_mention_in_a_comment_or_string_is_not_dispatch() -> Result<(), String> {
    for tests in [
        "from delta import Delta\n\n\ndef test_n():\n    # bool(Delta(1)) and __bool__ are not checked here\n    assert Delta(1).n == 1\n",
        "from delta import Delta\n\n\ndef test_n():\n    assert Delta(1).n == 1, \"bool(Delta(1)) via __bool__\"\n",
        "from delta import Delta\n\n\ndef test_n():\n    \"\"\"Not about __bool__ or bool(x).\"\"\"\n    assert Delta(1).n == 1\n",
    ] {
        let finding = classify_delta(tests)?;
        assert!(names_dunder_binding_limit(&finding), "{tests}: {finding:?}");
    }
    Ok(())
}

#[test]
fn a_context_dunder_binding_needs_its_name_not_any_with_block() -> Result<(), String> {
    // `with pytest.raises(..)` runs `__exit__` of the raises context, not of
    // `Delta`, so it does not show dispatch through the changed binding.
    let source = DELTA.replace("    __bool__ = empty\n", "    __exit__ = empty\n");
    let finding = classify_binding(
        &source,
        Some("    __exit__ = nonempty"),
        "    __exit__ = empty",
        "import pytest\nfrom delta import Delta\n\n\ndef test_n():\n    with pytest.raises(ValueError):\n        Delta(\"x\").check()\n    assert Delta(1).n == 1\n",
    )?;
    assert!(names_dunder_binding_limit(&finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_dunder_binding_fails_open_for_decorated_classes_and_multi_target_bindings()
-> Result<(), String> {
    // A decorator can synthesize or wrap dunders.
    let decorated = format!("@total_ordering\n{DELTA}");
    let finding = classify_binding(
        &decorated,
        Some("    __bool__ = nonempty"),
        "    __bool__ = empty",
        N_TEST,
    )?;
    assert!(!names_dunder_binding_limit(&finding), "{finding:?}");
    // `a = b = x` is not a plain single-target binding.
    let chained = DELTA.replace(
        "    __bool__ = empty\n",
        "    __bool__ = __nonzero__ = empty\n",
    );
    let finding = classify_binding(
        &chained,
        Some("    __bool__ = __nonzero__ = nonempty"),
        "    __bool__ = __nonzero__ = empty",
        N_TEST,
    )?;
    assert!(!names_dunder_binding_limit(&finding), "{finding:?}");
    Ok(())
}

#[test]
fn excluded_dunders_need_their_name_not_generic_syntax() -> Result<(), String> {
    // Each generic spelling runs on a value that is not a `Delta`, so it does
    // not show dispatch through the changed binding; the spelled name does.
    for (dunder, generic) in [
        ("__ne__", "    assert Delta(1).n != 2\n"),
        ("__hash__", "    assert hash(Delta(1).n) == hash(1)\n"),
        ("__str__", "    assert str(Delta(1).n) == \"1\"\n"),
        ("__contains__", "    assert Delta(1).n in [1]\n"),
        (
            "__enter__",
            "    with pytest.raises(ValueError):\n        int(\"x\")\n    assert Delta(1).n == 1\n",
        ),
    ] {
        let new_line = format!("    {dunder} = empty");
        let old_line = format!("    {dunder} = nonempty");
        let source = DELTA.replace("    __bool__ = empty", &new_line);
        let tests = format!("import pytest\nfrom delta import Delta\n\n\ndef test_n():\n{generic}");
        let finding = classify_binding(&source, Some(&old_line), &new_line, &tests)?;
        assert!(
            names_dunder_binding_limit(&finding),
            "{dunder}: {finding:?}"
        );
        let spelled = format!(
            "from delta import Delta\n\n\ndef test_n():\n    assert Delta(1).{dunder}() == 0\n"
        );
        let finding = classify_binding(&source, Some(&old_line), &new_line, &spelled)?;
        assert!(
            !names_dunder_binding_limit(&finding),
            "{dunder}: {finding:?}"
        );
    }
    Ok(())
}

const DERIVED: &str = "class Base:\n    def label(self):\n        return 'clock'\n\n\n";

fn derived(base_block: &str, header: &str) -> (String, usize) {
    let source = format!(
        "{base_block}{}",
        CLOCK.replace("class Clock:", &format!("class Clock({header}):"))
    );
    let line = base_block.lines().count() + 2;
    (source, line)
}

#[test]
fn class_attribute_value_with_a_listable_same_file_base_is_weakly_exposed() -> Result<(), String> {
    for (base_block, header) in [
        (DERIVED.to_string(), "Base"),
        ("class Base(object):\n    pass\n\n\n".to_string(), "Base"),
        // A chain of plain same-file bases, and two bases.
        (
            "class Root:\n    pass\n\n\nclass Base(Root):\n    pass\n\n\n".to_string(),
            "Base",
        ),
        (
            "class Root:\n    pass\n\n\nclass Base:\n    pass\n\n\n".to_string(),
            "Root, Base",
        ),
    ] {
        let (source, line) = derived(&base_block, header);
        let finding = classify(&source, line, DAYS_TEST)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{source}: {finding:?}"
        );
    }
    // A test that calls a reader keeps the verdict under the same base.
    let (source, line) = derived(DERIVED, "Base");
    let finding = classify(
        &source,
        line,
        "from clock import Clock\n\n\ndef test_years():\n    assert Clock(48).years(24) == 2\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn class_attribute_value_fails_open_for_a_base_whose_readers_cannot_be_listed() -> Result<(), String>
{
    let cases = [
        // Imported, dotted or computed bases.
        ("from lib import Base\n\n\n".to_string(), "Base"),
        ("import lib\n\n\n".to_string(), "lib.Base"),
        (DERIVED.to_string(), "pick(Base)"),
        // A base method reads the name or calls a reader.
        (
            "class Base:\n    def more(self):\n        return self._PER_YEAR + 1\n\n\n".to_string(),
            "Base",
        ),
        (
            "class Base:\n    def more(self):\n        return self.years(24)\n\n\n".to_string(),
            "Base",
        ),
        // A reflective base can read a subclass attribute without naming it.
        (
            "class Base:\n    def __init_subclass__(cls):\n        cls.seen = True\n\n\n"
                .to_string(),
            "Base",
        ),
        (
            "class Base:\n    def dump(self):\n        return vars(type(self))\n\n\n".to_string(),
            "Base",
        ),
        // Decorated, keyword, rebound or twice-defined bases.
        ("@decorate\nclass Base:\n    pass\n\n\n".to_string(), "Base"),
        (
            "class Base(metaclass=Meta):\n    pass\n\n\n".to_string(),
            "Base",
        ),
        (
            "class Base:\n    pass\n\n\nBase = wrap(Base)\n\n\n".to_string(),
            "Base",
        ),
        (
            "class Base:\n    pass\n\n\nclass Base:\n    pass\n\n\n".to_string(),
            "Base",
        ),
        (
            "class Base:\n    pass\n\n\ndef Base():\n    pass\n\n\n".to_string(),
            "Base",
        ),
        // A listable base over one that is not.
        (
            "from lib import Root\n\n\nclass Base(Root):\n    pass\n\n\n".to_string(),
            "Base",
        ),
    ];
    for (base_block, header) in &cases {
        let (source, line) = derived(base_block, header);
        let finding = classify(&source, line, DAYS_TEST)?;
        assert_ne!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{source}: {finding:?}"
        );
    }
    Ok(())
}

/// `Clock` nested in `Outer`, with `outer_body` ahead of it in `Outer`.
fn nested(outer_body: &str, header: &str) -> (String, usize) {
    let clock = CLOCK
        .replace("class Clock:", &format!("class Clock{header}:"))
        .lines()
        .map(|text| {
            if text.is_empty() {
                String::new()
            } else {
                format!("    {text}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let source = format!(
        "from lib import Imported\n\n\nclass Base:\n    pass\n\n\nclass Outer:\n{outer_body}{clock}\n"
    );
    let line = 9 + outer_body.lines().count() + 1;
    (source, line)
}

#[test]
fn class_attribute_value_in_a_nested_class_fails_open_for_any_base_but_object() -> Result<(), String>
{
    // Base names resolve against module bindings only; the enclosing class
    // body can rebind `Base` to an imported class whose readers the file
    // does not show.
    let rebinding = "    Base = Imported\n\n";
    let (source, line) = nested(rebinding, "(Base)");
    let finding = classify_lines(
        &source,
        line,
        "        _PER_YEAR = 12",
        "        _PER_YEAR = 13",
        DAYS_TEST,
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "{source}: {finding:?}"
    );
    // The same nested class without a base keeps the gate.
    let (source, line) = nested("", "");
    let finding = classify_lines(
        &source,
        line,
        "        _PER_YEAR = 12",
        "        _PER_YEAR = 13",
        DAYS_TEST,
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "{source}: {finding:?}"
    );
    Ok(())
}

/// #18854: a reader counts only on an instance of the owner class. A
/// same-named method on another class's object reads another value.
#[test]
fn a_reader_name_on_another_class_does_not_observe_the_value() -> Result<(), String> {
    for tests in [
        // The issue's shape: the owner is built, but `.years(` runs on Cart.
        "from cart import Cart\nfrom clock import Clock\n\n\ndef test_days():\n    clock = Clock(48)\n    assert clock.days() == 2\n    assert Cart().years(24) == 0\n",
        // An unrelated local named like a reader's receiver.
        "from cart import Cart\nfrom clock import Clock\n\n\ndef test_days():\n    assert Clock(48).days() == 2\n    other = Cart()\n    assert other.total(24) == 0\n",
        // A local bound to the owner class and then rebound to another one.
        "from cart import Cart\nfrom clock import Clock\n\n\ndef test_days():\n    clock = Clock(48)\n    assert clock.days() == 2\n    clock = Cart()\n    assert clock.years(24) == 0\n",
    ] {
        let finding = classify(CLOCK, 2, tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{tests}: {finding:?}"
        );
    }
    Ok(())
}

/// #18854 controls: a reader on the class, an inline construction, a
/// once-bound local or a property read on it still observes the value.
#[test]
fn a_reader_on_an_owner_instance_still_observes_the_value() -> Result<(), String> {
    for tests in [
        "from clock import Clock\n\n\ndef test_years():\n    clock = Clock(1)\n    assert clock.years(24) == 2\n",
        "from clock import Clock\n\n\ndef test_total():\n    clock = Clock(1)\n    assert clock.total(24) == 3\n",
        "from clock import Clock as C\n\n\ndef test_years():\n    assert C(1).years(24) == 2\n",
    ] {
        let finding = classify(CLOCK, 2, tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{tests}: {finding:?}"
        );
    }
    let with_property = CLOCK.replace(
        "    def years(self, months):",
        "    @property\n    def yearly(self):\n        return self._PER_YEAR * 2\n\n    def years(self, months):",
    );
    for tests in [
        "from clock import Clock\n\n\ndef test_yearly():\n    clock = Clock(1)\n    assert clock.yearly == 26\n",
        "from clock import Clock\n\n\ndef test_yearly():\n    assert Clock(1).yearly == 26\n",
    ] {
        let finding = classify(&with_property, 2, tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{tests}: {finding:?}"
        );
    }
    Ok(())
}
