//! #20986: what the changed function leaves in a value the test hands it.
//!
//! `let mut c = Counter { k: 2 }; c.grow(); assert_eq!(c.k, 4);` passes on both
//! versions of `self.k *= 2;` changed to `self.k += 2;`. The compared value is
//! a place, not a call, so the test's statements ahead of the assertion are run
//! on each version: a `let` whose value is read, and a call of the owner, whose
//! body writes to its receiver and its `&mut` arguments.
//!
//! Every name a statement of another shape mentions is forgotten, since the
//! statement may have written it. An assertion that reads a forgotten name is
//! not answered for.

use super::super::ResolvedOperand;
use super::body_owner::{Body, Declared};
use super::{BTreeMap, Operand, Reading, Scope, Version, parse_operand, plain_name};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode, SyntaxToken, ast,
    ast::{HasArgList, HasName},
};

type Names = BTreeMap<String, Operand>;

impl Reading<'_> {
    /// Whether each of `operands`, compared by the assertion after the owner
    /// ran, has one value on both versions. `None` when one of them is not read.
    pub(super) fn leaves_one_value(&self, operands: &[ResolvedOperand]) -> Option<bool> {
        let left = self.leaves(operands)?;
        Some(
            left.iter()
                .all(|(changed, unchanged)| changed.same(unchanged)),
        )
    }

    /// The value of each of `operands` after the owner ran, on the current
    /// version and on the baseline.
    pub(super) fn leaves(&self, operands: &[ResolvedOperand]) -> Option<Vec<(Operand, Operand)>> {
        let at = super::single_occurrence(self.test_body, self.assertion)?;
        let current = self.names_at(at, Version::Current)?;
        let baseline = self.names_at(at, Version::Baseline)?;
        if operands.is_empty() {
            return None;
        }
        operands
            .iter()
            .map(|operand| {
                // A local's text is its initializer: the value before the owner ran.
                let compared = operand.binding.as_deref().unwrap_or(&operand.text);
                let operand = parse_operand(compared)?;
                let read = |version, names| self.eval(&operand, version, Scope::Owner(names), 0);
                Some((
                    read(Version::Current, &current)?,
                    read(Version::Baseline, &baseline)?,
                ))
            })
            .collect()
    }

    /// The test's locals where its statement at `at` runs. `None` when the owner did
    /// not run on one of them before.
    fn names_at(&self, at: usize, version: Version) -> Option<Names> {
        let body = self.body_owner.as_ref()?.of(version);
        if super::names_a_cfg(self.test_body) {
            return None;
        }
        let parse = parse_clean_source_file_memoized(self.test_body)?;
        let test = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        if test.async_token().is_some() {
            return None;
        }
        let mut names = Names::new();
        let mut ran = false;
        for statement in test.body()?.stmt_list()?.statements() {
            let range = statement.syntax().text_range();
            if usize::from(range.end()) > at {
                // The assertion is this statement, not one inside a block.
                return (ran && usize::from(range.start()) == at).then_some(names);
            }
            let read = match &statement {
                ast::Stmt::LetStmt(binding) => self.bind(version, binding, &mut names),
                ast::Stmt::ExprStmt(statement) => match statement.expr() {
                    Some(call) => self.owner_call(version, body, &call, &mut names),
                    None => None,
                },
                ast::Stmt::Item(_) => None,
            };
            match (read, &statement) {
                (Some(()), ast::Stmt::ExprStmt(_)) => ran = true,
                (Some(()), _) => {}
                (None, statement) if asserts_plain_places(statement) => {}
                (None, statement) => {
                    for name in identifiers(statement.syntax()) {
                        names.remove(name.text());
                    }
                }
            }
        }
        // The assertion is the block's tail.
        ran.then_some(names)
    }

    fn bind(&self, version: Version, binding: &ast::LetStmt, names: &mut Names) -> Option<()> {
        let ast::Pat::IdentPat(pattern) = binding.pat()? else {
            return None;
        };
        if pattern.ref_token().is_some() || pattern.pat().is_some() {
            return None;
        }
        let initializer = binding.initializer()?;
        // A borrow of a local would let a later write reach it by another name.
        if initializer
            .syntax()
            .descendants()
            .any(|node| ast::RefExpr::can_cast(node.kind()))
        {
            return None;
        }
        let value = match self.eval(&initializer, version, Scope::Owner(names), 0) {
            Some(value) => value,
            None => self.built(version, &initializer, names)?,
        };
        let value = match binding.ty() {
            Some(ty) => Declared::read(&ty, &|name| self.types().named(name)).hold(value)?,
            None => value,
        };
        names.insert(pattern.name()?.text().to_string(), value);
        Some(())
    }

    /// The value of `Counter::new(2)`.
    fn built(&self, version: Version, value: &ast::Expr, names: &Names) -> Option<Operand> {
        let ast::Expr::CallExpr(call) = value else {
            return None;
        };
        let arguments = call
            .arg_list()?
            .args()
            .map(|argument| self.eval(&argument, version, Scope::Owner(names), 0))
            .collect::<Option<_>>()?;
        self.receiver
            .as_ref()?
            .constructed(self, version, &call.expr()?, arguments)
    }

    /// Run `counter.grow(2);` or `grow(&mut counter, 2);`.
    fn owner_call(
        &self,
        version: Version,
        body: &Body,
        call: &ast::Expr,
        names: &mut Names,
    ) -> Option<()> {
        let owner = *self.names.first()?;
        let eval =
            |expr: &ast::Expr, names: &Names| self.eval(expr, version, Scope::Owner(names), 0);
        let (receiver, list) = match call {
            ast::Expr::MethodCallExpr(call) if call.name_ref()?.text() == owner => {
                (Some(call.receiver()?), call.arg_list()?)
            }
            ast::Expr::CallExpr(call) if plain_name(&call.expr()?)? == owner => {
                (None, call.arg_list()?)
            }
            _ => return None,
        };
        let held = match &receiver {
            Some(receiver) => Some(eval(receiver, names)?),
            None => None,
        };
        let declared = self.receiver.as_ref();
        let given = match &held {
            Some(held) => Some(declared?.shape().hold(held.clone(), false)?),
            None => None,
        };
        let mut places = Vec::new();
        let mut arguments = Vec::new();
        for (position, argument) in list.args().enumerate() {
            let value = match &argument {
                ast::Expr::RefExpr(lent) if lent.mut_token().is_some() => {
                    let lent = lent.expr()?;
                    if body.writes(Some(position)) {
                        places.push((position, plain_name(&lent)?));
                    }
                    eval(&lent, names)?
                }
                // `count` that is already a `&mut` is written too.
                _ if body.writes(Some(position)) => return None,
                argument => eval(argument, names)?,
            };
            arguments.push(value);
        }
        let mut written = body.written(self, version, given, arguments)?;
        if body.writes(None) {
            // A temporary receiver is gone after the call.
            if let Some(name) = receiver.as_ref().and_then(plain_name) {
                let after = declared?.shape().updated(held?, written.receiver.take()?)?;
                names.insert(name, after);
            }
        }
        for (position, name) in places {
            let before = names.get(&name)?.clone();
            let after = written.arguments.get(position)?.clone();
            let after = body.parameter(position)?.updated(before, after)?;
            names.insert(name, after);
        }
        Some(())
    }
}

/// Every identifier of `node`, a macro's tokens included.
fn identifiers(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == ra_ap_syntax::SyntaxKind::IDENT)
}

/// Whether `statement` is an `assert!` family macro over places and literals
/// (`assert_eq!(c.k, 4);`). With no call inside, it writes nothing.
fn asserts_plain_places(statement: &ast::Stmt) -> bool {
    let ast::Stmt::ExprStmt(statement) = statement else {
        return false;
    };
    let Some(ast::Expr::MacroExpr(invocation)) = statement.expr() else {
        return false;
    };
    let Some((path, tokens)) = invocation
        .macro_call()
        .and_then(|call| call.path().zip(call.token_tree()))
    else {
        return false;
    };
    let tokens = tokens.syntax().text().to_string();
    matches!(
        path.syntax().text().to_string().as_str(),
        "assert" | "assert_eq" | "assert_ne"
    ) && tokens
        .get(1..)
        .is_some_and(|inside| !inside.contains(['(', '{', '!']))
}
