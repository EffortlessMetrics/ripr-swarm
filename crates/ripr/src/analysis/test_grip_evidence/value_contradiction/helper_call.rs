//! #18353: the owner fold evaluates a call to a local helper function only
//! when the call provably runs the one helper body ripr read.
//!
//! The fold is a tiny integer evaluator over one function's tokens; a call
//! `name(..)` used to end it. An owner whose invisible change depends on a
//! helper (`if inv(x) > 50 { x * 11 }` at an input that leaves the guard
//! false, or `id(w) * 11` at `w = 0`) then fell through to the default
//! infection credit while the same shape without the helper read weakly.
//!
//! Design: the parser is handed a resolver ([`FoldHelpers`]) and folds the
//! helper's own text through its own [`super::FoldPlan`] at the folded
//! argument values, instead of textually inlining the helper into the owner.
//! Inlining would fold the helper's arithmetic under the owner's widths and
//! lose the helper's own parameter and return width checks; folding the
//! helper as itself keeps every refusal the fold already has. Only the
//! callers that pass a resolver read calls, and today that is the
//! withholding-only invisibility reading
//! ([`super::change_is_invisible_to_every_assertion`]); every other fold,
//! including the ones that grant credit, still stops at a call.
//!
//! A name resolves only when all of these hold, and any other shape keeps
//! the fold `None`:
//! - exactly one function with that name exists in the index, and it is a
//!   module-level free function with a body and no receiver, in production
//!   source, in the owner's file and in the same inline module nesting, so
//!   Rust resolves the bare call to it (a same-module item shadows glob
//!   imports and conflicts with any other import of the name);
//! - the helper carries only inert attributes (`inline`, `must_use`, lint
//!   levels, `doc`, `cold`, `track_caller`): an attribute macro can rewrite
//!   its body, and a cfg-gated definition can be one arm of a pair whose other arm is an import
//!   (`#[cfg(not(..))] use other::f as name;`) the index holds no function
//!   for, so ripr cannot tell which body runs;
//! - it is not the owner, its block names neither itself nor the owner (no
//!   recursion), and its header spells no generics, `async`, `unsafe` or
//!   `extern`;
//! - every occurrence of the name in the folded owner text is a bare call
//!   (not a binding, closure, nested `fn`, path, method or macro that could
//!   shadow or redirect it);
//! - at the call, every parameter and the return type are recognized integer
//!   widths, the return width equals the width the owner's fold holds its
//!   results to, every argument folds to an integer within its parameter's
//!   width, and the helper body itself folds to an integer;
//! - the helper fold has no resolver of its own (depth one): a helper that
//!   calls anything, itself included, does not fold.
//!
//! An owner that calls itself is read by [`super::recursive_owner`] (#20229).

use super::recursive_owner::SelfCalls;
use super::{FoldPlan, Token, Value};
use crate::analysis::facts::{FunctionContainer, FunctionImplContext, FunctionSourceRole};
use crate::analysis::facts::{FunctionSummary, RustIndex};
use crate::analysis::syntax::run_memo::{self, Product};
use ra_ap_syntax::ast::{HasAttrs, HasName};
use ra_ap_syntax::{AstNode, ast};
use std::collections::BTreeMap;
use std::rc::Rc;

/// The helper functions an owner fold may evaluate, by name, each with its
/// whole function text. Empty folds no call, which is the default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::analysis) struct FoldHelpers {
    bodies: BTreeMap<String, String>,
    /// #20229: the owner itself, when its body calls it.
    owner: Option<SelfCalls>,
    /// #20229: the owner's name, when each version that takes these helpers
    /// is to read its own calls of itself.
    self_name: Option<String>,
    /// #20229: whether the changed line is the only line of the owner the
    /// diff changes.
    sole_change: bool,
}

impl FoldHelpers {
    /// The helpers `owner` calls by bare name that resolve to exactly one
    /// same-module free production function in `index`.
    pub(in crate::analysis) fn for_owner(owner: &FunctionSummary, index: &RustIndex) -> Self {
        let mut bodies = BTreeMap::new();
        let Some(tokens) = block_tokens(owner.body.as_str()) else {
            return Self::default();
        };
        // The owner's file is read only once a call names a helper that the
        // function index alone leaves standing: most owners call none, and an
        // eager read per probe is counted against the classifier's indexed
        // read budget (`check_work_budget`).
        let mut source = None;
        for name in called_names(&tokens) {
            if name == owner.name
                || bodies.contains_key(&name)
                || owner.nested_fn_names.contains(&name)
            {
                continue;
            }
            let mut same_name = index
                .functions()
                .iter()
                .filter(|function| function.name == name);
            let (Some(helper), None) = (same_name.next(), same_name.next()) else {
                continue;
            };
            if helper.item.container != FunctionContainer::Free
                || helper.item.has_self_param
                || !helper.item.has_body
                || helper.impl_context != FunctionImplContext::Free
                || helper.source_role != FunctionSourceRole::Production
                || helper.file != owner.file
                || !plain_header(helper.body.as_str(), &name)
                || mentions_owner_or_itself(helper.body.as_str(), &name, &owner.name)
            {
                continue;
            }
            if source.is_none() {
                source = index
                    .files()
                    .get(&owner.file)
                    .map(|file| file.source.clone());
            }
            let Some(source) = source.as_ref() else {
                return Self {
                    bodies,
                    ..Self::default()
                };
            };
            if !same_module(source, owner.start_line, helper.start_line)
                || !unconditional(source, helper.start_line, &name)
            {
                continue;
            }
            bodies.insert(name, helper.body.as_str().to_string());
        }
        Self {
            bodies,
            ..Self::default()
        }
    }

    /// These helpers narrowed to the names whose every occurrence in each of
    /// `texts` is a bare call: a binding, closure parameter, path segment,
    /// method or macro of the same name could make one call run something
    /// else.
    pub(super) fn called_only_in(&self, texts: &[&str]) -> Self {
        let tokenized = texts
            .iter()
            .map(|text| block_tokens(text))
            .collect::<Option<Vec<_>>>();
        let Some(tokenized) = tokenized else {
            return Self::default();
        };
        let bodies = self
            .bodies
            .iter()
            .filter(|(name, _)| {
                tokenized
                    .iter()
                    .all(|tokens| every_occurrence_is_bare_call(tokens, name))
            })
            .map(|(name, body)| (name.clone(), body.clone()))
            .collect();
        Self {
            bodies,
            self_name: self.self_name.clone(),
            ..Self::default()
        }
    }

    /// These helpers, for an owner of which the diff changes one line only
    /// when `sole_change`.
    pub(in crate::analysis) fn with_sole_change(self, sole_change: bool) -> Self {
        Self {
            sole_change,
            ..self
        }
    }

    /// Whether a call of the owner by itself may be read: the owner has no
    /// other changed line, and calls no helper, which the same diff could
    /// change.
    pub(super) fn reads_self_calls(&self) -> bool {
        self.sole_change && self.bodies.is_empty()
    }

    /// No helper, and each version of the owner `name` reads its own calls
    /// of itself (#20229).
    pub(super) fn for_self_calls(name: &str) -> Self {
        Self {
            self_name: Some(name.to_string()),
            ..Self::default()
        }
    }

    /// These helpers for the owner version `text`, whose calls of itself run
    /// that text again when [`Self::for_self_calls`] asked for it.
    pub(super) fn for_version(self, text: &str) -> Self {
        Self {
            owner: self
                .self_name
                .as_deref()
                .map(|name| SelfCalls::new(name, text)),
            ..self
        }
    }

    /// The owner's own version, when its body calls it.
    pub(super) fn self_calls(&self) -> Option<&SelfCalls> {
        self.owner.as_ref()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.bodies.is_empty() && self.owner.is_none()
    }

    /// #23718. A same-module function whose name is used only as a bare
    /// call in the owner's block. The caller checks the parameter bindings.
    pub(in crate::analysis) fn unshadowed_body(
        &self,
        owner: &FunctionSummary,
        name: &str,
    ) -> Option<&str> {
        let body = self.body(name)?;
        every_occurrence_is_bare_call(&block_tokens(&owner.body)?, name).then_some(body)
    }

    pub(super) fn body(&self, name: &str) -> Option<&str> {
        self.bodies.get(name).map(String::as_str)
    }
}

/// The helper at `body` called with `arguments` from a fold whose results
/// are held to `owner_range`: its integer value, or `None` for any shape
/// outside the module contract.
pub(super) fn fold_helper_call(
    body: &str,
    arguments: &[i128],
    owner_range: Option<(i128, i128)>,
) -> Option<i128> {
    let owner_range = owner_range?;
    let plan = run_memo::memoize(Product::OwnerFoldPlan, 0, body, || {
        Rc::new(FoldPlan::read(body))
    });
    let plan = plan.as_ref().as_ref()?;
    if plan.fold_range != Some(owner_range)
        || plan
            .names
            .iter()
            .any(|name| !plan.widths.contains_key(name))
    {
        return None;
    }
    match plan.fold(arguments, None, None)? {
        Value::Int(value) => Some(value),
        Value::Bool(_) => None,
    }
}

/// The tokens of the body block of the one function `text` holds, with
/// comments and strings masked; `None` when it does not parse cleanly or
/// does not tokenize.
pub(super) fn block_tokens(text: &str) -> Option<Vec<Token>> {
    let parse = crate::analysis::syntax::parse_clean_source_file_memoized(text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let block = function.body()?.syntax().text().to_string();
    super::tokenize(&crate::analysis::extract::mask_comments_and_strings(&block))
}

/// Whether the helper's block names itself or the owner, or does not
/// tokenize: a recursive helper is refused outright, not only where its
/// recursive call happens to be evaluated.
fn mentions_owner_or_itself(body: &str, name: &str, owner_name: &str) -> bool {
    block_tokens(body).is_none_or(|tokens| {
        tokens.iter().any(
            |token| matches!(token, Token::Ident(found) if found == name || found == owner_name),
        )
    })
}

/// Distinct names followed by `(` and preceded by nothing that makes them a
/// method, path segment or declaration.
fn called_names(tokens: &[Token]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (position, token) in tokens.iter().enumerate() {
        if let Token::Ident(name) = token
            && is_bare_call(tokens, position)
            && !names.contains(name)
        {
            names.push(name.clone());
        }
    }
    names
}

/// Whether every token spelling `name` is a bare call; see
/// [`is_bare_call`]. `::` does not tokenize at all, so a path already fails.
pub(super) fn every_occurrence_is_bare_call(tokens: &[Token], name: &str) -> bool {
    tokens
        .iter()
        .enumerate()
        .all(|(position, token)| match token {
            Token::Ident(found) if found == name => is_bare_call(tokens, position),
            _ => true,
        })
}

/// Whether the identifier at `position` is directly followed by `(` and
/// preceded by neither `.` (a method) nor an identifier other than an
/// expression keyword (`fn name(`, `let name`, `mut name` declare it).
fn is_bare_call(tokens: &[Token], position: usize) -> bool {
    matches!(tokens.get(position + 1), Some(Token::Symbol("(")))
        && match position
            .checked_sub(1)
            .and_then(|before| tokens.get(before))
        {
            Some(Token::Symbol(".")) => false,
            Some(Token::Ident(keyword)) => {
                matches!(keyword.as_str(), "if" | "return" | "match" | "while" | "in")
            }
            _ => true,
        }
}

/// Whether the function text's header before its parameter list is only
/// visibility, `const` and `fn name`, with no generics, `async`, `unsafe`,
/// or `extern`. Attributes sit outside the indexed function text; see
/// [`unconditional`] for the cfg refusal.
pub(super) fn plain_header(body: &str, name: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    // A lexically indexed body may start at `pub(crate)`: the parameter list
    // is the first `(` after the `fn` keyword, not the visibility group.
    let Some(open) = masked
        .find("fn ")
        .and_then(|keyword| Some(keyword + masked.get(keyword..)?.find('(')?))
    else {
        return false;
    };
    let header = &masked[..open];
    let words: Vec<&str> = header
        .split(|character: char| !(crate::analysis::is_name_letter(character) || character == '_'))
        .filter(|word| !word.is_empty())
        .collect();
    let Some((last, leading)) = words.split_last() else {
        return false;
    };
    *last == name
        && leading.last() == Some(&"fn")
        && leading
            .iter()
            .all(|word| matches!(*word, "pub" | "crate" | "const" | "fn"))
        && !header.contains(['<', '#', '"'])
        && header.trim_end().ends_with(name)
}

/// Attributes that change neither whether the helper exists nor what its
/// body computes. Any other attribute (`cfg`, `cfg_attr`, an attribute macro
/// that may rewrite the body) leaves the helper unfolded.
const INERT_ATTRIBUTES: [&str; 9] = [
    "allow",
    "cold",
    "deny",
    "doc",
    "expect",
    "inline",
    "must_use",
    "track_caller",
    "warn",
];

/// Whether the function `name` whose item covers 1-based `helper_line` of
/// `source` is found and carries only [`INERT_ATTRIBUTES`], so no `cfg` or
/// `cfg_attr` attribute and no attribute macro. A
/// cfg-gated helper may be the inactive arm of a pair whose other arm is an
/// import (`#[cfg(not(feature = "x"))] use other::f as name;`), which the
/// index holds no function for, so the one indexed body need not be the one
/// that runs (#18353 review). An unparseable file, or no such item, is
/// `false`.
fn unconditional(source: &str, helper_line: usize, name: &str) -> bool {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file_memoized(source) else {
        return false;
    };
    let Some(offset) = line_offset(source, helper_line).and_then(|o| u32::try_from(o).ok()) else {
        return false;
    };
    let mut items = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function
                .syntax()
                .text_range()
                .contains_inclusive(offset.into())
                && function.name().is_some_and(|found| found.text() == name)
        });
    let (Some(function), None) = (items.next(), items.next()) else {
        return false;
    };
    function.attrs().all(|attribute| {
        attribute
            .path()
            .and_then(|path| path.as_single_name_ref())
            .is_some_and(|segment| {
                INERT_ATTRIBUTES
                    .iter()
                    .any(|inert| segment.text() == *inert)
            })
    })
}

/// Whether the 1-based lines `owner_line` and `helper_line` sit in the same
/// set of inline `mod { .. }` blocks of `source`. An unparseable file is
/// `false`.
fn same_module(source: &str, owner_line: usize, helper_line: usize) -> bool {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file_memoized(source) else {
        return false;
    };
    let (Some(owner_offset), Some(helper_offset)) = (
        line_offset(source, owner_line),
        line_offset(source, helper_line),
    ) else {
        return false;
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .filter(|module| module.item_list().is_some())
        .all(|module| {
            let range = module.syntax().text_range();
            let contains = |offset: usize| {
                u32::try_from(offset).is_ok_and(|offset| range.contains(offset.into()))
            };
            contains(owner_offset) == contains(helper_offset)
        })
}

/// The byte offset of the first non-blank character of 1-based `line`.
fn line_offset(source: &str, line: usize) -> Option<usize> {
    let mut offset = 0usize;
    for (number, text) in source.split_inclusive('\n').enumerate() {
        if number + 1 == line {
            let indent = text.len() - text.trim_start().len();
            return Some(offset + indent);
        }
        offset += text.len();
    }
    None
}

#[cfg(test)]
mod tests;
