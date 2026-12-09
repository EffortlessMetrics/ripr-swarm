#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::helper_transfer"))]
use super::*;
use crate::analysis::rust_index::summarize_file;

fn path_of(files: &[(&str, &str)]) -> Option<Vec<String>> {
    let mut index = RustIndex::default();
    for (path, text) in files {
        let facts = summarize_file(PathBuf::from(path), (*text).to_string());
        index.extend_functions(facts.functions.iter().cloned());
        index.insert_file_only(PathBuf::from(path), facts);
    }
    let callee = index
        .functions()
        .iter()
        .find(|function| function.name == "discount")?
        .clone();
    public_path(&index, &callee).map(|found| found.modules)
}

const FN: &str = "pub fn discount(p: u32) -> u32 {\n    p\n}\n";

fn segments(names: &[&str]) -> Option<Vec<String>> {
    Some(names.iter().map(|name| name.to_string()).collect())
}

#[test]
fn a_function_is_named_by_its_chain_of_public_modules() {
    assert_eq!(path_of(&[("wscore/src/lib.rs", FN)]), segments(&[]));
    assert_eq!(
        path_of(&[("wscore/src/lib.rs", &format!("#[inline]\n{FN}"))]),
        segments(&[])
    );
    // Documentation and lint attributes do not change presence, and the
    // library root keeps its crate-level inner attributes.
    assert_eq!(
        path_of(&[(
            "wscore/src/lib.rs",
            &format!("#![deny(missing_docs)]\n#[cfg_attr(docsrs, doc(hidden))]\n{FN}")
        )]),
        segments(&[])
    );
    assert_eq!(
        path_of(&[(
            "wscore/src/lib.rs",
            &format!("pub mod pricing {{\n    {FN}}}\n")
        )]),
        segments(&["pricing"])
    );
    assert_eq!(
        path_of(&[
            ("wscore/src/lib.rs", "pub mod pricing;\n"),
            ("wscore/src/pricing.rs", FN),
        ]),
        segments(&["pricing"])
    );
    assert_eq!(
        path_of(&[
            ("wscore/src/lib.rs", "pub mod pricing;\n"),
            ("wscore/src/pricing/mod.rs", "pub mod rules;\n"),
            ("wscore/src/pricing/rules.rs", FN),
        ]),
        segments(&["pricing", "rules"])
    );
    assert_eq!(
        path_of(&[
            ("wscore/src/lib.rs", "pub mod pricing;\n"),
            (
                "wscore/src/pricing.rs",
                &format!("pub mod rules {{\n    {FN}}}\n")
            ),
        ]),
        segments(&["pricing", "rules"])
    );
}

#[test]
fn any_link_that_is_not_plain_public_and_unique_names_no_path() {
    let private_fn = "fn discount(p: u32) -> u32 {\n    p\n}\n";
    for (label, files) in [
        (
            "private function",
            vec![("wscore/src/lib.rs", private_fn.to_string())],
        ),
        (
            "pub(crate) function",
            vec![(
                "wscore/src/lib.rs",
                "pub(crate) fn discount(p: u32) -> u32 {\n    p\n}\n".to_string(),
            )],
        ),
        (
            "cfg function",
            vec![("wscore/src/lib.rs", format!("#[cfg(test)]\n{FN}"))],
        ),
        (
            "cfg_attr that adds a cfg",
            vec![(
                "wscore/src/lib.rs",
                format!("#[cfg_attr(unix, cfg(test))]\n{FN}"),
            )],
        ),
        (
            "raw-identifier cfg on the function",
            vec![("wscore/src/lib.rs", format!("#[r#cfg(test)]\n{FN}"))],
        ),
        (
            "nested cfg_attr that adds a cfg",
            vec![(
                "wscore/src/lib.rs",
                format!("#[cfg_attr(unix, cfg_attr(test, cfg(test)))]\n{FN}"),
            )],
        ),
        (
            "inner cfg on an inline module",
            vec![(
                "wscore/src/lib.rs",
                format!("pub mod pricing {{\n    #![cfg(test)]\n    {FN}}}\n"),
            )],
        ),
        (
            "cfg_attr on a parent module",
            vec![(
                "wscore/src/lib.rs",
                format!("#[cfg_attr(unix, path = \"x.rs\")]\npub mod pricing {{\n    {FN}}}\n"),
            )],
        ),
        (
            "restricted-in module",
            vec![(
                "wscore/src/lib.rs",
                format!("pub(in crate) mod pricing {{\n    {FN}}}\n"),
            )],
        ),
        (
            "inner attribute on a module file",
            vec![
                ("wscore/src/lib.rs", "pub mod pricing;\n".to_string()),
                (
                    "wscore/src/pricing.rs",
                    format!("#![cfg(feature = \"x\")]\n{FN}"),
                ),
            ],
        ),
        (
            "re-export of a private module's function",
            vec![
                (
                    "wscore/src/lib.rs",
                    "mod pricing;\npub use pricing::discount;\n".to_string(),
                ),
                ("wscore/src/pricing.rs", FN.to_string()),
            ],
        ),
        (
            "private module",
            vec![("wscore/src/lib.rs", format!("mod pricing {{\n    {FN}}}\n"))],
        ),
        (
            "pub(crate) module",
            vec![(
                "wscore/src/lib.rs",
                format!("pub(crate) mod pricing {{\n    {FN}}}\n"),
            )],
        ),
        (
            "attributed module",
            vec![(
                "wscore/src/lib.rs",
                format!("#[cfg(feature = \"x\")]\npub mod pricing {{\n    {FN}}}\n"),
            )],
        ),
        (
            "private file module",
            vec![
                ("wscore/src/lib.rs", "mod pricing;\n".to_string()),
                ("wscore/src/pricing.rs", FN.to_string()),
            ],
        ),
        (
            "path-remapped file module",
            vec![
                (
                    "wscore/src/lib.rs",
                    "#[path = \"other.rs\"]\npub mod pricing;\n".to_string(),
                ),
                ("wscore/src/pricing.rs", FN.to_string()),
            ],
        ),
        (
            "undeclared file",
            vec![
                ("wscore/src/lib.rs", "pub fn other() {}\n".to_string()),
                ("wscore/src/pricing.rs", FN.to_string()),
            ],
        ),
        (
            "both module files",
            vec![
                ("wscore/src/lib.rs", "pub mod pricing;\n".to_string()),
                ("wscore/src/pricing.rs", FN.to_string()),
                ("wscore/src/pricing/mod.rs", FN.to_string()),
            ],
        ),
        (
            "module declared twice",
            vec![(
                "wscore/src/lib.rs",
                format!("pub mod pricing {{\n    {FN}}}\npub mod pricing {{}}\n"),
            )],
        ),
        (
            "macro in the chain",
            vec![(
                "wscore/src/lib.rs",
                format!("macro_rules! m {{ () => {{}} }}\npub mod pricing {{\n    {FN}}}\n"),
            )],
        ),
        (
            "binary target",
            vec![("wscore/src/main.rs", FN.to_string())],
        ),
        (
            "method of a type",
            vec![(
                "wscore/src/lib.rs",
                "pub struct S;\nimpl S {\n    pub fn discount(&self) -> u32 {\n        1\n    }\n}\n"
                    .to_string(),
            )],
        ),
    ] {
        let borrowed: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, text)| (*path, text.as_str()))
            .collect();
        assert_eq!(path_of(&borrowed), None, "{label}");
    }
}
