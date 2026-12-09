#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::owner_opt_out"))]
use super::{FileOwnerOptOuts, OwnerOptOutReason, OwnerOptOutScope, decide_in_file};
use crate::analysis::facts::{FileFacts, FunctionFact};
use crate::analysis::syntax::{LexicalRustSyntaxAdapter, RaRustSyntaxAdapter, RustSyntaxAdapter};
use std::path::Path;

const SOURCE: &str = "#[mutants::skip]
pub fn fn_level(level: u32) -> bool {
    level > 3
}

#[doc = \"mutants::skip\"]
pub fn documented(level: u32) -> bool {
    level > 3
}

#[cfg_attr(test, mutants::skip)]
pub fn gated(level: u32) -> bool {
    level > 3
}

pub fn control(level: u32) -> bool {
    level > 3
}
";

/// The repo-scope decision ([`FileOwnerOptOuts`]) for the one function
/// named `name`.
fn decision(facts: &FileFacts, name: &str) -> Result<Option<OwnerOptOutReason>, String> {
    let decided =
        FileOwnerOptOuts::decide(&facts.source, facts.used_lexical_fallback, &facts.functions);
    facts
        .functions
        .iter()
        .find(|function| function.name == name)
        .map(|function| decided.reason(function))
        .ok_or_else(|| format!("fixture must index `{name}`"))
}

/// #14139: the one owner decision the repo-scope seam extraction reads.
/// Parser-backed attributes opt out `fn_level` and the `cfg_attr` form;
/// a doc string naming the path and an unattributed owner do not.
#[test]
fn parser_backed_owner_decision_reads_only_a_real_mutants_skip() -> Result<(), String> {
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), SOURCE)?;
    assert!(!facts.used_lexical_fallback, "fixture must parse cleanly");
    let skip = Some(OwnerOptOutReason::MutantsSkip);
    assert_eq!(decision(&facts, "fn_level")?, skip);
    assert_eq!(decision(&facts, "gated")?, skip);
    assert_eq!(decision(&facts, "documented")?, None);
    assert_eq!(decision(&facts, "control")?, None);
    Ok(())
}

/// A lexically read owner carries no parser-backed attributes, so the
/// same source never opts it out.
#[test]
fn lexically_read_owner_is_never_opted_out() -> Result<(), String> {
    let facts = LexicalRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), SOURCE)?;
    assert!(
        facts.used_lexical_fallback,
        "fixture must exercise the lexical fallback"
    );
    for name in ["fn_level", "gated", "documented", "control"] {
        assert_eq!(decision(&facts, name)?, None, "{name}");
    }
    Ok(())
}

/// #15000: one source per enclosing kind cargo-mutants honors, each with
/// an unannotated same-named sibling outside the skipped scope.
const ENCLOSING: &str = "pub struct Cart;
pub struct Bag;

#[mutants::skip]
impl Cart {
    pub fn limit(&self, x: u32) -> bool {
        x > 3
    }
}

impl Bag {
    pub fn limit(&self, x: u32) -> bool {
        x > 3
    }
}

#[mutants::skip]
pub trait Capped {
    fn capped(&self, x: u32) -> bool {
        x > 3
    }
}

pub trait Open {
    fn capped(&self, x: u32) -> bool {
        x > 3
    }
}

#[mutants::skip]
pub mod skipped {
    pub mod inner {
        pub fn bound(x: u32) -> bool {
            x > 3
        }
    }
}

pub mod kept {
    pub fn bound(x: u32) -> bool {
        x > 3
    }
}

pub fn outer(x: u32) -> bool {
    #![mutants::skip]
    x > 3
}

pub fn plain(x: u32) -> bool {
    x > 3
}
";

/// Every function of `facts` named `name`, in file order.
fn named<'a>(facts: &'a FileFacts, name: &str) -> Vec<&'a FunctionFact> {
    facts
        .functions
        .iter()
        .filter(|function| function.name == name)
        .collect()
}

/// #15000: the repo-scope decision honors an enclosing `impl`, `trait`,
/// inline module and the owner's own inner attribute, and leaves each
/// same-named sibling outside the skipped scope reporting.
#[test]
fn repo_decision_honors_enclosing_scopes_but_not_siblings() -> Result<(), String> {
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), ENCLOSING)?;
    assert!(!facts.used_lexical_fallback, "fixture must parse cleanly");
    let decided =
        FileOwnerOptOuts::decide(&facts.source, facts.used_lexical_fallback, &facts.functions);
    let skip = Some(OwnerOptOutReason::MutantsSkip);
    for (name, want) in [
        ("limit", [skip, None]),
        ("capped", [skip, None]),
        ("bound", [skip, None]),
    ] {
        let owners = named(&facts, name);
        assert_eq!(owners.len(), 2, "fixture must index two `{name}` owners");
        let got: Vec<_> = owners.iter().map(|owner| decided.reason(owner)).collect();
        assert_eq!(got, want, "{name}: the skipped scope's owner comes first");
    }
    assert_eq!(decided.reason(named(&facts, "outer")[0]), skip, "outer");
    assert_eq!(decided.reason(named(&facts, "plain")[0]), None, "plain");
    Ok(())
}

/// #15000: a file-level inner `#![mutants::skip]` opts out every owner in
/// the file.
#[test]
fn repo_decision_honors_a_file_level_inner_skip() -> Result<(), String> {
    let source = format!("#![mutants::skip]\n{ENCLOSING}").replace("    #![mutants::skip]\n", "");
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), &source)?;
    assert!(!facts.used_lexical_fallback, "fixture must parse cleanly");
    let decided =
        FileOwnerOptOuts::decide(&facts.source, facts.used_lexical_fallback, &facts.functions);
    assert_eq!(facts.functions.len(), 8, "fixture must index every owner");
    for function in &facts.functions {
        assert_eq!(
            decided.reason(function),
            Some(OwnerOptOutReason::MutantsSkip),
            "{}",
            function.name
        );
    }
    Ok(())
}

/// #15000: one decision owner. The repo-scope answer for every function
/// equals the diff-scope decision ([`decide_in_file`], which
/// `rust_owner_opt_outs` consumes), and the diff-scope decision names the
/// scope that carried the skip.
#[test]
fn repo_and_diff_scope_decisions_agree() -> Result<(), String> {
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), ENCLOSING)?;
    let owners: Vec<&FunctionFact> = facts.functions.iter().collect();
    let diff = decide_in_file(&facts.source, facts.used_lexical_fallback, &owners);
    let repo =
        FileOwnerOptOuts::decide(&facts.source, facts.used_lexical_fallback, &facts.functions);
    for (owner, decision) in owners.iter().zip(&diff) {
        assert_eq!(
            repo.reason(owner).is_some(),
            decision.is_some(),
            "{}",
            owner.name
        );
    }
    let scopes: Vec<(&str, Option<OwnerOptOutScope>)> = owners
        .iter()
        .zip(&diff)
        .map(|(owner, decision)| (owner.name.as_str(), decision.as_ref().map(|d| d.0)))
        .collect();
    assert_eq!(
        scopes,
        [
            ("limit", Some(OwnerOptOutScope::Impl)),
            ("limit", None),
            ("capped", Some(OwnerOptOutScope::Trait)),
            ("capped", None),
            ("bound", Some(OwnerOptOutScope::Module)),
            ("bound", None),
            ("outer", Some(OwnerOptOutScope::Fn)),
            ("plain", None),
        ]
    );
    Ok(())
}

/// A function the decision was not built over is never opted out, even
/// when an equal fact was.
#[test]
fn repo_decision_answers_only_for_the_functions_it_decided() -> Result<(), String> {
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), SOURCE)?;
    let decided =
        FileOwnerOptOuts::decide(&facts.source, facts.used_lexical_fallback, &facts.functions);
    let copy = named(&facts, "fn_level")[0].clone();
    assert_eq!(
        decided.reason(named(&facts, "fn_level")[0]),
        Some(OwnerOptOutReason::MutantsSkip)
    );
    assert_eq!(decided.reason(&copy), None);
    Ok(())
}
