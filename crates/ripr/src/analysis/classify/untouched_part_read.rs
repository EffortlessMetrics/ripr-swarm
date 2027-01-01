//! #22068: an assertion on a part of the returned value that the changed text
//! cannot reach.
//!
//! `Angle::new(self.turns * 2, self.label)` changes what `turns` holds. A test
//! that compares `Angle::new(5, 2).twice().label` passes whatever the change
//! computes, yet it spells `Angle` and `new` in its own input, and those names
//! were taken as a sight of the changed line.
//!
//! The changed text must sit in one part of a value the owner returns: a field
//! of a struct literal, an element of a tuple or tuple struct, or an argument
//! of a function whose body is only such a value, also when plain setters
//! follow it (`Angle::new(a, b).with_label(c)`). The assertion must read the
//! owner's result, and every read of it must pick a part that the changed text
//! does not feed. The same must hold for everything else the related tests do
//! with the result: a check that ripr cannot credit by itself may still be the
//! one that notices the change. Nothing but those tests may name the owner, not
//! even a comment or a string, and it may not be a trait's method: another
//! function, impl, table, alias or attribute would let a test run it unseen.
//! No workspace type may act when dropped or stand for another one (`Deref`),
//! and the changed line must be the owner's only one. The changed text must be
//! known neither to panic nor to act later ([`is_plain`],
//! [`fed_parts_are_inert`], [`SmallInputs::may_have_large_input`]): such code
//! shows in more than its own part. Anything this module cannot read keeps
//! the previous answer.
//! It narrows credit and never adds any.

use super::activation::{mounts_path_module, tests_may_reach_owner_unread};
use super::reveal::{assertion_comparison_operands, contains_as_whole_word};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionContainer, FunctionImplContext};
use crate::analysis::rust_index::{FunctionSummary, OracleFact, RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, TextRange, TextSize,
    ast::{self, HasArgList, HasName},
};
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;

/// Constructors that call each other are followed this far.
const MAX_CONSTRUCTOR_HOPS: usize = 3;

/// Methods that hand on the value they are called on, or a view of it.
const SAME_VALUE_METHODS: [&str; 7] = [
    "as_deref", "as_mut", "as_ref", "clone", "expect", "to_owned", "unwrap",
];

/// Methods of standard types that neither panic, write nor run code of their
/// operand's type.
const PLAIN_METHODS: [&str; 11] = [
    "abs_diff",
    "is_empty",
    "is_none",
    "is_some",
    "len",
    "saturating_add",
    "saturating_mul",
    "saturating_sub",
    "wrapping_add",
    "wrapping_mul",
    "wrapping_sub",
];

/// Types that do nothing when dropped, however they are combined.
const INERT_TYPES: [&str; 19] = [
    "Option", "String", "Vec", "bool", "char", "f32", "f64", "i128", "i16", "i32", "i64", "i8",
    "isize", "str", "u128", "u16", "u32", "u64", "usize",
];

/// The largest number a changed sum or product may hold. It is the only
/// arithmetic of the test and of all it runs, so with inputs of four digits
/// it stays within 32 bits.
const MAX_STEP: u32 = 16;

/// Calls of the standard library that make no number larger than what a test
/// writes out.
const STEADY_CALLS: [&str; 18] = [
    "as_deref",
    "as_ref",
    "as_str",
    "clone",
    "default",
    "expect",
    "get",
    "is_empty",
    "is_err",
    "is_none",
    "is_ok",
    "is_some",
    "iter",
    "len",
    "map",
    "to_owned",
    "to_string",
    "unwrap",
];

/// Functions read to see how large the numbers of a test may be.
const MAX_WALKED_FUNCTIONS: usize = 64;

/// Macros that only format or compare what they are given.
const PLAIN_MACROS: [&str; 12] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprint",
    "eprintln",
    "format",
    "print",
    "println",
    "vec",
];

/// What this module asks of the whole workspace, read once for each index.
pub(in crate::analysis) struct PartReadWorkspace {
    /// Code may run that no indexed line shows, or a value may act on drop or
    /// stand for another.
    runs_unseen: bool,
    /// Two spellings of one name (`width`, `r#width`), or a `Some` or `Ok` that
    /// is not the standard one.
    has_unusual_names: bool,
    /// `+` or `*` may panic on everyday inputs or run a workspace operator, or
    /// a constant is not written as one.
    has_small_numbers_or_operators: bool,
    /// The files that declare a type of this name or import any item under it,
    /// one entry for each time.
    declared: BTreeMap<String, Vec<PathBuf>>,
}

impl PartReadWorkspace {
    pub(in crate::analysis) fn of(index: &RustIndex) -> &Self {
        index
            .call_identity_memos
            .part_read_workspace
            .get_or_init(|| Self::read(index))
    }

    fn read(index: &RustIndex) -> Self {
        let mut found = Self {
            runs_unseen: mounts_path_module(index),
            has_unusual_names: false,
            has_small_numbers_or_operators: false,
            declared: BTreeMap::new(),
        };
        let mut modules = BTreeSet::new();
        let mut files = BTreeSet::new();
        for (path, file) in index.files().iter() {
            let source = file.source.as_ref();
            let named_file = match path.file_stem() {
                Some(stem) if stem == "mod" => path.parent().and_then(|folder| folder.file_name()),
                stem => stem,
            };
            files.extend(named_file.map(|name| name.to_string_lossy().into_owned()));
            let code = mask_comments_and_strings(source);
            let spelled = words(&code).collect::<Vec<_>>();
            found.runs_unseen |= code.contains("include!")
                // A README's examples run as tests.
                || code.contains("include_str!") && spelled.contains(&"doc")
                || spelled.iter().any(|word| matches!(
                        *word,
                        // A lazy static runs its code when it is first read.
                        "Drop" | "Deref" | "Lazy" | "LazyCell" | "LazyLock" | "lazy_static"
                    ));
            found.has_small_numbers_or_operators |= spelled.iter().any(|word| {
                matches!(
                    *word,
                    "u8" | "i8"
                        | "u16"
                        | "i16"
                        | "Duration"
                        | "Instant"
                        | "SystemTime"
                        | "Add"
                        | "Mul"
                )
            });
            found.has_unusual_names |= has_raw_identifier(&code);
            found.has_small_numbers_or_operators |= has_lowercase_constant(&code);
            for pair in spelled.windows(2) {
                found.has_unusual_names |=
                    matches!(pair[0], "fn" | "struct" | "as") && is_wrapper(pair[1]);
                if matches!(pair[0], "struct" | "enum" | "union" | "type" | "as") {
                    found
                        .declared
                        .entry(pair[1].to_string())
                        .or_default()
                        .push(path.clone());
                }
            }
            modules.extend(code.match_indices("mod ").filter_map(|(at, keyword)| {
                let (name, _) = code[at + keyword.len()..].split_once(';')?;
                let name = name.trim();
                (words(name).next() == Some(name)).then(|| name.to_string())
            }));
        }
        found.runs_unseen |= !modules.is_subset(&files);
        found
    }
}

/// #23718, #23527. A line can run and its argument or element can change while the
/// tail returns a different position. Only a single paired edit inside an
/// unchanged consumer establishes that separation.
pub(in crate::analysis) fn discarded_return_position(
    context: &super::ProbeContext<'_>,
    helpers: &crate::analysis::test_grip_evidence::FoldHelpers,
) -> Option<&'static str> {
    let owner = context.owner_fn?;
    let before = context.owner_sole_change.as_deref()?;
    let diff = context.owner_file_diff?;
    if !matches!(owner.item.container, FunctionContainer::Free)
        || !context.workspace_complete
        || !context.owner_file_attributes_inert
        || context.owner_may_be_swapped
        || diff.added_lines.len() != 1
        || diff.removed_lines.len() != 1
        || context.related_tests.is_empty()
    {
        return None;
    }
    let body = owner.body.as_str();
    let line = line_range(
        body,
        context.probe.location.line.checked_sub(owner.start_line)?,
    )?;
    let function = parsed_function(body)?;
    let tail = function.body()?.stmt_list()?.tail_expr()?;
    let tail_range = tail.syntax().text_range();
    let (value, selected, reason) = match &tail {
        ast::Expr::CallExpr(call) => {
            let position = returned_parameter(call, &function, owner, helpers)?;
            (
                tail,
                position,
                "The callee returns a different argument from the one that changed",
            )
        }
        ast::Expr::IndexExpr(read) => {
            let array @ ast::Expr::ArrayExpr(_) = read.base()? else {
                return None;
            };
            let ast::Expr::Literal(index) = read.index()? else {
                return None;
            };
            let position = usize::try_from(number_in(index.syntax())?).ok()?;
            (
                array,
                position,
                "The return reads a different array element from the one that changed",
            )
        }
        _ => return None,
    };
    // An attribute can remove a position. A macro can introduce a binding.
    if !(value.syntax().text_range().contains_range(line) || line == tail_range)
        || function
            .syntax()
            .descendants()
            .any(|node| node.kind() == SyntaxKind::ATTR)
        || has_macro(function.syntax())
    {
        return None;
    }
    let index = context.index;
    let parts = direct_parts(&value)?;
    let selected = parts.get(selected)?;
    // The old tail alone can hide another edit. Removing `let x = 5;`
    // before `first(x, x * 2)` can change the selected argument too.
    // Replacing the one position must recover the whole old line.
    let before = without_line_comment(before).trim();
    let old_in_place = |part: TextRange| {
        let prefix = body.get(usize::from(line.start())..usize::from(part.start()))?;
        let suffix = body.get(usize::from(part.end())..usize::from(line.end()))?;
        before.strip_prefix(prefix)?.strip_suffix(suffix)
    };
    let changed = changed_parts(
        index,
        &value,
        &parts,
        line,
        before,
        body,
        |range, new, old| {
            old_in_place(range) == Some(old)
                && [new, old]
                    .into_iter()
                    .all(|argument| super::offset_core_is_primitive_integer(argument, owner, index))
        },
    )?;
    if changed.len() != 1 || changed.contains(&selected.name) {
        return None;
    }

    // Evaluating even a discarded expression can write or panic. Require a
    // plain integer on both sides, and keep the existing small-input bound
    // for a sum or product, including calls through the wrapper.
    let after = body.get(usize::from(line.start())..usize::from(line.end()))?;
    let workspace = PartReadWorkspace::of(index);
    if workspace.runs_unseen || workspace.has_unusual_names {
        return None;
    }
    let inputs = SmallInputs {
        index,
        owner,
        line,
        type_name: None,
    };
    if (may_overflow(before) || may_overflow(after))
        && context
            .related_tests
            .iter()
            .any(|(test, _)| inputs.may_have_large_input(test))
    {
        return None;
    }
    Some(reason)
}

/// The one parameter returned by a uniquely resolved, statement-free callee.
fn returned_parameter(
    call: &ast::CallExpr,
    function: &ast::Fn,
    owner: &FunctionSummary,
    helpers: &crate::analysis::test_grip_evidence::FoldHelpers,
) -> Option<usize> {
    let name = call_path(call)?.as_single_name_ref()?;
    if simple_parameters(&function.param_list()?)?
        .iter()
        .any(|param| param == name.text())
    {
        return None;
    }
    let callee = parsed_function(helpers.unshadowed_body(owner, name.text())?)?;
    let parameters = callee.param_list()?;
    let params = simple_parameters(&parameters)?;
    let block = callee.body()?.stmt_list()?;
    if params.len() != call.arg_list()?.args().count()
        // `impl Trait` is generic even without a type parameter list.
        || !parameters.params().all(|param| is_inert(param.ty()))
        || block.statements().next().is_some()
        || callee
            .syntax()
            .descendants()
            .any(|node| node.kind() == SyntaxKind::ATTR)
    {
        return None;
    }
    let ast::Expr::PathExpr(path) = block.tail_expr()? else {
        return None;
    };
    let returned = path.path()?.as_single_name_ref()?;
    params.iter().position(|param| param == returned.text())
}

/// The locals of a test that hold the owner's result, or `None` when the test
/// takes more from it than untouched parts.
type Holders = Option<Rc<BTreeSet<String>>>;

/// The parts of a value the changed owner returns, and whether the changed
/// text feeds each one.
pub(in crate::analysis) struct ReturnedParts<'a> {
    index: &'a RustIndex,
    owner: &'a FunctionSummary,
    /// The returned type's name, when it is a struct.
    type_name: Option<String>,
    fed_by_change: BTreeMap<String, bool>,
    /// What each test seen so far holds of the owner's result.
    tests: RefCell<HashMap<(PathBuf, usize), Holders>>,
    /// The changed line, as a range of the owner's text.
    line: TextRange,
    /// Whether the changed value may be a sum or product, which overflows on
    /// large inputs.
    adds: bool,
    /// Whether the related tests are all that runs the owner, and each takes
    /// only untouched parts.
    related_are_blind: OnceCell<bool>,
}

impl<'a> ReturnedParts<'a> {
    /// `None` unless the changed text sits in one or more parts of a value the
    /// owner returns and leaves another part alone.
    pub(in crate::analysis) fn read(
        probe: &Probe,
        owner: &'a FunctionSummary,
        index: &'a RustIndex,
    ) -> Option<Self> {
        if probe.family != ProbeFamily::ReturnValue {
            return None;
        }
        let before = probe.before.as_deref()?;
        let body = owner.body.as_str();
        let line = line_range(body, probe.location.line.checked_sub(owner.start_line)?)?;
        let function = parsed_function(body)?;
        let value = function
            .syntax()
            .descendants()
            .filter_map(ast::Expr::cast)
            .find(|value| {
                value.syntax().text_range().intersect(line).is_some()
                    && is_built_value(value)
                    && is_returned(value.syntax(), function.syntax())
            })?;
        let parts = direct_parts(&value)?;
        let changed = changed_parts(index, &value, &parts, line, before, body, |_, _, _| true)?;
        if changed.is_empty() {
            return None;
        }
        let own_type = own_type_of(owner);
        let (type_name, fed_by_change) =
            feed(index, &value, &parts, &changed, own_type.as_deref(), 0)?;
        if !fed_parts_are_inert(index, type_name.as_deref(), &fed_by_change, &function) {
            return None;
        }
        let named_by_owner = owner.calls.iter().map(|call| call.name.clone());
        let adds = may_overflow(before)
            || may_overflow(body)
            || reached(index, named_by_owner.collect()).is_none_or(|functions| {
                functions
                    .iter()
                    .any(|function| may_overflow(function.body.as_str()))
            });
        let feeds_some_part_only =
            fed_by_change.values().any(|fed| !fed) && fed_by_change.values().any(|fed| *fed);
        feeds_some_part_only.then_some(Self {
            line,
            adds,
            index,
            owner,
            type_name,
            fed_by_change,
            tests: RefCell::default(),
            related_are_blind: OnceCell::new(),
        })
    }

    /// Whether `assertion` compares the owner's result only through parts the
    /// changed text does not feed, and no `related` test takes more from it.
    pub(in crate::analysis) fn only_untouched_read_by(
        &self,
        test: &TestSummary,
        assertion: &OracleFact,
        related: impl FnOnce() -> Vec<&'a TestSummary>,
    ) -> bool {
        self.reads_untouched(test, assertion).unwrap_or(false)
            && *self.related_are_blind.get_or_init(|| {
                let related = related();
                related.iter().all(|test| self.results_in(test).is_some())
                    && !self.runs_outside(&related)
            })
    }

    /// Whether anything but the bodies of the `related` tests may run the
    /// owner: a trait's method runs without its name, and every other route
    /// has to spell it somewhere.
    fn runs_outside(&self, related: &[&TestSummary]) -> bool {
        let inputs = SmallInputs {
            index: self.index,
            owner: self.owner,
            line: self.line,
            type_name: self.type_name.as_deref(),
        };
        !matches!(
            self.owner.item.container,
            FunctionContainer::Free | FunctionContainer::Inherent { .. }
        ) || PartReadWorkspace::of(self.index).runs_unseen
            || PartReadWorkspace::of(self.index).has_unusual_names
            || tests_may_reach_owner_unread(related.iter().copied(), &self.owner.name, self.index)
            || self
                .type_name
                .as_deref()
                .is_some_and(|name| declaring_file(self.index, name).is_none())
            || self
                .owner
                .attrs
                .iter()
                .any(|attribute| attribute.contains("export_name"))
            || self.adds && related.iter().any(|test| inputs.may_have_large_input(test))
            || self.index.files().iter().any(|(path, file)| {
                let read = related
                    .iter()
                    .filter(|test| test.file == *path)
                    .map(|test| (test.start_line, test.body.as_str()))
                    .collect::<BTreeMap<_, _>>();
                let read = read
                    .values()
                    .map(|body| word_count(body, &self.owner.name))
                    .sum::<usize>();
                let header = usize::from(*path == self.owner.file);
                mentions(file.source.as_ref(), &self.owner.name) != read + header
            })
    }
}

/// A panic during evaluation is observable even when the result is discarded.
struct SmallInputs<'a> {
    index: &'a RustIndex,
    owner: &'a FunctionSummary,
    line: TextRange,
    type_name: Option<&'a str>,
}

impl SmallInputs<'_> {
    /// Whether the test, or a function it names, may work with a number that
    /// is not written out in four digits or fewer. The changed line may hold
    /// one sum or product.
    fn may_have_large_input(&self, test: &TestSummary) -> bool {
        let named_by_test = words(test.body.as_str()).map(str::to_string).collect();
        !test
            .attrs
            .iter()
            .all(|attribute| attribute.trim() == "#[test]")
            // `for`, `sizes[0]` and `-size` run these without their names.
            || ["index", "neg", "next"]
                .iter()
                .any(|method| named(self.index, method).next().is_some())
            || !self.has_only_small_numbers(test.body.as_str(), None)
            || reached(self.index, named_by_test).is_none_or(|functions| {
                !functions.iter().all(|function| {
                    // The line's offsets belong to the owner being read. Its
                    // tail can be laid out differently in the original index.
                    if function.id == self.owner.id {
                        self.has_only_small_numbers(self.owner.body.as_str(), Some(self.line))
                    } else {
                        self.has_only_small_numbers(function.body.as_str(), None)
                    }
                })
            })
    }

    /// Whether every number `function` works with is written out in four
    /// digits or fewer, or given to it: no constant, no cast, no sum or product
    /// but one small one inside `step`, no function as a value, and only calls
    /// that [`Self::is_steady_call`] knows.
    fn has_only_small_numbers(&self, function: &str, step: Option<TextRange>) -> bool {
        let Some(roots) = parsed_function(function).and_then(|code| with_macro_arguments(&code))
        else {
            return false;
        };
        // A local hides a function of its name.
        let bound = roots
            .iter()
            .flat_map(|root| root.syntax().descendants())
            .filter_map(ast::IdentPat::cast)
            .filter_map(|pattern| Some(pattern.name()?.text().to_string()))
            .collect::<BTreeSet<_>>();
        let sums = roots
            .iter()
            .flat_map(|root| root.syntax().descendants())
            .filter_map(ast::BinExpr::cast)
            .filter(|operation| matches!(operation.op_kind(), Some(ast::BinaryOp::ArithOp(_))))
            .count();
        sums <= 1
            && roots.iter().enumerate().all(|(position, root)| {
                // The arguments of a macro stand in a text of their own.
                let step = step.filter(|_| position == 0);
                root.syntax().descendants().all(|node| match node.kind() {
                    SyntaxKind::LITERAL => number_in(&node).is_none_or(|number| number < 10_000),
                    SyntaxKind::BIN_EXPR => ast::BinExpr::cast(node).is_some_and(|operation| {
                        match operation.op_kind() {
                            Some(ast::BinaryOp::ArithOp(_)) => {
                                is_small_step(&operation)
                                    && step.is_some_and(|step| {
                                        step.contains_range(operation.syntax().text_range())
                                    })
                            }
                            Some(ast::BinaryOp::Assignment { op }) => op.is_none(),
                            operator => operator.is_some(),
                        }
                    }),
                    SyntaxKind::PREFIX_EXPR => ast::PrefixExpr::cast(node)
                        .is_some_and(|prefix| prefix.op_kind() != Some(ast::UnaryOp::Not)),
                    SyntaxKind::CAST_EXPR => false,
                    SyntaxKind::NAME_REF => !names_constant(self.index, &node.text().to_string()),
                    SyntaxKind::PATH_EXPR => !self.is_function_value(&node, &bound),
                    SyntaxKind::METHOD_CALL_EXPR | SyntaxKind::CALL_EXPR => {
                        self.is_steady_call(&node)
                    }
                    _ => true,
                })
            })
    }

    /// Whether the path `node` names a function without calling it, as in
    /// `map(str::parse)`: no call shows what runs then.
    fn is_function_value(&self, node: &SyntaxNode, bound: &BTreeSet<String>) -> bool {
        let is_called = node
            .parent()
            .and_then(ast::CallExpr::cast)
            .and_then(|call| call.expr())
            .is_some_and(|called| called.syntax() == node);
        let Some(path) = ast::PathExpr::cast(node.clone()).and_then(|path| path.path()) else {
            return true;
        };
        !is_called
            && last_name(&path).is_some_and(|name| {
                !is_constant_name(&name)
                    && (path.qualifier().is_some()
                        || !bound.contains(&name) && named(self.index, &name).next().is_some())
            })
    }

    /// Whether a call makes no number larger than those it is given: one of
    /// [`STEADY_CALLS`], a variant, or a workspace function, whose own body is
    /// read as well. A workspace function does not vouch for a standard one
    /// of its name, so its type must be spelled, or be the built one and the
    /// name not one that numbers use.
    fn is_steady_call(&self, call: &SyntaxNode) -> bool {
        if let Some(call) = ast::MethodCallExpr::cast(call.clone()) {
            let Some(name) = call.name_ref().map(|name| name.text().to_string()) else {
                return false;
            };
            return STEADY_CALLS.contains(&name.as_str())
                || name == self.owner.name
                || self
                    .type_name
                    .is_some_and(|ty| associated(self.index, ty, &name).is_some())
                    && !may_be_of_a_number(&name);
        }
        let Some(path) = ast::CallExpr::cast(call.clone()).and_then(|call| call_path(&call)) else {
            return false;
        };
        let Some(name) = last_name(&path) else {
            return false;
        };
        let spelled = path.syntax().text().to_string();
        let qualifier = path.qualifier().and_then(|qualifier| last_name(&qualifier));
        match qualifier.as_deref() {
            _ if is_constant_name(&name) || spelled == "String::from" => true,
            // The arguments of a macro stand in a call of `probe`.
            None => {
                spelled == "probe"
                    || named(self.index, &name)
                        .any(|function| function.impl_context == FunctionImplContext::Free)
            }
            Some("Self" | "Default") => true,
            Some(ty) if is_constant_name(ty) => {
                name == "default" || associated(self.index, ty, &name).is_some()
            }
            Some(_) => false,
        }
    }
}

impl ReturnedParts<'_> {
    fn reads_untouched(&self, test: &TestSummary, assertion: &OracleFact) -> Option<bool> {
        let operands = assertion_comparison_operands(&assertion.text)?;
        // Every read of the result in the test picks an untouched part, so
        // the assertion only has to hold one.
        let results = self.results_in(test)?;
        let mut read_any = false;
        for operand in operands {
            let function = parsed_function(&format!("fn probe() {{ {operand}\n }}"))?;
            read_any |= with_macro_arguments(&function)?
                .iter()
                .flat_map(|root| root.syntax().descendants())
                .any(|node| self.is_owner_call(&node) || names_one_of(&node, &results));
        }
        Some(read_any)
    }

    fn results_in(&self, test: &TestSummary) -> Option<Rc<BTreeSet<String>>> {
        let key = (test.file.clone(), test.start_line);
        if let Some(known) = self.tests.borrow().get(&key) {
            return known.clone();
        }
        let results = self.untouched_reads(test).map(Rc::new);
        self.tests.borrow_mut().insert(key, results.clone());
        results
    }

    /// The locals that hold the owner's result. `None` unless every use of
    /// the result, in the test's code and in its macros, picks an untouched
    /// part, stores the whole in an immutable `let`, or drops it.
    fn untouched_reads(&self, test: &TestSummary) -> Option<BTreeSet<String>> {
        let function = parsed_function(test.body.as_str())?;
        // `#[case(Angle::new(5, 2).twice())]` runs code as well.
        if test
            .attrs
            .iter()
            .any(|attribute| contains_as_whole_word(attribute, &self.owner.name))
        {
            return None;
        }
        let roots = with_macro_arguments(&function)?;
        let mut results = BTreeSet::new();
        let mut owner_calls = 0;
        // In source order, so a local's own `let` comes before its uses, and
        // before the macros that read it.
        for root in &roots {
            for node in root.syntax().descendants() {
                let is_call = self.is_owner_call(&node);
                owner_calls += usize::from(is_call);
                if !is_call && !names_one_of(&node, &results)
                    || self.picks_untouched(&node, root.syntax()).is_some()
                {
                    continue;
                }
                if let Some(name) = stored_or_dropped(self.index, &node)? {
                    results.insert(name);
                }
            }
        }
        let bound_once = |name: &String| {
            function
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .filter(|pattern| {
                    pattern
                        .name()
                        .is_some_and(|bound| bound.text() == name.as_str())
                })
                .count()
                == 1
        };
        // `Angle::twice` as a function value is no call; `{end:?}` prints a
        // local that only a format string names.
        let unspaced = test.body.as_str().replace(' ', "");
        let spelled = word_count(
            &mask_comments_and_strings(test.body.as_str()),
            &self.owner.name,
        );
        (spelled == owner_calls
            && results.iter().all(|name| {
                // `r#type` is printed as `{type}`.
                let printed = name.strip_prefix("r#").unwrap_or(name);
                bound_once(name) && !unspaced.contains(&format!("{{{printed}"))
            }))
        .then_some(results)
    }

    fn is_owner_call(&self, node: &SyntaxNode) -> bool {
        let name = self.owner.name.as_str();
        if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
            return call.name_ref().is_some_and(|called| called.text() == name);
        }
        ast::CallExpr::cast(node.clone())
            .and_then(|call| call_path(&call))
            .and_then(|path| last_name(&path))
            .is_some_and(|called| called == name)
    }

    /// `Some` when what `operand` takes from the result at `node` is one
    /// untouched part.
    fn picks_untouched(&self, node: &SyntaxNode, operand: &SyntaxNode) -> Option<()> {
        let mut at = node.clone();
        // A setter the test calls on the result replaces what a field holds.
        let mut fed = self.fed_by_change.clone();
        while at != *operand {
            let parent = at.parent()?;
            if let Some(field) = ast::FieldExpr::cast(parent.clone()) {
                return (fed.get(&field_name(&field)?) == Some(&false)).then_some(());
            }
            if let Some(call) = ast::MethodCallExpr::cast(parent.clone()) {
                if call.receiver()?.syntax() != &at {
                    return None;
                }
                let method = call.name_ref()?.text().to_string();
                let arguments = call.arg_list()?.args().collect::<Vec<_>>();
                if self.declares_method(&method) {
                    if let Some(type_name) = self.type_name.as_deref()
                        && !arguments.is_empty()
                    {
                        let given = vec![false; arguments.len()];
                        apply_setter(self.index, type_name, &method, &given, &mut fed)?;
                        at = parent;
                        continue;
                    }
                    return (fed == self.fed_by_change
                        && arguments.is_empty()
                        && self.getter_reads_untouched(&method))
                    .then_some(());
                }
                if method == "map" {
                    let [ast::Expr::ClosureExpr(closure)] = arguments.as_slice() else {
                        return None;
                    };
                    return (fed == self.fed_by_change && self.closure_reads_untouched(closure))
                        .then_some(());
                }
                if !hands_on_value(self.index, &method) {
                    return None;
                }
            } else if !matches!(
                parent.kind(),
                SyntaxKind::PAREN_EXPR | SyntaxKind::TRY_EXPR | SyntaxKind::REF_EXPR
            ) {
                return None;
            }
            at = parent;
        }
        None
    }

    fn is_untouched(&self, part: &str) -> bool {
        self.fed_by_change.get(part) == Some(&false)
    }

    /// Whether the workspace declares any function of this name that takes a
    /// receiver, so the call may not be the standard one.
    fn declares_method(&self, method: &str) -> bool {
        named(self.index, method).any(|function| function.impl_context != FunctionImplContext::Free)
    }

    fn getter_reads_untouched(&self, method: &str) -> bool {
        let Some(type_name) = self.type_name.as_deref() else {
            return false;
        };
        associated(self.index, type_name, method)
            .and_then(|getter| parsed_function(getter.body.as_str()))
            .and_then(|getter| getter.body())
            .is_some_and(|body| self.reads_only_untouched(body.syntax(), "self"))
    }

    fn closure_reads_untouched(&self, closure: &ast::ClosureExpr) -> bool {
        let Some(parameters) = closure.param_list() else {
            return false;
        };
        let parameters = parameters.params().collect::<Vec<_>>();
        let [parameter] = parameters.as_slice() else {
            return false;
        };
        let Some(ast::Pat::IdentPat(pattern)) = parameter.pat() else {
            return false;
        };
        pattern
            .name()
            .zip(closure.body())
            .is_some_and(|(name, body)| self.reads_only_untouched(body.syntax(), name.text()))
    }

    /// Whether `code` uses the value `name` only through untouched parts.
    fn reads_only_untouched(&self, code: &SyntaxNode, name: &str) -> bool {
        if has_macro(code) {
            return false;
        }
        let uses = code
            .descendants()
            .filter_map(ast::PathExpr::cast)
            .filter(|path| path.syntax().text() == name)
            .collect::<Vec<_>>();
        !uses.is_empty()
            && uses.iter().all(|path| {
                path.syntax()
                    .parent()
                    .and_then(ast::FieldExpr::cast)
                    .and_then(|field| field_name(&field))
                    .is_some_and(|part| self.is_untouched(&part))
            })
    }
}

/// Whether `node` is a use of one of these locals.
fn names_one_of(node: &SyntaxNode, locals: &BTreeSet<String>) -> bool {
    !locals.is_empty()
        && node.kind() == SyntaxKind::PATH_EXPR
        && locals.contains(&node.text().to_string())
}

/// The local an immutable `let` stores the whole value of `node` in, or
/// `Some(None)` when the statement drops it. `None` when it goes elsewhere.
fn stored_or_dropped(index: &RustIndex, node: &SyntaxNode) -> Option<Option<String>> {
    let mut at = node.clone();
    loop {
        let parent = at.parent()?;
        if let Some(statement) = ast::LetStmt::cast(parent.clone()) {
            return match statement.pat()? {
                ast::Pat::WildcardPat(_) => Some(None),
                ast::Pat::IdentPat(pattern)
                    if pattern.mut_token().is_none()
                        && pattern.pat().is_none()
                        && statement.let_else().is_none() =>
                {
                    Some(Some(pattern.name()?.text().to_string()))
                }
                _ => None,
            };
        }
        match parent.kind() {
            SyntaxKind::EXPR_STMT => return (at == *node).then_some(None),
            SyntaxKind::PAREN_EXPR | SyntaxKind::TRY_EXPR | SyntaxKind::REF_EXPR => {}
            SyntaxKind::METHOD_CALL_EXPR => {
                let call = ast::MethodCallExpr::cast(parent.clone())?;
                if call.receiver()?.syntax() != &at
                    || !hands_on_value(index, call.name_ref()?.text())
                {
                    return None;
                }
            }
            _ => return None,
        }
        at = parent;
    }
}

/// `code` and what its macros are given, at any depth. `None` when a macro may
/// do more than format or compare that, or when it does not read as values.
fn with_macro_arguments(code: &ast::Fn) -> Option<Vec<ast::Fn>> {
    let mut roots = vec![code.clone()];
    let mut read = 0;
    while let Some(root) = roots.get(read) {
        let calls = root
            .syntax()
            .descendants()
            .filter_map(ast::MacroCall::cast)
            .collect::<Vec<_>>();
        for call in calls {
            if !PLAIN_MACROS.contains(&last_name(&call.path()?)?.as_str()) {
                return None;
            }
            roots.push(macro_arguments(&call)?);
        }
        read += 1;
    }
    Some(roots)
}

/// The arguments of a macro call, read as those of a function call, or as an
/// array for `vec![x; n]`.
fn macro_arguments(call: &ast::MacroCall) -> Option<ast::Fn> {
    let tree = call.token_tree()?.syntax().text().to_string();
    let inside = tree.get(1..tree.len().checked_sub(1)?)?;
    parsed_function(&format!("fn probe() {{ probe({inside}\n) }}"))
        .or_else(|| parsed_function(&format!("fn probe() {{ [{inside}\n] }}")))
}

/// Whether `method` is a standard method that hands on the value it is called
/// on. A workspace `clone` or `deref` may hand on another.
fn hands_on_value(index: &RustIndex, method: &str) -> bool {
    let runs = match method {
        "to_owned" => "clone",
        "as_deref" => "deref",
        method => method,
    };
    SAME_VALUE_METHODS.contains(&method)
        && named(index, method).next().is_none()
        && named(index, runs).next().is_none()
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|letter: char| !letter.is_alphanumeric() && letter != '_')
        .filter(|word| !word.is_empty())
}

/// Whether `code` spells a name as `r#name`.
fn has_raw_identifier(code: &str) -> bool {
    code.split("r#")
        .skip(1)
        .any(|rest| rest.starts_with(|first: char| first.is_alphabetic() || first == '_'))
}

/// Whether `code` declares `const limit: ..`, `static limit: ..` or `const
/// _LIMIT: ..`, which [`names_constant`] does not know as constants.
fn has_lowercase_constant(code: &str) -> bool {
    ["const ", "static "].iter().any(|keyword| {
        code.split(keyword).skip(1).any(|rest| {
            let rest = rest.trim_start();
            let rest = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
            words(rest).next().is_some_and(|name| {
                (name.contains(|letter: char| letter.is_lowercase())
                    || name.len() > 1 && name.starts_with('_'))
                    && rest
                        .strip_prefix(name)
                        .and_then(|after| after.trim_start().strip_prefix(':'))
                        // `*const std::ffi::c_void` declares nothing.
                        .is_some_and(|after| !after.starts_with(':'))
            })
        })
    })
}

/// How often `text` spells `word`, in comments and strings as well.
fn word_count(text: &str, word: &str) -> usize {
    if !text.contains(word) {
        return 0;
    }
    words(text).filter(|spelled| *spelled == word).count()
}

/// As [`word_count`], without plain one-line `use` items, which run nothing.
/// `use a as b` counts: `b` runs it unseen.
fn mentions(source: &str, name: &str) -> usize {
    if !source.contains(name) {
        return 0;
    }
    let imported = source
        .lines()
        .map(str::trim)
        .filter(|line| {
            (line.starts_with("use ") || line.starts_with("pub use "))
                && line.find(';') == line.len().checked_sub(1)
                && !line.contains('<')
                && !words(line).any(|word| word == "as")
        })
        .map(|line| word_count(line, name))
        .sum::<usize>();
    word_count(source, name).saturating_sub(imported)
}

/// The file that declares the type `name`, when it is declared once.
fn declaring_file<'a>(index: &'a RustIndex, name: &str) -> Option<&'a PathBuf> {
    match PartReadWorkspace::of(index).declared.get(name)?.as_slice() {
        [only] => Some(only),
        _ => None,
    }
}

/// Whether numbers have methods like `name`, so that a call of it may be theirs.
fn may_be_of_a_number(name: &str) -> bool {
    [
        "checked_",
        "from_",
        "overflowing_",
        "rotate_",
        "saturating_",
        "swap_",
        "to_",
        "wrapping_",
    ]
    .iter()
    .any(|family| name.starts_with(family))
        || matches!(
            name,
            "abs" | "count" | "finish" | "fold" | "into" | "parse" | "pow" | "product" | "sum"
        )
}

/// Whether `operation` adds or multiplies by a written number up to
/// [`MAX_STEP`].
fn is_small_step(operation: &ast::BinExpr) -> bool {
    matches!(
        operation.op_kind(),
        Some(ast::BinaryOp::ArithOp(
            ast::ArithOp::Add | ast::ArithOp::Mul
        ))
    ) && [operation.lhs(), operation.rhs()]
        .iter()
        .flatten()
        .any(|side| {
            matches!(side, ast::Expr::Literal(_))
                && number_in(side.syntax()).is_some_and(|number| number <= MAX_STEP)
        })
}

fn may_overflow(code: &str) -> bool {
    code.contains(['+', '*'])
}

/// The functions `names` may call, by name alone and at any depth. `None` when
/// they are too many to read.
fn reached(index: &RustIndex, mut names: Vec<String>) -> Option<Vec<&FunctionSummary>> {
    let mut found = Vec::new();
    let mut visited = BTreeSet::new();
    while let Some(name) = names.pop() {
        for function in named(index, &name) {
            if visited.insert(&function.id) {
                if visited.len() > MAX_WALKED_FUNCTIONS {
                    return None;
                }
                names.extend(function.calls.iter().map(|call| call.name.clone()));
                found.push(function);
            }
        }
    }
    Some(found)
}

/// The value of an integer literal, or the largest one when it is not plainly
/// decimal or is made of bytes, which overflow early. `None` for any other
/// literal.
fn number_in(literal: &SyntaxNode) -> Option<u32> {
    let token = literal.first_token()?;
    match token.kind() {
        SyntaxKind::INT_NUMBER | SyntaxKind::FLOAT_NUMBER => {}
        SyntaxKind::BYTE | SyntaxKind::BYTE_STRING => return Some(u32::MAX),
        _ => return None,
    }
    let text = token.text().replace('_', "");
    let digits = text
        .find(|letter: char| !letter.is_ascii_digit())
        .unwrap_or(text.len());
    let (number, kind) = text.split_at(digits);
    let is_plain = kind.is_empty() || kind.starts_with(['i', 'u']);
    Some(number.parse().ok().filter(|_| is_plain).unwrap_or(u32::MAX))
}

/// Whether `ty` is made of [`INERT_TYPES`] alone. Such a type also says nothing
/// itself, unlike the `C` of `C::CODE`.
fn is_inert(ty: Option<ast::Type>) -> bool {
    ty.is_some_and(|ty| {
        ty.syntax().descendants().all(|node| match node.kind() {
            SyntaxKind::PATH => ast::Path::cast(node)
                .filter(|path| path.qualifier().is_none())
                .and_then(|path| last_name(&path))
                .is_some_and(|name| INERT_TYPES.contains(&name.as_str())),
            SyntaxKind::DYN_TRAIT_TYPE
            | SyntaxKind::IMPL_TRAIT_TYPE
            | SyntaxKind::FN_PTR_TYPE
            | SyntaxKind::PTR_TYPE
            | SyntaxKind::MACRO_TYPE => false,
            _ => true,
        })
    })
}

/// Whether the parts the change feeds are declared with [`INERT_TYPES`]: a
/// shared or guarding value (`Arc`, `Sender`) shows a test when it is let go.
fn fed_parts_are_inert(
    index: &RustIndex,
    type_name: Option<&str>,
    fed: &BTreeMap<String, bool>,
    owner: &ast::Fn,
) -> bool {
    let Some(type_name) = type_name else {
        // A tuple stands in the signature.
        return is_inert(owner.ret_type().and_then(|returned| returned.ty()));
    };
    let declared = declaring_file(index, type_name)
        .and_then(|path| index.files().get(path))
        .and_then(|file| parse_clean_source_file_memoized(file.data().source.as_ref()))
        .and_then(|parsed| {
            parsed
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::Struct::cast)
                .find(|declared| declared.name().is_some_and(|name| name.text() == type_name))
        });
    let fields = match declared.and_then(|declared| declared.field_list()) {
        Some(ast::FieldList::RecordFieldList(list)) => list
            .fields()
            .filter_map(|field| Some((field.name()?.text().to_string(), field.ty())))
            .collect::<BTreeMap<_, _>>(),
        Some(ast::FieldList::TupleFieldList(list)) => list
            .fields()
            .enumerate()
            .map(|(position, field)| (position.to_string(), field.ty()))
            .collect(),
        None => return false,
    };
    fed.iter()
        .filter(|(_, is_fed)| **is_fed)
        .all(|(part, _)| fields.get(part).is_some_and(|ty| is_inert(ty.clone())))
}

/// Whether `code` neither panics nor writes: names, fields, literals and
/// comparisons with one, at most one sum or product with a number up to
/// [`MAX_STEP`], a variant around these, and [`PLAIN_METHODS`] no workspace
/// type declares. Anything else is not.
fn is_plain(index: &RustIndex, code: &ast::Expr) -> bool {
    let sums = code
        .syntax()
        .descendants()
        .filter_map(ast::BinExpr::cast)
        .filter(|operation| matches!(operation.op_kind(), Some(ast::BinaryOp::ArithOp(_))))
        .count();
    sums <= 1 && reads_plainly(index, code)
}

fn reads_plainly(index: &RustIndex, code: &ast::Expr) -> bool {
    let is_read =
        |inner: Option<ast::Expr>| inner.is_some_and(|inner| reads_plainly(index, &inner));
    let all_read = |list: Option<ast::ArgList>| {
        list.is_some_and(|list| list.args().all(|argument| reads_plainly(index, &argument)))
    };
    match code {
        ast::Expr::Literal(_) | ast::Expr::PathExpr(_) => true,
        ast::Expr::FieldExpr(field) => is_read(field.expr()),
        ast::Expr::ParenExpr(inner) => is_read(inner.expr()),
        ast::Expr::RefExpr(inner) => inner.mut_token().is_none() && is_read(inner.expr()),
        ast::Expr::PrefixExpr(prefix) => match prefix.op_kind() {
            // The least number has no opposite.
            Some(ast::UnaryOp::Neg) => matches!(prefix.expr(), Some(ast::Expr::Literal(_))),
            Some(ast::UnaryOp::Not) => {
                named(index, "not").next().is_none() && is_read(prefix.expr())
            }
            _ => false,
        },
        ast::Expr::BinExpr(operation) => {
            let sides = [operation.lhs(), operation.rhs()];
            let is_known = match operation.op_kind() {
                Some(ast::BinaryOp::ArithOp(ast::ArithOp::Add | ast::ArithOp::Mul)) => {
                    is_small_step(operation)
                        && !words(&operation.syntax().text().to_string())
                            .any(|word| names_constant(index, word))
                        && !PartReadWorkspace::of(index).has_small_numbers_or_operators
                }
                // Beside a literal a comparison is one of standard types,
                // unless the workspace compares with them itself.
                Some(ast::BinaryOp::CmpOp(_)) => {
                    sides
                        .iter()
                        .flatten()
                        .any(|side| matches!(side, ast::Expr::Literal(_)))
                        && ["eq", "partial_cmp", "cmp"]
                            .iter()
                            .all(|method| named(index, method).next().is_none())
                }
                Some(ast::BinaryOp::LogicOp(_)) => true,
                _ => false,
            };
            is_known && sides.into_iter().all(is_read)
        }
        ast::Expr::MethodCallExpr(call) => {
            call.name_ref().is_some_and(|name| {
                PLAIN_METHODS.contains(&name.text()) && named(index, name.text()).next().is_none()
            }) && is_read(call.receiver())
                && all_read(call.arg_list())
        }
        // `Some(x + 1)`, a variant.
        ast::Expr::CallExpr(call) => {
            call_path(call)
                .and_then(|path| last_name(&path))
                .is_some_and(|name| is_constant_name(&name) && named(index, &name).next().is_none())
                && all_read(call.arg_list())
        }
        _ => false,
    }
}

/// Whether what `value` writes as the part called `part.name` is plain.
fn part_is_plain(index: &RustIndex, value: &ast::Expr, part: &Part) -> bool {
    value
        .syntax()
        .descendants()
        .filter(|node| node.text_range() == part.value)
        .find_map(ast::Expr::cast)
        .is_some_and(|code| is_plain(index, &code))
}

/// One written part of a built value: its name, its text's range, and the
/// range of the value alone (`self.label` in `label: self.label`).
struct Part {
    name: String,
    range: TextRange,
    value: TextRange,
}

fn parsed_function(text: &str) -> Option<ast::Fn> {
    parse_clean_source_file_memoized(text)?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
}

fn line_range(text: &str, line: usize) -> Option<TextRange> {
    let start = text
        .split_inclusive('\n')
        .take(line)
        .map(str::len)
        .sum::<usize>();
    let written = text.get(start..)?.lines().next()?;
    let written = without_line_comment(written);
    let code = written.trim();
    if code.is_empty() {
        return None;
    }
    let from = start + written.len() - written.trim_start().len();
    Some(TextRange::at(
        TextSize::try_from(from).ok()?,
        TextSize::of(code),
    ))
}

/// `line` up to its trailing `// ..` comment.
fn without_line_comment(line: &str) -> &str {
    let masked = mask_comments_and_strings(line);
    line.match_indices("//")
        .map(|(at, _)| at)
        // Only a comment is blank from its first slash to the line's end.
        .find(|&at| masked.get(at..).is_some_and(|rest| rest.trim().is_empty()))
        .and_then(|at| line.get(..at))
        .unwrap_or(line)
}

fn is_built_value(value: &ast::Expr) -> bool {
    match value {
        ast::Expr::RecordExpr(_) | ast::Expr::TupleExpr(_) => true,
        ast::Expr::CallExpr(call) => {
            call_path(call).is_some_and(|path| !is_wrapper(&path.syntax().text().to_string()))
        }
        ast::Expr::MethodCallExpr(call) => call
            .receiver()
            .is_some_and(|receiver| is_built_value(&receiver)),
        _ => false,
    }
}

fn is_wrapper(path: &str) -> bool {
    matches!(path, "Ok" | "Some")
}

/// Whether the owner returns `value` as it is, or inside `Ok(..)`/`Some(..)`.
fn is_returned(value: &SyntaxNode, function: &SyntaxNode) -> bool {
    let mut at = value.clone();
    while let Some(parent) = at.parent() {
        if parent == *function {
            return true;
        }
        let passes = match parent.kind() {
            SyntaxKind::RETURN_EXPR => return !inside_closure(&parent, function),
            SyntaxKind::PAREN_EXPR | SyntaxKind::MATCH_ARM_LIST | SyntaxKind::BLOCK_EXPR => true,
            SyntaxKind::MATCH_EXPR => at.kind() == SyntaxKind::MATCH_ARM_LIST,
            SyntaxKind::STMT_LIST => ast::StmtList::cast(parent.clone())
                .and_then(|list| list.tail_expr())
                .is_some_and(|tail| tail.syntax() == &at),
            SyntaxKind::IF_EXPR => ast::IfExpr::cast(parent.clone())
                .and_then(|branch| branch.condition())
                .is_some_and(|condition| condition.syntax() != &at),
            SyntaxKind::MATCH_ARM => ast::MatchArm::cast(parent.clone())
                .and_then(|arm| arm.expr())
                .is_some_and(|result| result.syntax() == &at),
            SyntaxKind::ARG_LIST => parent
                .parent()
                .and_then(ast::CallExpr::cast)
                .and_then(|call| call_path(&call))
                .is_some_and(|path| is_wrapper(&path.syntax().text().to_string())),
            SyntaxKind::CALL_EXPR => at.kind() == SyntaxKind::ARG_LIST,
            _ => false,
        };
        if !passes {
            return false;
        }
        at = parent;
    }
    false
}

fn inside_closure(node: &SyntaxNode, function: &SyntaxNode) -> bool {
    node.ancestors()
        .take_while(|ancestor| ancestor != function)
        .any(|ancestor| {
            matches!(ancestor.kind(), SyntaxKind::CLOSURE_EXPR | SyntaxKind::FN)
                || ast::BlockExpr::cast(ancestor).is_some_and(|block| {
                    block.async_token().is_some() || block.try_block_modifier().is_some()
                })
        })
}

/// Named fields or the positions in a tuple, array literal or call.
fn direct_parts(value: &ast::Expr) -> Option<Vec<Part>> {
    let positional = |values: Vec<ast::Expr>| {
        values
            .iter()
            .enumerate()
            .map(|(position, value)| Part {
                name: position.to_string(),
                range: value.syntax().text_range(),
                value: value.syntax().text_range(),
            })
            .collect()
    };
    match value {
        ast::Expr::RecordExpr(record) => record
            .record_expr_field_list()?
            .fields()
            .map(|field| {
                Some(Part {
                    name: field.field_name()?.text().to_string(),
                    range: field.syntax().text_range(),
                    value: field.expr()?.syntax().text_range(),
                })
            })
            .collect(),
        ast::Expr::TupleExpr(tuple) => Some(positional(tuple.fields().collect())),
        ast::Expr::ArrayExpr(array) if array.semicolon_token().is_none() => {
            Some(positional(array.exprs().collect()))
        }
        ast::Expr::CallExpr(call) => Some(positional(call.arg_list()?.args().collect())),
        ast::Expr::MethodCallExpr(call) => {
            let mut parts = direct_parts(&call.receiver()?)?;
            let earlier = parts.len();
            parts.extend(
                call.arg_list()?
                    .args()
                    .enumerate()
                    .map(|(position, value)| Part {
                        name: setter_argument(earlier, position),
                        range: value.syntax().text_range(),
                        value: value.syntax().text_range(),
                    }),
            );
            Some(parts)
        }
        _ => None,
    }
}

/// The part name of a setter's argument. `earlier` parts stand before the
/// setter's own, so two setters never share a name.
fn setter_argument(earlier: usize, position: usize) -> String {
    format!("{earlier}@{position}")
}

/// The names of the parts whose text differs from `before`, the changed
/// line's old text. `None` when more than parts may have changed, or when
/// either version of a changed part is not plain or fails the caller's extra check.
fn changed_parts(
    index: &RustIndex,
    value: &ast::Expr,
    parts: &[Part],
    line: TextRange,
    before: &str,
    body: &str,
    accepts: impl Fn(TextRange, &str, &str) -> bool,
) -> Option<BTreeSet<String>> {
    let text = |range: TextRange| body.get(usize::from(range.start())..usize::from(range.end()));
    let whole = value.syntax().text_range();
    let is_whole = line.contains_range(whole);
    let on_line = parts
        .iter()
        .filter(|part| {
            part.range
                .intersect(line)
                .is_some_and(|shared| !shared.is_empty())
        })
        .collect::<Vec<_>>();
    // Where the read text stands on the line: the value, or those of its
    // parts that a line of a longer value holds.
    let span = if is_whole {
        whole
    } else {
        TextRange::new(on_line.first()?.range.start(), on_line.last()?.range.end())
    };
    if !line.contains_range(span) {
        return None;
    }
    // The rest of the line must be the same in both versions.
    let head = text(TextRange::new(line.start(), span.start()))?;
    let tail = text(TextRange::new(span.end(), line.end()))?;
    let before = without_line_comment(before).trim();
    let old = before
        .strip_prefix(head)
        .and_then(|old| {
            old.strip_suffix(tail)
                .or_else(|| old.strip_suffix(tail.trim_end_matches(';')))
        })
        // On a line that holds more than the value, the probe may keep only
        // the value's own old text.
        .or(is_whole.then_some(before))?;
    let source = match value {
        _ if is_whole => format!("fn probe() {{ {old}\n }}"),
        ast::Expr::RecordExpr(_) => format!("fn probe() {{ Probe {{ {old}\n }} }}"),
        _ => format!("fn probe() {{ probe({old}\n) }}"),
    };
    let old_value = parsed_function(&source)?.body()?.stmt_list()?.tail_expr()?;
    let old_parts = direct_parts(&old_value)?;
    let is_record = matches!(value, ast::Expr::RecordExpr(_));
    let same_shape = if is_whole {
        old_value.syntax().kind() == value.syntax().kind()
            && built_name(&old_value) == built_name(value)
            && spread_text(&old_value) == spread_text(value)
    } else {
        spread_text(&old_value).is_none()
    };
    if !same_shape || old_parts.len() != on_line.len() {
        return None;
    }
    let mut changed = BTreeSet::new();
    for (new, old) in on_line.iter().zip(&old_parts) {
        if (is_whole || is_record) && new.name != old.name {
            return None;
        }
        let old_text = source.get(usize::from(old.range.start())..usize::from(old.range.end()))?;
        let new_text = text(new.range)?;
        if new_text == old_text {
            continue;
        }
        if !part_is_plain(index, value, new)
            || !part_is_plain(index, &old_value, old)
            || !accepts(new.range, new_text, old_text)
        {
            return None;
        }
        changed.insert(new.name.clone());
    }
    Some(changed)
}

/// The path a struct literal or call names.
fn built_name(value: &ast::Expr) -> Option<String> {
    match value {
        ast::Expr::RecordExpr(record) => Some(record.path()?.syntax().text().to_string()),
        ast::Expr::CallExpr(call) => Some(call.expr()?.syntax().text().to_string()),
        ast::Expr::MethodCallExpr(call) => Some(format!(
            "{}.{}/{}",
            built_name(&call.receiver()?)?,
            call.name_ref()?.text(),
            call.arg_list()?.args().count()
        )),
        _ => None,
    }
}

fn spread_text(value: &ast::Expr) -> Option<String> {
    let record = match value {
        ast::Expr::RecordExpr(record) => record,
        ast::Expr::MethodCallExpr(call) => return spread_text(&call.receiver()?),
        _ => return None,
    };
    Some(
        record
            .record_expr_field_list()?
            .spread()?
            .syntax()
            .text()
            .to_string(),
    )
}

type Fed = (Option<String>, BTreeMap<String, bool>);

/// The parts of the value `value` builds, each with whether a changed part
/// feeds it. Follows a constructor into its body.
fn feed(
    index: &RustIndex,
    value: &ast::Expr,
    parts: &[Part],
    changed: &BTreeSet<String>,
    own_type: Option<&str>,
    hops: usize,
) -> Option<Fed> {
    let as_written = || {
        parts
            .iter()
            .map(|part| (part.name.clone(), changed.contains(&part.name)))
            .collect::<BTreeMap<_, _>>()
    };
    let call = match value {
        ast::Expr::TupleExpr(_) => return Some((None, as_written())),
        ast::Expr::RecordExpr(record) => {
            let name = resolved_type(&record.path()?, own_type)?;
            return Some((Some(name), as_written()));
        }
        ast::Expr::MethodCallExpr(call) => {
            let receiver = call.receiver()?;
            let earlier = direct_parts(&receiver)?;
            let (type_name, mut fed) = feed(index, &receiver, &earlier, changed, own_type, hops)?;
            let given = (0..call.arg_list()?.args().count())
                .map(|position| changed.contains(&setter_argument(earlier.len(), position)))
                .collect::<Vec<_>>();
            apply_setter(
                index,
                type_name.as_deref()?,
                call.name_ref()?.text(),
                &given,
                &mut fed,
            )?;
            return Some((type_name, fed));
        }
        ast::Expr::CallExpr(call) => call,
        _ => return None,
    };
    let path = call_path(call)?;
    let name = last_name(&path)?;
    let constructor = match path.qualifier() {
        Some(qualifier) => associated(index, &resolved_type(&qualifier, own_type)?, &name)?,
        None if name.starts_with(|first: char| first.is_uppercase()) => {
            // `Pair(a, b)`, a tuple struct. A function of that name is not.
            return named(index, &name)
                .next()
                .is_none()
                .then(|| Some((resolved_type(&path, own_type), as_written())))?;
        }
        None => {
            // `let size = |w, h| size(w, w);` hides the function `size`, and so
            // does `use square as size;`.
            let bound_here = value
                .syntax()
                .ancestors()
                .last()?
                .descendants()
                .any(|node| {
                    ast::IdentPat::cast(node)
                        .and_then(|bound| bound.name())
                        .is_some_and(|bound| bound.text() == name.as_str())
                });
            if bound_here || PartReadWorkspace::of(index).declared.contains_key(&name) {
                return None;
            }
            let mut declared = named(index, &name)
                .filter(|function| function.impl_context == FunctionImplContext::Free);
            declared.next().filter(|_| declared.next().is_none())?
        }
    };
    if hops >= MAX_CONSTRUCTOR_HOPS || constructor.source_role.is_evidence_role() {
        return None;
    }
    let function = parsed_function(constructor.body.as_str())?;
    let list = function.param_list()?;
    let parameters = simple_parameters(&list)?;
    if list.self_param().is_some() || parameters.len() != parts.len() {
        return None;
    }
    let statements = function.body()?.stmt_list()?;
    if statements.statements().next().is_some() {
        return None;
    }
    let mut built = statements.tail_expr()?;
    // `try_new` that only wraps the value.
    while let ast::Expr::CallExpr(wrapper) = &built {
        if !is_wrapper(&call_path(wrapper)?.syntax().text().to_string()) {
            break;
        }
        built = wrapper.arg_list()?.args().next()?;
    }
    // `C::CODE` in the body reads a changed `_currency: C` without its name.
    if list
        .params()
        .enumerate()
        .any(|(position, given)| changed.contains(&position.to_string()) && !is_inert(given.ty()))
    {
        return None;
    }
    let changed_parameters = parameters
        .iter()
        .enumerate()
        .filter(|(position, _)| changed.contains(&position.to_string()))
        .map(|(_, name)| name.as_str())
        .collect::<BTreeSet<_>>();
    let mentions = |range: TextRange| {
        function
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| range.contains_range(token.text_range()))
            .any(|token| {
                changed_parameters.contains(token.text())
                    // `format!("{turns}")` names a parameter in its text.
                    || token.kind() == SyntaxKind::STRING && token.text().contains('{')
            })
    };
    let inner_parts = direct_parts(&built)?;
    let inner_changed = inner_parts
        .iter()
        .filter(|part| mentions(part.value))
        .map(|part| part.name.clone())
        .collect::<BTreeSet<_>>();
    // Dividing by a changed argument may panic in the constructor.
    if inner_parts
        .iter()
        .any(|part| inner_changed.contains(&part.name) && !part_is_plain(index, &built, part))
    {
        return None;
    }
    let inner_text = inner_parts
        .iter()
        .map(|part| part.range)
        .collect::<Vec<_>>();
    // `..base(turns)` would feed fields that are not written out.
    let outside = function
        .body()?
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            !inner_text
                .iter()
                .any(|range| range.contains_range(token.text_range()))
        })
        .any(|token| changed_parameters.contains(token.text()));
    if outside {
        return None;
    }
    feed(
        index,
        &built,
        &inner_parts,
        &inner_changed,
        own_type_of(constructor).as_deref(),
        hops + 1,
    )
}

/// Read `type_name::method` as a setter: it takes `self`, only assigns fields
/// (`self.label = label;`) and returns `self`. Each assigned field is then fed
/// by the change when its new value reads a `given` argument that is.
fn apply_setter(
    index: &RustIndex,
    type_name: &str,
    method: &str,
    given: &[bool],
    fed: &mut BTreeMap<String, bool>,
) -> Option<()> {
    let setter = associated(index, type_name, method)?;
    let function = parsed_function(setter.body.as_str())?;
    let list = function.param_list()?;
    if list.self_param()?.amp_token().is_some() || has_macro(function.syntax()) {
        return None;
    }
    let parameters = simple_parameters(&list)?;
    if parameters.len() != given.len() {
        return None;
    }
    if list
        .params()
        .zip(given)
        .any(|(parameter, changed)| *changed && !is_inert(parameter.ty()))
    {
        return None;
    }
    let body = function.body()?.stmt_list()?;
    if body.tail_expr()?.syntax().text() != "self" {
        return None;
    }
    let mut assigned = Vec::new();
    for statement in body.statements() {
        let ast::Stmt::ExprStmt(statement) = statement else {
            return None;
        };
        let ast::Expr::BinExpr(assignment) = statement.expr()? else {
            return None;
        };
        let ast::Expr::FieldExpr(target) = assignment.lhs()? else {
            return None;
        };
        let value = assignment.rhs()?;
        if assignment.op_kind()? != (ast::BinaryOp::Assignment { op: None })
            || target.expr()?.syntax().text() != "self"
        {
            return None;
        }
        let written = value.syntax().text().to_string();
        // `self.label = self.turns` carries one field into another.
        if value
            .syntax()
            .descendants_with_tokens()
            .any(|element| element.kind() == SyntaxKind::SELF_KW)
        {
            return None;
        }
        let reads_change = parameters
            .iter()
            .zip(given)
            .any(|(parameter, changed)| *changed && word_count(&written, parameter) > 0);
        if reads_change && !is_plain(index, &value) {
            return None;
        }
        assigned.push((field_name(&target)?, reads_change));
    }
    if assigned.is_empty() {
        return None;
    }
    fed.extend(assigned);
    Some(())
}

/// The parameter names after `self`, when each is one plain name.
fn simple_parameters(list: &ast::ParamList) -> Option<Vec<String>> {
    list.params()
        .map(|parameter| match parameter.pat()? {
            ast::Pat::IdentPat(pattern) if pattern.pat().is_none() => {
                Some(pattern.name()?.text().to_string())
            }
            _ => None,
        })
        .collect()
}

/// The plain type a one- or many-segment path names, with `Self` read as
/// `own_type`.
fn resolved_type(path: &ast::Path, own_type: Option<&str>) -> Option<String> {
    let name = last_name(path)?;
    if name == "Self" {
        return own_type.map(str::to_string);
    }
    Some(name)
}

fn own_type_of(function: &FunctionSummary) -> Option<String> {
    match &function.impl_context {
        FunctionImplContext::Impl { self_type } => Some(self_type.clone()),
        _ => None,
    }
}

fn named<'a>(index: &'a RustIndex, name: &str) -> impl Iterator<Item = &'a FunctionSummary> {
    let functions = index.functions();
    index
        .call_identity_memos
        .function_positions_named(index, name.strip_prefix("r#").unwrap_or(name))
        .iter()
        .filter_map(move |&position| functions.get(position))
}

/// The one function `type_name::name`, declared in an inherent impl.
fn associated<'a>(
    index: &'a RustIndex,
    type_name: &str,
    name: &str,
) -> Option<&'a FunctionSummary> {
    let mut declared =
        named(index, name).filter(|function| own_type_of(function).as_deref() == Some(type_name));
    let only = declared.next()?;
    (declared.next().is_none() && matches!(only.item.container, FunctionContainer::Inherent { .. }))
        .then_some(only)
}

fn call_path(call: &ast::CallExpr) -> Option<ast::Path> {
    match call.expr()? {
        ast::Expr::PathExpr(path) => path.path(),
        _ => None,
    }
}

fn last_name(path: &ast::Path) -> Option<String> {
    Some(path.segment()?.name_ref()?.text().to_string())
}

fn field_name(field: &ast::FieldExpr) -> Option<String> {
    field
        .name_ref()
        .map(|name| name.text().to_string())
        .or_else(|| field.index_token().map(|index| index.text().to_string()))
}

fn has_macro(node: &SyntaxNode) -> bool {
    node.descendants()
        .any(|inner| inner.kind() == SyntaxKind::MACRO_CALL)
}

fn is_constant_name(name: &str) -> bool {
    name.starts_with(|first: char| first.is_uppercase())
}

/// Whether `name` is written as a constant (`LIMIT`), whose value stands
/// elsewhere. A type may have a name of one letter.
fn names_constant(index: &RustIndex, name: &str) -> bool {
    is_constant_name(name)
        && !name.contains(|letter: char| letter.is_lowercase())
        && !(name.len() == 1 && PartReadWorkspace::of(index).declared.contains_key(name))
}
