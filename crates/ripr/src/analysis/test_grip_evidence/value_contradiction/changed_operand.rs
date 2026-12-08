//! #17347: an owner the whole-body fold cannot read (it calls another
//! function, `level(n.min(4))`) whose change is confined to one integer
//! operand over its own parameters.
//!
//! The owner's two versions are textually identical outside that operand, so
//! at an input where the old and new operand fold to the same integer the
//! owner evaluates the same code on the same values and returns the same
//! result. The reading only ever withholds credit: it is consulted after the
//! whole-body fold abstained, and every shape it does not admit (a rebound or
//! `mut` parameter, a parameter of an unrecognized or mixed integer width, an
//! operand that calls, casts, or reads a non-parameter name, more than one
//! changed site) keeps today's reading.

use super::{OwnerFold, Parser, Token, Value, declared_integer_range, fold_expression, tokenize};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{AstNode, NodeOrToken, SyntaxKind, SyntaxNode, ast, ast::HasName};
use std::collections::BTreeMap;

/// Macros that read their arguments without binding a name in the caller's
/// scope. Any other macro that mentions a parameter could rebind it.
const NON_BINDING_MACROS: [&str; 16] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "dbg",
    "eprint",
    "eprintln",
    "format",
    "matches",
    "panic",
    "print",
    "println",
    "unreachable",
    "vec",
];

/// The one changed operand of an owner's two versions, folded at an
/// asserted call's literal arguments.
pub(super) struct ChangedOperand {
    /// Every parameter name, in declaration order, so call arguments align.
    parameters: Vec<String>,
    /// Positions of the parameters either operand reads.
    referenced: Vec<usize>,
    /// The one declared integer type every referenced parameter shares,
    /// which is the operand's own type: its range, and whether that range is
    /// the type's exact one (see [`operand_width`]).
    range: (i128, i128),
    exact: bool,
    current: Vec<Token>,
    baseline: Vec<Token>,
}

impl ChangedOperand {
    /// Read the operand that alone separates `current` from `baseline`, two
    /// whole owner texts. `None` for every shape outside the admitted one.
    pub(super) fn read(current: &str, baseline: &str) -> Option<Self> {
        let current_parse = parse_clean_source_file(current)?;
        let baseline_parse = parse_clean_source_file(baseline)?;
        let current_fn = current_parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let baseline_fn = baseline_parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let (changed, unchanged) = changed_expressions(current_fn.syntax(), baseline_fn.syntax())?;
        // The changed operand must sit strictly inside the body: a changed
        // signature, or a whole changed body, is not one operand.
        let body = current_fn.body()?;
        if changed.syntax() == body.syntax()
            || !changed
                .syntax()
                .ancestors()
                .any(|ancestor| &ancestor == body.syntax())
        {
            return None;
        }
        let param_list = current_fn.param_list()?;
        if param_list.self_param().is_some() {
            return None;
        }
        let mut parameters = Vec::new();
        let mut widths = Vec::new();
        for param in param_list.params() {
            let ast::Pat::IdentPat(ident) = param.pat()? else {
                return None;
            };
            if ident.pat().is_some() || ident.mut_token().is_some() || ident.ref_token().is_some() {
                return None;
            }
            parameters.push(ident.name()?.text().to_string());
            widths.push(
                param
                    .ty()
                    .and_then(|ty| operand_width(&ty.syntax().text().to_string())),
            );
        }
        let current = operand_tokens(&changed)?;
        let baseline = operand_tokens(&unchanged)?;
        let referenced: Vec<usize> = parameters
            .iter()
            .enumerate()
            .filter(|(_, name)| {
                [&current, &baseline]
                    .iter()
                    .any(|tokens| tokens.iter().any(|token| token_names(token, name)))
            })
            .map(|(position, _)| position)
            .collect();
        let first = *referenced.first()?;
        let (range, exact) = widths[first]?;
        for &position in &referenced {
            if widths[position] != Some((range, exact))
                || parameter_is_rebound(current_fn.syntax(), &parameters[position])
            {
                return None;
            }
        }
        Some(Self {
            parameters,
            referenced,
            range,
            exact,
            current,
            baseline,
        })
    }

    /// Whether the two operands fold to the same integer at the call's
    /// literal `arguments`. Any argument that does not fold, or does not fit
    /// its parameter's width, is not an agreement.
    pub(super) fn agrees_at(&self, arguments: &[String]) -> bool {
        if arguments.len() != self.parameters.len() {
            return false;
        }
        let mut environment = BTreeMap::new();
        for &position in &self.referenced {
            let Some(value) = fold_expression(&arguments[position], &BTreeMap::new())
                .filter(|value| (self.range.0..=self.range.1).contains(value))
            else {
                return false;
            };
            environment.insert(self.parameters[position].clone(), value);
        }
        matches!(self.values_at(&environment), Some((changed, unchanged)) if changed == unchanged)
    }

    /// Whether the operands fold to different integers somewhere on a small
    /// input grid, so an equivalent rewrite is not reported as a reachable
    /// difference no test names.
    #[cfg(test)]
    fn differs_on_small_inputs(&self) -> bool {
        self.separating_arguments().is_some()
    }

    /// The first call, over the whole-body fold's input grids, at which the
    /// two operands fold to different integers: one value per parameter, with
    /// a parameter neither operand reads held at `0`.
    fn separating_arguments(&self) -> Option<Vec<i128>> {
        const SMALL_GRID: [i128; 8] = [0, 1, 2, 3, 5, 6, 7, 10];
        const WIDE_GRID: [i128; 16] = [
            0, 1, 2, 3, 5, 6, 7, 10, 16, 31, 64, 100, 255, 1000, 4096, 65536,
        ];
        const MAX_PARAMETERS: usize = 3;
        let count = self.referenced.len();
        if count == 0 || count > MAX_PARAMETERS {
            return None;
        }
        let grid: &[i128] = if count == 1 { &WIDE_GRID } else { &SMALL_GRID };
        let mut counters = vec![0usize; count];
        loop {
            let mut arguments = vec![0; self.parameters.len()];
            let mut environment = BTreeMap::new();
            for (&position, &counter) in self.referenced.iter().zip(&counters) {
                arguments[position] = grid[counter];
                environment.insert(self.parameters[position].clone(), grid[counter]);
            }
            if environment
                .values()
                .all(|value| (self.range.0..=self.range.1).contains(value))
                && let Some((changed, unchanged)) = self.values_at(&environment)
                && changed != unchanged
            {
                return Some(arguments);
            }
            let mut slot = 0;
            loop {
                *counters.get_mut(slot)? += 1;
                if counters[slot] < grid.len() {
                    break;
                }
                counters[slot] = 0;
                slot += 1;
            }
        }
    }

    fn values_at(&self, environment: &BTreeMap<String, i128>) -> Option<(i128, i128)> {
        Some((
            self.fold(&self.current, environment)?,
            self.fold(&self.baseline, environment)?,
        ))
    }

    /// Fold one operand in its own type: every literal and intermediate
    /// must fit the shared parameter width, as the compiled operand would.
    fn fold(&self, tokens: &[Token], environment: &BTreeMap<String, i128>) -> Option<i128> {
        let mut parser = Parser {
            tokens,
            position: 0,
            environment,
            bools: None,
            range: Some(self.range),
            literal_range: Some(self.range),
            uniform: self.exact.then_some(self.range),
            widths: None,
        };
        let value = parser.parse_expression()?;
        if parser.position != tokens.len() {
            return None;
        }
        match value {
            Value::Int(value) => Some(value),
            Value::Bool(_) => None,
        }
    }
}

/// The changed operand of an owner whose whole-body fold found no separating
/// input. When that fold does complete on both versions at the operand's
/// separating call, the owner maps the differing operands to one value there
/// (an equivalent rewrite as a whole), so nothing is read; the whole-body
/// reading's own refusal of an equivalent rewrite then stands.
pub(super) fn unfolded_operand(
    current: &str,
    baseline: &str,
    folds: Option<&(OwnerFold, OwnerFold)>,
) -> Option<ChangedOperand> {
    let operand = ChangedOperand::read(current, baseline)?;
    let separating = operand.separating_arguments()?;
    if let Some((current_fold, baseline_fold)) = folds {
        if current_fold.has_receiver()
            || baseline_fold.has_receiver()
            || current_fold.flat_parameters() != separating.len()
            || baseline_fold.flat_parameters() != separating.len()
        {
            return None;
        }
        if current_fold.at(None, &separating).is_some()
            && baseline_fold.at(None, &separating).is_some()
        {
            return None;
        }
    }
    Some(operand)
}

/// A parameter type's value range for the operand fold, and whether it is the
/// type's exact range. `usize` and `isize` are held to their 32-bit range,
/// where they compute alike on every 32- and 64-bit target: an argument or
/// intermediate outside it is not read, and the saturating methods, whose
/// result depends on the exact width, do not fold (#17347).
fn operand_width(ty: &str) -> Option<((i128, i128), bool)> {
    match ty.replace(' ', "").as_str() {
        "usize" => Some(((0, i128::from(u32::MAX)), false)),
        "isize" => Some(((i128::from(i32::MIN), i128::from(i32::MAX)), false)),
        other => declared_integer_range(other).map(|range| (range, true)),
    }
}

fn token_names(token: &Token, name: &str) -> bool {
    matches!(token, Token::Ident(ident) if ident == name)
}

fn operand_tokens(expression: &ast::Expr) -> Option<Vec<Token>> {
    let masked = crate::analysis::extract::mask_comments_and_strings(
        &expression.syntax().text().to_string(),
    );
    tokenize(&masked)
}

/// The smallest pair of expressions, one per version, outside which the two
/// function trees agree token for token (whitespace and comments aside).
/// Two or more separate changed sites are `None`.
fn changed_expressions(
    current: &SyntaxNode,
    baseline: &SyntaxNode,
) -> Option<(ast::Expr, ast::Expr)> {
    let (mut changed, mut unchanged) = divergence(current, baseline)?;
    loop {
        if let (Some(changed), Some(unchanged)) = (
            ast::Expr::cast(changed.clone()),
            ast::Expr::cast(unchanged.clone()),
        ) {
            return Some((changed, unchanged));
        }
        changed = changed.parent()?;
        unchanged = unchanged.parent()?;
    }
}

/// The one node pair at which the trees stop agreeing. `None` when they
/// agree everywhere or differ at more than one site.
fn divergence(current: &SyntaxNode, baseline: &SyntaxNode) -> Option<(SyntaxNode, SyntaxNode)> {
    if current.kind() != baseline.kind() {
        return Some((current.clone(), baseline.clone()));
    }
    let significant = |node: &SyntaxNode| {
        node.children_with_tokens()
            .filter(|element| {
                !matches!(element.kind(), SyntaxKind::WHITESPACE | SyntaxKind::COMMENT)
            })
            .collect::<Vec<_>>()
    };
    let (current_children, baseline_children) = (significant(current), significant(baseline));
    if current_children.len() != baseline_children.len() {
        return Some((current.clone(), baseline.clone()));
    }
    let mut found = None;
    for pair in current_children.iter().zip(&baseline_children) {
        let site = match pair {
            (NodeOrToken::Token(left), NodeOrToken::Token(right)) => {
                if left.kind() == right.kind() && left.text() == right.text() {
                    continue;
                }
                (current.clone(), baseline.clone())
            }
            (NodeOrToken::Node(left), NodeOrToken::Node(right)) => {
                if left.kind() == right.kind() && same_significant_text(left, right) {
                    continue;
                }
                divergence(left, right)?
            }
            _ => (current.clone(), baseline.clone()),
        };
        if found.is_some() {
            // Two separately changed children: the change is this node.
            return Some((current.clone(), baseline.clone()));
        }
        found = Some(site);
    }
    found
}

fn same_significant_text(left: &SyntaxNode, right: &SyntaxNode) -> bool {
    let tokens = |node: &SyntaxNode| {
        node.descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !matches!(token.kind(), SyntaxKind::WHITESPACE | SyntaxKind::COMMENT))
            .map(|token| (token.kind(), token.text().to_string()))
            .collect::<Vec<_>>()
    };
    tokens(left) == tokens(right)
}

/// Whether anything in the owner other than its own parameter could give
/// `name` another value where the operand reads it: a second binding of the
/// name (a `let`, a closure or match pattern, a nested function's
/// parameter), or a macro outside [`NON_BINDING_MACROS`] that mentions it.
fn parameter_is_rebound(function: &SyntaxNode, name: &str) -> bool {
    let bindings = function
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|ident| ident.name().is_some_and(|ident| ident.text() == name))
        .count();
    if bindings != 1 {
        return true;
    }
    function
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .any(|call| {
            let macro_name = call
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .map(|name_ref| name_ref.text().to_string());
            let reads_only = macro_name
                .as_deref()
                .is_some_and(|macro_name| NON_BINDING_MACROS.contains(&macro_name))
                && call.path().is_some_and(|path| path.qualifier().is_none());
            !reads_only
                && call.token_tree().is_some_and(|tree| {
                    tree.syntax()
                        .descendants_with_tokens()
                        .filter_map(|element| element.into_token())
                        .any(|token| token.kind() == SyntaxKind::IDENT && token.text() == name)
                })
        })
}

#[cfg(test)]
mod tests;
