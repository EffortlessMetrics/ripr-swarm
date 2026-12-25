//! #19920: integration-test files loaded only through a block-level `#[path] mod`
//! must not credit their `#[test]` functions; item-level loaders still do.
//!
//! #19984: a block inside an inline module names its file below the directory
//! that module owns. #19985: a block-level loader removes no credit from a
//! file libtest runs through another loader.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn gate(input: u32) -> bool {\n    input >= 10\n}\n";
const STRONG: &str = "#[test]\nfn strong() {\n    assert_eq!(pkg::gate(10), true);\n    assert_eq!(pkg::gate(9), false);\n}\n";
const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn gate(input: u32) -> bool {\n-    input > 10\n+    input >= 10\n }\n";

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn assert_no_related_oracle(finding: &ripr::Finding) {
    assert!(
        finding
            .related_tests
            .iter()
            .all(|related| related.oracle.is_none()),
        "unexpected related-test oracle: {:?}",
        finding.related_tests
    );
}

fn gate_finding(repo: &TempRepo) -> Result<ripr::Finding, String> {
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check: {error}"))?;
    output
        .findings
        .into_iter()
        .find(|finding| finding.probe.expression.contains("input >= 10"))
        .ok_or_else(|| "no finding for `input >= 10`".to_string())
}

fn repo(files: &[(&str, &str)]) -> Result<TempRepo, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-block-path-19920-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let write = |path: &str, text: &str| -> Result<(), String> {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("dir {path:?}: {error}"))?;
        }
        std::fs::write(&path, text).map_err(|error| format!("write {path:?}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"pkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", OWNER)?;
    for (path, text) in files {
        write(path, text)?;
    }
    write("diff.patch", DIFF)?;
    Ok(TempRepo { root })
}

#[test]
fn function_body_path_loader_withholds_strong_tests() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "fn f() {\n    #[path = \"N/strong.rs\"]\n    mod strong;\n}\n",
        ),
        ("tests/N/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn const_block_path_loader_withholds_strong_tests() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "const _: () = {\n    #[path = \"N/strong.rs\"]\n    mod strong;\n};\n",
        ),
        ("tests/N/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn transitive_child_of_block_loaded_file_is_withheld() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "fn f() {\n    #[path = \"N/host.rs\"]\n    mod host;\n}\n",
        ),
        ("tests/N/host.rs", "mod child;\n"),
        (
            "tests/N/child.rs",
            "#[test]\nfn leaf() {\n    assert_eq!(pkg::gate(10), true);\n    assert_eq!(pkg::gate(9), false);\n}\n",
        ),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn top_level_path_loader_still_credits() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        ("tests/real.rs", "#[path = \"N/strong.rs\"]\nmod strong;\n"),
        ("tests/N/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(
        !finding.related_tests.is_empty(),
        "expected a related test oracle"
    );
    Ok(())
}

#[test]
fn wrapper_module_path_loader_still_credits() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "mod wrapper {\n    #[path = \"N/strong.rs\"]\n    mod strong;\n}\n",
        ),
        // rustc reads a `#[path]` inside `mod wrapper { .. }` of a crate
        // root below `tests/wrapper/`.
        ("tests/wrapper/N/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(!finding.related_tests.is_empty());
    Ok(())
}

#[test]
fn dual_loaded_file_still_credits_when_item_level_path_exists() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "fn f() {\n    #[path = \"N/strong.rs\"]\n    mod hidden;\n}\n\
             #[path = \"N/strong.rs\"]\nmod strong;\n",
        ),
        ("tests/N/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(!finding.related_tests.is_empty());
    Ok(())
}

const WEAK: &str = "#[test]\nfn weak() {\n    let _ = 1;\n}\n";
const BLOCK_IN_M: &str =
    "mod m {\n    fn f() {\n        #[path = \"strong.rs\"]\n        mod strong;\n    }\n}\n";

fn block(path: &str, name: &str) -> String {
    format!("fn f() {{\n    #[path = \"{path}\"]\n    mod {name};\n}}\n")
}

fn item(path: &str, name: &str) -> String {
    format!("#[path = \"{path}\"]\nmod {name};\n")
}

fn assert_withheld(files: &[(&str, &str)]) -> Result<(), String> {
    let finding = gate_finding(&repo(files)?)?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_no_related_oracle(&finding);
    Ok(())
}

fn assert_credited(files: &[(&str, &str)]) -> Result<(), String> {
    let finding = gate_finding(&repo(files)?)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(
        finding
            .related_tests
            .iter()
            .any(|related| related.oracle.is_some()),
        "expected a credited oracle: {:?}",
        finding.related_tests
    );
    Ok(())
}

#[test]
fn block_inside_an_inline_module_of_a_crate_root_is_withheld() -> Result<(), String> {
    // rustc loads `tests/m/strong.rs`, not `tests/strong.rs`.
    assert_withheld(&[("tests/real.rs", BLOCK_IN_M), ("tests/m/strong.rs", STRONG)])
}

#[test]
fn block_inside_an_inline_module_of_a_main_rs_root_is_withheld() -> Result<(), String> {
    assert_withheld(&[
        ("tests/real/main.rs", BLOCK_IN_M),
        ("tests/real/m/strong.rs", STRONG),
    ])
}

#[test]
fn block_inside_two_inline_modules_is_withheld() -> Result<(), String> {
    assert_withheld(&[
        (
            "tests/real.rs",
            "mod a {\n    mod b {\n        fn f() {\n            #[path = \"strong.rs\"]\n            mod strong;\n        }\n    }\n}\n",
        ),
        ("tests/a/b/strong.rs", STRONG),
    ])
}

#[test]
fn block_inside_an_inline_module_of_a_path_loaded_file_is_withheld() -> Result<(), String> {
    // A `#[path]` file owns its directory: `tests/N/m/strong.rs`.
    assert_withheld(&[
        ("tests/real.rs", &item("N/host.rs", "host")),
        ("tests/N/host.rs", BLOCK_IN_M),
        ("tests/N/m/strong.rs", STRONG),
    ])
}

#[test]
fn child_of_a_file_a_nested_block_loads_is_withheld() -> Result<(), String> {
    assert_withheld(&[
        (
            "tests/real.rs",
            "mod m {\n    fn f() {\n        #[path = \"host.rs\"]\n        mod host;\n    }\n}\n",
        ),
        ("tests/m/host.rs", "mod child;\n"),
        ("tests/m/child.rs", STRONG),
    ])
}

#[test]
fn same_literal_in_an_inline_module_does_not_hide_a_block_loader() -> Result<(), String> {
    // The item-level one loads `tests/m/x/s.rs`, the block `tests/x/s.rs`.
    assert_withheld(&[
        (
            "tests/real.rs",
            "mod m {\n    #[path = \"x/s.rs\"]\n    mod a;\n}\nfn f() {\n    #[path = \"x/s.rs\"]\n    mod b;\n}\n",
        ),
        ("tests/m/x/s.rs", WEAK),
        ("tests/x/s.rs", STRONG),
    ])
}

#[test]
fn disabled_inline_module_item_does_not_hide_a_nested_block_loader() -> Result<(), String> {
    assert_withheld(&[
        (
            "tests/real.rs",
            "#[cfg(any())]\nmod m {\n    #[path = \"strong.rs\"]\n    mod a;\n}\n#[cfg(all())]\nmod m {\n    fn f() {\n        #[path = \"strong.rs\"]\n        mod b;\n    }\n}\n",
        ),
        ("tests/m/strong.rs", STRONG),
    ])
}

#[test]
fn block_loader_of_a_shadowed_test_root_is_withheld() -> Result<(), String> {
    let repo = repo(&[
        ("tests/real.rs", &block("N/main.rs", "n")),
        ("tests/N/main.rs", STRONG),
    ])?;
    std::fs::write(
        repo.root.join("Cargo.toml"),
        "[package]\nname = \"pkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[[test]]\nname = \"N\"\npath = \"tests/real.rs\"\n\n[workspace]\n",
    )
    .map_err(|error| format!("manifest: {error}"))?;
    let finding = gate_finding(&repo)?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn item_level_loader_in_another_target_keeps_credit() -> Result<(), String> {
    assert_credited(&[
        ("tests/real.rs", &block("N/strong.rs", "strong")),
        ("tests/other.rs", &item("N/strong.rs", "strong")),
        ("tests/N/strong.rs", STRONG),
    ])
}

#[test]
fn child_of_a_host_another_target_loads_at_item_level_keeps_credit() -> Result<(), String> {
    assert_credited(&[
        ("tests/real.rs", &block("N/host.rs", "host")),
        ("tests/other.rs", &item("N/host.rs", "host")),
        ("tests/N/host.rs", "mod child;\n"),
        ("tests/N/child.rs", STRONG),
    ])
}

#[test]
fn block_loader_of_a_built_test_root_keeps_the_roots_credit() -> Result<(), String> {
    assert_credited(&[
        ("tests/real.rs", &block("other.rs", "o")),
        ("tests/other.rs", STRONG),
    ])
}

#[test]
fn dual_loaded_file_keeps_credit_when_the_spellings_differ() -> Result<(), String> {
    let source = format!(
        "{}{}",
        block("N/strong.rs", "a"),
        item("./N/strong.rs", "b")
    );
    assert_credited(&[("tests/real.rs", &source), ("tests/N/strong.rs", STRONG)])
}

#[test]
fn nested_block_keeps_credit_when_the_inline_module_also_loads_the_file() -> Result<(), String> {
    assert_credited(&[
        (
            "tests/real.rs",
            "mod m {\n    #[path = \"strong.rs\"]\n    mod a;\n    fn f() {\n        #[path = \"strong.rs\"]\n        mod b;\n    }\n}\n",
        ),
        ("tests/m/strong.rs", STRONG),
    ])
}

#[test]
fn nested_block_keeps_credit_when_a_default_mod_beside_it_loads_the_file() -> Result<(), String> {
    assert_credited(&[
        (
            "tests/real.rs",
            "mod m {\n    fn f() {\n        #[path = \"s.rs\"]\n        mod b;\n    }\n    mod s;\n}\n",
        ),
        ("tests/m/s.rs", STRONG),
    ])
}

#[test]
fn nested_block_keeps_credit_when_the_item_level_loader_is_cfg_test() -> Result<(), String> {
    assert_credited(&[
        (
            "tests/real.rs",
            "#[cfg(test)]\nmod m {\n    fn f() {\n        #[path = \"s.rs\"]\n        mod b;\n    }\n    #[cfg(test)]\n    #[path = \"s.rs\"]\n    mod a;\n}\n",
        ),
        ("tests/m/s.rs", STRONG),
    ])
}

#[test]
fn nested_block_is_withheld_when_the_item_level_loader_is_feature_gated() -> Result<(), String> {
    assert_withheld(&[
        (
            "tests/real.rs",
            "mod m {\n    fn f() {\n        #[path = \"s.rs\"]\n        mod b;\n    }\n    #[cfg(feature = \"x\")]\n    #[path = \"s.rs\"]\n    mod a;\n}\n",
        ),
        ("tests/m/s.rs", STRONG),
    ])
}

#[test]
fn block_loader_keeps_the_children_of_a_default_loaded_host() -> Result<(), String> {
    // `mod h;` loads `tests/real/h.rs`, whose `mod x;` is `tests/real/h/x.rs`.
    // The block compiles a second copy whose `mod x;` is `tests/real/x.rs`.
    assert_credited(&[
        (
            "tests/real/main.rs",
            &format!("mod h;\n{}", block("h.rs", "hh")),
        ),
        ("tests/real/h.rs", "mod x;\n"),
        ("tests/real/h/x.rs", STRONG),
        ("tests/real/x.rs", WEAK),
    ])
}

#[test]
fn block_loader_of_another_packages_test_root_is_withheld() -> Result<(), String> {
    // `cargo test` in this package never builds `x/tests/other.rs`.
    assert_withheld(&[
        ("tests/real.rs", &block("../x/tests/other.rs", "o")),
        (
            "x/Cargo.toml",
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\npkg = { path = \"..\" }\n\n[workspace]\n",
        ),
        ("x/src/lib.rs", ""),
        ("x/tests/other.rs", STRONG),
    ])
}

#[test]
fn item_level_loader_in_a_file_nothing_loads_does_not_cancel_a_block() -> Result<(), String> {
    // `tests/x/orphan.rs` is no target and no module: cargo runs nothing.
    assert_withheld(&[
        ("tests/real.rs", &block("x/s.rs", "b")),
        ("tests/x/orphan.rs", &item("s.rs", "s")),
        ("tests/x/s.rs", STRONG),
    ])
}

#[test]
fn item_level_loader_in_a_module_file_does_not_cancel_a_block() -> Result<(), String> {
    // Only a test root's own declaration proves the run; a module's does
    // not, so this running layout stays withheld.
    assert_withheld(&[
        (
            "tests/real.rs",
            &format!("{}{}", block("x/s.rs", "b"), item("N/host.rs", "host")),
        ),
        ("tests/N/host.rs", &item("../x/s.rs", "a")),
        ("tests/x/s.rs", STRONG),
    ])
}

#[test]
fn main_rs_root_keeps_credit_for_a_default_module_a_block_also_names() -> Result<(), String> {
    assert_credited(&[
        (
            "tests/real/main.rs",
            &format!("mod s;\n{}", block("s.rs", "b")),
        ),
        ("tests/real/s.rs", STRONG),
    ])
}

#[test]
fn block_loader_of_a_main_rs_test_root_keeps_the_roots_credit() -> Result<(), String> {
    assert_credited(&[
        ("tests/real.rs", &block("other/main.rs", "o")),
        ("tests/other/main.rs", STRONG),
    ])
}

#[test]
fn path_whose_file_name_spells_cfg_is_not_read_as_a_cfg() -> Result<(), String> {
    assert_credited(&[
        (
            "tests/real.rs",
            "mod m {\n    #[path = \"cfgs.rs\"]\n    mod a;\n    fn f() {\n        #[path = \"cfgs.rs\"]\n        mod b;\n    }\n}\n",
        ),
        ("tests/m/cfgs.rs", STRONG),
    ])
}

fn assert_withheld_with_test_table(table: &str, files: &[(&str, &str)]) -> Result<(), String> {
    let repo = repo(files)?;
    std::fs::write(
        repo.root.join("Cargo.toml"),
        format!(
            "[package]\nname = \"pkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[[test]]\n{table}\n[workspace]\n"
        ),
    )
    .map_err(|error| format!("manifest: {error}"))?;
    let finding = gate_finding(&repo)?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn block_loader_of_a_main_rs_a_renamed_table_switches_off_is_withheld() -> Result<(), String> {
    for switch in ["harness = false", "test = false"] {
        assert_withheld_with_test_table(
            &format!("name = \"cc\"\npath = \"tests/c/main.rs\"\n{switch}\n"),
            &[
                (
                    "tests/real.rs",
                    &format!("{WEAK}{}", block("c/main.rs", "hb")),
                ),
                ("tests/c/main.rs", STRONG),
            ],
        )?;
    }
    Ok(())
}

#[test]
fn item_level_loader_in_a_main_rs_a_renamed_table_switches_off_does_not_cancel_a_block()
-> Result<(), String> {
    assert_withheld_with_test_table(
        "name = \"mm\"\npath = \"tests/m/main.rs\"\nharness = false\n",
        &[
            ("tests/real.rs", &format!("{WEAK}{}", block("m/c.rs", "hb"))),
            ("tests/m/main.rs", "mod c;\nfn main() {}\n"),
            ("tests/m/c.rs", STRONG),
        ],
    )
}

#[test]
fn inner_cfg_on_an_inline_module_does_not_hide_a_nested_block_loader() -> Result<(), String> {
    assert_withheld(&[
        (
            "tests/real.rs",
            "#[test]\nfn weak() {\n    let _ = 1;\n}\nmod m {\n    #![cfg(not(test))]\n    mod s;\n    fn f() {\n        #[path = \"s.rs\"]\n        mod sb;\n    }\n}\n",
        ),
        ("tests/m/s.rs", STRONG),
    ])
}

#[test]
fn inline_wrapper_path_loader_does_not_credit_unloaded_decoy() -> Result<(), String> {
    // Retained from #20040: the exact-edge spare in `drop_unreached_test_files`
    // must not spare `tests/N/strong.rs` for a loader that resolves below
    // `tests/wrapper/`; the strong decoy is loaded by nothing.
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "mod wrapper {\n    #[path = \"Q/strong.rs\"]\n    mod strong;\n}\n",
        ),
        ("tests/wrapper/Q/strong.rs", WEAK),
        ("tests/N/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn non_root_file_inline_path_loader_still_credits() -> Result<(), String> {
    // Retained from #20040: `tests/sub/foo.rs` is loaded by default
    // resolution (`pub mod foo;` in `tests/sub/mod.rs`), so it is not a
    // root and rustc loads the inline `#[path]` below `tests/sub/foo/m/`,
    // not beside it. (A `#[path]`-loaded file is a directory owner
    // instead; see the landed #20038 rows.)
    let finding = gate_finding(&repo(&[
        ("tests/real.rs", "mod sub;\n"),
        ("tests/sub/mod.rs", "pub mod foo;\n"),
        (
            "tests/sub/foo.rs",
            "pub mod m {\n    #[path = \"x/strong.rs\"]\n    pub mod strong;\n}\n",
        ),
        ("tests/sub/foo/m/x/strong.rs", STRONG),
        ("tests/sub/m/x/strong.rs", WEAK),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(!finding.related_tests.is_empty());
    Ok(())
}

#[test]
fn non_root_file_inline_path_loader_does_not_credit_decoy() -> Result<(), String> {
    // Retained from #20040: the strong decoy sits where the pre-#20040
    // resolution looked (`tests/sub/m/...`); rustc loads the weak file
    // under `tests/sub/foo/m/...` because `foo` arrives by default
    // resolution.
    let finding = gate_finding(&repo(&[
        ("tests/real.rs", "mod sub;\n"),
        ("tests/sub/mod.rs", "pub mod foo;\n"),
        (
            "tests/sub/foo.rs",
            "pub mod m {\n    #[path = \"x/strong.rs\"]\n    pub mod strong;\n}\n",
        ),
        ("tests/sub/foo/m/x/strong.rs", WEAK),
        ("tests/sub/m/x/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn non_root_file_block_path_inside_inline_withholds() -> Result<(), String> {
    // Retained from #20040: a block loader inside an inline module of a
    // non-root file loaded by default resolution resolves below
    // `tests/sub/foo/m/`.
    let finding = gate_finding(&repo(&[
        ("tests/real.rs", "mod sub;\n"),
        ("tests/sub/mod.rs", "pub mod foo;\n"),
        (
            "tests/sub/foo.rs",
            "pub mod m {\n    pub fn f() {\n        #[path = \"x/strong.rs\"]\n        pub mod strong;\n    }\n}\n",
        ),
        ("tests/sub/foo/m/x/strong.rs", STRONG),
        ("tests/sub/m/x/strong.rs", WEAK),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn block_inside_an_inline_module_of_an_included_fragment_is_withheld() -> Result<(), String> {
    // The fragment is not an indexed Rust file, so no declaration fact marks
    // the load as block-level; the file must not read as an ordinary module.
    for (fragment, target) in [
        ("frag.inc", "tests/m/strong.rs"),
        ("inc/frag.inc", "tests/inc/m/strong.rs"),
    ] {
        assert_withheld(&[
            ("tests/b.rs", &format!("include!(\"{fragment}\");\n{WEAK}")),
            (&format!("tests/{fragment}"), BLOCK_IN_M),
            (target, STRONG),
        ])?;
    }
    Ok(())
}

/// #20044: a block-level `#[path] mod` in an `include!`d fragment that is not
/// an indexed Rust file loads its target like one written in the includer,
/// so libtest never runs the target's tests. `cargo test` runs only `weak`.
#[test]
fn block_in_an_unindexed_included_fragment_is_withheld() -> Result<(), String> {
    assert_withheld(&[
        ("tests/b.rs", &format!("include!(\"frag.inc\");\n{WEAK}")),
        ("tests/frag.inc", &block("h/c.rs", "cc")),
        ("tests/h/c.rs", STRONG),
    ])
}

/// #20044: a fragment with a byte-order mark still loads its block's target
/// (rustc drops the mark), so the target's tests stay withheld.
#[test]
fn block_in_an_unindexed_fragment_with_a_byte_order_mark_is_withheld() -> Result<(), String> {
    assert_withheld(&[
        ("tests/b.rs", &format!("include!(\"frag.inc\");\n{WEAK}")),
        (
            "tests/frag.inc",
            &format!("\u{feff}{}", block("h/c.rs", "cc")),
        ),
        ("tests/h/c.rs", STRONG),
    ])
}

/// #20044: an includer loaded by `#[path]` owns its directory, so the inline
/// module `m` of its fragment lives in `inc/m/` and the block's `x.rs` is
/// `tests/inc/m/x.rs`, the only place rustc finds it. `cargo test` runs only
/// `weak`, and a mention of the name (`mod x {}`, `"x.rs"`) must not keep the
/// target's tests credited.
#[test]
fn nested_block_in_a_fragment_of_a_path_loaded_includer_is_withheld() -> Result<(), String> {
    for other in ["", "mod x {}\n", "const NAME: &str = \"x.rs\";\n"] {
        let b = format!("#[path = \"inc/b2.rs\"]\nmod b2;\n{other}{WEAK}");
        let repo = repo(&[
            ("tests/b.rs", &b),
            ("tests/inc/b2.rs", "include!(\"frag.inc\");\n"),
            (
                "tests/inc/frag.inc",
                "mod m {\n    fn f() {\n        #[path = \"x.rs\"]\n        mod y;\n    }\n}\n",
            ),
            ("tests/inc/m/x.rs", STRONG),
        ])?;
        let finding = gate_finding(&repo)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{other}");
        assert_no_related_oracle(&finding);
    }
    Ok(())
}

/// #20044 control: an item-level `#[path] mod` in the same fragment is a
/// module of the test target, whose tests `cargo test` runs.
#[test]
fn item_level_path_mod_in_an_unindexed_included_fragment_keeps_credit() -> Result<(), String> {
    assert_credited(&[
        ("tests/b.rs", &format!("include!(\"frag.inc\");\n{WEAK}")),
        ("tests/frag.inc", &item("h/c.rs", "cc")),
        ("tests/h/c.rs", STRONG),
    ])
}

const X_RS: &str = "pub fn g(input: u32) -> bool {\n    input >= 10\n}\n";
const DIFF_X: &str = "diff --git a/src/m/x.rs b/src/m/x.rs\nindex 0000000..1111111 100644\n--- a/src/m/x.rs\n+++ b/src/m/x.rs\n@@ -1,3 +1,3 @@\n pub fn g(input: u32) -> bool {\n-    input > 10\n+    input >= 10\n }\n";
const STRONG_VIA_GATE: &str = "#[test]\nfn strong() {\n    assert_eq!(pkg::m::gate(10), true);\n    assert_eq!(pkg::m::gate(9), false);\n}\n";

fn changed_g_finding(repo: &TempRepo) -> Result<ripr::Finding, String> {
    std::fs::write(repo.root.join("diff.patch"), DIFF_X)
        .map_err(|error| format!("diff: {error}"))?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check: {error}"))?;
    output
        .findings
        .into_iter()
        .find(|finding| finding.probe.expression.contains("input >= 10"))
        .ok_or_else(|| "no finding for `input >= 10`".to_string())
}

/// #20044 row 3: a production file loaded only by a block inside an inline
/// module of an unindexed `src/` fragment is compiled, and the test that
/// discriminates it through the fragment's `gate` reaches it the same way
/// it does when the block is written directly in `src/lib.rs`
/// (`weakly_exposed`). `cargo test` runs `strong` and it passes.
#[test]
fn production_file_loaded_by_a_nested_block_in_an_unindexed_fragment_is_reached()
-> Result<(), String> {
    let repo = repo(&[
        ("src/lib.rs", "include!(\"frag.inc\");\n"),
        (
            "src/frag.inc",
            "pub mod m {\n    pub fn gate(input: u32) -> bool {\n        #[path = \"x.rs\"]\n        mod y;\n        y::g(input)\n    }\n}\n",
        ),
        ("src/m/x.rs", X_RS),
        ("tests/t.rs", STRONG_VIA_GATE),
    ])?;
    let finding = changed_g_finding(&repo)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

/// #20044 row 3 control: the same production layout with the block written
/// directly in `src/lib.rs` reads the same.
#[test]
fn production_file_loaded_by_a_nested_block_in_lib_rs_is_reached() -> Result<(), String> {
    let repo = repo(&[
        (
            "src/lib.rs",
            "pub mod m {\n    pub fn gate(input: u32) -> bool {\n        #[path = \"x.rs\"]\n        mod y;\n        y::g(input)\n    }\n}\n",
        ),
        ("src/m/x.rs", X_RS),
        ("tests/t.rs", STRONG_VIA_GATE),
    ])?;
    let finding = changed_g_finding(&repo)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

/// #20044 row 3 negative: the fragment loads the file but never calls the
/// changed function, so no test path to it is invented.
#[test]
fn production_file_a_fragment_loads_but_never_calls_stays_without_a_path() -> Result<(), String> {
    let repo = repo(&[
        ("src/lib.rs", "include!(\"frag.inc\");\n"),
        (
            "src/frag.inc",
            "pub mod m {\n    pub fn gate(input: u32) -> bool {\n        #[path = \"x.rs\"]\n        mod y;\n        input >= 10\n    }\n}\n",
        ),
        ("src/m/x.rs", X_RS),
        ("tests/t.rs", STRONG_VIA_GATE),
    ])?;
    let finding = changed_g_finding(&repo)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

/// #20044: an explicit `[[test]]` named `b` with another path shadows
/// `tests/b.rs`, so nothing builds the block inside the inline module of its
/// unindexed fragment. A mention of the name elsewhere (`mod x {}`, or the
/// string `"x.rs"`) must not keep the target's tests credited.
#[test]
fn nested_block_in_an_unindexed_fragment_of_a_shadowed_root_is_withheld() -> Result<(), String> {
    for other in ["mod x {}\n", "const NAME: &str = \"x.rs\";\n"] {
        let repo = repo(&[
            ("tests/b.rs", "include!(\"frag.inc\");\n"),
            (
                "tests/frag.inc",
                "mod m {\n    fn f() {\n        #[path = \"x.rs\"]\n        mod y;\n    }\n}\n",
            ),
            ("tests/m/x.rs", STRONG),
            ("tests/other.rs", &format!("{other}{WEAK}")),
        ])?;
        std::fs::write(
            repo.root.join("Cargo.toml"),
            "[package]\nname = \"pkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[[test]]\nname = \"b\"\npath = \"tests/other.rs\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("manifest: {error}"))?;
        let finding = gate_finding(&repo)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{other}");
        assert_no_related_oracle(&finding);
    }
    Ok(())
}
