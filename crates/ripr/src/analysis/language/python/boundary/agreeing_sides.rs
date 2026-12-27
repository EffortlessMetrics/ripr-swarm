//! Comparisons whose two sides give the same result at their limit (#21910).
//!
//! `if n > top: return top` followed by `return n` returns the same number
//! for `n == top` whichever side runs. A test there passes with the guard,
//! without it and with the limit moved by one, so it does not check the
//! comparison and asking for it asks for a test that checks nothing. The Rust
//! twin is `classify/agreeing_sides.rs` (#21839).
//!
//! The reading only withholds. The `if` whose whole condition is the
//! comparison must do one thing: return a value, or bind one name. The other
//! side is its `else`, the `return` right after it, or, for `n = top`, the
//! unchanged name. The two values must read the same once the compared
//! operands stand for each other. Any other shape keeps its reading, and so
//! does a comparison inside a loop: `if x >= best: best = x` picks one of
//! several equal items, which a test can tell apart by identity. An owner
//! that spells the comparison anywhere else (`over = n > top`) keeps its
//! reading too: the changed line may be that one.

use super::guarded_rebinding::owner_function;
use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::source_facts::parse_module_result;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use rustpython_parser::{Mode, Tok, lexer::lex};
use std::path::Path;

/// Whether every `if` of `owner` on `condition` gives the same result on both
/// sides when its two operands are equal, and at least one does.
pub(super) fn sides_agree_at_the_limit(
    owner_source: &str,
    owner: &PythonOwner,
    condition: &str,
) -> bool {
    // Cheap refusal before the parse: only an ordering has a limit here.
    if !condition.contains(['<', '>']) {
        return false;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), owner_source) else {
        return false;
    };
    let Some(function) = owner_function(&module.body, owner_source, owner) else {
        return false;
    };
    let mut reading = Reading {
        source: owner_source,
        wanted: compact(condition),
        found: 0,
        differs: false,
        looped: false,
    };
    reading.read(&function.body, true);
    let span = usize::from(function.start())..usize::from(function.end());
    reading.found > 0
        && !reading.differs
        && times_spelled(owner_source, span, condition) == Some(reading.found)
}

/// How often `span` of `source` spells `condition`. A longer path around it
/// (`other.n > 20`) is another comparison. None when the text does not lex.
fn times_spelled(source: &str, span: std::ops::Range<usize>, condition: &str) -> Option<usize> {
    let tokens = |text: &str, mode: Mode, span: std::ops::Range<usize>| -> Option<Vec<Tok>> {
        let mut tokens = Vec::new();
        for token in lex(text, mode) {
            let (token, range) = token.ok()?;
            let layout = matches!(
                token,
                Tok::Newline | Tok::Indent | Tok::Dedent | Tok::EndOfFile
            );
            if !layout && span.contains(&usize::from(range.start())) {
                tokens.push(token);
            }
        }
        Some(tokens)
    };
    let wanted = tokens(condition, Mode::Expression, 0..condition.len())?;
    let written = tokens(source, Mode::Module, span)?;
    let joined = |at: Option<usize>| at.and_then(|at| written.get(at)) == Some(&Tok::Dot);
    (!wanted.is_empty()).then(|| {
        written
            .windows(wanted.len())
            .enumerate()
            .filter(|(at, window)| {
                *window == wanted.as_slice()
                    && !joined(at.checked_sub(1))
                    && !joined(Some(at + wanted.len()))
            })
            .count()
    })
}

/// Whether `discriminator` is the limit itself, `n == top` for `n > top`.
pub(super) fn is_the_limit(discriminator: &str, condition: &str) -> bool {
    let sides = |text: &str, operators: &[&str]| -> Option<Vec<String>> {
        operators.iter().find_map(|operator| {
            let (left, right) = text.split_once(operator)?;
            let mut sides = vec![compact(left), compact(right)];
            sides.sort();
            Some(sides)
        })
    };
    let limit = sides(condition, &[">=", "<=", ">", "<"]);
    limit.is_some() && sides(discriminator, &["=="]) == limit
}

struct Reading<'a> {
    source: &'a str,
    wanted: String,
    found: usize,
    differs: bool,
    looped: bool,
}

impl Reading<'_> {
    fn text(&self, expression: &Expr) -> String {
        self.source
            .get(usize::from(expression.start())..usize::from(expression.end()))
            .map(compact)
            .unwrap_or_default()
    }

    fn note(&mut self, agrees: bool) {
        self.found += 1;
        self.differs |= !agrees || self.looped;
    }

    /// `outer` is the function's own statement list, where the statement
    /// after an `if` is what runs when the `if` is not taken.
    fn read(&mut self, body: &[Stmt], outer: bool) {
        for (at, statement) in body.iter().enumerate() {
            match statement {
                Stmt::If(branch) => {
                    if self.text(&branch.test) == self.wanted {
                        let next = outer.then(|| body.get(at + 1)).flatten();
                        let agrees = self.branch_agrees(branch, next);
                        self.note(agrees);
                    }
                    self.read(&branch.body, false);
                    self.read(&branch.orelse, false);
                }
                Stmt::Return(ast::StmtReturn {
                    value: Some(value), ..
                }) => self.conditional(value),
                Stmt::Assign(assignment) => self.conditional(&assignment.value),
                Stmt::For(repeat) => {
                    self.read_loop(&repeat.body);
                    self.read(&repeat.orelse, false);
                }
                Stmt::While(repeat) => {
                    if self.text(&repeat.test) == self.wanted {
                        self.note(false);
                    }
                    self.read_loop(&repeat.body);
                    self.read(&repeat.orelse, false);
                }
                Stmt::With(context) => self.read(&context.body, false),
                Stmt::Try(attempt) => {
                    self.read(&attempt.body, false);
                    self.read(&attempt.orelse, false);
                    self.read(&attempt.finalbody, false);
                }
                _ => {}
            }
        }
    }

    fn read_loop(&mut self, body: &[Stmt]) {
        let outer = std::mem::replace(&mut self.looped, true);
        self.read(body, false);
        self.looped = outer;
    }

    /// `top if n > top else n`.
    fn conditional(&mut self, value: &Expr) {
        if let Expr::IfExp(choice) = value
            && self.text(&choice.test) == self.wanted
        {
            let agrees = self
                .operands(&choice.test)
                .is_some_and(|operands| self.same(&choice.body, &choice.orelse, &operands));
            self.note(agrees);
        }
    }

    fn branch_agrees(&self, branch: &ast::StmtIf, next: Option<&Stmt>) -> bool {
        let Some(operands) = self.operands(&branch.test) else {
            return false;
        };
        let ([taken], other) = (branch.body.as_slice(), branch.orelse.as_slice()) else {
            return false;
        };
        let other = match other {
            [] => None,
            [only] => Some(only),
            _ => return false,
        };
        match (taken, other) {
            (Stmt::Return(taken), other) => {
                let Some(Stmt::Return(other)) = other.or(next) else {
                    return false;
                };
                match (&taken.value, &other.value) {
                    (Some(taken), Some(other)) => self.same(taken, other, &operands),
                    _ => false,
                }
            }
            (Stmt::Assign(taken), Some(Stmt::Assign(other))) => {
                match (taken.targets.as_slice(), other.targets.as_slice()) {
                    ([target @ Expr::Name(_)], [other_target]) => {
                        self.text(target) == self.text(other_target)
                            && self.same(&taken.value, &other.value, &operands)
                    }
                    _ => false,
                }
            }
            (Stmt::Assign(taken), None) => match taken.targets.as_slice() {
                [target @ Expr::Name(_)] => {
                    let bound = (self.text(target), self.text(&taken.value));
                    bound == operands || (bound.1, bound.0) == operands
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// The two sides of one ordering comparison between plain operands.
    fn operands(&self, test: &Expr) -> Option<(String, String)> {
        let Expr::Compare(comparison) = test else {
            return None;
        };
        let ([ast::CmpOp::Lt | ast::CmpOp::LtE | ast::CmpOp::Gt | ast::CmpOp::GtE], [right]) =
            (comparison.ops.as_slice(), comparison.comparators.as_slice())
        else {
            return None;
        };
        (is_plain_operand(&comparison.left) && is_plain_operand(right))
            .then(|| (self.text(&comparison.left), self.text(right)))
    }

    /// Whether the two values are equal once the operands are.
    fn same(&self, one: &Expr, other: &Expr, operands: &(String, String)) -> bool {
        if is_plain_operand(one) && is_plain_operand(other) {
            let texts = (self.text(one), self.text(other));
            return texts.0 == texts.1 || texts == *operands || (texts.1, texts.0) == *operands;
        }
        match (one, other) {
            (Expr::BinOp(one), Expr::BinOp(other)) => {
                one.op == other.op
                    && self.same(&one.left, &other.left, operands)
                    && self.same(&one.right, &other.right, operands)
            }
            (Expr::UnaryOp(one), Expr::UnaryOp(other)) => {
                one.op == other.op && self.same(&one.operand, &other.operand, operands)
            }
            _ => false,
        }
    }
}

/// A name, attribute path or number, with a leading sign: reading it twice
/// gives the same value.
fn is_plain_operand(expression: &Expr) -> bool {
    match expression {
        Expr::Name(_) | Expr::Constant(_) => true,
        Expr::Attribute(attribute) => is_plain_operand(&attribute.value),
        Expr::UnaryOp(unary) => {
            matches!(unary.op, ast::UnaryOp::USub | ast::UnaryOp::UAdd)
                && matches!(unary.operand.as_ref(), Expr::Constant(_))
        }
        _ => false,
    }
}

fn compact(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}
