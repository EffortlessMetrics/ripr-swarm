//! #20727: an operator swap that changes nothing while one operand is zero,
//! where the owner reads that operand from its receiver's state.
//!
//! `idx * 64` and `idx / 64` agree at `idx == 0`. The same-value fold answers
//! that for an operand it can read at the test's inputs. A local the owner
//! binds from `self` is not one of them, so a pin on the result does not show
//! that the two versions differ there. The pin keeps its credit when the test
//! shows that the local is not zero: the expected value cannot come from a zero
//! (`idx * 64` pinned to 192, `x + n` called with 10 and pinned to 13), or the test builds the receiver with a non-zero
//! number in that field. Withhold only: an owner of any other shape keeps
//! today's reading.

use crate::analysis::facts::FunctionSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasArgList, HasName},
};

/// The owner's locals, read from its receiver's state, whose zero makes both
/// versions agree.
#[derive(Clone, Debug)]
pub(in crate::analysis) struct NeutralStateOperand {
    /// Each such local, and the receiver field it is a plain copy of when the
    /// local is the operand itself. `idx / 64` is zero at `idx == 3` too.
    locals: Vec<(String, Option<String>)>,
    /// The changed expression, when it is the value every call returns.
    whole_value: Option<String>,
    /// The owner's parameters after `self`, in order. `None` for one that a
    /// call's argument does not settle: a pattern, a `mut` one, or a name the
    /// body binds again.
    parameters: Vec<Option<String>>,
}

/// The numbers that names in an expression stand for.
type Numbers<'a> = [(&'a str, i128)];

impl NeutralStateOperand {
    /// `None` unless the one difference between `before` and `after` is an
    /// operator that is neutral at a zero operand, and that operand is a local
    /// `owner` binds from `self`.
    pub(in crate::analysis) fn read(
        owner: &FunctionSummary,
        before: &str,
        after: &str,
    ) -> Option<Self> {
        if before == after || !owner.body.contains("self") {
            return None;
        }
        let operands = swapped_operator_operands(before, after)?;
        let parse = parse_clean_source_file_memoized(owner.body.as_str())?;
        let tree = parse.tree();
        let root = tree.syntax();
        let locals: Vec<_> = operands
            .into_iter()
            .filter(|(name, _)| local_is_read_from_self(root, name))
            .map(|(name, is_operand)| {
                let field = is_operand.then(|| copied_field(root, &name)).flatten();
                (name, field)
            })
            .collect();
        if locals.is_empty() {
            return None;
        }
        let after = after.trim().trim_end_matches(';').trim();
        Some(Self {
            locals,
            whole_value: returns_only(root, after).then(|| after.to_string()),
            parameters: settled_parameters(root),
        })
    }

    /// Whether `call` returning `expected` shows that no such local is zero:
    /// `idx * 64` pinned to 192, or `x + n` pinned to 13 by `b.off(10)`, which
    /// a zero would make 10. `unwrapped` when the assertion compares
    /// the payload of the returned `Some` or `Ok`.
    pub(in crate::analysis) fn pin_excludes_zero(
        &self,
        call: Option<&str>,
        expected: &str,
        unwrapped: bool,
    ) -> bool {
        let Some(returned) = self.whole_value.as_deref().and_then(single_expression) else {
            return false;
        };
        let Some(expected) = single_expression(expected) else {
            return false;
        };
        let (returned, expected) = match (payload(&returned), payload(&expected)) {
            (Some((_, returned)), None) if unwrapped => (returned, expected),
            (Some((wrapper, returned)), Some((other, expected)))
                if !unwrapped && wrapper == other =>
            {
                (returned, expected)
            }
            (None, None) if !unwrapped => (returned, expected),
            _ => return false,
        };
        let Some(expected) = value(&expected, &[]) else {
            return false;
        };
        let arguments = self.literal_arguments(call);
        self.locals.iter().all(|(name, _)| {
            let mut numbers = arguments.clone();
            numbers.push((name.as_str(), 0));
            value(&returned, &numbers).is_some_and(|zero| zero != expected)
        })
    }

    /// The parameters that the method call `call` fills with a number.
    fn literal_arguments(&self, call: Option<&str>) -> Vec<(&str, i128)> {
        let Some(ast::Expr::MethodCallExpr(call)) = call.and_then(single_expression) else {
            return Vec::new();
        };
        let arguments: Vec<_> = call
            .arg_list()
            .into_iter()
            .flat_map(|list| list.args())
            .collect();
        if arguments.len() != self.parameters.len() {
            return Vec::new();
        }
        self.parameters
            .iter()
            .zip(&arguments)
            .filter_map(|(name, argument)| Some((name.as_deref()?, value(argument, &[])?)))
            .collect()
    }

    /// Whether the receiver of `call` is a struct literal that spells a
    /// non-zero number for the field each such local copies. `binding` reads
    /// the initializer of the test's one immutable `let` of a name.
    pub(in crate::analysis) fn receiver_excludes_zero(
        &self,
        call: Option<&str>,
        binding: &dyn Fn(&str) -> Option<String>,
    ) -> bool {
        let Some(ast::Expr::MethodCallExpr(call)) = call.and_then(single_expression) else {
            return false;
        };
        let literal = match call.receiver().map(without_parentheses) {
            Some(ast::Expr::RecordExpr(literal)) => literal,
            Some(ast::Expr::PathExpr(path)) => {
                match binding(&path.syntax().text().to_string())
                    .as_deref()
                    .and_then(single_expression)
                {
                    Some(ast::Expr::RecordExpr(literal)) => literal,
                    _ => return false,
                }
            }
            _ => return false,
        };
        self.locals.iter().all(|(_, field)| {
            field.as_deref().is_some_and(|field| {
                literal
                    .record_expr_field_list()
                    .into_iter()
                    .flat_map(|fields| fields.fields())
                    .find(|spelled| {
                        spelled
                            .field_name()
                            .is_some_and(|name| name.text() == field)
                    })
                    .and_then(|spelled| value(&spelled.expr()?, &[]))
                    .is_some_and(|number| number != 0)
            })
        })
    }
}

/// The parameters after `self` of the function in `owner`, each by its name
/// when the body cannot give that name another value.
fn settled_parameters(owner: &SyntaxNode) -> Vec<Option<String>> {
    let bound: Vec<_> = owner
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter_map(|pattern| Some(pattern.name()?.text().to_string()))
        .collect();
    owner
        .descendants()
        .find_map(ast::Fn::cast)
        .and_then(|function| function.param_list())
        .into_iter()
        .flat_map(|list| list.params())
        .map(|parameter| {
            let Some(ast::Pat::IdentPat(pattern)) = parameter.pat() else {
                return None;
            };
            let name = pattern.name()?.text().to_string();
            let once = bound.iter().filter(|other| **other == name).count() == 1;
            (once && pattern.mut_token().is_none() && pattern.pat().is_none()).then_some(name)
        })
        .collect()
}

/// The receiver field that `name` is a plain copy of, in an owner that binds
/// it once and never changes it: `let idx = self.idx;` or
/// `let St { idx, .. } = self;`.
fn copied_field(owner: &SyntaxNode, name: &str) -> Option<String> {
    let borrows_mutably = owner
        .descendants()
        .find_map(ast::SelfParam::cast)
        .is_none_or(|receiver| receiver.mut_token().is_some());
    if borrows_mutably {
        return None;
    }
    let mut bindings = owner
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|bound| bound.name().is_some_and(|bound| bound.text() == name));
    let (Some(binding), None) = (bindings.next(), bindings.next()) else {
        return None;
    };
    if binding.mut_token().is_some() || binding.pat().is_some() {
        return None;
    }
    let statement = binding.syntax().ancestors().find_map(ast::LetStmt::cast)?;
    let initializer = without_parentheses(statement.initializer()?);
    match statement.pat()? {
        ast::Pat::IdentPat(_) => {
            let ast::Expr::FieldExpr(read) = initializer else {
                return None;
            };
            (read.expr()?.syntax().text() == "self").then(|| read.name_ref())??;
            Some(read.name_ref()?.text().to_string())
        }
        ast::Pat::RecordPat(pattern) => {
            let whole_receiver = ["self", "*self", "&self"]
                .iter()
                .any(|receiver| initializer.syntax().text() == *receiver);
            pattern
                .record_pat_field_list()
                .filter(|_| whole_receiver)?
                .fields()
                .find(|field| {
                    matches!(field.pat(), Some(ast::Pat::IdentPat(inner)) if inner == binding)
                })?
                .field_name()
                .map(|field| field.text().to_string())
        }
        _ => None,
    }
}

/// Whether `expression` is the tail of the function in `owner` and no `return`
/// leaves it earlier. A `?` leaves with `None` or `Err`, which a pin on a
/// payload tells apart.
fn returns_only(owner: &SyntaxNode, expression: &str) -> bool {
    let Some(tail) = owner
        .descendants()
        .find_map(ast::Fn::cast)
        .and_then(|function| function.body()?.tail_expr())
    else {
        return false;
    };
    tail.syntax().text() == expression
        && !owner.descendants().any(|node| {
            ast::ReturnExpr::can_cast(node.kind()) || ast::MacroCall::can_cast(node.kind())
        })
}

fn without_parentheses(expression: ast::Expr) -> ast::Expr {
    match &expression {
        ast::Expr::ParenExpr(inner) => match inner.expr() {
            Some(inner) => without_parentheses(inner),
            None => expression,
        },
        _ => expression,
    }
}

/// The one expression `text` spells.
fn single_expression(text: &str) -> Option<ast::Expr> {
    let block = ast::BlockExpr::cast(expression(text)?)?;
    if block.statements().next().is_some() {
        return None;
    }
    block.tail_expr().map(without_parentheses)
}

/// `Some(x)` or `Ok(x)`: its name and `x`.
fn payload(expression: &ast::Expr) -> Option<(&'static str, ast::Expr)> {
    let ast::Expr::CallExpr(call) = expression else {
        return None;
    };
    let name = call.expr()?.syntax().text().to_string();
    let wrapper = ["Some", "Ok"].into_iter().find(|known| *known == name)?;
    let mut arguments = call.arg_list()?.args();
    let (Some(inner), None) = (arguments.next(), arguments.next()) else {
        return None;
    };
    Some((wrapper, without_parentheses(inner)))
}

/// The number `expression` is, with each name in `numbers` read as its number. An operand
/// that is not read is no obstacle where a zero decides the result.
fn value(expression: &ast::Expr, numbers: &Numbers<'_>) -> Option<i128> {
    match expression {
        ast::Expr::ParenExpr(inner) => value(&inner.expr()?, numbers),
        // Every cast keeps a number this small.
        ast::Expr::CastExpr(cast) => {
            value(&cast.expr()?, numbers).filter(|number| (0..=127).contains(number))
        }
        ast::Expr::PrefixExpr(negated) if negated.op_kind() == Some(ast::UnaryOp::Neg) => {
            value(&negated.expr()?, numbers)?.checked_neg()
        }
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::IntNumber(number) => i128::try_from(number.value().ok()?).ok(),
            _ => None,
        },
        ast::Expr::PathExpr(path) => numbers
            .iter()
            .find(|(name, _)| path.syntax().text() == *name)
            .map(|(_, number)| *number),
        ast::Expr::BinExpr(operation) => {
            let left = value(&operation.lhs()?, numbers);
            let right = value(&operation.rhs()?, numbers);
            match (operation.op_token()?.text(), left, right) {
                ("*", Some(0), _) | ("*", _, Some(0)) => Some(0),
                ("/" | "%" | "<<" | ">>", Some(0), _) => Some(0),
                ("+", Some(left), Some(right)) => left.checked_add(right),
                ("-", Some(left), Some(right)) => left.checked_sub(right),
                ("*", Some(left), Some(right)) => left.checked_mul(right),
                ("/", Some(left), Some(right)) => left.checked_div(right),
                ("%", Some(left), Some(right)) => left.checked_rem(right),
                ("<<" | ">>", Some(left), Some(0)) => Some(left),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The plain names whose zero makes the two versions agree, when they are one
/// expression apart from one binary operator, and whether each is the whole
/// operand.
fn swapped_operator_operands(before: &str, after: &str) -> Option<Vec<(String, bool)>> {
    let (old, new) = (expression(before)?, expression(after)?);
    let operators = |root: &SyntaxNode| -> Vec<ast::BinExpr> {
        root.descendants().filter_map(ast::BinExpr::cast).collect()
    };
    let tokens = |root: &SyntaxNode| -> Vec<(usize, String)> {
        root.descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .map(|token| (token.text_range().start().into(), token.text().to_string()))
            .collect()
    };
    let (old_tokens, new_tokens) = (tokens(&old), tokens(&new));
    if old_tokens.len() != new_tokens.len() {
        return None;
    }
    let mut changed = old_tokens
        .iter()
        .zip(&new_tokens)
        .filter(|((_, old), (_, new))| old != new);
    let (Some(((old_at, old_operator), (new_at, new_operator))), None) =
        (changed.next(), changed.next())
    else {
        return None;
    };
    let operation = |root: &SyntaxNode, at: usize| {
        operators(root).into_iter().find(|expression| {
            expression
                .op_token()
                .is_some_and(|token| usize::from(token.text_range().start()) == at)
        })
    };
    // Both operators are of one precedence below, so the operands are the same.
    operation(&old, *old_at)?;
    let new = operation(&new, *new_at)?;
    let (left, right) = (new.lhs()?, new.rhs()?);
    let family = |operator: &str| match operator {
        "*" | "/" | "%" => Some(Neutral::Left),
        "+" | "-" => Some(Neutral::Right),
        "<<" | ">>" => Some(Neutral::Either),
        _ => None,
    };
    let neutral = family(old_operator)?;
    if family(new_operator)? != neutral {
        return None;
    }
    // `0 - x` is not `0 + x`, and `x / 0` does not return.
    let left = (neutral != Neutral::Right).then_some(left);
    let right = (neutral != Neutral::Left).then_some(right);
    let mut names = Vec::new();
    for operand in [left, right].into_iter().flatten() {
        let whole = without_parentheses(operand.clone())
            .syntax()
            .text()
            .to_string();
        let mut of_operand = Vec::new();
        names_that_zero(&operand, &mut of_operand);
        names.extend(of_operand.into_iter().map(|name| {
            let is_operand = name == whole;
            (name, is_operand)
        }));
    }
    (!names.is_empty()).then_some(names)
}

/// The operand whose zero makes the operators of a family agree.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Neutral {
    Left,
    Right,
    Either,
}

fn expression(text: &str) -> Option<SyntaxNode> {
    let text = text.trim().trim_end_matches(';');
    let parse = parse_clean_source_file_memoized(&format!("fn f() {{ {text} }}"))?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    Some(function.body()?.syntax().clone())
}

/// The plain names whose zero makes `operand` zero: the name itself, a factor
/// of a product (`idx * 64`), the left side of `/`, `%` and a shift, and any
/// of these behind parentheses or a cast.
fn names_that_zero(operand: &ast::Expr, names: &mut Vec<String>) {
    match operand {
        ast::Expr::ParenExpr(inner) => {
            if let Some(inner) = inner.expr() {
                names_that_zero(&inner, names);
            }
        }
        ast::Expr::CastExpr(inner) => {
            if let Some(inner) = inner.expr() {
                names_that_zero(&inner, names);
            }
        }
        ast::Expr::BinExpr(expression) => {
            let operator = expression.op_token().map(|token| token.text().to_string());
            let (left, right) = match operator.as_deref() {
                Some("*" | "&") => (expression.lhs(), expression.rhs()),
                Some("/" | "%" | "<<" | ">>") => (expression.lhs(), None),
                _ => return,
            };
            for side in [left, right].into_iter().flatten() {
                names_that_zero(&side, names);
            }
        }
        other => {
            let name = other.syntax().text().to_string();
            if is_plain_name(&name) {
                names.push(name);
            }
        }
    }
}

fn is_plain_name(text: &str) -> bool {
    text != "self"
        && !text.starts_with(|first: char| first.is_ascii_digit())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Whether a `let` (or `let ... else`, `if let`) pattern binds `name` from an
/// initializer that reads `self`.
fn local_is_read_from_self(owner: &SyntaxNode, name: &str) -> bool {
    let binds = |pattern: Option<ast::Pat>| {
        pattern.is_some_and(|pattern| {
            pattern
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .any(|bound| bound.name().is_some_and(|bound| bound.text() == name))
        })
    };
    let reads_self = |initializer: Option<ast::Expr>| {
        initializer.is_some_and(|initializer| {
            initializer
                .syntax()
                .descendants()
                .filter_map(ast::NameRef::cast)
                .any(|read| read.text() == "self")
        })
    };
    owner.descendants().any(|node| {
        if let Some(statement) = ast::LetStmt::cast(node.clone()) {
            return binds(statement.pat()) && reads_self(statement.initializer());
        }
        ast::LetExpr::cast(node)
            .is_some_and(|condition| binds(condition.pat()) && reads_self(condition.expr()))
    })
}

#[cfg(test)]
mod tests;
