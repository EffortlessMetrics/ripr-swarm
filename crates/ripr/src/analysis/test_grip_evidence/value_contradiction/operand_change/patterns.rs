//! #21660, #21662: what a pattern takes, and the names it binds.

use super::body_owner::plain_binding;
use super::std_values::ordering;
use super::{BTreeMap, Operand, Reading, Scope, Version, literal_value};
use ra_ap_syntax::{
    AstNode, ast,
    ast::{BinaryOp, HasName, LogicOp, RangeItem},
};

/// The names a pattern binds, with their values.
pub(super) type Bound = Vec<(String, Operand)>;

impl Reading<'_> {
    /// Whether `pattern` takes `value`, with what it binds added to `bound`.
    /// `None` for a pattern that is not read: a name in capitals may be a
    /// constant.
    pub(super) fn takes(
        &self,
        pattern: &ast::Pat,
        value: &Operand,
        bound: &mut Bound,
    ) -> Option<bool> {
        match pattern {
            ast::Pat::WildcardPat(_) | ast::Pat::RestPat(_) => Some(true),
            ast::Pat::ParenPat(inner) => self.takes(&inner.pat()?, value, bound),
            ast::Pat::RefPat(inner) => self.takes(&inner.pat()?, value, bound),
            ast::Pat::LiteralPat(pattern) => {
                let literal = literal_value(&pattern.literal()?)?;
                let literal = match (pattern.minus_token(), literal) {
                    (None, literal) => literal,
                    (Some(_), Operand::Int { value, ty }) => Operand::Int { value: -value, ty },
                    _ => return None,
                };
                Some(literal.same(value))
            }
            ast::Pat::RangePat(range) => {
                let Operand::Int { value, .. } = value else {
                    return None;
                };
                let end_of = |of: Option<ast::Pat>| match of {
                    None => Some(None),
                    Some(ast::Pat::LiteralPat(of)) => match literal_value(&of.literal()?)? {
                        Operand::Int { value, .. } if of.minus_token().is_some() => {
                            Some(Some(-value))
                        }
                        Operand::Int { value, .. } => Some(Some(value)),
                        _ => None,
                    },
                    Some(_) => None,
                };
                let is_above = end_of(range.start())?.is_none_or(|start| *value >= start);
                let is_below = match (end_of(range.end())?, range.op_kind()?) {
                    (None, _) => true,
                    (Some(end), ast::RangeOp::Inclusive) => *value <= end,
                    (Some(end), ast::RangeOp::Exclusive) => *value < end,
                };
                Some(is_above && is_below)
            }
            ast::Pat::OrPat(choices) => {
                for choice in choices.pats() {
                    let mut names = Bound::new();
                    if self.takes(&choice, value, &mut names)? {
                        bound.append(&mut names);
                        return Some(true);
                    }
                }
                Some(false)
            }
            ast::Pat::IdentPat(pattern) => {
                if pattern.syntax().text() == "None" {
                    return match value {
                        Operand::Maybe(held) => Some(held.is_none()),
                        Operand::Empty(_) => Some(true),
                        _ => None,
                    };
                }
                let name = pattern.name()?.text().to_string();
                // `ref mut` writes to the value under another name.
                if (pattern.ref_token().is_some() && pattern.mut_token().is_some())
                    || !name.starts_with(|first: char| first.is_ascii_lowercase() || first == '_')
                {
                    return None;
                }
                // A write through one name is not seen by the other.
                if value.holds_lock() {
                    return None;
                }
                bound.push((name, value.clone()));
                match pattern.pat() {
                    Some(inner) => self.takes(&inner, value, bound),
                    None => Some(true),
                }
            }
            ast::Pat::PathPat(pattern) => {
                let path = pattern.path()?.syntax().text().to_string();
                match value {
                    Operand::Path(of) if let Some(order) = ordering(of) => {
                        ordering(&path).map(|path| path == order)
                    }
                    Operand::Path(of) | Operand::Record(of, _) => {
                        self.types().is_same_variant(&path, of)
                    }
                    _ => None,
                }
            }
            ast::Pat::TupleStructPat(pattern) => {
                let path = pattern.path()?.syntax().text().to_string();
                let fields: Vec<ast::Pat> = pattern.fields().collect();
                let payload = match (path.as_str(), value) {
                    ("Some", Operand::Maybe(held)) => held.as_deref(),
                    ("Some", Operand::Empty(_)) => None,
                    ("Ok", Operand::Outcome(held)) => held.as_deref().ok(),
                    ("Err", Operand::Outcome(held)) => held.as_ref().err().map(AsRef::as_ref),
                    (_, Operand::Path(of) | Operand::Record(of, _)) => {
                        if !self.names_the_form(&path, of)? {
                            return Some(false);
                        }
                        let Operand::Record(_, held) = value else {
                            return None;
                        };
                        // By position, and only where each one is read.
                        let held = (0..held.len())
                            .map(|position| held.get(&position.to_string()))
                            .collect::<Option<Vec<_>>>()?;
                        return self.takes_each(&fields, &held, bound);
                    }
                    _ => return None,
                };
                match payload {
                    Some(held) => self.takes_each(&fields, &[held], bound),
                    None => Some(false),
                }
            }
            ast::Pat::RecordPat(pattern) => {
                let path = pattern.path()?.syntax().text().to_string();
                let (Operand::Path(of) | Operand::Record(of, _)) = value else {
                    return None;
                };
                if !self.names_the_form(&path, of)? {
                    return Some(false);
                }
                let mut takes = true;
                for field in pattern.record_pat_field_list()?.fields() {
                    let Operand::Record(_, held) = value else {
                        return None;
                    };
                    let inner = field.pat()?;
                    let name = match (field.name_ref(), &inner) {
                        (Some(name), _) => name.text().to_string(),
                        (None, ast::Pat::IdentPat(name)) => plain_binding(name)?,
                        _ => return None,
                    };
                    takes &= self.takes(&inner, held.get(&name)?, bound)?;
                }
                Some(takes)
            }
            ast::Pat::TuplePat(pattern) => {
                let Operand::List(held) = value else {
                    return None;
                };
                let held: Vec<&Operand> = held.iter().collect();
                self.takes_each(&pattern.fields().collect::<Vec<_>>(), &held, bound)
            }
            ast::Pat::SlicePat(pattern) => {
                let (Operand::Vector(held) | Operand::List(held)) = value else {
                    return None;
                };
                let held: Vec<&Operand> = held.iter().collect();
                self.takes_each(&pattern.pats().collect::<Vec<_>>(), &held, bound)
            }
            _ => None,
        }
    }

    /// Whether `path` names the variant or the struct a value was built by.
    fn names_the_form(&self, path: &str, of: &str) -> Option<bool> {
        self.types()
            .is_same_variant(path, of)
            .or_else(|| self.types().is_same_struct(path, of).then_some(true))
    }

    /// Patterns in a row, one of which may be `..`.
    fn takes_each(
        &self,
        patterns: &[ast::Pat],
        held: &[&Operand],
        bound: &mut Bound,
    ) -> Option<bool> {
        let rest = patterns
            .iter()
            .position(|pattern| matches!(pattern, ast::Pat::RestPat(_)));
        let (front, back) = match rest {
            None if patterns.len() != held.len() => return Some(false),
            None => (patterns, &patterns[patterns.len()..]),
            Some(at) => (&patterns[..at], &patterns[at + 1..]),
        };
        if front.len() + back.len() > held.len() {
            return Some(false);
        }
        // `[rest @ .., last]` binds a slice, which is not read.
        if patterns.iter().any(|pattern| {
            matches!(pattern, ast::Pat::IdentPat(name)
                if matches!(name.pat(), Some(ast::Pat::RestPat(_))))
        }) {
            return None;
        }
        let last = &held[held.len() - back.len()..];
        let mut takes = true;
        for (pattern, value) in front.iter().zip(held).chain(back.iter().zip(last)) {
            takes &= self.takes(pattern, value, bound)?;
        }
        Some(takes)
    }

    /// Whether the condition of an `if` holds, with what its `let`s bind added
    /// to `bound`.
    pub(super) fn holds(
        &self,
        condition: &ast::Expr,
        version: Version,
        scope: Scope<'_>,
        depth: usize,
        bound: &mut Bound,
    ) -> Option<bool> {
        match condition {
            ast::Expr::LetExpr(binding) => {
                let value = self.eval(&binding.expr()?, version, scope, depth + 1)?;
                self.takes(&binding.pat()?, &value, bound)
            }
            ast::Expr::BinExpr(both) if both.op_kind() == Some(BinaryOp::LogicOp(LogicOp::And)) => {
                if !self.holds(&both.lhs()?, version, scope, depth + 1, bound)? {
                    return Some(false);
                }
                if bound.is_empty() {
                    return self.holds(&both.rhs()?, version, scope, depth + 1, bound);
                }
                let names = with(scope, bound);
                self.holds(
                    &both.rhs()?,
                    version,
                    Scope::Owner(&names),
                    depth + 1,
                    bound,
                )
            }
            condition => match self.eval(condition, version, scope, depth + 1)? {
                Operand::Bool(holds) => Some(holds),
                _ => None,
            },
        }
    }

    /// The arm of a `match` that `value` takes, with what it binds.
    pub(super) fn arm_for(
        &self,
        choice: &ast::MatchExpr,
        value: &Operand,
        version: Version,
        scope: Scope<'_>,
        depth: usize,
    ) -> Option<(ast::Expr, Bound)> {
        for arm in choice.match_arm_list()?.arms() {
            let mut bound = Bound::new();
            if !self.takes(&arm.pat()?, value, &mut bound)? {
                continue;
            }
            if let Some(guard) = arm.guard() {
                let names = with(scope, &bound);
                let scope = if bound.is_empty() {
                    scope
                } else {
                    Scope::Owner(&names)
                };
                let mut inner = Bound::new();
                if !self.holds(&guard.condition()?, version, scope, depth + 1, &mut inner)? {
                    continue;
                }
                bound.append(&mut inner);
            }
            return Some((arm.expr()?, bound));
        }
        None
    }
}

/// The names of `scope` and, over them, those a pattern binds.
pub(super) fn with(scope: Scope<'_>, bound: &Bound) -> BTreeMap<String, Operand> {
    let mut names = match scope {
        Scope::Owner(names) => names.clone(),
        Scope::Test | Scope::Wrapper(..) => BTreeMap::new(),
    };
    names.extend(bound.iter().cloned());
    names
}
