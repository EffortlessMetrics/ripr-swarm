#![cfg(not(ripr_lib_test_skip = "analysis::classify::compile_time_guard"))]
use super::constrained_by_compile_time_assertion as guard;

const SRC: &str = "pub const N: usize = 12;\nconst _: () = assert!(N <= 12);\npub const M: usize = 3;\npub fn n() -> usize { N }\n";

#[test]
fn same_file_assertion_naming_the_const_constrains_it() {
    assert!(guard(SRC, 1, Some("N")));
}

#[test]
fn const_no_assertion_names_is_not_constrained() {
    assert!(!guard(SRC, 3, Some("M")));
    assert!(!guard(SRC, 4, None));
}

#[test]
fn a_longer_name_is_not_a_mention() {
    let src = "pub const N: usize = 1;\nconst _: () = assert!(N_MAX <= 4);\n";
    assert!(!guard(src, 1, Some("N")));
}

#[test]
fn a_name_declared_twice_is_not_linked() {
    let src =
        "const N: usize = 1;\nmod m { pub const N: usize = 2; }\nconst _: () = assert!(N <= 4);\n";
    assert!(!guard(src, 1, Some("N")));
}

#[test]
fn every_line_of_a_multi_line_assertion_is_constrained() {
    let src = "pub const N: usize = 12;\nconst _: () = assert!(\n    N <= 12\n);\npub const M: usize = 3;\n";
    for line in 2..=4 {
        assert!(guard(src, line, None), "line {line}");
    }
    assert!(!guard(src, 5, Some("M")));
}

#[test]
fn braced_block_assertions_and_static_assertions_count() {
    let block = "const K: usize = 2;\nconst _: () = {\n    assert!(K > 0);\n};\n";
    assert!(guard(block, 1, Some("K")));
    assert!(guard(block, 3, None));
    let macro_form = "const K: usize = 2;\nstatic_assertions::const_assert!(K > 0);\n";
    assert!(guard(macro_form, 1, Some("K")));
}

#[test]
fn a_path_field_or_local_binding_is_not_a_mention() {
    for assertion in [
        "assert!(other::N <= 4)",
        "assert!(cfg.N <= 4)",
        "{ let N = 3; assert!(N > 0); }",
    ] {
        let src = format!("pub const N: usize = 1;\nconst _: () = {assertion};\n");
        assert!(!guard(&src, 1, Some("N")), "{assertion}");
    }
}

#[test]
fn module_scoped_assertions_and_consts_are_not_linked() {
    let gated = "pub const N: usize = 1;\n#[cfg(test)]\nmod checks {\n    const _: () = assert!(N <= 4);\n}\n";
    assert!(!guard(gated, 1, Some("N")));
    assert!(!guard(gated, 4, None));
    let imported = "mod changed {\n    pub const N: usize = 2;\n}\nmod check {\n    use external::N;\n    const _: () = assert!(N < 4);\n}\n";
    assert!(!guard(imported, 2, Some("N")));
}

#[test]
fn a_one_line_module_declaration_is_not_top_level() {
    let src = "mod m { pub const N: usize = 2; }\nconst _: () = assert!(N <= 4);\n";
    assert!(!guard(src, 1, Some("N")));
}

#[test]
fn cfg_gated_and_macro_template_assertions_are_not_guards() {
    let gated =
        "pub const N: usize = 1;\n#[cfg(feature = \"x\")]\nconst _: () = assert!(N <= 4);\n";
    assert!(!guard(gated, 1, Some("N")));
    assert!(!guard(gated, 3, None));
    let multi = "pub const N: usize = 1;\n#[cfg(\n    feature = \"x\"\n)]\nconst _: () = assert!(N <= 4);\n";
    assert!(!guard(multi, 1, Some("N")));
    let same_line = "pub const N: usize = 1;\n#[cfg(x)] const _: () = assert!(N <= 4);\n";
    assert!(!guard(same_line, 1, Some("N")));
    let other_attr = "pub const N: usize = 1;\n#[inline]\nconst _: () = assert!(N <= 4);\n";
    assert!(guard(other_attr, 1, Some("N")));
    let template =
        "pub const N: usize = 1;\nmacro_rules! m { () => { const _: () = assert!(N <= 4); }; }\n";
    assert!(!guard(template, 1, Some("N")));
}

#[test]
fn a_non_assertion_underscore_const_is_not_a_guard() {
    let src = "const K: usize = 2;\nconst _: usize = K;\n";
    assert!(!guard(src, 1, Some("K")));
    assert!(!guard(src, 2, None));
    let named = "const _X: usize = 2;\nconst _X2: () = assert!(true);\n";
    assert!(!guard(named, 2, None));
}

/// A character outside ASCII that no name can hold (`“`, a no-break space)
/// must not stop the scan (#21281).
#[test]
fn assertion_spans_pass_a_stray_character_that_is_not_a_letter() {
    for stray in ["“", "\u{a0}", "€", "\u{2028}"] {
        let source = format!("{stray} fn a() {{}} const _: () = assert!(N > 1);");
        let found = super::assertion_spans(&source);
        assert_eq!(found.len(), 1, "{stray:?}");
    }
}
