#![cfg(not(ripr_lib_test_skip = "analysis::classify::poll_helper"))]
use super::*;
use crate::analysis::classify::owner_pin::OwnerReturnPin;
use crate::analysis::facts::drop_in::temp_workspace;
use crate::analysis::facts::{RustIndex, SourceText, build_index};
use crate::analysis::rust_index::FunctionSummary;
use crate::domain::{DeltaKind, Probe, ProbeFamily, ProbeId, SourceLocation};
use std::path::PathBuf;

fn polls(source: &str) -> bool {
    let tokens = drop_std_prefixes(tokenize(&mask_comments_and_strings(source)));
    [IF_LET, MATCH]
        .iter()
        .any(|template| matches_template(&tokens, &tokenize(template)))
}

const HELPER: &str = "fn block_on<F: Future>(fut: F) -> F::Output {
        let mut fut = pin!(fut);
        let mut cx = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
                return v;
            }
        }
    }";

const LIB: &str = "src/lib.rs";

const MANIFEST: &str = "[workspace]\n[package]\nname='demo'\nversion='0.1.0'\nedition='2024'\n";

/// The imports that bind the helper's primitives to the standard library.
/// Without them the helper is only spelled like a poll loop and stays
/// unverified (RIPR-SPEC-0197).
const IMPORTS: &str = "use std::future::Future;\nuse std::pin::pin;\n\
    use std::task::{Context, Poll, Waker};\n";

/// A crate on disk, indexed the way a real run indexes it. Verifying a helper
/// reads the manifest and the file's own imports, so an index assembled in
/// memory can never verify one. The directory is removed on drop.
struct Fixture {
    root: PathBuf,
    index: RustIndex,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn fixture(owners: &str) -> Result<Fixture, String> {
    let lib = format!("{IMPORTS}{HELPER}\n{owners}");
    let root = temp_workspace("poll-helper-memo", &[("Cargo.toml", MANIFEST), (LIB, &lib)])?;
    match build_index(&root, &[PathBuf::from(LIB)]) {
        Ok(index) => Ok(Fixture { root, index }),
        Err(error) => {
            let _ = std::fs::remove_dir_all(&root);
            Err(error)
        }
    }
}

fn return_probe(owner: &FunctionSummary, expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe".to_string()),
        location: SourceLocation::new(owner.file.clone(), owner.start_line + 1, 1),
        owner: None,
        family: ProbeFamily::ReturnValue,
        delta: DeltaKind::Value,
        before: None,
        after: None,
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

fn establish_async_pin(index: &RustIndex, name: &str, expression: &str) -> Option<OwnerReturnPin> {
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == name)?;
    OwnerReturnPin::establish(&return_probe(owner, expression), owner, index)
}

#[test]
fn the_polling_loop_is_a_helper() {
    assert!(polls(HELPER));
}

#[test]
fn the_match_spelling_and_std_paths_are_a_helper() {
    assert!(polls(
        "fn run<T: Future>(f: T) -> T::Output {
                let mut g = std::pin::pin!(f);
                let mut c = std::task::Context::from_waker(std::task::Waker::noop());
                loop {
                    match g.as_mut().poll(&mut c) {
                        Poll::Ready(out) => return out,
                        Poll::Pending => {}
                    }
                }
            }"
    ));
}

#[test]
fn a_helper_that_changes_the_output_is_not_one() {
    assert!(!polls(&HELPER.replace("return v;", "return v + 1;")));
}

#[test]
fn a_helper_with_a_second_exit_is_not_one() {
    assert!(!polls(
        &HELPER.replace("loop {", "if false { return todo!(); } loop {")
    ));
}

#[test]
fn the_context_must_not_shadow_the_pinned_future() {
    assert!(!polls(
        &HELPER
            .replace("let mut cx =", "let mut fut =")
            .replace("&mut cx", "&mut fut")
    ));
}

#[test]
fn polling_a_different_binding_is_not_a_helper() {
    assert!(!polls(&HELPER.replace("fut.as_mut()", "other.as_mut()")));
}

fn strip(operand: &str) -> Option<&str> {
    let helpers = BTreeSet::from(["block_on".to_string()]);
    strip_helper_call(operand, &helpers)
}

#[test]
fn a_helper_call_reads_as_its_argument() {
    assert_eq!(strip("block_on(add_tax(100))"), Some("add_tax(100)"));
    assert_eq!(strip(" block_on (f(&[1, 2]))"), Some("f(&[1, 2])"));
}

#[test]
fn only_a_complete_call_of_a_verified_name_is_stripped() {
    assert_eq!(strip("block_on(a(1)).unwrap()"), None);
    assert_eq!(strip("block_on(a(1)) + 1"), None);
    assert_eq!(strip("other(a(1))"), None);
    assert_eq!(strip("rt.block_on(a(1))"), None);
    assert_eq!(strip("block_on"), None);
}

#[test]
fn verified_polling_helpers_are_memoized_per_index_revision() -> Result<(), String> {
    let fixture = fixture(
        "pub async fn owner_a(x: u32) -> u32 {\n    x + 1\n}\n\
         pub async fn owner_b(x: u32) -> u32 {\n    x * 2\n}\n",
    )?;
    let index = &fixture.index;
    // Building the index may already have asked; count from here.
    let _ = take_polling_helper_discovery_scans(index);
    let mut unmemoized = index.clone();
    unmemoized.function_at_mut(0);
    assert!(verified_polling_helpers(&unmemoized).contains("block_on"));
    assert_eq!(
        take_polling_helper_discovery_scans(&unmemoized),
        1,
        "an index with no memo scans once"
    );
    let _ = verified_polling_helpers(&unmemoized);
    assert_eq!(
        take_polling_helper_discovery_scans(&unmemoized),
        0,
        "cache hit"
    );
    assert!(
        establish_async_pin(&unmemoized, "owner_a", "x + 1").is_some(),
        "async owner_a must pin"
    );
    assert!(
        establish_async_pin(&unmemoized, "owner_b", "x * 2").is_some(),
        "async owner_b must pin"
    );
    assert_eq!(
        take_polling_helper_discovery_scans(&unmemoized),
        0,
        "OwnerReturnPin must reuse the index memo"
    );
    Ok(())
}

#[test]
fn mutating_a_function_body_recomputes_verified_polling_helpers() -> Result<(), String> {
    let mut fixture = fixture("pub async fn owner(x: u32) -> u32 { x }\n")?;
    let index = &mut fixture.index;
    assert!(verified_polling_helpers(index).contains("block_on"));
    let _ = take_polling_helper_discovery_scans(index);

    let helper_position = index
        .functions()
        .iter()
        .position(|function| function.name == "block_on")
        .ok_or("premise: block_on is indexed")?;
    index.function_at_mut(helper_position).body =
        SourceText::owned(HELPER.replace("return v;", "return v + 1;"));
    assert!(
        !verified_polling_helpers(index).contains("block_on"),
        "a changed helper body must drop the name"
    );
    assert_eq!(
        take_polling_helper_discovery_scans(index),
        1,
        "one recompute"
    );
    let _ = verified_polling_helpers(index);
    assert_eq!(take_polling_helper_discovery_scans(index), 0, "cache hit");
    Ok(())
}
