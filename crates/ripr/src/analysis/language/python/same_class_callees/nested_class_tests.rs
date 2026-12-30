#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::NestedClassEntry;
use crate::analysis::language::python::owners_tests::extract_owners;
use crate::analysis::language::python::related_tests::apply_class_facts;
use std::path::Path;

fn capped_source() -> String {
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

fn nested_go_entries(source: &str) -> Result<Vec<NestedClassEntry>, String> {
    let path = Path::new("src/routes.py");
    let mut owners = extract_owners(path, source);
    apply_class_facts(&mut owners);
    let owner = owners
        .iter()
        .find(|owner| owner.class_path == "Spec.Parent" && owner.name == "go")
        .ok_or_else(|| "missing Spec.Parent.go owner".to_string())?;
    Ok(owner.class_facts.nested_class_entries.clone())
}

#[test]
fn outer_class_entries_are_kept_before_alphabetically_earlier_classes() -> Result<(), String> {
    let entries = nested_go_entries(&capped_source())?;
    let spec_route = entries
        .iter()
        .find(|entry| entry.class == "Spec" && entry.method == "m6");
    if spec_route.is_none() {
        return Err(format!(
            "Spec.m6 entry missing from Spec.Parent.go routes ({} entries, classes: {:?})",
            entries.len(),
            entries
                .iter()
                .map(|entry| (&entry.class, &entry.method))
                .collect::<Vec<_>>()
        ));
    }
    Ok(())
}

#[test]
fn the_entry_cap_limits_total_routes_without_dropping_the_outer_class() -> Result<(), String> {
    let entries = nested_go_entries(&capped_source())?;
    if entries.len() > 32 {
        return Err(format!(
            "expected at most 32 entries, got {}",
            entries.len()
        ));
    }
    let spec_routes: Vec<_> = entries
        .iter()
        .filter(|entry| entry.class == "Spec")
        .collect();
    if spec_routes.len() < 4 {
        return Err(format!(
            "expected several Spec entry routes on Spec.Parent.go, got {:?}",
            entries
                .iter()
                .map(|entry| (&entry.class, &entry.method))
                .collect::<Vec<_>>()
        ));
    }
    Ok(())
}
