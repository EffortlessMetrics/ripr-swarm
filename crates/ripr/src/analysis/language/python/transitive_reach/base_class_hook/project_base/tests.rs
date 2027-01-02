#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use crate::analysis::language::python::classify::classify_change;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::analysis::language::python::related_tests::apply_class_facts;
use crate::domain::{ExposureClass, StaticLimitKind};
use std::path::Path;

const BASE: &str = "class Base:\n    def dumps(self, n):\n        return self.payload(n)\n\n    def payload(self, n):\n        return n\n";
const SUB: &str = "class Sub(Base):\n    def payload(self, n):\n        return n + 1  # changed\n";
const TEST: &str = "from pkg.m import Sub\n\n\ndef test_a():\n    assert Sub().dumps(1) == 2\n";

/// The missing lines of the changed line in `pkg/m.py`, beside `others`.
fn missing(source: &str, others: &[(&str, &str)], tests: &str) -> Result<String, String> {
    let file = Path::new("pkg/m.py");
    let (at, text) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("# changed"))
        .ok_or_else(|| "the source marks its changed line".to_string())?;
    let mut owners = extract_owners(file, source);
    for (other, source) in others {
        owners.extend(extract_owners(Path::new(other), source));
    }
    apply_class_facts(&mut owners);
    let tests = extract_tests(Path::new("tests/test_m.py"), tests);
    let finding = classify_change(file, at + 1, text, &owners, &tests)
        .ok_or_else(|| "the change must produce a finding".to_string())?;
    let missing = finding.missing.join("\n");
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{missing}");
    assert!(finding.related_tests.is_empty(), "{missing}");
    assert_eq!(
        finding.static_limit_kind == Some(StaticLimitKind::PythonTransitiveReachUnresolved),
        missing.contains("` calls `payload` itself"),
        "{missing}"
    );
    Ok(missing)
}

#[test]
fn a_method_that_a_base_class_in_another_file_calls_names_the_base() -> Result<(), String> {
    let imported = format!("from pkg.b import Base\n\n\n{SUB}");
    let renamed = format!(
        "from pkg.b import Base as Root\n\n\n{}",
        SUB.replace("(Base)", "(Root)")
    );
    let through_module = format!(
        "from pkg import b\n\n\n{}",
        SUB.replace("(Base)", "(b.Base)")
    );
    let in_function = format!("{imported}\n\ndef go(n):\n    return Sub().dumps(n)\n");
    for (what, source, tests, used) in [
        ("imported by name", imported.as_str(), TEST, "Sub"),
        ("imported under another name", &renamed, TEST, "Sub"),
        ("read from its module", &through_module, TEST, "Sub"),
        (
            "used by a function of the module",
            &in_function,
            "from pkg.m import go\n\n\ndef test_a():\n    assert go(1) == 2\n",
            "go",
        ),
    ] {
        let missing = missing(source, &[("pkg/b.py", BASE)], tests)?;
        assert!(
            missing.contains("`Base` calls `payload` itself"),
            "{what}: {missing}"
        );
        assert!(
            missing.contains(&format!("a test that uses `{used}`")),
            "{what}: {missing}"
        );
    }
    Ok(())
}

#[test]
fn a_mixin_is_run_through_the_class_that_joins_it_to_the_base() -> Result<(), String> {
    let mixin = SUB.replace("Sub(Base)", "Mix");
    let joined =
        "from pkg.b import Base\nfrom pkg.m import Mix\n\n\nclass Joined(Mix, Base):\n    pass\n";
    let tests = TEST.replace("pkg.m", "pkg.c").replace("Sub", "Joined");
    let others = [("pkg/b.py", BASE), ("pkg/c.py", joined)];
    let found = missing(&mixin, &others, &tests)?;
    assert!(
        found.contains("`Base` calls `payload` itself, so a test that uses `Joined`"),
        "{found}"
    );
    // The joining class has a method of its own in the mixin's place.
    let own = joined.replace(
        "    pass\n",
        "    def payload(self, n):\n        return 2\n",
    );
    let found = missing(&mixin, &[("pkg/b.py", BASE), ("pkg/c.py", &own)], &tests)?;
    assert!(!found.contains("itself"), "{found}");
    Ok(())
}

#[test]
fn a_base_that_does_not_call_the_method_says_nothing() -> Result<(), String> {
    let imported = format!("from pkg.b import Base\n\n\n{SUB}");
    let quiet = BASE.replace("self.payload(n)", "n");
    let elsewhere = imported.replace("pkg.b", "pkg.other");
    let unused = "from pkg.m import other\n\n\ndef test_a():\n    assert other() == 1\n";
    for (what, source, base, tests) in [
        (
            "the base never calls it",
            imported.as_str(),
            quiet.as_str(),
            TEST,
        ),
        (
            "a base of that name from another module",
            &elsewhere,
            BASE,
            TEST,
        ),
        ("no test uses the class", &imported, BASE, unused),
    ] {
        let missing = missing(source, &[("pkg/b.py", base)], tests)?;
        assert!(!missing.contains("itself"), "{what}: {missing}");
    }
    Ok(())
}
