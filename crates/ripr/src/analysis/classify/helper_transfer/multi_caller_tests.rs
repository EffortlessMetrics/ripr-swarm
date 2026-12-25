#![cfg(not(ripr_lib_test_skip = "analysis::classify::helper_transfer"))]
//! Multi-caller binding (#9329, RIPR-SPEC-0158): a callee with several
//! direct callers binds through the one caller a test reaches.

use super::*;
use crate::analysis::facts::OwnedRustIndex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn index_of(source: &str) -> Result<RustIndex, String> {
    let facts =
        crate::analysis::syntax::ra::summarize_file_with_parser(Path::new("src/lib.rs"), source)?;
    let mut by_file = BTreeMap::new();
    by_file.insert(PathBuf::from("src/lib.rs"), facts.clone());
    Ok(RustIndex::from_owned(OwnedRustIndex {
        functions: facts.functions.clone(),
        tests: facts.tests.clone(),
        files: by_file,
        ..Default::default()
    }))
}

const PRELUDE: &str = "pub struct ByteSize(pub u64);\n\
pub fn fmt_size(bytes: u64, si: bool) -> String {\n\
    if si { bytes.to_string() } else { String::new() }\n\
}\n\
impl ByteSize {\n\
    pub fn to_string_as(&self, si_unit: bool) -> String {\n\
        fmt_size(self.0, si_unit)\n\
    }\n\
}\n";
/// A second production caller of the owner, shaped like `Display::fmt`.
const OTHER_CALLER: &str = "pub fn render(b: &ByteSize) -> String {\n    fmt_size(b.0, true)\n}\n";
const CHECK: &str = "fn check(expected: &str, b: ByteSize, si: bool) {\n        assert_eq!(expected, b.to_string_as(si));\n    }\n";

fn crate_with(extra: &str, tests_body: &str) -> String {
    format!(
        "{PRELUDE}{extra}#[cfg(test)]\nmod tests {{\n    use super::*;\n    {CHECK}    #[test]\n    fn t() {{\n{tests_body}\n    }}\n}}\n"
    )
}

fn chain_of(source: &str) -> Result<HelperChain, String> {
    Ok(resolve_chain("fmt_size", &index_of(source)?, true, &[]))
}

fn callers(chain: &HelperChain) -> Vec<&str> {
    chain
        .hops
        .iter()
        .map(|hop| hop.caller.name.as_str())
        .collect()
}

const CALLS: &str = "        check(\"215 B\", ByteSize(215), true);";

#[test]
fn a_caller_no_test_reaches_neither_binds_nor_blocks() -> Result<(), String> {
    let chain = chain_of(&crate_with(OTHER_CALLER, CALLS))?;
    assert_eq!(callers(&chain), vec!["to_string_as", "check"], "{chain:?}");
    assert_eq!(
        chain.hops[1].receiver.as_ref().and_then(|r| r.parameter()),
        Some("b")
    );
    Ok(())
}

#[test]
fn the_reached_caller_is_chosen_whichever_is_declared_first() -> Result<(), String> {
    let source = crate_with("", CALLS).replace(
        "impl ByteSize {",
        &format!("{OTHER_CALLER}impl ByteSize {{"),
    );
    let chain = chain_of(&source)?;
    assert_eq!(callers(&chain), vec!["to_string_as", "check"], "{chain:?}");
    Ok(())
}

#[test]
fn tests_reaching_two_callers_carry_reach_and_no_value() -> Result<(), String> {
    for body in [
        // One test calls both entries.
        "        check(\"215 B\", ByteSize(215), true);\n        render(&ByteSize(1));",
        // The second caller is reached by a test of its own.
        "        check(\"215 B\", ByteSize(215), true);\n    }\n    #[test]\n    fn u() {\n        render(&ByteSize(1));",
    ] {
        let chain = chain_of(&crate_with(OTHER_CALLER, body))?;
        // #21212: the owner runs whichever caller the test enters through, so
        // the first one stands for reach. It binds no argument, because the
        // other caller may pass another.
        let hop = chain.hops.first().ok_or_else(|| format!("{chain:?}"))?;
        assert_eq!(hop.caller.name, "to_string_as", "{chain:?}");
        assert!(hop.reach_only(), "{chain:?}");
        assert!(
            hop.arguments.is_empty() && hop.receiver.is_none(),
            "{chain:?}"
        );
    }
    Ok(())
}

#[test]
fn a_test_calling_the_callee_directly_keeps_the_decline() -> Result<(), String> {
    let body = format!("{CALLS}\n        let _ = fmt_size(1, true);");
    let chain = chain_of(&crate_with("", &body))?;
    assert!(chain.hops.is_empty(), "{chain:?}");
    assert!(
        chain
            .stop_above
            .as_deref()
            .is_some_and(|edge| edge.contains("multi-caller binding is not transferred")),
        "{chain:?}"
    );
    Ok(())
}

#[test]
fn no_reached_caller_declines_with_the_multi_caller_edge() -> Result<(), String> {
    let chain = chain_of(&crate_with(OTHER_CALLER, "        let _ = 1;"))?;
    assert!(chain.hops.is_empty(), "{chain:?}");
    assert!(
        chain
            .stop_above
            .as_deref()
            .is_some_and(|edge| edge.contains("no related test reaches any of them")),
        "{chain:?}"
    );
    Ok(())
}

#[test]
fn a_reached_caller_whose_call_does_not_bind_carries_its_own_stop() -> Result<(), String> {
    // `to_string_as` spells the owner call with a turbofish: no hop shape
    // splits it, so the reached caller carries its own stop.
    let source = crate_with(OTHER_CALLER, CALLS).replace(
        "fmt_size(self.0, si_unit)\n",
        "fmt_size::<>(self.0, si_unit)\n",
    );
    let chain = chain_of(&source)?;
    assert!(chain.hops.is_empty(), "{chain:?}");
    assert!(
        chain
            .stop_above
            .as_deref()
            .is_some_and(|edge| edge.contains("not statically splittable")),
        "{chain:?}"
    );
    Ok(())
}

#[test]
fn a_reached_caller_with_a_wrapped_call_binds_its_arguments() -> Result<(), String> {
    // #18009: `to_string_as` splits the owner call over several lines; the
    // hop reads the wrapped list like the one-line spelling.
    let source = crate_with(OTHER_CALLER, CALLS).replace(
        "fmt_size(self.0, si_unit)\n",
        "fmt_size(\n            self.0,\n            si_unit,\n        )\n",
    );
    let chain = chain_of(&source)?;
    let hop = chain.hops.first().ok_or_else(|| format!("{chain:?}"))?;
    assert_eq!(hop.caller.name, "to_string_as", "{chain:?}");
    assert_eq!(hop.arguments, ["self.0", "si_unit"], "{chain:?}");
    Ok(())
}

#[test]
fn a_reached_caller_with_two_sites_carries_reach_only() -> Result<(), String> {
    // #14918: `to_string_as` calls the owner twice. The reached caller
    // still carries reach, through a reach-only hop that binds no rows.
    let source = crate_with(OTHER_CALLER, CALLS).replace(
        "fmt_size(self.0, si_unit)\n",
        "let _ = fmt_size(self.0, si_unit);\n        fmt_size(self.0, si_unit)\n",
    );
    let chain = chain_of(&source)?;
    assert_eq!(callers(&chain), vec!["to_string_as", "check"], "{chain:?}");
    assert!(chain.hops[0].multi_site && chain.hops[0].arguments.is_empty());
    Ok(())
}

#[test]
fn more_callers_than_the_binding_bound_decline() -> Result<(), String> {
    let mut extra = String::new();
    for n in 0..MAX_MULTI_CALLER_BINDINGS {
        extra.push_str(&format!(
            "pub fn render{n}(b: &ByteSize) -> String {{\n    fmt_size(b.0, true)\n}}\n"
        ));
    }
    let chain = chain_of(&crate_with(&extra, CALLS))?;
    assert!(chain.hops.is_empty(), "{chain:?}");
    Ok(())
}

/// #18589 (heck): `transform` runs inside two `Display::fmt` bodies, each
/// formatted by its own production function. Tests reach both; the hops
/// above `fmt` carry reach only, so the first reached chain stands.
const TWO_DISPLAY_CALLERS: &str = "use std::fmt;\n\
fn transform(s: &str) -> String {\n    s.to_lowercase()\n}\n\
pub struct AsKebab<'a>(pub &'a str);\n\
impl fmt::Display for AsKebab<'_> {\n    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {\n        f.write_str(&transform(self.0))\n    }\n}\n\
pub struct AsSnake<'a>(pub &'a str);\n\
impl fmt::Display for AsSnake<'_> {\n    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {\n        f.write_str(&transform(self.0))\n    }\n}\n\
pub fn to_kebab(s: &str) -> String {\n    AsKebab(s).to_string()\n}\n\
pub fn to_snake(s: &str) -> String {\n    AsSnake(s).to_string()\n}\n";

fn display_crate(tests_body: &str) -> String {
    format!(
        "{TWO_DISPLAY_CALLERS}#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n{tests_body}\n    }}\n}}\n"
    )
}

#[test]
fn reach_only_chains_through_several_display_callers_keep_the_first() -> Result<(), String> {
    let source = display_crate(
        "        assert_eq!(to_kebab(\"A\"), \"a\");\n        assert_eq!(to_snake(\"A\"), \"a\");",
    );
    let chain = resolve_chain("transform", &index_of(&source)?, true, &[]);
    assert_eq!(callers(&chain), vec!["fmt", "to_kebab"], "{chain:?}");
    assert!(chain.hops.iter().any(HelperHop::reach_only), "{chain:?}");
    Ok(())
}

#[test]
fn a_binding_chain_among_several_reached_callers_lends_no_value() -> Result<(), String> {
    // `render` calls `fmt_size` directly and binds its arguments, so which
    // caller a test enters through still decides a value. #21212: the owner
    // runs either way, so the first caller stands for reach alone.
    let chain = chain_of(&crate_with(
        OTHER_CALLER,
        "        check(\"215 B\", ByteSize(215), true);\n        render(&ByteSize(1));",
    ))?;
    assert!(
        chain.hops.first().is_some_and(|hop| hop.reach_only()
            && hop.arguments.is_empty()
            && hop.receiver.is_none()),
        "{chain:?}"
    );
    Ok(())
}
