//! Chains above an inherent method whose name another type's method shares
//! (#18010): identity is the impl type, never the bare name.

use super::*;
use crate::analysis::facts::OwnedRustIndex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn index_of(files: &[(&str, &str)]) -> Result<RustIndex, String> {
    let mut functions = Vec::new();
    let mut tests = Vec::new();
    let mut by_file = BTreeMap::new();
    for (path, source) in files {
        let facts =
            crate::analysis::syntax::ra::summarize_file_with_parser(Path::new(path), source)?;
        functions.extend(facts.functions.clone());
        tests.extend(facts.tests.clone());
        by_file.insert(PathBuf::from(path), facts);
    }
    Ok(RustIndex::from_owned(OwnedRustIndex {
        functions,
        tests,
        files: by_file,
        ..Default::default()
    }))
}

/// One type with a private `unit` behind a private `go`.
fn type_source(ty: &str, go_body: &str) -> String {
    format!(
        "pub struct {ty} {{ s: u64 }}\nimpl {ty} {{\n    fn go(&self) -> u64 {{\n{go_body}\n    }}\n    fn unit(&self) -> u64 {{ self.s * 2 }}\n}}\n"
    )
}

const SELF_UNIT: &str = "        self.unit()";

/// Each hop's function name and impl type.
type HopNames = Vec<(String, Option<String>)>;

fn chain_above_unit_of(ty: &str, source: &str) -> Result<(HopNames, HelperChain), String> {
    let index = index_of(&[("src/lib.rs", source)])?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "unit" && impl_self_type(function).as_deref() == Some(ty))
        .ok_or_else(|| format!("no `{ty}::unit` in the fixture"))?;
    let chain = resolve_chain_for(owner, &index, true, &[]);
    let hops = chain
        .hops
        .iter()
        .map(|hop| (hop.caller.name.clone(), impl_self_type(&hop.caller)))
        .collect();
    Ok((hops, chain))
}

fn two_types(top_p: &str, top_q: &str) -> String {
    format!(
        "{}{}pub fn top_p(n: u64) -> u64 {{\n{top_p}\n}}\npub fn top_q(n: u64) -> u64 {{\n{top_q}\n}}\n",
        type_source("P", SELF_UNIT),
        type_source("Q", SELF_UNIT),
    )
}

fn owned(name: &str, ty: Option<&str>) -> (String, Option<String>) {
    (name.to_string(), ty.map(str::to_string))
}

#[test]
fn depth_two_chain_climbs_through_each_types_own_methods() -> Result<(), String> {
    // Both receiver spellings of the constructed value bind: one line, and
    // rustfmt's split `P {\n s: n,\n}\n.go()`.
    for top_p in [
        "    P { s: n }.go()",
        "    P {\n        s: n,\n    }\n    .go()",
    ] {
        let source = two_types(top_p, "    Q { s: n }.go()");
        let (p_hops, _) = chain_above_unit_of("P", &source)?;
        assert_eq!(
            p_hops,
            [owned("go", Some("P")), owned("top_p", None)],
            "{top_p}"
        );
        let (q_hops, _) = chain_above_unit_of("Q", &source)?;
        assert_eq!(
            q_hops,
            [owned("go", Some("Q")), owned("top_q", None)],
            "{top_p}"
        );
    }
    Ok(())
}

#[test]
fn a_different_types_same_named_middle_hop_gives_no_link() -> Result<(), String> {
    // `top_p` constructs `Q`, so no caller binds to `P::go`: the chain stops
    // at `P::go` on the uniqueness refusal and never reaches either `top_*`.
    let source = two_types("    Q { s: n }.go()", "    Q { s: n }.go()");
    let (hops, chain) = chain_above_unit_of("P", &source)?;
    assert_eq!(hops, [owned("go", Some("P"))], "{chain:?}");
    assert_eq!(uniqueness_refusal_callee(&chain), Some("go"));
    Ok(())
}

#[test]
fn a_same_named_method_that_forwards_here_is_a_second_caller() -> Result<(), String> {
    // `Q::unit` calls `P::unit`, so `P::go` is not the only way in. Its own
    // header names `unit` too, and is no call of it.
    for body in [
        "{ P { s: self.s }.unit() }",
        "{\n        P { s: self.s }.unit()\n    }",
    ] {
        let source = format!(
            "{}pub struct Q {{ s: u64 }}\nimpl Q {{\n    fn unit(&self) -> u64 {body}\n}}\n",
            type_source("P", SELF_UNIT)
        );
        let (hops, chain) = chain_above_unit_of("P", &source)?;
        assert_eq!(hops, [], "{body}: {chain:?}");
    }
    Ok(())
}

#[test]
fn a_free_function_of_the_middle_name_is_not_the_method() -> Result<(), String> {
    let source = format!(
        "{}pub fn go(n: u64) -> u64 {{ n }}\npub fn top(n: u64) -> u64 {{\n    go(n)\n}}\n{}",
        type_source("P", SELF_UNIT),
        type_source("Q", SELF_UNIT),
    );
    let (hops, chain) = chain_above_unit_of("P", &source)?;
    assert_eq!(hops, [owned("go", Some("P"))], "{chain:?}");
    Ok(())
}

#[test]
fn a_production_caller_with_an_untyped_receiver_declines() -> Result<(), String> {
    let source = format!(
        "{}pub fn other(p: &P) -> u64 {{\n    p.unit()\n}}\npub fn top(n: u64) -> u64 {{\n    P {{ s: n }}.go()\n}}\n{}",
        type_source("P", SELF_UNIT),
        type_source("Q", SELF_UNIT),
    );
    let (hops, chain) = chain_above_unit_of("P", &source)?;
    assert!(hops.is_empty(), "{chain:?}");
    assert_eq!(uniqueness_refusal_callee(&chain), Some("unit"));
    Ok(())
}

#[test]
fn a_trait_method_of_the_name_may_take_the_call() -> Result<(), String> {
    let source = |go_receiver: &str, extra: &str| {
        format!(
            "{}{}pub fn top(n: u64) -> u64 {{\n    P {{ s: n }}.go()\n}}\n{extra}",
            type_source("P", SELF_UNIT).replace("fn go(&self)", &format!("fn go({go_receiver})")),
            type_source("Q", SELF_UNIT),
        )
    };
    for (receiver, declines, extra) in [
        // A default body, a blanket impl and an impl a macro writes.
        (
            "&self",
            true,
            "trait Go: Sized { fn go(self) -> u64 { 77 } }\nimpl Go for P {}\n",
        ),
        (
            "&self",
            true,
            "trait Go { fn go(self) -> u64; }\nimpl<T> Go for T { fn go(self) -> u64 { 77 } }\n",
        ),
        (
            "&self",
            true,
            "trait Go { fn go(self) -> u64; }\nmacro_rules! im { ($t:ty) => { impl Go for $t { fn go(self) -> u64 { 77 } } } }\nim!(P);\n",
        ),
        // A block in the trait's header is not its body.
        (
            "&self",
            true,
            "trait Go<const N: usize = { 3 }>: Sized { fn go(self) -> u64 { 77 } }\nimpl Go for P {}\n",
        ),
        (
            "&self",
            true,
            "trait Go<F: Fn() -> u64>: Sized where [(); { 1 + 2 }]: Sized { const K: u64 = { 1 }; fn go(self) -> u64 { 77 } }\nimpl Go<fn() -> u64> for P {}\n",
        ),
        // The lower hop.
        (
            "self",
            true,
            "trait Unit: Sized { fn unit(self) -> u64 { 77 } }\nimpl Unit for P {}\n",
        ),
        // Another method, a comment and a call beside a trait take nothing.
        (
            "&self",
            false,
            "trait Other: Sized { fn gone(self) -> u64 { 77 } /* fn go(self) */ }\nimpl Other for P {}\n",
        ),
        (
            "&self",
            false,
            "trait Other<const N: usize = { 3 }>: Sized { fn gone(self) -> u64 { 77 } }\nimpl Other for P { }\nfn free() { fn go() {} }\n",
        ),
        (
            "&self",
            false,
            "trait Other { fn run(&self) -> u64; }\nimpl Other for P { fn run(&self) -> u64 { 1 } }\n",
        ),
    ] {
        let (hops, chain) = chain_above_unit_of("P", &source(receiver, extra))?;
        if declines {
            assert!(
                !hops.iter().any(|(name, _)| name == "top"),
                "{extra}: {chain:?}"
            );
        } else {
            assert_eq!(
                hops,
                vec![owned("go", Some("P")), owned("top", None)],
                "{extra}: {chain:?}"
            );
        }
    }
    Ok(())
}

/// `P { .. }.count()` runs `Iterator::count(self)`, and `.into()` runs
/// `Into::into(self)`, before an inherent `&self` method of the name.
#[test]
fn a_std_by_value_method_may_take_the_call() -> Result<(), String> {
    let source = |method: &str, extra: &str| {
        let ty = |ty: &str| {
            type_source(ty, SELF_UNIT).replace("fn go(&self)", &format!("fn {method}(&self)"))
        };
        format!(
            "{}{}pub fn top(n: u64) -> u64 {{\n    P {{ s: n }}.{method}()\n}}\n{extra}",
            ty("P"),
            ty("Q"),
        )
    };
    let iterator = |ty: &str| {
        format!(
            "impl Iterator for {ty} {{ type Item = u64; fn next(&mut self) -> Option<u64> {{ None }} }}\n"
        )
    };
    for (method, extra, climbs) in [
        ("into", String::new(), false),
        ("count", iterator("P"), false),
        ("count", iterator("Q"), true),
        ("count", String::new(), true),
    ] {
        let (hops, chain) = chain_above_unit_of("P", &source(method, &extra))?;
        assert_eq!(
            hops.iter().any(|(name, _)| name == "top"),
            climbs,
            "{method} {extra}: {chain:?}"
        );
    }
    Ok(())
}

#[test]
fn two_types_of_the_same_name_decline() -> Result<(), String> {
    // `a::P` and `b::P` share the bare type name, so `self.unit()` in either
    // impl is not identified by it.
    let source = format!(
        "mod a {{\n{}}}\nmod b {{\n{}}}\npub fn top(n: u64) -> u64 {{\n    a::P {{ s: n }}.go()\n}}\n",
        type_source("P", SELF_UNIT),
        type_source("P", SELF_UNIT),
    );
    let index = index_of(&[("src/lib.rs", &source)])?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "unit")
        .ok_or("no unit")?;
    let chain = resolve_chain_for(owner, &index, true, &[]);
    assert!(chain.hops.is_empty(), "{chain:?}");
    Ok(())
}

#[test]
fn a_recursive_middle_hop_stays_bounded() -> Result<(), String> {
    let go_body = "        if self.s > 9 { self.go() } else { self.unit() }";
    let source = format!(
        "{}{}pub fn top(n: u64) -> u64 {{\n    P {{ s: n }}.go()\n}}\n",
        type_source("P", go_body),
        type_source("Q", SELF_UNIT),
    );
    let (hops, chain) = chain_above_unit_of("P", &source)?;
    assert_eq!(
        hops,
        [owned("go", Some("P")), owned("top", None)],
        "{chain:?}"
    );
    Ok(())
}

#[test]
fn the_hop_bound_still_stops_a_deeper_chain() -> Result<(), String> {
    // top -> go -> mid -> hop4 -> unit: four hops exceed MAX_HELPER_HOPS.
    let source = format!(
        "pub struct P {{ s: u64 }}\nimpl P {{\n    fn go(&self) -> u64 {{\n        self.mid()\n    }}\n    fn mid(&self) -> u64 {{\n        self.hop4()\n    }}\n    fn hop4(&self) -> u64 {{\n        self.unit()\n    }}\n    fn unit(&self) -> u64 {{ self.s * 2 }}\n}}\n{}pub fn top(n: u64) -> u64 {{\n    P {{ s: n }}.go()\n}}\n",
        type_source("Q", SELF_UNIT),
    );
    let (hops, chain) = chain_above_unit_of("P", &source)?;
    assert!(hops.len() <= MAX_HELPER_HOPS, "{chain:?}");
    assert!(
        !hops.iter().any(|(name, _)| name == "top"),
        "the entry above the bound must not be credited: {chain:?}"
    );
    Ok(())
}

#[test]
fn a_unique_name_resolves_exactly_as_the_name_resolver() -> Result<(), String> {
    let source = format!(
        "{}pub fn top(n: u64) -> u64 {{\n    P {{ s: n }}.go()\n}}\n",
        type_source("P", SELF_UNIT)
    );
    let index = index_of(&[("src/lib.rs", &source)])?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "unit")
        .ok_or("no unit")?;
    assert_eq!(
        resolve_chain_for(owner, &index, true, &[]),
        resolve_chain("unit", &index, true, &[])
    );
    Ok(())
}

/// The macro scan parses every candidate file, and each hop of each finding's
/// chain asks it again (#13577): one index answers equal macro names once.
#[test]
fn the_workspace_macro_scan_runs_once_per_macro_name_set() -> Result<(), String> {
    use crate::analysis::syntax::take_binding_free_index_count;
    let index = index_of(&[(
        "src/lib.rs",
        "macro_rules! vec { ($($x:tt)*) => { 0 }; }\npub fn total(n: u64) -> u64 { vec![n] }\n",
    )])?;
    let mut answers = Vec::new();
    for body in ["{ assert!(n > 0); n }", "{ assert!(m > 1); m + 1 }"] {
        take_binding_free_index_count();
        let rebound = transparent_macro_name_rebound(body, &index);
        answers.push((rebound, take_binding_free_index_count() > 0));
    }
    if answers != [(true, true), (true, false)] {
        return Err(format!("expected one scan and two refusals: {answers:?}"));
    }
    Ok(())
}

/// A stored answer serves only the macro names it was asked about: `env` is
/// rebound here, and only a caller that invokes it is refused.
#[test]
fn a_stored_macro_answer_is_not_reused_for_other_names() -> Result<(), String> {
    let index = index_of(&[(
        "src/lib.rs",
        "macro_rules! env { ($name:expr) => { \"\" }; }\npub fn f() -> &'static str { env!(\"A\") }\n",
    )])?;
    let answers = ["{ assert!(n > 0); n }", "{ env!(\"A\") }"]
        .map(|body| transparent_macro_name_rebound(body, &index));
    if answers != [false, true] {
        return Err(format!(
            "expected only the `env!` caller refused: {answers:?}"
        ));
    }
    Ok(())
}

/// Each crate keeps its own stored answer (#13577): a bench target that
/// rebinds `vec` is refused, and the library beside it is not, whichever is
/// asked first. A caller with no file reads every crate, so it is refused.
#[test]
fn a_stored_macro_answer_stays_in_its_own_crate() -> Result<(), String> {
    let library = Path::new("src/lib.rs");
    let bench = Path::new("benches/speed.rs");
    let expected = [(Some(library), false), (Some(bench), true), (None, true)];
    for reversed in [false, true] {
        let mut index = index_of(&[
            (
                "src/lib.rs",
                "pub fn total(n: u64) -> u64 { assert!(n > 0); n }\n",
            ),
            (
                "benches/speed.rs",
                "macro_rules! vec { ($($x:tt)*) => { 0 }; }\nfn main() { vec![1]; }\n",
            ),
        ])?;
        // Neither file is a module of the other: each is its own crate root.
        index.execution_module_parents = Some(BTreeMap::new());
        let mut cases = expected.to_vec();
        if reversed {
            cases.reverse();
        }
        for (file, rebound) in cases {
            let answer = transparent_macro_name_rebound_for("{ assert!(n > 0); n }", &index, file);
            if answer != rebound {
                return Err(format!(
                    "{file:?} (reversed: {reversed}) expected {rebound}, got {answer}"
                ));
            }
        }
    }
    Ok(())
}
