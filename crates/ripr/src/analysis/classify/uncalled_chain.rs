//! Owners named only by production functions that nothing can run either.
//!
//! [`UnseenReachNames::may_reach_unseen`] keeps reach undecided as soon as any
//! source names the owner. When every such naming sits in the body of another
//! production function, and nothing can enter that function, no test runs the
//! owner through it: a new private step behind a new public method that has no
//! test yet is as unreached as the method.
//!
//! The answer fails closed. One naming outside such a body (a test, a
//! doctest, a `const`, a macro definition, a `use`), a caller that a framework
//! or a foreign trait may enter without spelling its name, or a chain longer
//! than [`MAX_CHAIN`] keeps reach undecided.

use super::reach::{UnseenReachNames, attributes_are_inert, count_namings_for_owner};
use crate::analysis::facts::{
    FunctionContainer, FunctionImplContext, FunctionSourceRole, FunctionSummary, RustIndex,
};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{AstNode, SyntaxKind, ast};
use std::collections::BTreeSet;

/// The most functions one chain may hold before the answer is given up.
const MAX_CHAIN: usize = 32;

/// Macros of the standard library that run their arguments where they stand,
/// so a name inside one runs only with the function around it.
const IN_PLACE_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "dbg",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprint",
    "eprintln",
    "format",
    "matches",
    "panic",
    "print",
    "println",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
    "writeln",
];

/// The production functions through which `owner` could be run, when nothing
/// can run any of them.
#[derive(Debug, Default)]
pub(in crate::analysis) struct UncalledChain {
    /// The name of every function in the chain, the owner's included. A
    /// source outside the index that spells one of them can break the chain.
    pub(in crate::analysis) names: BTreeSet<String>,
    /// The functions of the chain that no source names: where a new test can
    /// enter it.
    pub(in crate::analysis) entries: BTreeSet<String>,
}

impl UncalledChain {
    /// The chain in one sentence, naming where a new test can enter it.
    pub(in crate::analysis) fn sentence(&self) -> String {
        let callers = "Only functions that no test runs call it";
        if self.entries.is_empty() {
            return callers.to_string();
        }
        let entries = self.entries.iter().map(String::as_str);
        let entries = entries.collect::<Vec<_>>().join(" or ");
        format!("{callers}; a test can reach it through {entries}")
    }
}

impl UnseenReachNames {
    /// The chain of callers behind `owner` when none of them can be entered,
    /// `None` when `owner` may be reached. An owner that no source names is
    /// answered by [`Self::may_reach_unseen`] and has a chain of its own name.
    pub(in crate::analysis) fn uncalled_chain(
        &self,
        owner: &FunctionSummary,
        index: &RustIndex,
    ) -> Option<UncalledChain> {
        if self.reads_external_docs() {
            return None;
        }
        let functions = index.functions();
        let mut chain = vec![owner];
        let mut answer = UncalledChain::default();
        let mut next = 0;
        while let Some(function) = chain.get(next).copied() {
            next += 1;
            if self.runs_through_language_dispatch(function)
                || !entered_only_by_name(function, index)
            {
                return None;
            }
            answer.names.insert(function.name.clone());
            let own = count_namings_for_owner(&function.body, function);
            let mut outside = self.namings_of(function).checked_sub(own)?;
            if outside == 0 {
                answer.entries.insert(function.name.clone());
                continue;
            }
            for caller in functions.iter() {
                if caller.id == function.id || !caller.body.contains(function.name.as_str()) {
                    continue;
                }
                let namings = count_namings_for_owner(&caller.body, function);
                if namings == 0 {
                    continue;
                }
                if !names_only_in_place(caller, &function.name) {
                    return None;
                }
                outside = outside.checked_sub(namings)?;
                if calls_its_own_method(caller, function, namings, index) {
                    continue;
                }
                if !chain.iter().any(|known| known.id == caller.id) {
                    chain.push(caller);
                }
                if chain.len() > MAX_CHAIN {
                    return None;
                }
            }
            if outside > 0 {
                return None;
            }
        }
        Some(answer)
    }

    /// Whether a test could run `owner` without any indexed test body calling
    /// it: some source names it, and not only code that nothing can run.
    pub(in crate::analysis) fn may_be_entered_unseen(
        &self,
        owner: &FunctionSummary,
        index: &RustIndex,
    ) -> bool {
        self.may_reach_unseen(owner) && self.uncalled_chain(owner, index).is_none()
    }
}

/// Whether running `function` takes a source that spells its name: ordinary
/// production code, parsed in full, with no attribute that may register or
/// export it, no foreign ABI, and not a program's entry point.
fn entered_only_by_name(function: &FunctionSummary, index: &RustIndex) -> bool {
    // A source may spell `r#entry` without the prefix (`w::entry(..)`), which
    // no count of the raw name sees.
    if function.name.is_empty()
        || function.name.starts_with("r#")
        || function.name == "main"
        || function.source_role != FunctionSourceRole::Production
        || !function.item.has_body
        || !attributes_are_inert(function)
    {
        return false;
    }
    index.files().get(&function.file).is_some_and(|file| {
        !file.used_lexical_fallback
            && !file
                .source
                .lines()
                .skip(function.start_line.saturating_sub(1))
                .take_while(|line| !line.contains('{'))
                .chain(
                    file.source
                        .lines()
                        .skip(function.start_line.saturating_sub(1))
                        .find(|line| line.contains('{')),
                )
                .any(|line| line.contains("extern"))
    })
}

/// Whether every naming of `name` in `caller` runs only when `caller` does.
/// An item declared inside the body (`impl Display for Local`, a `static`)
/// lives on its own, and an unknown macro may expand to one.
fn names_only_in_place(caller: &FunctionSummary, name: &str) -> bool {
    let Some(parse) = parse_clean_source_file(&caller.body) else {
        return false;
    };
    let file = parse.tree();
    let Some(function) = file.syntax().children().find_map(ast::Fn::cast) else {
        return false;
    };
    function.syntax().descendants().skip(1).all(|node| {
        if let Some(call) = ast::MacroCall::cast(node.clone()) {
            let known = call.path().is_some_and(|path| {
                let path = path.syntax().text().to_string();
                let path = path.strip_prefix("std::").unwrap_or(&path);
                IN_PLACE_MACROS.contains(&path)
            });
            return known || !node.text().to_string().contains(name);
        }
        !matches!(
            node.kind(),
            SyntaxKind::FN
                | SyntaxKind::IMPL
                | SyntaxKind::TRAIT
                | SyntaxKind::MODULE
                | SyntaxKind::CONST
                | SyntaxKind::STATIC
                | SyntaxKind::MACRO_RULES
                | SyntaxKind::MACRO_DEF
                | SyntaxKind::EXTERN_BLOCK
        )
    })
}

/// Whether all `namings` of `function`'s name in `caller` are `self.name(..)`
/// calls of a method that the caller's own type declares. Another type's
/// method of that name is not what they run: an inherent method is taken
/// before any the type dereferences to.
fn calls_its_own_method(
    caller: &FunctionSummary,
    function: &FunctionSummary,
    namings: usize,
    index: &RustIndex,
) -> bool {
    let (
        FunctionImplContext::Impl { self_type: own },
        FunctionImplContext::Impl { self_type: other },
        FunctionContainer::Inherent { self_ty },
    ) = (
        &caller.impl_context,
        &function.impl_context,
        &caller.item.container,
    )
    else {
        return false;
    };
    let declared = |candidate: &FunctionSummary| {
        candidate.name == function.name
            && candidate.file == caller.file
            && candidate.item.has_self_param
            && attributes_are_inert(candidate)
            && matches!(&candidate.item.container,
                FunctionContainer::Inherent { self_ty: declared } if declared == self_ty)
    };
    own != other
        && index.functions().iter().any(declared)
        && parse_clean_source_file(&caller.body).is_some_and(|parse| {
            parse
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::MethodCallExpr::cast)
                .filter(|call| {
                    call.name_ref()
                        .is_some_and(|name| name.text() == function.name.as_str())
                        && call
                            .receiver()
                            .is_some_and(|receiver| receiver.syntax().text() == "self")
                })
                .count()
                == namings
        })
}
