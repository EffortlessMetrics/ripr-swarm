//! #14852: a returned constant replaced by a different constant.
//!
//! cargo-mutants' most common mutant (FnValue) replaces a function body with
//! a constant (`true` → `false`, `vec![1, 2]` → `vec![]`). When the owner's
//! whole body is one constant tail on both sides of the diff, every call
//! returns the new constant instead of the old one, so the changed value is
//! the owner's return with nothing in between, and the two values differ on
//! every input. Only that shape is admitted; whether a related test pins the
//! returned value stays reveal's question.
//!
//! The decision reads the base-side owner body reconstructed from the diff,
//! never the probe's one paired removed line (`probe.before`), which may be
//! another statement of a body the diff rewrote. Fails closed on:
//!
//! - any name, call, path, field, cast, block or unread macro in either tail
//!   (`-delta`, `a & b`, `p.x`, `flag`): a named value can agree with the
//!   constant on the inputs a test passes;
//! - a base body that is not a whole-body constant tail (an early return, a
//!   statement, a binding);
//! - a base-side item that is not verified to be the same item by the
//!   shared owner [`crate::analysis::diff::verified_base_owner`] (same
//!   qualified path and attributes, unique under it, no changed header, no
//!   changed `mod` declaration on its module chain and no changed `#[path]`
//!   declaration), so a diff that swaps two modules', impls', `cfg` twins'
//!   or `#[path]` targets' functions never pairs one with the other;
//! - a gate the shared owner reports: a `cfg` or `cfg_attr` on the
//!   function, an inner attribute of its body (#15003), an enclosing item,
//!   the file, or a `mod` declaration on its module chain, any `#[path]`
//!   declaration, or a gate outside `mod` declarations (a gated `use` naming
//!   the owner, an owner file reached only through `include!`, a module-
//!   emitting macro; #14952) (a gated function may be compiled out for one
//!   a test runs instead);
//! - any other difference inside the item (signature, comments,
//!   attributes), or a first or last item line the diff touched;
//! - constants that are not provably different values after folding
//!   (`false` → `!true`; an integer outside `i8` range, whose value an
//!   allowed overflow lint could wrap; a float);
//! - a `vec!` (or standard assertion macro) the new-side workspace may
//!   rebind, or that the base side of any changed Rust file may rebind,
//!   including a removed `#[macro_use]`, `macro_rules`, `extern crate` or
//!   `use` line ([`base_side_may_rebind_trusted_macros`]). The diff parser
//!   registers no section for a deleted file, so a deleted file is seen
//!   only through such a removed line in a surviving file.
//!
//! #14938: the same folder also answers the opposite question for probe
//! seeding, [`is_equal_constant_respelling`]: a returned constant rewritten
//! as the same value (`65` → `0x41`, `"A"` → `"\x41"`, `1.0` → `1e0`) with
//! every numeric literal suffix kept. Floats fold (as exact decimals) only
//! for that equality; a float tail is never an admitted change.

use crate::analysis::diff::{ChangedFile, ModuleDeclarations};
use crate::analysis::facts::FunctionSummary;
use crate::analysis::rust_index::{RustIndex, find_file_facts};
use crate::domain::{FlowSinkFact, FlowSinkKind, Probe, ProbeFamily};
use ra_ap_syntax::{AstNode, SyntaxKind, ast, ast::HasArgList};

/// Owners longer than this are not read.
const MAX_OWNER_LINES: usize = 64;
/// Collection literals with more elements than this are not folded.
const MAX_ELEMENTS: usize = 256;
/// Expression nesting deeper than this is not folded.
const MAX_DEPTH: usize = 16;
const INTEGER_SUFFIXES: [&str; 12] = [
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
];

/// A whole-body constant tail the diff replaced with a different constant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct ConstantTailChange {
    /// New-side line of the changed tail (the probe's line).
    pub(in crate::analysis) line: usize,
    /// The tail's raw source text, never a masked copy.
    pub(in crate::analysis) text: String,
}

impl ConstantTailChange {
    /// The owner's returned-value sink this change reaches.
    pub(in crate::analysis) fn return_sink(&self, owner: &FunctionSummary) -> FlowSinkFact {
        FlowSinkFact {
            kind: FlowSinkKind::ReturnValue,
            text: self.text.clone(),
            line: self.line,
            owner: Some(owner.id.clone()),
        }
    }
}

/// The admitted change for `probe`, read from the owner's new-side item and
/// its base-side counterpart in `changed`. `base_may_rebind_vec` is the
/// diff-wide answer of [`base_side_may_rebind_trusted_macros`]. `None`
/// whenever any condition in the module documentation fails.
pub(in crate::analysis) fn constant_tail_change(
    probe: &Probe,
    owner: &FunctionSummary,
    changed: &ChangedFile,
    index: &RustIndex,
    modules: &ModuleDeclarations,
    base_may_rebind_vec: bool,
) -> Option<ConstantTailChange> {
    if probe.family != ProbeFamily::ReturnValue
        || probe.owner.as_ref() != Some(&owner.id)
        || !probe.location.file.ends_with(&owner.file)
        || owner.end_line < owner.start_line
        || owner.end_line - owner.start_line >= MAX_OWNER_LINES
    {
        return None;
    }
    let facts = find_file_facts(index, &owner.file)?;
    let new_source: &str = facts.source.as_ref();
    // The cheap reading of the owner's own lines runs first; most probes
    // stop here, before any whole-file parse.
    let owner_text = new_source
        .lines()
        .collect::<Vec<_>>()
        .get(owner.start_line.checked_sub(1)?..owner.end_line)?
        .join("\n");
    whole_body_constant_tail(&owner_text)?;

    // Identity of the base-side item is the shared owner's question; this
    // claim reads only the two item texts it verified.
    let base = crate::analysis::diff::verified_base_owner(
        new_source,
        &owner.file,
        changed,
        modules,
        &owner.name,
        owner.start_line,
        owner.end_line,
    )?;
    // A `cfg` or `cfg_attr` on the item, an enclosing item or the file may
    // compile this function out in favour of one a test runs instead.
    if base.cfg_gated {
        return None;
    }
    let new_tail = whole_body_constant_tail(&base.new_text)?;
    let old_tail = whole_body_constant_tail(&base.old_text)?;
    let tail_line =
        base.new_first_line + base.new_text.get(..new_tail.start)?.matches('\n').count();
    if tail_line != probe.location.line || compact(&new_tail.text) != compact(&probe.expression) {
        return None;
    }
    // Only the tail differs inside the item: signature, attributes, comments
    // and closing text are the same on both sides.
    if compact(base.old_text.get(..old_tail.start)?)
        != compact(base.new_text.get(..new_tail.start)?)
        || compact(base.old_text.get(old_tail.end..)?)
            != compact(base.new_text.get(new_tail.end..)?)
    {
        return None;
    }
    // A float anywhere refuses, as before #14938 taught the folder floats
    // for equality only: a float tail is never admitted as a changed value.
    if old_tail.value.holds_float()
        || new_tail.value.holds_float()
        || !distinct(&old_tail.value, &new_tail.value)
        || !unit_variant_change_verified(new_source, &old_tail.value, &new_tail.value)
    {
        return None;
    }
    if (old_tail.uses_vec || new_tail.uses_vec)
        && (base_may_rebind_vec || super::activation::macro_names_rebound(index, &TRUSTED_MACROS))
    {
        return None;
    }
    Some(ConstantTailChange {
        line: tail_line,
        text: new_tail.text,
    })
}

/// #14936: the base early return and candidate whole-body tail authenticated
/// for a removed-line return probe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct DeletedGuardReturn {
    /// Raw text of the candidate owner's whole-body constant tail.
    pub(in crate::analysis) tail: String,
    before_value: Const,
    after_value: Const,
    taken_argument: Option<i128>,
    return_type: String,
    trusted_source: bool,
}

impl DeletedGuardReturn {
    pub(in crate::analysis) fn values_agree(&self) -> bool {
        self.before_value == self.after_value
    }

    pub(in crate::analysis) fn established_agreement(&self) -> bool {
        self.trusted_source && self.values_agree()
    }

    pub(in crate::analysis) fn supports_pin(
        &self,
        index: &RustIndex,
        syntax: &super::OwnerPinSyntax,
    ) -> bool {
        if !self.trusted_source {
            return false;
        }
        if let Some(element) = self
            .return_type
            .strip_prefix("Vec<")
            .and_then(|ty| ty.strip_suffix('>'))
        {
            return INTEGER_SUFFIXES.contains(&element)
                && super::owner_pin::builtin_type_unshadowed("Vec", index, syntax)
                && super::owner_pin::builtin_type_unshadowed(element, index, syntax);
        }
        self.return_type == "bool"
            && super::owner_pin::builtin_type_unshadowed("bool", index, syntax)
    }

    /// Every statement of a test used for positive credit must be one of its
    /// indexed top-level comparisons. Nested, skipped and unmodeled statements
    /// cannot lend a syntactic assertion a runtime path through the test.
    pub(in crate::analysis) fn straight_comparisons(
        &self,
        owner: &str,
        body: &str,
        count: usize,
        old_matches: bool,
    ) -> bool {
        let Some(parsed) = crate::analysis::syntax::parse_clean_source_file(body) else {
            return false;
        };
        let Some(function) = parsed.tree().syntax().children().find_map(ast::Fn::cast) else {
            return false;
        };
        let Some(list) = function.body().and_then(|block| block.stmt_list()) else {
            return false;
        };
        let mut assertions = 0;
        for node in list.syntax().children() {
            let Some(call) = node.descendants().find_map(ast::MacroCall::cast) else {
                return false;
            };
            // The comparison itself must occupy this top-level statement.
            // A nested match, conditional or extension method is outside this proof.
            let same_statement = node.text().to_string();
            let call_text = call.syntax().text().to_string();
            if same_statement.trim().trim_end_matches(';').trim()
                != call_text.trim().trim_end_matches(';').trim()
                || self
                    .compared_call(owner, &call_text)
                    .is_none_or(|(_, baseline)| baseline != old_matches)
            {
                return false;
            }
            assertions += 1;
        }
        assertions == count && assertions > 0
    }

    /// A direct equality can separate distinct returns only for an argument
    /// known to enter the old guard and an expected value one side returns.
    pub(in crate::analysis) fn compared_call<'a>(
        &self,
        owner: &str,
        assertion: &'a str,
    ) -> Option<(&'a str, bool)> {
        let assertion = assertion.trim();
        if !assertion.starts_with("assert_eq!") {
            return None;
        }
        let operands = super::assertion_comparison_operands(assertion)?;
        for (call, expected) in [(operands[0], operands[1]), (operands[1], operands[0])] {
            if !super::owner_pin::is_whole_free_owner_call(call, owner) {
                continue;
            }
            let argument = call
                .trim()
                .strip_prefix(owner)?
                .trim()
                .strip_prefix('(')?
                .strip_suffix(')')?
                .trim();
            if !self.values_agree()
                && self
                    .taken_argument
                    .zip(argument.parse::<i128>().ok())
                    .is_none_or(|(guard, input)| guard != input)
            {
                continue;
            }
            let expected_value = if self
                .return_type
                .strip_prefix("Vec<")
                .and_then(|s| s.strip_suffix('>'))
                .is_some_and(|ty| INTEGER_SUFFIXES.contains(&ty))
                && compact(expected)
                    == format!("{}::new()", self.return_type.replacen("Vec<", "Vec::<", 1))
            {
                Const::List {
                    vec: true,
                    elements: Vec::new(),
                }
            } else {
                whole_body_constant_tail(&format!("fn expected() {{ {expected} }}"))?.value
            };
            if expected_value == self.before_value || expected_value == self.after_value {
                return Some((call, expected_value == self.before_value));
            }
        }
        None
    }

    /// The discriminate-stage summary that replaces a credited oracle.
    pub(in crate::analysis) fn summary(&self) -> String {
        format!(
            "Discriminator unconfirmed: the deleted early return gives the same value as the remaining tail `{}`, so a test whose input took the return sees the same value on both sides (deleted_guard_same_value)",
            self.tail
        )
    }
}

/// #14936: whether the removed-only `return_value` probe `probe` is a
/// deleted `if <cond> { return <constant>; }` guard and the new owner returns
/// a single constant. Distinct values also require a known guard input.
///
/// On the base side an input that takes the guard returns the guard's
/// constant; on the candidate side every input returns the owner's
/// whole-body constant tail. When the two fold to the same value, no
/// assertion on the owner's return can tell the guard's deletion apart on the
/// inputs it handled, so an exact pin is no discriminator for it.
///
/// Equal folded values may withhold credit. A positive discriminator also
/// requires trusted constructor, type and macro identities in both revisions,
/// an input that takes the old guard and consistent exact comparisons on the
/// resolved owner. The source shape refuses:
///
/// - a probe that is not removed-only, or whose owner or file differ;
/// - a candidate body that is not one constant tail (any statement, early
///   return, binding or name);
/// - a base-side item the shared owner
///   [`crate::analysis::diff::verified_base_owner`] does not verify, or one
///   it reports as gated;
/// - a deleted line that is not the base body's first statement, not a
///   guard with no `else` whose block is exactly one `return <constant>`,
///   or not the removed line the probe stands on;
/// - differing constants without a provable guard input and distinct values.
pub(in crate::analysis) fn deleted_guard_return(
    probe: &Probe,
    owner: &FunctionSummary,
    changed: &ChangedFile,
    index: &RustIndex,
    modules: &ModuleDeclarations,
    base_may_rebind: bool,
) -> Option<DeletedGuardReturn> {
    if probe.family != ProbeFamily::ReturnValue
        || probe.after.is_some()
        || probe.owner.as_ref() != Some(&owner.id)
        || !probe.location.file.ends_with(&owner.file)
        || owner.end_line < owner.start_line
        || owner.end_line - owner.start_line >= MAX_OWNER_LINES
    {
        return None;
    }
    let before = probe.before.as_deref()?;
    if !before.contains("return") {
        return None;
    }
    let facts = find_file_facts(index, &owner.file)?;
    let new_source: &str = facts.source.as_ref();
    let base = crate::analysis::diff::verified_base_owner(
        new_source,
        &owner.file,
        changed,
        modules,
        &owner.name,
        owner.start_line,
        owner.end_line,
    )?;
    if base.cfg_gated {
        return None;
    }
    let (tail_value, tail_text) = whole_body_agreement_tail(&base.new_text)?;
    let (guard_value, guard_text, guard_offset, taken_argument, return_type) =
        first_statement_return_guard(&base.old_text)?;
    let guard_line = base.old_first_line + base.old_text.get(..guard_offset)?.matches('\n').count();
    // The guard is exactly the removed line this probe stands on.
    // Compare trimmed text, not whitespace-collapsed text: a collapse would
    // also merge whitespace inside string literals, so a second deleted guard
    // returning `"a  b"` could borrow the first guard's `"a b"` agreement.
    if guard_text.trim() != before.trim()
        || !changed.removed_lines.iter().any(|line| {
            line.line == guard_line
                && line.new_side_line == probe.location.line
                && line.text.trim() == before.trim()
        })
    {
        return None;
    }
    if guard_value != tail_value
        && (taken_argument.is_none() || !distinct(&guard_value, &tail_value))
    {
        return None;
    }
    let trusted_source = !base_may_rebind
        && !super::activation::macro_names_rebound(index, &TRUSTED_MACROS)
        && base.old_text.split_once('{')?.0.trim() == base.new_text.split_once('{')?.0.trim()
        && (owner.file.ends_with("src/lib.rs") || owner.file.ends_with("src/main.rs"))
        && guard_prelude_identity(new_source, base.new_first_line, &owner.name)
        && crate::analysis::diff::reconstruct_old_source(new_source, changed)
            .is_some_and(|old| guard_prelude_identity(&old, base.old_first_line, &owner.name));
    Some(DeletedGuardReturn {
        tail: tail_text,
        before_value: guard_value,
        after_value: tail_value,
        taken_argument,
        return_type,
        trusted_source,
    })
}

/// The returned type and its constructor are resolved in each full source
/// revision. A matching function signature alone does not give the old
/// `Vec::new()` the candidate's prelude binding. External module bodies can
/// export a macro into the root, even without `#[macro_use]`. A removed
/// module body need not have a ChangedFile, so this proof stops at that edge.
fn guard_prelude_identity(source: &str, line: usize, owner: &str) -> bool {
    let Some(scopes) = crate::analysis::syntax::name_scopes_for_fn(source, line, owner) else {
        return false;
    };
    let names = ["std", "Vec", "String", "vec", "bool"];
    if scopes.scopes.iter().any(|scope| {
        !scope.globs.is_empty()
            || scope.block_globs
            || names.iter().chain(INTEGER_SUFFIXES.iter()).any(|name| {
                scope.defines.contains(*name)
                    || scope.child_modules.contains(*name)
                    || scope.block_binds(name)
                    || scope.imports_of(name).any(|binding| {
                        !matches!(binding, crate::analysis::syntax::UseBinding::Path(path)
                            if (*name == "Vec" && path == &["std", "vec", "Vec"])
                                || (*name == "String" && path == &["std", "string", "String"]))
                    })
            })
    }) {
        return false;
    }
    let Some(parsed) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    !parsed.tree().syntax().descendants().any(|node| {
        ast::Module::cast(node.clone()).is_some_and(|module| module.item_list().is_none())
            || ast::Attr::cast(node.clone()).is_some_and(|attr| {
                let target = attr.syntax().parent();
                let text = attr.syntax().text().to_string();
                match compact(&text).as_str() {
                    _ if crate::analysis::facts::cfg_predicates::attribute_is_plain_test_gate(
                        &text,
                    ) =>
                    {
                        !target.is_some_and(|item| {
                            ast::Module::can_cast(item.kind())
                                && crate::analysis::syntax::source_item_builtin_name_holds(
                                    "cfg", &item,
                                )
                        })
                    }
                    "#[test]" => !target.is_some_and(|item| {
                        ast::Fn::can_cast(item.kind())
                            && crate::analysis::syntax::source_item_builtin_name_holds(
                                "test", &item,
                            )
                    }),
                    _ => true,
                }
            })
            || ast::MacroCall::cast(node).is_some_and(|call| {
                call.path().is_none_or(|path| {
                    !TRUSTED_MACROS.contains(&path.syntax().text().to_string().as_str())
                })
            })
    })
}

/// The folded value and raw text of the tail of the one function in `text`
/// when its body is that tail alone, with no attribute anywhere in it.
fn whole_body_agreement_tail(text: &str) -> Option<(Const, String)> {
    let parse = crate::analysis::syntax::parse_clean_source_file(text)?;
    let mut items = parse.tree().syntax().children();
    let function = ast::Fn::cast(items.next()?)?;
    if items.next().is_some() {
        return None;
    }
    let list = function.body()?.stmt_list()?;
    if list.statements().next().is_some()
        || list
            .syntax()
            .descendants_with_tokens()
            .any(|element| element.kind() == SyntaxKind::POUND)
    {
        return None;
    }
    let tail = list.tail_expr()?;
    Some((
        fold_agreement_value(&tail)?,
        tail.syntax().text().to_string(),
    ))
}

/// The folded returned constant, raw text and byte offset of the first
/// statement of the one function in `text` when that statement is
/// `if <cond> { return <constant>; }` with no `else`.
fn first_statement_return_guard(
    text: &str,
) -> Option<(Const, String, usize, Option<i128>, String)> {
    let parse = crate::analysis::syntax::parse_clean_source_file(text)?;
    let mut items = parse.tree().syntax().children();
    let function = ast::Fn::cast(items.next()?)?;
    if items.next().is_some() {
        return None;
    }
    let list = function.body()?.stmt_list()?;
    let first = list.statements().next()?;
    let ast::Stmt::ExprStmt(statement) = first else {
        return None;
    };
    let ast::Expr::IfExpr(guard) = statement.expr()? else {
        return None;
    };
    if guard.else_branch().is_some() {
        return None;
    }
    let block = guard.then_branch()?.stmt_list()?;
    let mut statements = block.statements();
    let returned = match (statements.next(), block.tail_expr()) {
        (Some(ast::Stmt::ExprStmt(only)), None) if statements.next().is_none() => only.expr()?,
        (None, Some(tail)) => tail,
        _ => return None,
    };
    let ast::Expr::ReturnExpr(returned) = returned else {
        return None;
    };
    let value = fold_agreement_value(&returned.expr()?)?;
    let return_type = compact(&function.ret_type()?.ty()?.syntax().text().to_string());
    let taken_argument = (|| {
        let params = function.param_list()?;
        let mut params = params.params();
        let param = params.next()?;
        if params.next().is_some()
            || !INTEGER_SUFFIXES.contains(&param.ty()?.syntax().text().to_string().as_str())
        {
            return None;
        }
        let name = param.pat()?.syntax().text().to_string();
        let condition = guard.condition()?.syntax().text().to_string();
        let (lhs, rhs) = condition.split_once("==")?;
        (lhs.trim() == name)
            .then(|| rhs.trim().parse::<i128>().ok())
            .flatten()
    })();
    let range = statement.syntax().text_range();
    Some((
        value,
        statement.syntax().text().to_string(),
        usize::from(range.start()),
        taken_argument,
        return_type,
    ))
}

/// [`fold`], plus a bare `Vec::new()` or `String::new()` read as the empty
/// value. A positive comparison separately verifies the prelude bindings in
/// both revisions before trusting these syntactic spellings.
fn fold_agreement_value(expr: &ast::Expr) -> Option<Const> {
    if let ast::Expr::CallExpr(call) = expr
        && call.arg_list()?.args().next().is_none()
        && let Some(ast::Expr::PathExpr(path)) = call.expr()
    {
        return match compact(&path.syntax().text().to_string()).as_str() {
            "Vec::new" => Some(Const::List {
                vec: true,
                elements: Vec::new(),
            }),
            "String::new" => Some(Const::Str(String::new())),
            _ => None,
        };
    }
    let mut uses_vec = false;
    fold(expr, 0, &mut uses_vec)
}

/// `vec` plus the standard assertion macros. The binding scan reads the
/// arguments of every macro it does not trust as a possible definition site,
/// so trusting only `vec` would refuse every `assert_eq!(f(), vec![..])`;
/// trusting the assertion macros also requires that none of them is rebound.
const TRUSTED_MACROS: [&str; 7] = [
    "vec",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
];

/// Whether the base side of the diff may bind `vec` (or a standard assertion
/// macro) to something other than the standard one. The new side is the
/// index's question ([`super::activation::macro_names_rebound`]); a binding
/// the diff removed lives only in the base side of a changed file, possibly
/// a deleted file or another crate. Computed once per run over every changed
/// file. Any removed line naming `macro_use`, `macro_rules`, `extern crate`
/// or `no_implicit_prelude`, any changed Rust file whose base side cannot be
/// reconstructed, and any binding site in a reconstructed base side answer
/// yes.
pub(in crate::analysis) fn base_side_may_rebind_trusted_macros(
    changed_files: &[ChangedFile],
    index: &RustIndex,
) -> bool {
    changed_files.iter().any(|changed| {
        let is_rust = changed
            .path
            .extension()
            .is_some_and(|extension| extension == "rs");
        if !is_rust {
            return false;
        }
        if changed.removed_lines.iter().any(|line| {
            [
                "macro_use",
                "macro_rules",
                "extern crate",
                "no_implicit_prelude",
            ]
            .iter()
            .any(|marker| line.text.contains(marker))
        }) {
            return true;
        }
        if changed.removed_lines.is_empty() {
            return false;
        }
        let base =
            if changed.added_lines.is_empty() && find_file_facts(index, &changed.path).is_none() {
                // A file the index does not hold and the diff only removes from
                // (a deleted file, where a diff source registers one): its base
                // side is exactly its removed lines.
                Some(
                    changed
                        .removed_lines
                        .iter()
                        .map(|line| line.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                )
            } else {
                find_file_facts(index, &changed.path).and_then(|facts| {
                    crate::analysis::diff::reconstruct_old_source(&facts.source, changed)
                })
            };
        let Some(base) = base else {
            return true;
        };
        !crate::analysis::syntax::trusted_macro_binding_sites(
            &base,
            index.macro_scope_crates(),
            &TRUSTED_MACROS,
            &|_, _| false,
            &|_| false,
        )
        .is_empty()
    })
}

fn compact(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One folded constant. Integers keep their mathematical value; whether two
/// of them are different typed values is [`distinct`]'s question.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Const {
    Bool(bool),
    Int(i128),
    Byte(u8),
    Char(char),
    Str(String),
    /// A float literal as its exact decimal value, `digits × 10^exponent`
    /// with no leading or trailing zero digit (zero is empty digits), so two
    /// spellings fold equal only when they are the same rational number and
    /// therefore round alike at every width, `f16` and `f128` included. Two
    /// floats are never [`distinct`]: only equality is read from them.
    Float {
        digits: String,
        exponent: i64,
    },
    /// #15274: a whole tail spelled `Enum::Variant` (two plain segments).
    /// Read only as a whole tail, never inside a folded constant, and
    /// admitted as a change only after [`unit_variant_change_verified`].
    UnitVariant {
        owner: String,
        variant: String,
    },
    /// Elements of an array (`vec == false`) or `vec!` (`vec == true`).
    List {
        vec: bool,
        elements: Vec<Const>,
    },
}

impl Const {
    fn holds_float(&self) -> bool {
        match self {
            Const::Float { .. } => true,
            Const::List { elements, .. } => elements.iter().any(Const::holds_float),
            _ => false,
        }
    }
}

struct ConstantTail {
    /// Byte range of the tail inside the owner text.
    start: usize,
    end: usize,
    /// Raw tail text.
    text: String,
    value: Const,
    uses_vec: bool,
}

/// The tail of `text` when `text` is exactly one function whose body is one
/// tail expression that folds to a constant. Offsets are into `text`.
fn whole_body_constant_tail(text: &str) -> Option<ConstantTail> {
    let parse = crate::analysis::syntax::parse_clean_source_file(text)?;
    let mut items = parse.tree().syntax().children();
    let function = ast::Fn::cast(items.next()?)?;
    if items.next().is_some() {
        return None;
    }
    constant_tail_of(&function)
}

/// The tail of `function` when its body is one tail expression that folds to
/// a constant. Offsets are into the parsed text.
fn constant_tail_of(function: &ast::Fn) -> Option<ConstantTail> {
    let list = function.body()?.stmt_list()?;
    if list.statements().next().is_some() {
        return None;
    }
    // An inner attribute in the body (`#![cfg(any())]`) applies to the
    // function itself, and the shared gate check reads only outer ones, so
    // any attribute in the body refuses (fail closed).
    if list
        .syntax()
        .descendants_with_tokens()
        .any(|element| element.kind() == SyntaxKind::POUND)
    {
        return None;
    }
    let tail = list.tail_expr()?;
    let mut uses_vec = false;
    let value = match fold(&tail, 0, &mut uses_vec) {
        Some(value) => value,
        None => unit_variant_path(&tail)?,
    };
    let range = tail.syntax().text_range();
    Some(ConstantTail {
        start: usize::from(range.start()),
        end: usize::from(range.end()),
        text: tail.syntax().text().to_string(),
        value,
        uses_vec,
    })
}

/// #15274: `(Enum, Variant)` when `function_text` (one `fn` item, as a
/// [`FunctionSummary`] body holds it) has no statement and its whole tail is
/// a plain `Enum::Variant` path ([`unit_variant_path`]). Whether that names
/// a unit variant of a local enum is [`distinct_local_unit_variants`]'s
/// question.
pub(in crate::analysis) fn whole_body_unit_variant_tail(
    function_text: &str,
) -> Option<(String, String)> {
    let parse = crate::analysis::syntax::parse_clean_source_file(function_text)?;
    let mut functions = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast);
    let function = functions.next()?;
    if functions.next().is_some() {
        return None;
    }
    match constant_tail_of(&function)?.value {
        Const::UnitVariant { owner, variant } => Some((owner, variant)),
        _ => None,
    }
}

/// #15274: `Enum::Variant` as a whole tail: a path of exactly two plain
/// identifier segments with no generic arguments, qualifier keyword or
/// attribute. Whether `Enum` is a file-local enum and `Variant` one of its
/// unit variants is [`unit_variant_change_verified`]'s question.
fn unit_variant_path(expr: &ast::Expr) -> Option<Const> {
    let ast::Expr::PathExpr(path) = expr else {
        return None;
    };
    if path
        .syntax()
        .descendants_with_tokens()
        .any(|element| element.kind() == SyntaxKind::POUND)
    {
        return None;
    }
    let text = path.syntax().text().to_string();
    let (owner, variant) = super::text::plain_enum_variant_path(&text)?;
    Some(Const::UnitVariant {
        owner: owner.to_string(),
        variant: variant.to_string(),
    })
}

/// #15274: whether a variant tail change (`Lv::Trace` -> `Lv::Debug`) names
/// two different unit variants of the one enum the owner's file declares
/// under that name, with nothing in the file that could give either name
/// another meaning ([`crate::analysis::test_stub::match_inputs::unit_variants`]),
/// and no `const`, `static` or `fn` item spelled like either variant (an
/// associated item cannot then shadow the variant path). Non-variant
/// constants pass unchanged.
fn unit_variant_change_verified(new_source: &str, old: &Const, new: &Const) -> bool {
    let (
        Const::UnitVariant {
            owner,
            variant: old_variant,
        },
        Const::UnitVariant {
            variant: new_variant,
            ..
        },
    ) = (old, new)
    else {
        return !matches!(old, Const::UnitVariant { .. })
            && !matches!(new, Const::UnitVariant { .. });
    };
    distinct_local_unit_variants(new_source, owner, old_variant, new_variant)
}

/// #15274: whether `first` and `second` are two different unit variants of
/// the one enum named `owner` that `source` declares, with nothing in the
/// file that could give either name another meaning
/// ([`crate::analysis::test_stub::match_inputs::unit_variants`]), no
/// `const`, `static` or `fn` item spelled like either variant (an associated
/// item cannot then shadow the variant path), and equality derived
/// ([`derives_equality`]). Shared by the changed-tail reading and the
/// exact-assertion contradiction fold, so both read one enum the same way.
pub(in crate::analysis) fn distinct_local_unit_variants(
    source: &str,
    owner: &str,
    first: &str,
    second: &str,
) -> bool {
    if first == second {
        return false;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    let file = parse.tree();
    let Some(variants) = crate::analysis::test_stub::match_inputs::unit_variants(&file, owner)
    else {
        return false;
    };
    let declared = |name: &str| variants.iter().any(|variant| variant == name);
    let shadowed = |name: &str| {
        file.syntax().descendants().any(|node| {
            matches!(
                node.kind(),
                SyntaxKind::CONST | SyntaxKind::STATIC | SyntaxKind::FN
            ) && node
                .children()
                .find_map(ast::Name::cast)
                .is_some_and(|item| item.text() == name)
        })
    };
    declared(first)
        && declared(second)
        && !shadowed(first)
        && !shadowed(second)
        && derives_equality(&file, owner)
}

/// #15274: whether the file's one enum named `owner` carries a plain
/// `#[derive(..)]` listing both `PartialEq` and `Debug`, with no `use` in
/// the file importing either name. A derived `PartialEq` compares variants,
/// and it rules out any hand-written `impl PartialEq for owner` (in any
/// file: the two would conflict), so an exact `assert_eq!` or `{:?}` read
/// of the result tells the two variants apart. A hand-written `eq` that
/// answers `true` for every pair (RIPR-SPEC-0228's hazard) or a
/// `cfg_attr`-gated derive keeps the tail unread.
fn derives_equality(file: &ast::SourceFile, owner: &str) -> bool {
    use ast::{HasAttrs, HasName};
    let imports_derive_name = file.syntax().descendants().any(|node| {
        ast::UseTree::cast(node)
            .and_then(|tree| tree.path())
            .and_then(|path| path.segment())
            .is_some_and(|segment| {
                let text = segment.syntax().text().to_string();
                text == "PartialEq" || text == "Debug"
            })
    });
    if imports_derive_name {
        return false;
    }
    let Some(item) = file
        .syntax()
        .descendants()
        .filter_map(ast::Enum::cast)
        .find(|item| item.name().is_some_and(|name| name.text() == owner))
    else {
        return false;
    };
    let derived: Vec<String> = item
        .attrs()
        .filter_map(|attr| {
            let text: String = attr
                .syntax()
                .text()
                .to_string()
                .split_whitespace()
                .collect();
            let list = text.strip_prefix("#[derive(")?.strip_suffix(")]")?;
            Some(list.split(',').map(str::to_string).collect::<Vec<_>>())
        })
        .flatten()
        .collect();
    let has = |names: &[&str]| derived.iter().any(|entry| names.contains(&entry.as_str()));
    has(&["PartialEq", "std::cmp::PartialEq", "core::cmp::PartialEq"])
        && has(&["Debug", "std::fmt::Debug", "core::fmt::Debug"])
}

fn fold(expr: &ast::Expr, depth: usize, uses_vec: &mut bool) -> Option<Const> {
    if depth > MAX_DEPTH {
        return None;
    }
    // An attribute anywhere in the constant, such as `#[cfg(any())]` on a
    // collection element, can remove what the syntax shows, so the folded
    // value would not be the returned value (#14953 review).
    if expr
        .syntax()
        .descendants_with_tokens()
        .any(|element| element.kind() == SyntaxKind::POUND)
    {
        return None;
    }
    let next = depth + 1;
    match expr {
        ast::Expr::Literal(literal) => fold_literal(literal),
        ast::Expr::ParenExpr(inner) => fold(&inner.expr()?, next, uses_vec),
        ast::Expr::PrefixExpr(prefix) => {
            let operand = fold(&prefix.expr()?, next, uses_vec)?;
            match (prefix.op_kind()?, operand) {
                (ast::UnaryOp::Not, Const::Bool(value)) => Some(Const::Bool(!value)),
                (ast::UnaryOp::Neg, Const::Int(value)) => Some(Const::Int(value.checked_neg()?)),
                _ => None,
            }
        }
        ast::Expr::BinExpr(binary) => {
            let lhs = fold(&binary.lhs()?, next, uses_vec)?;
            let rhs = fold(&binary.rhs()?, next, uses_vec)?;
            fold_binary(binary.op_kind()?, &lhs, &rhs)
        }
        ast::Expr::ArrayExpr(array) => fold_array(array, false, next, uses_vec),
        ast::Expr::MacroExpr(macro_expr) => {
            let call = macro_expr.macro_call()?;
            if call.excl_token().is_none() || call.path()?.syntax().text() != "vec" {
                return None;
            }
            let tree = call.token_tree()?;
            let inner = tree.syntax().text().to_string();
            let inner = inner.get(1..inner.len().checked_sub(1)?)?;
            let parsed = crate::analysis::syntax::parse_clean_source_file(&format!(
                "fn ripr_vec() {{ let _ = [{inner}]; }}"
            ))?;
            let array = parsed
                .tree()
                .syntax()
                .descendants()
                .find_map(ast::LetStmt::cast)?
                .initializer()?;
            let ast::Expr::ArrayExpr(array) = array else {
                return None;
            };
            *uses_vec = true;
            fold_array(&array, true, next, uses_vec)
        }
        _ => None,
    }
}

fn fold_literal(literal: &ast::Literal) -> Option<Const> {
    match literal.kind() {
        ast::LiteralKind::Bool(value) => Some(Const::Bool(value)),
        ast::LiteralKind::IntNumber(number) => {
            // `1f32` lexes as an integer literal with a float suffix.
            if number
                .suffix()
                .is_some_and(|suffix| !INTEGER_SUFFIXES.contains(&suffix))
            {
                return None;
            }
            Some(Const::Int(i128::try_from(number.value().ok()?).ok()?))
        }
        ast::LiteralKind::Byte(byte) => Some(Const::Byte(byte.value().ok()?)),
        ast::LiteralKind::Char(character) => Some(Const::Char(character.value().ok()?)),
        ast::LiteralKind::String(text) => Some(Const::Str(text.value().ok()?.into_owned())),
        ast::LiteralKind::FloatNumber(number) => {
            let text = ast::AstToken::text(&number);
            let digits = text
                .strip_suffix(number.suffix().unwrap_or(""))?
                .replace('_', "");
            exact_decimal(&digits)
        }
        _ => None,
    }
}

/// A float literal's text (`1.5`, `15e-1`, `1.`, `2E+3`, no `_` or suffix)
/// as its exact decimal [`Const::Float`]; `None` for any other shape.
fn exact_decimal(text: &str) -> Option<Const> {
    let (mantissa, exponent) = match text.find(['e', 'E']) {
        Some(at) => (&text[..at], text.get(at + 1..)?),
        None => (text, "0"),
    };
    let exponent_digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
    if exponent_digits.is_empty()
        || exponent_digits.len() > 9
        || !exponent_digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.is_empty()
        || !format!("{whole}{fraction}")
            .bytes()
            .all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let mut exponent = exponent.parse::<i64>().ok()? - i64::try_from(fraction.len()).ok()?;
    let digits = format!("{whole}{fraction}");
    let digits = digits.trim_start_matches('0');
    let trimmed = digits.trim_end_matches('0');
    exponent += i64::try_from(digits.len() - trimmed.len()).ok()?;
    if trimmed.is_empty() {
        exponent = 0;
    }
    Some(Const::Float {
        digits: trimmed.to_string(),
        exponent,
    })
}

/// #14938: whether `new` respells the constant expression `old` as the same
/// value (`65` as `0x41`, `"A"` as `"\x41"` or `r#"A"#`, `'A'` as
/// `'\u{41}'`, `1.0` as `1e0`), so no test can tell the two apart. Both
/// sides must fold with the #14852 folder, and every numeric literal keeps
/// its suffix in order: `1` to `1i8` can change the inferred type. A `vec!`,
/// an attribute or anything the folder refuses answers `false`.
pub(in crate::analysis) fn is_equal_constant_respelling(old: &str, new: &str) -> bool {
    let (old, new) = (old.trim(), new.trim());
    if old == new {
        return false;
    }
    let read = |text: &str| {
        let tail = whole_body_constant_tail(&format!("fn ripr_respelling() {{ {text} }}"))?;
        let parse = crate::analysis::syntax::parse_clean_source_file(&format!(
            "fn ripr_suffixes() {{ {text} }}"
        ))?;
        // The folder negates in `i128`, so `-(-128i8)` folds to 128 although
        // it overflows `i8`. Equality reads a minus sign only directly on a
        // literal, where both spellings negate the same typed literal.
        let negates_non_literal = parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::PrefixExpr::cast)
            .any(|prefix| {
                prefix.op_kind() == Some(ast::UnaryOp::Neg)
                    && !matches!(prefix.expr(), Some(ast::Expr::Literal(_)))
            });
        if negates_non_literal {
            return None;
        }
        let suffixes = parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Literal::cast)
            .map(|literal| match literal.kind() {
                ast::LiteralKind::IntNumber(number) => {
                    Some(number.suffix().unwrap_or("").to_string())
                }
                ast::LiteralKind::FloatNumber(number) => {
                    Some(format!("float:{}", number.suffix().unwrap_or("")))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        (!tail.uses_vec).then_some((tail.value, suffixes))
    };
    match (read(old), read(new)) {
        (Some(old), Some(new)) => old == new,
        _ => false,
    }
}

fn fold_binary(op: ast::BinaryOp, lhs: &Const, rhs: &Const) -> Option<Const> {
    use ast::{ArithOp, BinaryOp, CmpOp, LogicOp};
    match (op, lhs, rhs) {
        (BinaryOp::LogicOp(LogicOp::And), Const::Bool(a), Const::Bool(b)) => {
            Some(Const::Bool(*a && *b))
        }
        (BinaryOp::LogicOp(LogicOp::Or), Const::Bool(a), Const::Bool(b)) => {
            Some(Const::Bool(*a || *b))
        }
        (BinaryOp::ArithOp(ArithOp::BitAnd), Const::Bool(a), Const::Bool(b)) => {
            Some(Const::Bool(*a & *b))
        }
        (BinaryOp::ArithOp(ArithOp::BitOr), Const::Bool(a), Const::Bool(b)) => {
            Some(Const::Bool(*a | *b))
        }
        (BinaryOp::ArithOp(ArithOp::BitXor), Const::Bool(a), Const::Bool(b)) => {
            Some(Const::Bool(*a ^ *b))
        }
        (BinaryOp::CmpOp(CmpOp::Eq { negated }), a, b) => {
            let equal = match (a, b) {
                (Const::Bool(a), Const::Bool(b)) => a == b,
                (Const::Int(a), Const::Int(b))
                    if fits_every_signed(*a) && fits_every_signed(*b) =>
                {
                    a == b
                }
                _ => return None,
            };
            Some(Const::Bool(equal != negated))
        }
        _ => None,
    }
}

fn fold_array(
    array: &ast::ArrayExpr,
    vec: bool,
    depth: usize,
    uses_vec: &mut bool,
) -> Option<Const> {
    if array.semicolon_token().is_some() {
        return None;
    }
    let mut elements = Vec::new();
    for element in array.exprs() {
        if elements.len() == MAX_ELEMENTS {
            return None;
        }
        elements.push(fold(&element, depth, uses_vec)?);
    }
    Some(Const::List { vec, elements })
}

/// Whether `value` is the same typed value in every integer type that can
/// hold it: `i8::MIN..=i8::MAX`. A negative literal does not compile for an
/// unsigned type, and a larger one could wrap under an allowed
/// `overflowing_literals` lint.
fn fits_every_signed(value: i128) -> bool {
    (i128::from(i8::MIN)..=i128::from(i8::MAX)).contains(&value)
}

/// Whether two folded constants of one owner's return type are provably
/// different values. Anything not provable answers `false`.
fn distinct(old: &Const, new: &Const) -> bool {
    match (old, new) {
        (Const::Bool(a), Const::Bool(b)) => a != b,
        (Const::Int(a), Const::Int(b)) => fits_every_signed(*a) && fits_every_signed(*b) && a != b,
        (Const::Byte(a), Const::Byte(b)) => a != b,
        (Const::Char(a), Const::Char(b)) => a != b,
        (Const::Str(a), Const::Str(b)) => a != b,
        (
            Const::UnitVariant {
                owner: old_owner,
                variant: old_variant,
            },
            Const::UnitVariant {
                owner: new_owner,
                variant: new_variant,
            },
        ) => old_owner == new_owner && old_variant != new_variant,
        (
            Const::List {
                vec: old_vec,
                elements: old_elements,
            },
            Const::List {
                vec: new_vec,
                elements: new_elements,
            },
        ) => {
            old_vec == new_vec
                && (old_elements.len() != new_elements.len()
                    || old_elements
                        .iter()
                        .zip(new_elements)
                        .any(|(old, new)| distinct(old, new)))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
