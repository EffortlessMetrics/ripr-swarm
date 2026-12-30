//! Items a native host build does not compile (#17829).
//!
//! `#[cfg(all(target_family = "wasm", not(target_os = "wasi")))] use
//! wasm_bindgen_test::wasm_bindgen_test as test;` and the
//! `wasm_bindgen_test_configure!(..)` call beside it exist only in a
//! WebAssembly build. A plain `cargo test` builds for the host
//! (`NATIVE_HOST_TEST_BUILD`, #17399), where rustc strips such an item
//! before name resolution and macro expansion, so it binds no name and
//! emits no item there.

use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasAttrs},
};
use std::collections::BTreeSet;

/// Whether `defaults`, a test target's default set from
/// `MemberCrates::default_test_features`, records that a plain `cargo test`
/// builds for the host.
pub(crate) fn is_native_host_test_build(defaults: Option<&BTreeSet<String>>) -> bool {
    defaults
        .is_some_and(|defaults| defaults.contains(crate::analysis::facts::NATIVE_HOST_TEST_BUILD))
}

/// Whether `node`, or an item or module around it in this file, carries a
/// plain outer `#[cfg(..)]` that is false on every native host, so a host
/// build compiles none of it. Only a gate
/// `cfg_gate_is_off_on_native_host` accepts counts: a positive WebAssembly
/// target atom, an `any(..)` of only those, or an `all(..)` holding one.
/// `cfg(unix)`, a feature gate, a `cfg_attr` and an inner `#![cfg(..)]`
/// answer false, and the caller keeps its reading of the item.
pub(crate) fn compiled_out_on_native_host(node: &SyntaxNode) -> bool {
    node.ancestors().any(|scope| {
        ast::AnyHasAttrs::cast(scope).is_some_and(|scope| {
            scope.attrs().any(|attr| {
                crate::analysis::facts::cfg_gate_is_off_on_native_host(
                    &attr.syntax().text().to_string(),
                )
            })
        })
    })
}

#[cfg(test)]
mod tests;
