//! Owner-result observation for a method owner (#17883).
//!
//! Every case changes the same predicate on the owner's parameter
//! (`if token == "":` -> `if token != "":`), the shape whose name-coincidence
//! credit #17434 removed. A test that compares the owner's result on a
//! receiver bound to the owner's class is credited through
//! `strong_oracle_observes_owner_method_result`; every receiver, result or
//! comparison this module cannot identify keeps the orthogonal reading.

use super::owners_tests::{extract_owners, extract_tests};
use super::related_tests::apply_class_facts;
use super::*;
use std::path::Path;

const SOURCE: &str = "class Version:\n    def __init__(self, patch, pre=None):\n        self.patch = patch\n        self.pre = pre\n\n    @classmethod\n    def parse(cls, text):\n        parts = text.split(\"-\")\n        if len(parts) > 1:\n            return cls(int(parts[0]), parts[1])\n        return cls(int(parts[0]))\n\n    @classmethod\n    def load(cls, text):\n        return Other()\n\n    @classmethod\n    def maybe(cls, text):\n        if text:\n            return cls(int(text))\n        return Other()\n\n    def bump_pre(self, token=\"rc\"):\n        if token != \"\":\n            pre = \"1\"\n        else:\n            pre = token + \".1\"\n        return Version(self.patch, pre)\n\n\nclass Other:\n    def bump_pre(self, token=\"rc\"):\n        return Version(5, \"1\")\n";
const CHANGED_LINE: usize = 24;
const NEW_LINE: &str = "        if token != \"\":";
const OLD_LINE: &str = "        if token == \"\":";
const REASON: &str = "strong_oracle_observes_owner_method_result";

fn classify_in(
    source: &str,
    imports: &str,
    changed_line: usize,
    new_line: &str,
    old_line: &str,
    body: &str,
) -> Result<Finding, String> {
    let header = format!("from fx.core import {imports}\n");
    classify_under(source, &header, changed_line, new_line, old_line, body)
}

/// [`classify_in`] under the test module's own import `header`.
fn classify_under(
    source: &str,
    header: &str,
    changed_line: usize,
    new_line: &str,
    old_line: &str,
    body: &str,
) -> Result<Finding, String> {
    let mut owners = extract_owners(Path::new("src/fx/core.py"), source);
    apply_class_facts(&mut owners);
    let test_src = format!("{header}\n\ndef test_it():\n{body}");
    let tests = extract_tests(Path::new("tests/test_t.py"), &test_src);
    if tests.len() != 1 {
        return Err(format!("fixture must parse one test: {test_src}"));
    }
    if source.lines().nth(changed_line - 1) != Some(new_line) {
        return Err(format!("line {changed_line} must be the changed line"));
    }
    classify_change_with_source(
        Path::new("src/fx/core.py"),
        changed_line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "the change must yield a finding".to_string())
}

fn assert_credited(case: &str, body: &str) -> Result<(), String> {
    credited_in(SOURCE, "from fx.core import Version, Other\n", case, body)
}

fn credited_in(source: &str, header: &str, case: &str, body: &str) -> Result<(), String> {
    let finding = classify_under(source, header, CHANGED_LINE, NEW_LINE, OLD_LINE, body)?;
    if finding.class != ExposureClass::Exposed
        || finding.oracle_alignment.as_deref() != Some("direct")
        || finding.alignment_reason.as_deref() != Some(REASON)
    {
        return Err(format!(
            "{case}: expected exposed through {REASON}, got {:?} {:?} {:?}",
            finding.class, finding.oracle_alignment, finding.alignment_reason
        ));
    }
    Ok(())
}

fn assert_unread(case: &str, body: &str) -> Result<(), String> {
    unread_in(SOURCE, "from fx.core import Version, Other\n", case, body)
}

fn unread_in(source: &str, header: &str, case: &str, body: &str) -> Result<(), String> {
    let finding = classify_under(source, header, CHANGED_LINE, NEW_LINE, OLD_LINE, body)?;
    if finding.class == ExposureClass::Exposed
        || finding.alignment_reason.as_deref() == Some(REASON)
    {
        return Err(format!(
            "{case}: expected no owner-result credit, got {:?} {:?} {:?}",
            finding.class, finding.oracle_alignment, finding.alignment_reason
        ));
    }
    Ok(())
}

const TARGET_REBOUND_FACTORY: &str = "class Rival:\n    def total(self, token=\"rc\"):\n        return Target(5, \"1\")\n\n\nclass Target:\n    def __init__(self, n, pre=None):\n        self.n = n\n        self.pre = pre\n\n    @classmethod\n    def make(cls, n):\n        return cls(n)\n\n    make = Rival\n\n    def total(self, token=\"rc\"):\n        if token != \"\":\n            pre = \"1\"\n        else:\n            pre = token + \".1\"\n        return Target(self.n, pre)\n";
const TARGET_SINGLE_FACTORY: &str = "class Rival:\n    def total(self, token=\"rc\"):\n        return Target(5, \"1\")\n\n\nclass Target:\n    def __init__(self, n, pre=None):\n        self.n = n\n        self.pre = pre\n\n    @classmethod\n    def make(cls, n):\n        return cls(n)\n\n    def total(self, token=\"rc\"):\n        if token != \"\":\n            pre = \"1\"\n        else:\n            pre = token + \".1\"\n        return Target(self.n, pre)\n";
const TARGET_RETURN_LINE: usize = 18;
const TARGET_RETURN_NEW: &str = "        if token != \"\":";
const TARGET_RETURN_OLD: &str = "        if token == \"\":";

#[test]
fn a_class_body_rebound_factory_is_not_an_instance_factory() -> Result<(), String> {
    let mut owners = extract_owners(Path::new("src/fx/core.py"), TARGET_REBOUND_FACTORY);
    apply_class_facts(&mut owners);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Target.total")
        .ok_or("fixture must define Target.total")?;
    if !owner.class_facts.instance_factories.is_empty() {
        return Err(format!(
            "a class-body rebound of `make` must not list factories, got {:?}",
            owner.class_facts.instance_factories
        ));
    }
    let rebound_changed = TARGET_REBOUND_FACTORY.replace(TARGET_RETURN_OLD, TARGET_RETURN_NEW);
    let finding = classify_in(
        &rebound_changed,
        "Target, Rival",
        TARGET_RETURN_LINE,
        TARGET_RETURN_NEW,
        TARGET_RETURN_OLD,
        "    assert Target.make(5).total(\"\") == Target(5, \"1\")\n",
    )?;
    if finding.class == ExposureClass::Exposed
        || finding.alignment_reason.as_deref() == Some(REASON)
    {
        return Err(format!(
            "factory rebound through Rival.total must not credit Target.total, got {:?} {:?}",
            finding.class, finding.alignment_reason
        ));
    }
    let mut owners = extract_owners(Path::new("src/fx/core.py"), TARGET_SINGLE_FACTORY);
    apply_class_facts(&mut owners);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Target.total")
        .ok_or("fixture must define Target.total")?;
    if owner.class_facts.instance_factories.as_slice() != ["make".to_string()] {
        return Err(format!(
            "a single-bound `@classmethod make` stays a factory, got {:?}",
            owner.class_facts.instance_factories
        ));
    }
    let single_changed = TARGET_SINGLE_FACTORY.replace(TARGET_RETURN_OLD, TARGET_RETURN_NEW);
    let credited = classify_in(
        &single_changed,
        "Target, Rival",
        16,
        TARGET_RETURN_NEW,
        TARGET_RETURN_OLD,
        "    v = Target.make(5)\n    assert v.total(\"\") == Target(5, \"1\")\n",
    )?;
    if credited.class != ExposureClass::Exposed
        || credited.alignment_reason.as_deref() != Some(REASON)
    {
        return Err(format!(
            "a single-bound factory on a Target instance should credit, got {:?} {:?}",
            credited.class, credited.alignment_reason
        ));
    }
    Ok(())
}

#[test]
fn alternate_constructors_are_recorded_per_class() -> Result<(), String> {
    let mut owners = extract_owners(Path::new("src/fx/core.py"), SOURCE);
    apply_class_facts(&mut owners);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Version.bump_pre")
        .ok_or("fixture must define Version.bump_pre")?;
    if owner.class_facts.instance_factories.as_slice() != ["parse".to_string()] {
        return Err(format!(
            "only `parse` returns `cls(...)` on every path, got {:?}",
            owner.class_facts.instance_factories
        ));
    }
    let other = owners
        .iter()
        .find(|owner| owner.qualified_name == "Other.bump_pre")
        .ok_or("fixture must define Other.bump_pre")?;
    if !other.class_facts.instance_factories.is_empty() {
        return Err("another class must not inherit the factories".to_string());
    }
    Ok(())
}

#[test]
fn an_exact_assertion_on_a_result_local_is_credited() -> Result<(), String> {
    assert_credited(
        "alternate-constructor receiver",
        "    v = Version.parse(\"5\")\n    out = v.bump_pre(\"\")\n    assert out == Version(5, \"1\")\n",
    )?;
    assert_credited(
        "unittest-style equality under a materializer",
        "    v = Version(5)\n    out = v.bump_pre(\"\")\n    check.assertEqual([Version(5, \"1\")], list(out))\n",
    )?;
    assert_credited(
        "result local rebound to another owner call",
        "    v = Version(5)\n    out = v.bump_pre(\"x\")\n    assert out == Version(5, \"x.1\")\n    out = v.bump_pre(\"\")\n    assert out == Version(5, \"1\")\n",
    )
}

#[test]
fn a_receiver_from_a_generic_alias_or_alternate_constructor_is_bound() -> Result<(), String> {
    assert_credited(
        "subscripted generic alias",
        "    v = Version[int](5)\n    out = v.bump_pre(\"\")\n    assert out == Version(5, \"1\")\n",
    )?;
    assert_credited(
        "alternate constructor bound to a local",
        "    v = Version.parse(\"5\")\n    assert v.bump_pre(\"\") == Version(5, \"1\")\n",
    )?;
    assert_credited(
        "inline alternate constructor under str",
        "    assert str(Version.parse(\"5\").bump_pre(\"\")) == \"5-1\"\n",
    )
}

#[test]
fn an_unidentified_receiver_is_not_credited() -> Result<(), String> {
    assert_unread(
        "another class's same-named method",
        "    v = Version(5)\n    o = Other()\n    out = o.bump_pre(\"\")\n    assert out == Version(5, \"1\")\n",
    )?;
    assert_unread(
        "classmethod that returns another class",
        "    v = Version.load(\"5\")\n    out = v.bump_pre(\"\")\n    assert out == Version(5, \"1\")\n",
    )?;
    assert_unread(
        "classmethod that returns the class on one path only",
        "    v = Version.maybe(\"5\")\n    out = v.bump_pre(\"\")\n    assert out == Version(5, \"1\")\n",
    )?;
    assert_unread(
        "receiver rebound to another class",
        "    v = Version(5)\n    v = Other()\n    out = v.bump_pre(\"\")\n    assert out == Version(5, \"1\")\n",
    )?;
    assert_unread(
        "method replaced on the instance",
        "    v = Version.parse(\"5\")\n    v.bump_pre = lambda token: Version(5, \"1\")\n    out = v.bump_pre(\"\")\n    assert out == Version(5, \"1\")\n",
    )
}

#[test]
fn a_comparison_that_is_not_the_owners_result_is_not_credited() -> Result<(), String> {
    assert_unread(
        "expected side is the owner's own output",
        "    v = Version(5)\n    a = v.bump_pre(\"\")\n    b = v.bump_pre(\"\")\n    assert a == b\n",
    )?;
    assert_unread(
        "result local rebound to another value",
        "    v = Version(5)\n    out = v.bump_pre(\"\")\n    out = Version(5, \"1\")\n    assert out == Version(5, \"1\")\n",
    )?;
    assert_unread(
        "result under a wrapper that may ignore it",
        "    v = Version(5)\n    out = v.bump_pre(\"\")\n    assert bool(out) == True\n",
    )?;
    assert_unread(
        "attribute of the result",
        "    v = Version.parse(\"5\")\n    out = v.bump_pre(\"\")\n    assert out.pre == \"1\"\n",
    )?;
    // #18849: these wrappers erase order or repeats, so an edit that only
    // reorders or repeats elements passes the same comparison.
    for callee in ["assertCountEqual", "assertItemsEqual", "assertSetEqual"] {
        assert_unread(
            &format!("`{callee}` ignores order or repeats"),
            &format!(
                "    v = Version(5)\n    out = v.bump_pre(\"\")\n    check.{callee}([Version(5, \"1\")], list(out))\n"
            ),
        )?;
    }
    for wrapper in ["set", "frozenset", "sorted"] {
        assert_unread(
            &format!("result under `{wrapper}`"),
            &format!(
                "    v = Version(5)\n    out = v.bump_pre(\"\")\n    check.assertEqual({wrapper}([Version(5, \"1\")]), {wrapper}(out))\n"
            ),
        )?;
    }
    Ok(())
}

/// #18849: `add` returns its argument; the changed line only writes
/// `self.total`, so an exact pin on the result passes before and after.
const LEDGER: &str = "class Ledger:\n    def __init__(self):\n        self.total = 0\n\n    @classmethod\n    def start(cls):\n        return cls()\n\n    def add(self, amount):\n        self.total += amount * 2\n        return amount\n";

#[test]
fn a_changed_field_write_is_not_credited_through_the_result() -> Result<(), String> {
    let finding = classify_in(
        LEDGER,
        "Ledger",
        10,
        "        self.total += amount * 2",
        "        self.total += amount",
        "    ledger = Ledger.start()\n    added = ledger.add(3)\n    assert added == 3\n",
    )?;
    if finding.class == ExposureClass::Exposed
        || finding.alignment_reason.as_deref() == Some(REASON)
    {
        return Err(format!(
            "a self-field write must not be credited through the result, got {:?} {:?} {:?}",
            finding.class, finding.oracle_alignment, finding.alignment_reason
        ));
    }
    Ok(())
}

/// #18849 review: an alternate-constructor receiver with a changed line the
/// result does not depend on, or a value edit with an input both versions
/// map alike.
const COUNTER: &str = "class Counter:\n    def __init__(self, v):\n        self.v = v\n\n    @classmethod\n    def parse(cls, text):\n        return cls(int(text))\n\n    def bump(self):\n        tmp = self.v * 4\n        return self.v\n\n    def step(self):\n        return self.v * 2\n";

#[test]
fn a_change_the_result_does_not_depend_on_is_not_credited() -> Result<(), String> {
    for (case, line, new_line, old_line, body) in [
        (
            "dead local",
            10,
            "        tmp = self.v * 4",
            "        tmp = self.v * 3",
            "    assert Counter.parse(\"1\").bump() == 1\n",
        ),
        (
            "value edit at an input both versions map alike",
            14,
            "        return self.v * 2",
            "        return self.v + 1",
            "    assert Counter.parse(\"1\").step() == 2\n",
        ),
    ] {
        let finding = classify_in(COUNTER, "Counter", line, new_line, old_line, body)?;
        if finding.class == ExposureClass::Exposed
            || finding.alignment_reason.as_deref() == Some(REASON)
        {
            return Err(format!(
                "{case}: expected no owner-result credit, got {:?} {:?} {:?}",
                finding.class, finding.oracle_alignment, finding.alignment_reason
            ));
        }
    }
    Ok(())
}

#[test]
fn only_a_line_that_decides_the_returned_value_feeds_the_result() -> Result<(), String> {
    let source = "class Box:\n    def f(self, num):\n        tmp = num * 3\n        if num > 0:\n            self.seen = num\n        if num > 1:\n            out = 1\n        else:\n            out = 2\n        return out\n\n    def g(self, flag):\n        if flag:\n            return 1\n        return 0\n";
    let owners = extract_owners(Path::new("src/fx/core.py"), source);
    let owner_named = |name: &str| {
        owners
            .iter()
            .find(|owner| owner.name == name)
            .ok_or_else(|| format!("fixture must define {name}"))
    };
    let f = owner_named("f")?;
    let g = owner_named("g")?;
    for (owner, line, feeds) in [
        (f, 3, false), // dead local
        (f, 4, false), // arm only writes a field
        (f, 6, true),  // arms bind the returned local
        (f, 10, true), // the return itself
        (g, 13, true), // arm returns
        (g, 14, true), // return inside the arm
    ] {
        let read = super::owner_method_result::changed_line_feeds_return(source, owner, line);
        if read != feeds {
            return Err(format!(
                "{}:{line}: expected {feeds}, got {read}",
                owner.name
            ));
        }
    }
    Ok(())
}

/// Review of #18759: one result local read on both sides of the equality
/// (`out["a"] == out["b"]`) compares two parts of the same output, which a
/// changed condition moves together.
#[test]
fn one_result_local_on_both_sides_is_not_credited() -> Result<(), String> {
    let source = "class View:\n    def headers(self, code):\n        h = {}\n        if code >= 500:\n            h[\"a\"] = 1\n            h[\"b\"] = 1\n        else:\n            h[\"a\"] = 2\n            h[\"b\"] = 2\n        return h\n";
    let finding = classify_in(
        source,
        "View",
        4,
        "        if code >= 500:",
        "        if code > 500:",
        "    out = View().headers(500)\n    assert out[\"a\"] == out[\"b\"]\n",
    )?;
    if finding.class == ExposureClass::Exposed {
        return Err(format!(
            "both operands read the owner's result, got {:?} {:?} {:?}",
            finding.class, finding.oracle_alignment, finding.alignment_reason
        ));
    }
    let control = classify_in(
        source,
        "View",
        4,
        "        if code >= 500:",
        "        if code > 500:",
        "    out = View().headers(500)\n    assert out[\"a\"] == 1\n",
    )?;
    if control.class != ExposureClass::Exposed {
        return Err(format!(
            "control: one operand reads the result and is expected exposed, got {:?} {:?} {:?}",
            control.class, control.oracle_alignment, control.alignment_reason
        ));
    }
    Ok(())
}

// Module-level factory functions (#18216), appended after the class so the
// changed line keeps its number.
const FACTORIES: &str = "\n\ndef make(patch, pre=None):\n    return Version(patch, pre)\n\n\ndef make_doc(patch):\n    \"\"\"Build one.\"\"\"\n    if patch < 0:\n        raise ValueError(patch)\n    return Version(patch)\n\n\ndef make_other(patch):\n    return Other()\n\n\ndef make_mixed(patch):\n    if patch:\n        return Version(patch)\n    return Other()\n\n\ndef make_one_path(patch):\n    if patch:\n        return Version(patch)\n\n\ndef make_bare(patch):\n    return\n\n\ndef make_none(patch):\n    Version(patch)\n\n\nCACHED = Version(1)\n\n\ndef make_cached(patch):\n    return CACHED\n\n\ndef make_mutated(patch):\n    v = Version(patch)\n    v.pre = \"x\"\n    return v\n\n\nclass Sub(Version):\n    pass\n\n\ndef make_sub(patch):\n    return Sub(patch)\n\n\ndef make_alt(patch):\n    return Version.parse(str(patch))\n\n\ndef make_shadowed(Version):\n    return Version(5)\n\n\ndef make_gen(patch):\n    yield Version(patch)\n\n\nasync def make_async(patch):\n    return Version(patch)\n\n\ndef make_twice(patch):\n    return Version(patch)\n\n\ndef make_twice(patch):\n    return Other()\n\n\ndef make_rebound(patch):\n    return Version(patch)\n\n\nmake_rebound = make_other\n\n\ndef decorate(fn):\n    return fn\n\n\n@decorate\ndef make_decorated(patch):\n    return Version(patch)\n";
const FACTORY_HEADER: &str = "from fx.core import Version, Other, make, make_doc, make_other, make_mixed, make_one_path, make_bare, make_none, make_cached, make_mutated, make_sub, make_alt, make_shadowed, make_gen, make_async, make_twice, make_rebound, make_decorated\n";

fn factory_source() -> String {
    format!("{SOURCE}{FACTORIES}")
}

const FACTORY_BODY: &str =
    "    v = NAME(5)\n    out = v.bump_pre(\"\")\n    assert out == Version(5, \"1\")\n";

#[test]
fn a_receiver_from_a_module_level_factory_is_bound() -> Result<(), String> {
    let source = factory_source();
    for name in ["make", "make_doc"] {
        credited_in(
            &source,
            FACTORY_HEADER,
            name,
            &FACTORY_BODY.replace("NAME", name),
        )?;
    }
    credited_in(
        &source,
        FACTORY_HEADER,
        "inline call under a result assertion",
        "    assert make(5).bump_pre(\"\") == Version(5, \"1\")\n",
    )?;
    credited_in(
        &source,
        "import fx.core as core\nfrom fx.core import Version\n",
        "module-qualified factory",
        "    v = core.make(5)\n    assert v.bump_pre(\"\") == Version(5, \"1\")\n",
    )
}

#[test]
fn a_factory_that_may_not_return_exactly_the_class_binds_nothing() -> Result<(), String> {
    let source = factory_source();
    for name in [
        "make_other",
        "make_mixed",
        "make_one_path",
        "make_bare",
        "make_none",
        "make_cached",
        "make_mutated",
        "make_sub",
        "make_alt",
        "make_shadowed",
        "make_gen",
        "make_async",
        "make_twice",
        "make_rebound",
        "make_decorated",
    ] {
        unread_in(
            &source,
            FACTORY_HEADER,
            name,
            &FACTORY_BODY.replace("NAME", name),
        )?;
    }
    Ok(())
}

#[test]
fn a_factory_name_the_test_cannot_trust_binds_nothing() -> Result<(), String> {
    let source = factory_source();
    unread_in(
        &source,
        FACTORY_HEADER,
        "shadowed by a local",
        "    make = Other\n    v = make()\n    assert v.bump_pre(\"\") == Version(5, \"1\")\n",
    )?;
    unread_in(
        &source,
        "from fx.core import Version, Other\nfrom elsewhere import make\n",
        "imported from a module that is not the owner's",
        "    v = make(5)\n    assert v.bump_pre(\"\") == Version(5, \"1\")\n",
    )?;
    unread_in(
        &source,
        "from fx.core import Version, Other\n",
        "never imported",
        "    v = make(5)\n    assert v.bump_pre(\"\") == Version(5, \"1\")\n",
    )?;
    unread_in(
        &source,
        "from fx.core import Version, Other\nfrom fx.core import make as build\nfrom elsewhere import make as build\n",
        "alias imported twice",
        "    v = build(5)\n    assert v.bump_pre(\"\") == Version(5, \"1\")\n",
    )
}

#[test]
fn a_class_that_may_build_or_run_something_else_has_no_factory() -> Result<(), String> {
    let source = factory_source();
    let new = source.replace(
        "\n\n\nclass Other:",
        "\n\n    def __new__(cls, *args):\n        return Other()\n\n\nclass Other:",
    );
    let based = source.replace("class Version:", "class Version(Other):");
    let replaced =
        format!("{source}\n\nVersion.bump_pre = lambda self, token: Version(5, \"1\")\n");
    for (case, changed) in [
        ("own __new__", new),
        ("a base class", based),
        ("replaced method", replaced),
    ] {
        if changed == source {
            return Err(format!("{case}: the source must change"));
        }
        unread_in(
            &changed,
            FACTORY_HEADER,
            case,
            &FACTORY_BODY.replace("NAME", "make"),
        )?;
    }
    Ok(())
}

#[test]
fn module_factories_are_recorded_per_class() -> Result<(), String> {
    let source = factory_source();
    let mut owners = extract_owners(Path::new("src/fx/core.py"), &source);
    apply_class_facts(&mut owners);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Version.bump_pre")
        .ok_or("fixture must define Version.bump_pre")?;
    let mut got = owner.class_facts.module_factories.as_ref().clone();
    got.sort();
    if got != ["make".to_string(), "make_doc".to_string()] {
        return Err(format!("unexpected module factories {got:?}"));
    }
    Ok(())
}
