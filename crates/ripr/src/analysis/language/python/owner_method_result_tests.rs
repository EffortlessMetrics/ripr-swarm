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
    let finding = classify_in(source, header, CHANGED_LINE, NEW_LINE, OLD_LINE, body)?;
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
    let finding = classify_in(source, header, CHANGED_LINE, NEW_LINE, OLD_LINE, body)?;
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
        "constructed receiver",
        "    v = Version(5)\n    out = v.bump_pre(\"\")\n    assert out == Version(5, \"1\")\n",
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
        "    v = Version(5)\n    v.bump_pre = lambda token: Version(5, \"1\")\n    out = v.bump_pre(\"\")\n    assert out == Version(5, \"1\")\n",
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
const LEDGER: &str = "class Ledger:\n    def __init__(self):\n        self.total = 0\n\n    def add(self, amount):\n        self.total += amount * 2\n        return amount\n";

#[test]
fn a_changed_field_write_is_not_credited_through_the_result() -> Result<(), String> {
    let finding = classify_in(
        LEDGER,
        "from fx.core import Ledger\n",
        6,
        "        self.total += amount * 2",
        "        self.total += amount",
        "    ledger = Ledger()\n    added = ledger.add(3)\n    assert added == 3\n",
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
