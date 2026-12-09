#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::facts"))]
use super::*;

fn atoms(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

#[test]
fn owner_gate_atoms_read_the_custom_names_a_cfg_requires_on() {
    assert_eq!(
        owner_gate_atoms("#[cfg(error_generic_member_access)]"),
        atoms(&["error_generic_member_access"])
    );
    assert_eq!(
        owner_gate_atoms("#[cfg(all(nightly_api, not(other_api)))]"),
        atoms(&["nightly_api"]),
        "a name under `not(..)` is required off"
    );
    assert_eq!(
        owner_gate_atoms("#[cfg(not(not(nightly_api)))]"),
        atoms(&["nightly_api"])
    );
    assert!(owner_gate_atoms("#[cfg(not(nightly_api))]").is_empty());
    assert!(
        owner_gate_atoms("#[cfg(not(all(not(nightly_api), other_api)))]").is_empty(),
        "this is `nightly_api || not(other_api)`, so neither name is required"
    );
    assert_eq!(
        owner_gate_atoms("#[cfg(not(any(not(nightly_api), other_api)))]"),
        atoms(&["nightly_api"]),
        "this is `nightly_api && not(other_api)`"
    );
    assert!(
        owner_gate_atoms("#[cfg(any(nightly_api, feature = \"serde\"))]").is_empty(),
        "under `any(..)` no single name is required"
    );
    assert!(
        owner_gate_atoms("#[cfg(feature = \"std\")]").is_empty(),
        "a key-value pair is not a custom name"
    );
    assert!(
        owner_gate_atoms("#[cfg(all(unix, target_os = \"linux\", target_has_atomic))]").is_empty()
    );
    assert!(owner_gate_atoms("#[cfg(all(test, doctest, docsrs))]").is_empty());
    assert!(owner_gate_atoms("#[cfg_attr(nightly_api, inline)]").is_empty());
    assert!(owner_gate_atoms("#[must_use]").is_empty());
    assert!(owner_gate_atoms("#[cfg(unbalanced").is_empty());
}

#[test]
fn example_atoms_need_doc_text_inside_a_fence_or_a_required_cfg_after_one() {
    let stub = "#[cfg_attr(not(error_generic_member_access), doc = \"# _ = stringify! {\")]";
    assert_eq!(
        example_gate_atoms(stub, true, true),
        atoms(&["error_generic_member_access"]),
        "a stub under not(x) runs the example only with x on"
    );
    let inverted = "#[cfg_attr(nightly_api, doc = \"# _ = stringify! {\")]";
    assert!(
        example_gate_atoms(inverted, true, true).is_empty(),
        "a stub under x runs the example only with x off"
    );
    assert!(
        example_gate_atoms(stub, false, true).is_empty(),
        "outside an open runnable fence it rewrites no example code"
    );
    assert!(
        example_gate_atoms("#[cfg_attr(nightly_api, derive(Debug))]", true, true).is_empty(),
        "a cfg_attr that adds no doc text does not change the example"
    );
    assert!(
        example_gate_atoms("#[cfg_attr(docsrs, doc(cfg(nightly_api)))]", true, true).is_empty()
    );
    assert_eq!(
        example_gate_atoms("#[cfg(custom_gate)]", false, true),
        atoms(&["custom_gate"])
    );
    assert!(
        example_gate_atoms("#[cfg(not(custom_gate))]", false, true).is_empty(),
        "an item behind cfg(not(x)) runs its example only with x off"
    );
    assert!(example_gate_atoms("#[cfg(custom_gate)]", false, false).is_empty());
    assert!(example_gate_atoms("#[cfg(unix)]", false, true).is_empty());
}

#[test]
fn refused_examples_record_the_names_of_the_refusing_attribute() {
    let source = "/// ```\n\
#[cfg_attr(not(nightly_api), doc = \"# _ = stringify! {\")]\n\
/// assert!(lib::f());\n\
#[cfg_attr(not(nightly_api), doc = \"# };\")]\n\
/// ```\n\
#[must_use]\n\
pub fn f() -> bool { true }\n";
    assert_eq!(
        refused_example_gate_atoms(source, None),
        vec![(7, atoms(&["nightly_api"]))],
        "keyed by the item line the document ends at"
    );
}

#[test]
fn a_non_example_document_or_an_admitted_gate_records_nothing() {
    // No fence: a doc comment with a gate is not an example.
    let plain = "/// Plain docs.\n#[cfg(custom_gate)]\npub fn f() {}\n";
    assert!(refused_example_gate_atoms(plain, None).is_empty());
    // A `text` block is not run, and its closing fence opens nothing.
    let text = "/// ```text\n/// f()\n/// ```\n#[cfg(custom_gate)]\npub fn f() {}\n";
    assert!(refused_example_gate_atoms(text, None).is_empty());
    // A doc-text cfg_attr inside a `text` block after a runnable one.
    let later = "/// ```\n/// lib::f();\n/// ```\n/// ```text\n#[cfg_attr(custom_gate, doc = \"x\")]\n/// ```\npub fn f() {}\n";
    assert!(refused_example_gate_atoms(later, None).is_empty());
    // A gate after the item line belongs to the next item, not the example.
    let next =
        "/// ```\n/// lib::f();\n/// ```\npub fn f() {}\n#[cfg(custom_gate)]\npub fn g() {}\n";
    assert!(refused_example_gate_atoms(next, None).is_empty());
    // `cfg(doctest)` admits the example, so nothing was left unread.
    let doctest = "/// ```\n/// lib::f();\n/// ```\n#[cfg(doctest)]\npub fn f() {}\n";
    assert!(refused_example_gate_atoms(doctest, None).is_empty());
    let custom = "/// ```\n/// lib::f();\n/// ```\n#[cfg(custom_gate)]\npub fn f() {}\n";
    assert_eq!(
        refused_example_gate_atoms(custom, None),
        vec![(5, atoms(&["custom_gate"]))]
    );
}
