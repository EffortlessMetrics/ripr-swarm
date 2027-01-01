//! #6649: an assertion on the parameter of a local closure or nested `fn`
//! that the test always calls with the owner's result:
//!
//! ```text
//! let check = |status: Status| {
//!     assert_eq!(status, Status::Complete(5));
//! };
//! check(header(&[1, 3, 0, 0, 0]));
//! ```
//!
//! The parameter holds exactly what the call passes, so the assertion pins
//! the owner call's result and joins the lent selections when that call's
//! input selects the arm. This is also the shape a `macro_rules!` test
//! generator with a closure callback expands to.
//!
//! The other operand is built only from literals and constructors (see
//! `is_constructed_literal`): a constant or a variable may hold what the
//! owner computed, and would then move with the arm.
//!
//! Everything else refuses, including a file that may rebind an assertion
//! macro the test invokes. The closure or `fn` is a statement of the test's
//! own top-level block, and its name appears only where it is defined and in
//! top-level `name(argument);` calls. A closure is called only after its
//! `let`; a nested `fn` is hoisted and may be called before its item.
//!
//! Nothing that runs may leave the test or never return. Only an inert
//! expression (see `is_inert`) is accepted in a `let` initializer before a
//! call, in any assertion's operands, and as a call's argument, which may also
//! be the owner call over inert inputs. Before a call stand only such `let`s,
//! items, assertions and other such calls; the closure body holds only such
//! assertions. A message is one string literal with no placeholder, since a
//! failing assertion would run the formatting impl of whatever it names.
//!
//! A hand-written `Drop`, `Debug`, `Display` or `PartialEq` impl also runs
//! code here that no statement shows, so one for a type that the owner's or
//! the test's file names refuses (see `may_run_hand_written_impl`).

#[cfg(feature = "lang-rust")]
use super::split_top_level_arguments;
use super::{ArmSelection, ArmSelector, owner_calls_in, whole_word_offsets};
use crate::analysis::classify::OwnerPinSyntax;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::{RustIndex, TestSummary};
#[cfg(feature = "lang-rust")]
use std::collections::BTreeSet;

impl ArmSelector {
    /// Keeps each related test's assertion that reads this arm's result
    /// through an always-called local closure or nested `fn`.
    pub(in crate::analysis) fn with_called_closures<'a>(
        mut self,
        tests: impl IntoIterator<Item = &'a TestSummary>,
        pin_syntax: &OwnerPinSyntax,
        index: &RustIndex,
    ) -> Self {
        for test in tests {
            for assertion in &test.assertions {
                if self.called_closure_selects(test, &assertion.text, index)
                    && !invokes_rebound_assertion(test, pin_syntax, index)
                {
                    self.lent_selections.insert((
                        test.file.clone(),
                        test.start_line,
                        test.name.clone(),
                        assertion.line,
                        assertion.text.clone(),
                    ));
                }
            }
        }
        self
    }

    fn called_closure_selects(
        &self,
        test: &TestSummary,
        assertion_text: &str,
        index: &RustIndex,
    ) -> bool {
        // A panicking assertion passes a `should_panic` test.
        if test.attrs.iter().any(|attr| attr.contains("should_panic")) {
            return false;
        }
        let Some(operands) = self.exact_operands(assertion_text) else {
            return false;
        };
        let Some(call) = always_called_with(self, index, test, assertion_text) else {
            return false;
        };
        let [left, right] = operands.map(str::trim);
        let other = match (left == call.parameter, right == call.parameter) {
            (true, false) => right,
            (false, true) => left,
            _ => return false,
        };
        if !call.declared.is_constructed_literal_text(other) {
            return false;
        }
        call.arguments.iter().any(|argument| {
            let argument = argument.trim();
            owner_calls_in(argument, &self.owner, self.method, &self.local_roots, None)
                .into_iter()
                .filter(|owner_call| owner_call.span == (0, argument.len()))
                .filter_map(|owner_call| self.call_input_text(&owner_call))
                .any(|input| {
                    !self.input_import_ambiguous(test, &input)
                        && self.judge(&input) == ArmSelection::Selects
                })
        })
    }
}

/// Whether the file of `test` may bind an assertion macro the test invokes
/// to something else: a local `assert!` that returns would skip the read.
fn invokes_rebound_assertion(
    test: &TestSummary,
    pin_syntax: &OwnerPinSyntax,
    index: &RustIndex,
) -> bool {
    let body = mask_comments_and_strings(&test.body);
    ["assert", "assert_eq", "assert_ne"].iter().any(|name| {
        !whole_word_offsets(&body, name).is_empty()
            && pin_syntax
                .rebound_assertion_macro_site(test, test.end_line, name, index)
                .is_some()
    })
}

/// The parameter an assertion's closure or nested `fn` takes, and the
/// argument of each call the test makes to it.
struct CalledWith {
    parameter: String,
    arguments: Vec<String>,
    declared: Declared,
}

#[cfg(not(feature = "lang-rust"))]
struct Declared;

#[cfg(not(feature = "lang-rust"))]
impl Declared {
    fn is_constructed_literal_text(&self, _text: &str) -> bool {
        false
    }
}

#[cfg(not(feature = "lang-rust"))]
fn always_called_with(
    _arm: &ArmSelector,
    _index: &RustIndex,
    _test: &TestSummary,
    _assertion: &str,
) -> Option<CalledWith> {
    None
}

#[cfg(feature = "lang-rust")]
fn always_called_with(
    arm: &ArmSelector,
    index: &RustIndex,
    test: &TestSummary,
    assertion: &str,
) -> Option<CalledWith> {
    use ra_ap_syntax::{
        AstNode, SyntaxKind, SyntaxNode,
        ast::{self, HasArgList, HasGenericParams, HasName},
    };
    let squeeze = |text: &str| {
        text.chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
            .trim_end_matches(';')
            .to_string()
    };
    let plain_name = |pattern: Option<ast::Pat>| match pattern? {
        // `mut` or `@` change nothing: only assertions may run on it.
        ast::Pat::IdentPat(pattern) => Some(pattern.name()?.text().to_string()),
        _ => None,
    };
    let is_assert = |node: &SyntaxNode| {
        node.descendants()
            .find_map(ast::MacroCall::cast)
            .and_then(|call| {
                let path = call.path()?.syntax().text().to_string();
                let whole =
                    squeeze(&node.text().to_string()) == squeeze(&call.syntax().text().to_string());
                Some(whole && matches!(path.as_str(), "assert" | "assert_eq" | "assert_ne"))
            })
            .unwrap_or(false)
    };

    let parse = crate::analysis::syntax::parse_clean_source_file(&test.body)?;
    let tree = parse.tree();
    let function = tree.syntax().descendants().find_map(ast::Fn::cast)?;
    let test_block = function.body()?.stmt_list()?;
    // A `cfg`d statement may not run, and a local macro or import may
    // replace `assert_eq!` or a name read here.
    if test_block.syntax().descendants().any(|node| {
        ast::Attr::can_cast(node.kind())
            || ast::MacroRules::can_cast(node.kind())
            || ast::Use::can_cast(node.kind())
    }) {
        return None;
    }
    let wanted = squeeze(assertion);
    let mut matches = test_block
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| squeeze(&call.syntax().text().to_string()) == wanted);
    let asserted = matches.next()?;
    if matches.next().is_some() {
        return None;
    }

    // The innermost closure or `fn` holding the assertion.
    let holder = asserted
        .syntax()
        .ancestors()
        .find(|node| ast::ClosureExpr::can_cast(node.kind()) || ast::Fn::can_cast(node.kind()))?;
    let is_closure = ast::ClosureExpr::can_cast(holder.kind());
    let (name, params, holder_body, definition) =
        if let Some(closure) = ast::ClosureExpr::cast(holder.clone()) {
            let statement = ast::LetStmt::cast(closure.syntax().parent()?)?;
            if closure.async_token().is_some() || statement.let_else().is_some() {
                return None;
            }
            (
                plain_name(statement.pat())?,
                closure.param_list()?,
                closure.body()?.syntax().clone(),
                statement.syntax().clone(),
            )
        } else {
            let nested = ast::Fn::cast(holder)?;
            if nested.async_token().is_some()
                || nested.const_token().is_some()
                || nested.unsafe_token().is_some()
                || nested.generic_param_list().is_some()
            {
                return None;
            }
            (
                nested.name()?.text().to_string(),
                nested.param_list()?,
                nested.body()?.syntax().clone(),
                nested.syntax().clone(),
            )
        };
    if definition.parent().as_ref() != Some(test_block.syntax()) || params.self_param().is_some() {
        return None;
    }
    let mut params = params.params();
    let parameter = plain_name(params.next()?.pat())?;
    if params.next().is_some() {
        return None;
    }

    let declared = Declared::read(arm, index, test)?;

    // Inside the holder the assertion is a statement of its block, which holds
    // only inert assertions, or the whole closure body.
    let inert_assert = |node: &SyntaxNode| {
        is_assert(node)
            && node
                .descendants()
                .find_map(ast::MacroCall::cast)
                .and_then(|call| {
                    let positional = match call.path()?.syntax().text().to_string().as_str() {
                        "assert" => 1,
                        _ => 2,
                    };
                    let tree = call.token_tree()?.syntax().text().to_string();
                    Some(has_inert_operands(&tree, positional, &declared))
                })
                .unwrap_or(false)
    };
    let direct = |node: &SyntaxNode| squeeze(&node.text().to_string()) == wanted;
    match ast::BlockExpr::cast(holder_body.clone()) {
        Some(block) => {
            if block.syntax().children_with_tokens().any(|child| {
                !matches!(
                    child.kind(),
                    SyntaxKind::STMT_LIST | SyntaxKind::WHITESPACE | SyntaxKind::COMMENT
                )
            }) {
                return None;
            }
            let list = block.stmt_list()?;
            let statements = list
                .statements()
                .map(|statement| statement.syntax().clone())
                .chain(list.tail_expr().map(|tail| tail.syntax().clone()))
                .collect::<Vec<_>>();
            if !statements.iter().any(direct) || !statements.iter().all(inert_assert) {
                return None;
            }
        }
        None if direct(&holder_body) && inert_assert(&holder_body) => {}
        None => return None,
    }

    // Every other mention of the name is a top-level `name(argument)` call
    // that nothing earlier can skip.
    let statements = test_block
        .statements()
        .map(|statement| statement.syntax().clone())
        .chain(test_block.tail_expr().map(|tail| tail.syntax().clone()))
        .collect::<Vec<_>>();
    let mut arguments = Vec::new();
    let mut may_have_left = false;
    let mut defined = false;
    for statement in &statements {
        if *statement == definition {
            defined = true;
            continue;
        }
        let expression = ast::ExprStmt::cast(statement.clone())
            .and_then(|statement| statement.expr())
            .or_else(|| ast::Expr::cast(statement.clone()));
        if let Some(ast::Expr::CallExpr(call)) = expression
            && call
                .expr()
                .is_some_and(|callee| callee.syntax().text() == name.as_str())
        {
            let mut passed = call.arg_list()?.args();
            let argument = passed.next()?;
            let text = argument.syntax().text().to_string();
            // Before a closure's `let`, the name is some other function.
            if passed.next().is_some()
                || (is_closure && !defined)
                || may_have_left
                || !(is_inert(&argument, &declared) || is_inert_owner_call(arm, &text, &declared))
            {
                return None;
            }
            arguments.push(text);
        } else if let Some(statement) = ast::LetStmt::cast(statement.clone()) {
            // A closure literal runs nothing where it is written.
            may_have_left |= statement.let_else().is_some()
                || statement.initializer().is_some_and(|value| {
                    !(ast::ClosureExpr::can_cast(value.syntax().kind())
                        || is_inert(&value, &declared))
                });
        } else if !inert_assert(statement) {
            // An item runs nothing, unless it is a macro call. Any other
            // statement may leave or never return.
            may_have_left |= !ast::Item::can_cast(statement.kind())
                || ast::MacroCall::can_cast(statement.kind());
        }
    }
    let mentions = test_block
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        // `r#check` is the same name as `check`.
        .filter(|token| {
            token.kind() == SyntaxKind::IDENT && token.text().trim_start_matches("r#") == name
        })
        .count();
    // The definition and each call; anything else passes the closure away,
    // rebinds the name or calls it conditionally.
    (!arguments.is_empty()
        && mentions == arguments.len() + 1
        && !may_run_hand_written_impl(arm, index, test)?)
    .then_some(CalledWith {
        parameter,
        arguments,
        declared,
    })
}

/// Whether some indexed file hand-implements `Drop`, `Debug`, `Display` or
/// `PartialEq` for a type that the owner's file, the test's file or the test
/// names. Such an impl runs on a dropped value, a failing assertion or a
/// comparison: it may end the test with success, or make the assertion hold
/// for any result. Derived impls are not written out and do not count.
///
/// The impl's trait is read by its last path segment. A `use` that renames one
/// of these traits, in any indexed file, refuses too: an impl under the new
/// name does not spell the trait.
#[cfg(feature = "lang-rust")]
fn may_run_hand_written_impl(
    arm: &ArmSelector,
    index: &RustIndex,
    test: &TestSummary,
) -> Option<bool> {
    use ra_ap_syntax::{AstNode, ast};
    const TRAITS: [&str; 4] = ["Drop", "Debug", "Display", "PartialEq"];
    let read = [
        &*index.files().get(&arm.owner_file)?.source,
        &*index.files().get(&test.file)?.source,
        test.body.as_str(),
    ];
    for facts in index.files().values() {
        let source: &str = &facts.source;
        if !TRAITS.iter().any(|name| source.contains(name))
            || !(source.contains("impl") || !whole_word_offsets(source, "as").is_empty())
        {
            continue;
        }
        // A file that cannot be read may hold any impl.
        let parse = crate::analysis::syntax::parse_clean_source_file(source)?;
        if parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::UseTree::cast)
            .any(|tree| renames_one_of(&tree, &TRAITS))
        {
            return Some(true);
        }
        let runs = parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Impl::cast)
            .filter(|item| {
                item.trait_()
                    .and_then(|of| match of {
                        ast::Type::PathType(of) => of.path()?.segment()?.name_ref(),
                        _ => None,
                    })
                    .is_some_and(|name| TRAITS.iter().any(|of| name.text() == *of))
            })
            .filter_map(|item| item.self_ty())
            .flat_map(|ty| ty.syntax().descendants().filter_map(ast::NameRef::cast))
            .any(|name| {
                let name = name.text().to_string();
                read.iter()
                    .any(|text| !whole_word_offsets(text, &name).is_empty())
            });
        if runs {
            return Some(true);
        }
    }
    Some(false)
}

/// Whether `tree` imports one of `traits` under another name, as in
/// `std::cmp::PartialEq as Equal` or `PartialEq::{self as Equal}`.
#[cfg(feature = "lang-rust")]
fn renames_one_of(tree: &ra_ap_syntax::ast::UseTree, traits: &[&str]) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    if tree.rename().and_then(|rename| rename.name()).is_none() {
        return false;
    }
    let last = |tree: ast::UseTree| tree.path()?.segment()?.name_ref();
    // `self` in a list names the path the list hangs from.
    let imported = match last(tree.clone()) {
        Some(name) if name.text() != "self" => Some(name),
        _ => tree
            .syntax()
            .ancestors()
            .skip(1)
            .find_map(ast::UseTree::cast)
            .and_then(last),
    };
    imported.is_some_and(|name| traits.iter().any(|of| name.text() == *of))
}

/// What the owner's file, the test's file and the test itself declare,
/// as far as it decides whether a name is a constructor.
#[cfg(feature = "lang-rust")]
#[derive(Default)]
struct Declared {
    functions: BTreeSet<String>,
    /// `(enum, variant)`.
    variants: BTreeSet<(String, String)>,
    tuple_structs: BTreeSet<String>,
    /// Names that may stand for something else than an enum or tuple struct
    /// of these files: another kind of item, or an import that renames or
    /// comes from outside the workspace.
    other_names: BTreeSet<String>,
}

#[cfg(feature = "lang-rust")]
impl Declared {
    fn read(arm: &ArmSelector, index: &RustIndex, test: &TestSummary) -> Option<Self> {
        use ra_ap_syntax::{
            AstNode,
            ast::{self, HasName},
        };
        let mut declared = Self::default();
        let owner_file = index.files().get(&arm.owner_file)?;
        let test_file = index.files().get(&test.file)?;
        for source in [&*owner_file.source, &*test_file.source, test.body.as_str()] {
            let parse = crate::analysis::syntax::parse_clean_source_file(source)?;
            for node in parse.tree().syntax().descendants() {
                if let Some(tree) = ast::UseTree::cast(node.clone()) {
                    declared.read_import(&tree, &arm.local_roots);
                    continue;
                }
                let Some(name) = ast::AnyHasName::cast(node.clone()).and_then(|item| item.name())
                else {
                    continue;
                };
                let name = name.text().to_string();
                if ast::Fn::can_cast(node.kind()) {
                    declared.functions.insert(name);
                } else if let Some(variant) = ast::Variant::cast(node.clone()) {
                    let of = variant.syntax().ancestors().find_map(ast::Enum::cast);
                    let of = of.and_then(|of| of.name())?;
                    declared.variants.insert((of.text().to_string(), name));
                } else if let Some(item) = ast::Struct::cast(node.clone())
                    && matches!(item.field_list(), Some(ast::FieldList::TupleFieldList(_)))
                {
                    declared.tuple_structs.insert(name);
                } else if ast::Struct::can_cast(node.kind())
                    || ast::Union::can_cast(node.kind())
                    || ast::TypeAlias::can_cast(node.kind())
                    || ast::Trait::can_cast(node.kind())
                    || ast::Module::can_cast(node.kind())
                    || ast::Const::can_cast(node.kind())
                    || ast::Static::can_cast(node.kind())
                {
                    declared.other_names.insert(name);
                }
            }
        }
        Some(declared)
    }

    fn read_import(&mut self, tree: &ra_ap_syntax::ast::UseTree, local_roots: &[String]) {
        use ra_ap_syntax::{
            AstNode,
            ast::{self, HasName},
        };
        if let Some(rename) = tree.rename() {
            if let Some(name) = rename.name() {
                self.other_names.insert(name.text().to_string());
            }
            return;
        }
        let Some(name) = tree
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
        else {
            return;
        };
        let root = tree
            .syntax()
            .ancestors()
            .filter_map(ast::UseTree::cast)
            .filter_map(|outer| outer.path())
            .last()
            .and_then(|path| path.first_segment())
            .map(|segment| segment.syntax().text().to_string());
        let local = root.is_some_and(|root| {
            matches!(root.as_str(), "crate" | "self" | "super") || local_roots.contains(&root)
        });
        if !local && tree.use_tree_list().is_none() {
            self.other_names.insert(name.text().to_string());
        }
    }

    /// Whether `path` names a variant of a declared enum, a declared tuple
    /// struct (`call` only) or `Some`, `Ok`, `Err` or `None`.
    fn names_constructor(&self, path: &ra_ap_syntax::ast::Path, call: bool) -> bool {
        use ra_ap_syntax::AstNode;
        let text = path
            .syntax()
            .text()
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>();
        let mut segments = text.split("::").collect::<Vec<_>>();
        while segments.len() > 1 && matches!(segments[0], "crate" | "self" | "super") {
            segments.remove(0);
        }
        let shadowed = |name: &str| self.other_names.contains(name);
        match segments.as_slice() {
            [name] => {
                !shadowed(name)
                    && !self.functions.contains(*name)
                    && if call {
                        matches!(*name, "Some" | "Ok" | "Err") || self.tuple_structs.contains(*name)
                    } else {
                        *name == "None"
                    }
            }
            [of, name] => {
                !shadowed(of)
                    && self
                        .variants
                        .contains(&((*of).to_string(), (*name).to_string()))
            }
            _ => false,
        }
    }

    /// Whether `expression` is written only with literals and constructors,
    /// so no owner-computed value can be behind it.
    fn is_constructed_literal(&self, expression: &ra_ap_syntax::ast::Expr) -> bool {
        use ra_ap_syntax::{
            AstNode, SyntaxKind,
            ast::{self, HasArgList},
        };
        let all_parts = || {
            expression
                .syntax()
                .children()
                .filter_map(ast::Expr::cast)
                .all(|part| self.is_constructed_literal(&part))
        };
        match expression {
            ast::Expr::Literal(_) => true,
            ast::Expr::ParenExpr(_)
            | ast::Expr::RefExpr(_)
            | ast::Expr::TupleExpr(_)
            | ast::Expr::ArrayExpr(_) => all_parts(),
            ast::Expr::PrefixExpr(prefix) => {
                prefix
                    .syntax()
                    .first_token()
                    .is_some_and(|token| token.kind() == SyntaxKind::MINUS)
                    && matches!(prefix.expr(), Some(ast::Expr::Literal(_)))
            }
            ast::Expr::PathExpr(path) => path
                .path()
                .is_some_and(|path| self.names_constructor(&path, false)),
            ast::Expr::RecordExpr(record) => record.record_expr_field_list().is_some_and(|list| {
                list.spread().is_none()
                    && list.fields().all(|field| {
                        field.name_ref().is_some()
                            && field
                                .expr()
                                .is_some_and(|value| self.is_constructed_literal(&value))
                    })
            }),
            ast::Expr::CallExpr(call) => {
                matches!(call.expr(), Some(ast::Expr::PathExpr(callee))
                    if callee.path().is_some_and(|path| self.names_constructor(&path, true)))
                    && call.arg_list().is_some_and(|list| {
                        list.args()
                            .all(|argument| self.is_constructed_literal(&argument))
                    })
            }
            _ => false,
        }
    }

    fn is_constructed_literal_text(&self, text: &str) -> bool {
        expression_of(text).is_some_and(|value| self.is_constructed_literal(&value))
    }
}

/// Whether evaluating `expression` runs no code that could leave the test or
/// never return: a literal, a path, a tuple, array, reference or struct
/// literal of inert parts, or a call of a constructor (see
/// `Declared::names_constructor`) over inert arguments.
/// Every other shape (a call, method call, macro, operator, block, branch,
/// loop, `return`, `?`, `break`) may.
#[cfg(feature = "lang-rust")]
fn is_inert(expression: &ra_ap_syntax::ast::Expr, declared: &Declared) -> bool {
    use ra_ap_syntax::{
        AstNode, SyntaxKind,
        ast::{self, HasArgList},
    };
    let parts_inert = || {
        expression
            .syntax()
            .children()
            .filter_map(ast::Expr::cast)
            .all(|part| is_inert(&part, declared))
    };
    match expression {
        ast::Expr::Literal(_) | ast::Expr::PathExpr(_) => true,
        ast::Expr::ParenExpr(_)
        | ast::Expr::RefExpr(_)
        | ast::Expr::TupleExpr(_)
        | ast::Expr::ArrayExpr(_) => parts_inert(),
        ast::Expr::PrefixExpr(prefix) => {
            prefix
                .syntax()
                .first_token()
                .is_some_and(|token| token.kind() == SyntaxKind::MINUS)
                && matches!(prefix.expr(), Some(ast::Expr::Literal(_)))
        }
        ast::Expr::RecordExpr(record) => record.record_expr_field_list().is_some_and(|list| {
            list.spread()
                .is_none_or(|spread| is_inert(&spread, declared))
                && list
                    .fields()
                    .all(|field| field.expr().is_none_or(|value| is_inert(&value, declared)))
        }),
        ast::Expr::CallExpr(call) => {
            matches!(call.expr(), Some(ast::Expr::PathExpr(callee))
                if callee.path().is_some_and(|path| declared.names_constructor(&path, true)))
                && call
                    .arg_list()
                    .is_some_and(|list| list.args().all(|argument| is_inert(&argument, declared)))
        }
        _ => false,
    }
}

/// The one expression `text` is exactly; `None` for any other text.
#[cfg(feature = "lang-rust")]
fn expression_of(text: &str) -> Option<ra_ap_syntax::ast::Expr> {
    use ra_ap_syntax::{AstNode, ast};
    let text = text.trim();
    crate::analysis::syntax::parse_clean_source_file(&format!("fn f() {{ let _x = {text}; }}"))
        .and_then(|parse| {
            parse
                .tree()
                .syntax()
                .descendants()
                .find_map(ast::LetStmt::cast)?
                .initializer()
        })
        .filter(|value| value.syntax().text() == text)
}

/// [`is_inert`] over one expression's text.
#[cfg(feature = "lang-rust")]
fn is_inert_text(text: &str, declared: &Declared) -> bool {
    expression_of(text).is_some_and(|value| is_inert(&value, declared))
}

/// Whether the first `positional` operands of an assertion's delimited token
/// tree are inert and what follows them is at most one plain message (see
/// `is_plain_message`).
#[cfg(feature = "lang-rust")]
fn has_inert_operands(token_tree: &str, positional: usize, declared: &Declared) -> bool {
    token_tree
        .get(1..token_tree.len().saturating_sub(1))
        .and_then(split_top_level_arguments)
        .is_some_and(|operands| {
            let mut operands = operands
                .into_iter()
                .map(str::trim)
                .filter(|operand| !operand.is_empty());
            operands
                .by_ref()
                .take(positional)
                .all(|operand| is_inert_text(operand, declared))
                && operands.next().is_none_or(is_plain_message)
                && operands.next().is_none()
        })
}

/// Whether `text` is one string literal that formats nothing: every `{` is
/// an escaped `{{`, and no `\x` or `\u` escape can spell one.
#[cfg(feature = "lang-rust")]
fn is_plain_message(text: &str) -> bool {
    use ra_ap_syntax::ast;
    let string = matches!(
        expression_of(text),
        Some(ast::Expr::Literal(literal))
            if matches!(literal.kind(), ast::LiteralKind::String(_))
    );
    string && !text.replace("{{", "").contains('{') && !text.contains("\\x")
}

/// Whether `argument` is exactly a direct owner call whose receiver and inputs
/// are inert.
#[cfg(feature = "lang-rust")]
fn is_inert_owner_call(arm: &ArmSelector, argument: &str, declared: &Declared) -> bool {
    let argument = argument.trim();
    owner_calls_in(argument, &arm.owner, arm.method, &arm.local_roots, None)
        .iter()
        .any(|call| {
            call.span == (0, argument.len())
                && call
                    .receiver
                    .is_none_or(|receiver| is_inert_text(receiver, declared))
                && call
                    .arguments
                    .iter()
                    .all(|input| is_inert_text(input, declared))
        })
}
