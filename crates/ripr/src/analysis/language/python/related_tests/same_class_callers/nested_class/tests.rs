//! #20581: a method of a nested class relates the tests that run the
//! enclosing class's methods entering it, through the weak relation only.

use super::nested_class_candidates;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::analysis::language::python::related_tests::apply_class_facts;
use crate::analysis::language::python::sink_alignment::{
    reset_uncached_test_body_parses, uncached_test_body_parses,
};
use crate::analysis::language::python::*;
use crate::domain::ExposureClass;
use std::path::Path;

const SPEC_PY: &str = "class Spec:
    def __init__(self, expression):
        self.parts = self.Parser.parse(expression)

    class Parser:
        @classmethod
        def parse(cls, expression):
            return [cls.parse_block(block) for block in expression.split(',')]

        @classmethod
        def parse_block(cls, block):
            return ('eq', block)

        @classmethod
        def unused(cls, block):
            return block * 2
";

/// The class and evidence for a change to the line `needle` of `source`.
fn read(
    source: &str,
    test_source: &str,
    needle: &str,
) -> Result<(ExposureClass, Vec<String>), String> {
    let owner_path = Path::new("src/spec.py");
    let mut owners = extract_owners(owner_path, source);
    apply_class_facts(&mut owners);
    let tests = extract_tests(Path::new("tests/test_behavior.py"), test_source);
    assert!(!tests.is_empty(), "the fixture must collect a test");
    let (index, line) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.trim() == needle)
        .ok_or_else(|| format!("no line `{needle}`"))?;
    classify_change(owner_path, index + 1, line, &owners, &tests)
        .map(|finding| (finding.class, finding.evidence))
        .ok_or_else(|| format!("expected a finding for `{needle}`"))
}

fn assert_reached(
    source: &str,
    test_source: &str,
    needle: &str,
    route: &str,
) -> Result<(), String> {
    let (class, evidence) = read(source, test_source, needle)?;
    assert_ne!(class, ExposureClass::NoStaticPath, "{test_source}");
    // Reach only: the relation carries no oracle.
    assert_ne!(class, ExposureClass::Exposed, "{test_source}");
    assert!(
        evidence.iter().any(|line| line.contains(route)),
        "{route}: {evidence:#?}"
    );
    Ok(())
}

fn assert_unreached(source: &str, test_source: &str, needle: &str) -> Result<(), String> {
    let (class, evidence) = read(source, test_source, needle)?;
    assert_eq!(
        class,
        ExposureClass::NoStaticPath,
        "{test_source}: {evidence:#?}"
    );
    Ok(())
}

const PARSE: &str = "return [cls.parse_block(block) for block in expression.split(',')]";
const PARSE_BLOCK: &str = "return ('eq', block)";
const CONSTRUCTS: &str =
    "from src.spec import Spec\n\ndef test_parts():\n    assert Spec('1').parts == [('eq', '1')]\n";

#[test]
fn constructing_the_outer_class_reaches_the_nested_methods() -> Result<(), String> {
    assert_reached(
        SPEC_PY,
        CONSTRUCTS,
        PARSE,
        "helper_owner_call: Spec.__init__ calls parse (",
    )?;
    assert_reached(
        SPEC_PY,
        CONSTRUCTS,
        PARSE_BLOCK,
        "helper_owner_call: Spec.__init__ calls parse_block through Parser.parse (",
    )
}

/// A conditional skip is the named limit only while no other test runs the
/// nested method. Beside a running one, the limit is that both reach the method
/// through its caller (#21313).
#[test]
fn a_conditionally_skipped_test_does_not_limit_a_running_one() -> Result<(), String> {
    let skipped = "@unittest.skipIf(DEBUG, 'slow')\ndef test_other():\n    assert Spec('2').parts == [('eq', '2')]\n";
    let alone = format!("import unittest\nfrom src.spec import Spec\n\n{skipped}");
    let (class, evidence) = read(SPEC_PY, &alone, PARSE)?;
    assert_eq!(class, ExposureClass::StaticUnknown, "{evidence:#?}");
    let through_caller = |evidence: &[String]| {
        evidence
            .iter()
            .any(|line| line.contains("python_transitive_reach_unresolved"))
    };
    assert!(!through_caller(&evidence), "{evidence:#?}");
    let beside = format!("import unittest\n{CONSTRUCTS}\n\n{skipped}");
    let (class, evidence) = read(SPEC_PY, &beside, PARSE)?;
    assert_eq!(class, ExposureClass::StaticUnknown, "{evidence:#?}");
    assert!(through_caller(&evidence), "{evidence:#?}");
    Ok(())
}

#[test]
fn a_nested_method_no_route_enters_stays_unreached() -> Result<(), String> {
    assert_unreached(SPEC_PY, CONSTRUCTS, "return block * 2")?;
    // The outer class never enters the nested one.
    let unentered = SPEC_PY.replace("self.Parser.parse(expression)", "[expression]");
    assert_unreached(&unentered, CONSTRUCTS, PARSE)?;
    // The test imports the class and never runs it.
    assert_unreached(
        SPEC_PY,
        "from src.spec import Spec\n\ndef test_name():\n    assert Spec.__name__ == 'Spec'\n",
        PARSE,
    )?;
    // Another module's `Spec`.
    assert_unreached(
        SPEC_PY,
        "from other.spec import Spec\n\ndef test_parts():\n    assert Spec('1').parts == [('eq', '1')]\n",
        PARSE,
    )
}

#[test]
fn entries_through_a_construction_a_local_and_the_class_name() -> Result<(), String> {
    for entering in [
        "self.Parser().parse(expression)",
        "Spec.Parser.parse(expression)",
        "Spec.Parser().parse(expression)",
    ] {
        let source = SPEC_PY.replace("self.Parser.parse(expression)", entering);
        assert_reached(&source, CONSTRUCTS, PARSE, "Spec.__init__ calls parse (")?;
    }
    let local = SPEC_PY.replace(
        "self.parts = self.Parser.parse(expression)",
        "parser = self.Parser()\n        self.parts = parser.parse(expression)",
    );
    assert_reached(&local, CONSTRUCTS, PARSE, "Spec.__init__ calls parse (")?;
    let rebound = SPEC_PY.replace(
        "self.parts = self.Parser.parse(expression)",
        "parser = self.Parser()\n        parser = Other()\n        self.parts = parser.parse(expression)",
    );
    assert_unreached(&rebound, CONSTRUCTS, PARSE)
}

#[test]
fn a_called_outer_method_needs_a_receiver_of_the_class() -> Result<(), String> {
    let source = SPEC_PY.replace(
        "    def __init__(self, expression):\n        self.parts = self.Parser.parse(expression)\n",
        "    def load(self, expression):\n        return self._load(expression)\n\n    def _load(self, expression):\n        return self.Parser.parse(expression)\n",
    );
    assert_reached(
        &source,
        "from src.spec import Spec\n\ndef test_load():\n    spec = Spec()\n    assert spec.load('1') == [('eq', '1')]\n",
        PARSE_BLOCK,
        "helper_owner_call: Spec.load calls parse_block through _load -> Parser.parse (",
    )?;
    // Construction alone runs neither `load` nor the nested class, and a
    // namesake method of another object is not the class's.
    assert_unreached(
        &source,
        "from src.spec import Spec\n\ndef test_load():\n    assert Spec() is not None\n",
        PARSE,
    )?;
    assert_unreached(
        &source,
        "from src.spec import Spec\nfrom other import Loader\n\ndef test_load():\n    Spec()\n    assert Loader().load('1') == []\n",
        PARSE,
    )
}

const BASES_PY: &str = "class Base:
    def __init__(self, expression):
        self.clause = self._clause(expression)

    def _clause(self, expression):
        raise NotImplementedError()


class Simple(Base):
    def _clause(self, expression):
        return self.Parser.parse(expression)

    class Parser:
        @classmethod
        def parse(cls, expression):
            return expression.split(',')


class Npm(Base):
    def _clause(self, expression):
        return self.Parser.parse(expression)

    class Parser:
        @classmethod
        def parse(cls, expression):
            return expression.split('||')


class Quiet(Simple):
    def _clause(self, expression):
        return []


class Loud(Simple):
    def shout(self):
        return self.clause
";

fn builds(class: &str) -> String {
    format!("import src.spec\n\ndef test_clause():\n    assert src.spec.{class}('1').clause\n")
}

#[test]
fn an_inherited_constructor_enters_the_subclass_it_builds() -> Result<(), String> {
    let simple = "return expression.split(',')";
    let npm = "return expression.split('||')";
    assert_reached(
        BASES_PY,
        &builds("Simple"),
        simple,
        "Simple.__init__ calls parse through _clause (",
    )?;
    assert_reached(
        BASES_PY,
        &builds("Loud"),
        simple,
        "Loud.__init__ calls parse through _clause (",
    )?;
    // Each class enters its own `Parser`, and an override that enters none
    // cuts the route.
    assert_unreached(BASES_PY, &builds("Simple"), npm)?;
    assert_unreached(BASES_PY, &builds("Quiet"), simple)?;
    assert_unreached(BASES_PY, &builds("Base"), simple)
}

#[test]
fn a_replaced_route_relates_nothing() -> Result<(), String> {
    for test in [
        "from src.spec import Spec\nfrom unittest import mock\n\ndef test_parts():\n    with mock.patch.object(Spec, 'Parser'):\n        assert Spec('1').parts\n",
        "from src.spec import Spec\n\ndef test_parts(monkeypatch):\n    monkeypatch.setattr(Spec.Parser, 'parse_block', lambda block: block)\n    assert Spec('1').parts == ['1']\n",
        "from src.spec import Spec\n\ndef test_parts():\n    Spec.Parser = Fast\n    assert Spec('1').parts == []\n",
        "from src.spec import Spec\nfrom unittest import mock\n\n@mock.patch('src.spec.Spec.Parser')\ndef test_parts(parser):\n    assert Spec('1').parts\n",
    ] {
        assert_unreached(SPEC_PY, test, PARSE)?;
    }
    // The module replaces the nested class after the definition.
    let replaced = format!("{SPEC_PY}\nSpec.Parser = Fast\n");
    assert_unreached(&replaced, CONSTRUCTS, PARSE)?;
    // A name the nested class binds twice is no hop.
    let rebound = format!("{SPEC_PY}\n        parse_block = str\n");
    assert_unreached(&rebound, CONSTRUCTS, PARSE_BLOCK)
}

fn cap_routes_source() -> String {
    let mut source = String::new();
    for index in 0..=30 {
        source.push_str(&format!(
            "class A{index:02}:\n    def e0(self):\n        return Spec.Parent.go(0)\n\n    def e1(self):\n        return Spec.Parent.go(1)\n\n"
        ));
    }
    source.push_str("class Spec:\n");
    for method in 0..=6 {
        source.push_str(&format!(
            "    def m{method}(self):\n        return self.Parent.go({method})\n\n"
        ));
    }
    source.push_str(
        "    class Parent:\n        @classmethod\n        def go(cls, t):\n            return t\n",
    );
    source
}

fn mention_only_tests(count: usize) -> String {
    let mut source = String::from("from src.routes import Spec\n\n");
    for index in 0..count {
        source.push_str(&format!(
            "def test_{index}():\n    assert Spec.__name__ == 'Spec'\n\n"
        ));
    }
    source
}

fn unrelated_tests(count: usize) -> String {
    let mut source = String::from("import unrelated\n\n");
    for index in 0..count {
        source.push_str(&format!("def test_{index}():\n    assert 1 == 1\n\n"));
    }
    source
}

#[test]
fn unrelated_tests_are_not_parsed() -> Result<(), String> {
    let owners = extract_owners(Path::new("src/routes.py"), &cap_routes_source());
    let mut owners = owners;
    apply_class_facts(&mut owners);
    let owner = owners
        .iter()
        .find(|owner| owner.class_path == "Spec.Parent" && owner.name == "go")
        .ok_or_else(|| "missing Spec.Parent.go".to_string())?;
    let tests = extract_tests(Path::new("tests/test_routes.py"), &unrelated_tests(120));
    reset_uncached_test_body_parses();
    let _ = nested_class_candidates(owner, &owners, &tests, &[]);
    let parses = uncached_test_body_parses();
    if parses != 0 {
        return Err(format!(
            "nested_class_candidates parsed {parses} unrelated test bodies, expected 0"
        ));
    }
    Ok(())
}

#[test]
fn a_cached_unparseable_body_is_not_reparsed_per_entry() -> Result<(), String> {
    let owners = extract_owners(Path::new("src/routes.py"), &cap_routes_source());
    let mut owners = owners;
    apply_class_facts(&mut owners);
    let owner = owners
        .iter()
        .find(|owner| owner.class_path == "Spec.Parent" && owner.name == "go")
        .ok_or_else(|| "missing Spec.Parent.go".to_string())?;
    if owner.class_facts.nested_class_entries.len() < 4 {
        return Err("fixture should exercise several entries".to_string());
    }
    let mut tests = extract_tests(
        Path::new("tests/test_routes.py"),
        "from src.routes import Spec\n\ndef test_broken():\n    assert Spec\n",
    );
    let test = tests
        .pop()
        .ok_or_else(|| "the fixture must collect a test".to_string())?;
    let mut test = test;
    test.body_text = "    assert Spec\n    (+)\n".to_string();
    let tests = vec![test];
    reset_uncached_test_body_parses();
    let _ = nested_class_candidates(owner, &owners, &tests, &[]);
    let parses = uncached_test_body_parses();
    if parses != 1 {
        return Err(format!(
            "expected one parse for a cached refusal, parsed {parses} times across {} entries",
            owner.class_facts.nested_class_entries.len()
        ));
    }
    Ok(())
}

#[test]
fn each_test_is_parsed_once_across_many_nested_class_entries() -> Result<(), String> {
    let owners = extract_owners(Path::new("src/routes.py"), &cap_routes_source());
    let mut owners = owners;
    apply_class_facts(&mut owners);
    let owner = owners
        .iter()
        .find(|owner| owner.class_path == "Spec.Parent" && owner.name == "go")
        .ok_or_else(|| "missing Spec.Parent.go".to_string())?;
    if owner.class_facts.nested_class_entries.len() < 4 {
        return Err(format!(
            "fixture should retain several nested-class entries (got {})",
            owner.class_facts.nested_class_entries.len()
        ));
    }
    let tests = extract_tests(Path::new("tests/test_routes.py"), &mention_only_tests(48));
    reset_uncached_test_body_parses();
    let _ = nested_class_candidates(owner, &owners, &tests, &[]);
    let parses = uncached_test_body_parses();
    if parses > tests.len() {
        return Err(format!(
            "nested_class_candidates parsed {parses} test bodies for {} tests and {} entries (expected at most one parse per test)",
            tests.len(),
            owner.class_facts.nested_class_entries.len()
        ));
    }
    Ok(())
}

#[test]
fn nested_class_candidate_scan_stays_linear_in_test_count() -> Result<(), String> {
    crate::testing::scale::assert_growth_within("nested_class_candidates", 120, 240, 3, |tests| {
        let owners = extract_owners(Path::new("src/routes.py"), &cap_routes_source());
        let mut owners = owners;
        apply_class_facts(&mut owners);
        let owner = owners
            .iter()
            .find(|owner| owner.class_path == "Spec.Parent" && owner.name == "go");
        let tests = extract_tests(
            Path::new("tests/test_routes.py"),
            &mention_only_tests(tests),
        );
        if let Some(owner) = owner {
            let _ = nested_class_candidates(owner, &owners, &tests, &[]);
        }
    });
    Ok(())
}

#[test]
fn an_outer_method_entry_still_relates_under_the_entry_cap() -> Result<(), String> {
    let source = cap_routes_source();
    let owner_path = Path::new("src/routes.py");
    let test_source =
        "from src.routes import Spec\n\ndef test_m6():\n    assert Spec().m6(3) == 3\n";
    let needle = "return t";
    let mut owners = extract_owners(owner_path, &source);
    apply_class_facts(&mut owners);
    let tests = extract_tests(Path::new("tests/test_routes.py"), test_source);
    let (index, line) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.trim() == needle)
        .ok_or_else(|| format!("no line `{needle}`"))?;
    let (class, evidence) = classify_change(owner_path, index + 1, line, &owners, &tests)
        .map(|finding| (finding.class, finding.evidence))
        .ok_or_else(|| "expected a finding for m6".to_string())?;
    assert_ne!(class, ExposureClass::NoStaticPath, "{evidence:#?}");
    assert!(
        evidence
            .iter()
            .any(|line| line.contains("helper_owner_call: Spec.m6 calls go (")),
        "{evidence:#?}"
    );
    Ok(())
}
