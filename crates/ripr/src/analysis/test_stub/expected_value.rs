//! #8361: what the owner returns for a stub whose inputs decide the path.
//!
//! When every input that steers the owner's control flow is a value the stub
//! already wrote, and the owner returns a constant on the path those inputs
//! select, the `expected` fill-in's label names that constant, and for a
//! relational boundary also the constant the owner returns with the changed
//! operator's neighbor (`>` as `>=`). The stub never writes either as the
//! expected value. If both operators give the same known result the producer
//! refuses this input; otherwise the changed code may be the bug, so which one is intended
//! stays the developer's choice, and the stub still stops at that `todo!()`.
//!
//! The evaluation is deliberately small and fail-closed. The owner has no
//! receiver, type generics, `async`, attributes or `mut` parameter type, and
//! no `let`, assignment, closure, macro or nested item in its body, which is
//! walked statement by statement:
//!
//! - `if COND { .. }` statements, with or without `else`, blocks and
//!   `return EXPR;`; a statement-position block whose tail is not a `return`
//!   discards its value and refuses, as does any statement with an attribute
//!   or of any other kind;
//! - the tail may be a constant, an `if`/`else` chain, a block, or a `match`
//!   on a parameter whose arms up to the taken one are literal, unit-variant
//!   or `_` patterns without guards or attributes;
//! - a condition compares a parameter with an integer, bool, char or string
//!   literal (`<`, `<=`, `>`, `>=`, `==`, `!=`), possibly combined with `&&`,
//!   `||`, `!` and parentheses;
//! - a constant is a literal, a unit variant of a file-local enum (only in an
//!   inline test module), `None`, a tuple of constants, `Some`/`Ok`/`Err` of
//!   one constant, a parameter the stub wrote, or integer arithmetic on
//!   written parameters whose type an operand shows (#17454, see
//!   `arithmetic`), named by its value. A file that redeclares,
//!   imports or renames `Some`, `Ok`, `Err` or `None` by name refuses.
//!
//! Anything else keeps the labelled `todo!()`.

use super::super::seams::RepoSeam;
use super::super::syntax::fn_signature::OwnerSignature;
use super::super::syntax::parse_clean_source_file;
use super::is_integer_type;
use super::length_inputs::root_constant;
use super::match_inputs::{full_use_path, mentions, parse_integer, unit_variants, unraw};
use super::separating::type_range;
use ra_ap_syntax::ast::{self, HasArgList, HasAttrs, HasGenericArgs, HasName};
use ra_ap_syntax::{AstNode, SourceFile, SyntaxKind, TextRange, TextSize};

/// A value an input or a pattern names.
#[derive(Clone, PartialEq)]
enum Val {
    Int(i128),
    Bool(bool),
    /// A char or string literal without escapes, by its text.
    Text(String),
    /// A unit variant of a file-local enum, by its `Type::Variant` text.
    Variant(String),
}

struct Context<'a> {
    file: &'a SourceFile,
    /// The integer parameters with their type's range, and the owner, for
    /// comparing two results.
    owner: Option<(&'a ast::Fn, &'a OwnerSignature)>,
    /// `(parameter, written text, value)` for each input the stub wrote.
    inputs: Vec<(String, String, Option<Val>)>,
    allow_paths: bool,
    /// The changed comparison, evaluated with its neighbor operator
    /// (`>` as `>=`) when set.
    flip: Option<TextRange>,
    /// #20277: also decide [`TEXT_METHODS`] on a written string parameter.
    /// Only a caller that has checked the parameter is declared `&str` sets
    /// it, since another type may define its own method of that name.
    text_methods: bool,
    /// The changed comparison, evaluated as its opposite when set.
    negate: Option<TextRange>,
    /// The changed comparison, when two results are being compared. A returned
    /// expression that is no constant then still has a name to compare by:
    /// its value when it is a condition or integer arithmetic on written
    /// inputs, else its place in the source if it does not read the comparison.
    compares: Option<TextRange>,
}

/// What is known about the condition the changed comparison replaced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Replaced<'a> {
    Unknown,
    /// It differs from the changed one on the changed one's own boundary.
    AtBoundary,
    /// It differs at the written inputs; the text names it in a label.
    By(&'a str),
}

/// The `str` methods [`condition_value_with_text_methods`] decides.
pub(in crate::analysis) const TEXT_METHODS: &[&str] =
    &["starts_with", "ends_with", "contains", "is_empty"];

/// What the owner returns for the stub's inputs, for the label of the
/// `expected` fill-in.
#[derive(Debug, PartialEq)]
pub(super) struct ExpectedHint {
    /// The constant the changed code returns.
    pub(super) changed: String,
    /// `(alternative, constant)`: what the owner returns with the changed
    /// comparison's operator replaced by its neighbor (``with `>` ``), for a
    /// relational boundary, or with the condition the change replaced.
    pub(super) neighbor: Option<(String, String)>,
}

impl ExpectedHint {
    /// Equality is established only when both evaluations yield a value.
    /// Integer spellings can differ between a derived input and a literal,
    /// also inside a tuple or wrapper (`Some(0x78_u32)` is `Some(120)`).
    pub(super) fn same_boundary_output(&self) -> bool {
        self.neighbor.as_ref().is_some_and(|(_, value)| {
            self.changed == *value
                || integer_spellings_normalized(&self.changed)
                    .zip(integer_spellings_normalized(value))
                    .is_some_and(|(changed, neighbor)| changed == neighbor)
        })
    }
}

/// `text` with every integer literal token spelled as its decimal value, so
/// two constant texts that differ only in literal spelling compare equal. A
/// token is a run of identifier characters that starts with a digit and is
/// not part of a longer identifier; one `parse_integer` cannot read stays as
/// written. String and char literal contents are copied as written: digits
/// inside quotes are content, not integers, so `"0x78"` and `"120"` stay
/// different while `(0x78, "same")` equals `(120, "same")` and `(0x78, 'a')`
/// equals `(120, 'a')`. A lifetime's apostrophe is copied alone. Text this
/// scan cannot delimit safely (a raw string, an unterminated literal) is not
/// normalized at all and compares only exactly; the raw-string prefix is
/// recognised only outside quoted text, so `"bar"` is an ordinary string.
pub(super) fn integer_spellings_normalized(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    let mut previous_is_ident = false;
    while let Some((start, ch)) = chars.next() {
        if ch == '"' {
            // A raw string (`r"…"`, `r#"…"#`, `br"…"`) has no escapes and may
            // contain bare quotes: it can't be delimited here.
            if out.ends_with(['r', '#']) {
                return None;
            }
            out.push(ch);
            let mut closed = false;
            while let Some((_, inner)) = chars.next() {
                out.push(inner);
                if inner == '\\' {
                    out.push(chars.next()?.1);
                } else if inner == '"' {
                    closed = true;
                    break;
                }
            }
            if !closed {
                return None;
            }
            previous_is_ident = false;
            continue;
        }
        if ch == '\'' {
            out.push(ch);
            let mut ahead = text[start + ch.len_utf8()..].chars();
            let first = ahead.next();
            if first == Some('\\') {
                // Escaped char literal: copy through the closing quote.
                let mut closed = false;
                chars.next();
                out.push('\\');
                out.push(chars.next()?.1);
                for (_, inner) in chars.by_ref() {
                    out.push(inner);
                    if inner == '\'' {
                        closed = true;
                        break;
                    }
                }
                if !closed {
                    return None;
                }
            } else if first.is_some() && ahead.next() == Some('\'') {
                // Plain char literal `'x'`: copy it whole.
                out.push(chars.next()?.1);
                out.push(chars.next()?.1);
            }
            // Otherwise a lifetime: its name starts with a letter, which the
            // identifier rule below copies as written.
            previous_is_ident = false;
            continue;
        }
        if ch.is_ascii_digit() && !previous_is_ident {
            let mut end = start + ch.len_utf8();
            while let Some(&(index, next)) = chars.peek() {
                if crate::analysis::is_name_letter(next) || next == '_' {
                    end = index + next.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            let token = &text[start..end];
            match parse_integer(token) {
                Some(value) => out.push_str(&value.to_string()),
                None => out.push_str(token),
            }
            previous_is_ident = true;
            continue;
        }
        previous_is_ident = crate::analysis::is_name_letter(ch) || ch == '_';
        out.push(ch);
    }
    Some(out)
}

/// What a statement does to the walk.
enum Flow {
    /// The owner returns this constant.
    Return(String),
    /// Control continues with the next statement.
    Next,
}

/// The constant the owner returns for `inputs` (`(binding, value text)`),
/// and for a relational boundary what it returns with the neighbor
/// operator, or `None` when the path or the value is not decided.
///
/// `old` says that `inputs` were chosen so that the changed comparison and
/// the condition it replaced differ (#21814). The old result is then the
/// owner's with the changed comparison negated. The two results are compared
/// even where neither is a constant: a path that never reads the comparison
/// ends at the same expression both times.
pub(super) fn expected_value(
    seam: &RepoSeam,
    signature: &OwnerSignature,
    source: &str,
    inputs: &[(String, String)],
    allow_paths: bool,
    old: Replaced<'_>,
) -> Option<ExpectedHint> {
    // Two results are compared for any owner; a constant is named for a free
    // function only.
    let named = signature.receiver.is_none() && !signature.has_type_generics && !signature.is_async;
    if !named && old == Replaced::Unknown {
        return None;
    }
    // Predicate seams are measured in the same CRLF/BOM-normalized source
    // as the index. Keep placement in file bytes, but look up the comparison
    // in the coordinate space that produced its offset.
    let indexed;
    let source = if seam.kind() == super::SeamKind::PredicateBoundary {
        indexed = crate::analysis::facts::rust_source_text(source.as_bytes());
        indexed.text.as_ref()
    } else {
        source
    };
    let parse = parse_clean_source_file(source)?;
    let file = parse.tree();
    let offset = TextSize::try_from(seam.byte_offset()).ok()?;
    let owner = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| function.syntax().text_range().contains(offset))
        .max_by_key(|function| function.syntax().text_range().start())?;
    if owner.name()?.text() != signature.name.as_str() || owner.attrs().next().is_some() {
        return None;
    }
    // Every parameter is a plain, immutable binding of a non-`&mut` type.
    for param in owner.param_list()?.params() {
        let ast::Pat::IdentPat(ident) = param.pat()? else {
            return None;
        };
        if ident.mut_token().is_some() || ident.ref_token().is_some() || ident.pat().is_some() {
            return None;
        }
        let ty = param.ty()?;
        let mutable = ty
            .syntax()
            .descendants_with_tokens()
            .any(|element| element.kind() == SyntaxKind::MUT_KW);
        if mutable {
            return None;
        }
    }
    let body = owner.body()?;
    // A binding, assignment, closure or macro anywhere in the body could
    // change what a parameter or path names on the evaluated path, and an
    // attribute anywhere (`#[cfg]` on a statement, arm or tuple field) can
    // remove code the evaluator would otherwise count.
    let disturbs = body.syntax().descendants().any(|node| {
        matches!(
            node.kind(),
            SyntaxKind::ATTR
                | SyntaxKind::LET_STMT
                | SyntaxKind::MACRO_CALL
                | SyntaxKind::CLOSURE_EXPR
                | SyntaxKind::FN
                | SyntaxKind::CONST
                | SyntaxKind::STATIC
        ) || ast::BinExpr::cast(node.clone())
            .is_some_and(|bin| matches!(bin.op_kind(), Some(ast::BinaryOp::Assignment { .. })))
    });
    if disturbs {
        return None;
    }
    // `Some`, `Ok`, `Err` and `None` keep their prelude meaning.
    let prelude_shadowed = ["Some", "Ok", "Err", "None"].iter().any(|name| {
        file.syntax().descendants().any(|node| {
            matches!(
                node.kind(),
                SyntaxKind::USE_TREE
                    | SyntaxKind::RENAME
                    | SyntaxKind::MACRO_RULES
                    | SyntaxKind::MACRO_DEF
            ) && mentions(&node, name)
                || (ast::Item::can_cast(node.kind()) || ast::Variant::can_cast(node.kind()))
                    && node
                        .children()
                        .find_map(ast::Name::cast)
                        .is_some_and(|n| unraw(n.text()) == *name)
        })
    });
    // A glob import from elsewhere could bring in a `None` or `Some` the
    // file does not declare. Only `self::*`, and `super::*` inside an inline
    // module (whose parent is this file), stay in view; a file-root
    // `super::*` reaches the parent file, which is not read here.
    let foreign_glob = file
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .any(|tree| {
            tree.star_token().is_some() && {
                let full = full_use_path(&tree);
                let inline = tree
                    .syntax()
                    .ancestors()
                    .any(|node| node.kind() == SyntaxKind::MODULE);
                !(full.len() == 2
                    && full
                        .first()
                        .is_some_and(|first| first == "self" || first == "super" && inline))
            }
        });
    if prelude_shadowed || foreign_glob {
        return None;
    }
    let mut context = Context {
        file: &file,
        owner: Some((&owner, signature)),
        inputs: inputs
            .iter()
            .map(|(name, text)| (name.clone(), text.clone(), input_value(text, &file)))
            .collect(),
        allow_paths,
        flip: None,
        text_methods: false,
        negate: None,
        compares: None,
    };
    let own = match old {
        Replaced::Unknown => None,
        Replaced::AtBoundary | Replaced::By(_) => {
            seam_comparison(body.syntax(), seam, offset).map(|own| own.syntax().text_range())
        }
    };
    if let Some(own) = own {
        context.compares = Some(own);
        let list = body.stmt_list()?;
        let now = context.block(&list, true);
        context.negate = Some(own);
        let before = context.block(&list, true);
        context.negate = None;
        context.compares = None;
        if let (Some(Flow::Return(now)), Some(Flow::Return(before))) = (now, before) {
            let hint = ExpectedHint {
                changed: now,
                neighbor: Some((String::new(), before)),
            };
            if hint.same_boundary_output() {
                return Some(hint);
            }
        }
    }
    if !named {
        return None;
    }
    let changed = match context.block(&body.stmt_list()?, true)? {
        Flow::Return(value) => value,
        Flow::Next => return None,
    };
    if let Replaced::By(old) = old {
        context.negate = Some(own?);
        let neighbor = match context.block(&body.stmt_list()?, true)? {
            Flow::Return(value) => Some((old.to_string(), value)),
            Flow::Next => None,
        };
        return Some(ExpectedHint { changed, neighbor });
    }
    // The innermost relational comparison at the seam, if any.
    let boundary = body
        .syntax()
        .descendants()
        .filter_map(ast::BinExpr::cast)
        .filter(|bin| bin.syntax().text_range().contains(offset))
        .filter(|bin| {
            matches!(
                bin.op_kind(),
                Some(ast::BinaryOp::CmpOp(ast::CmpOp::Ord { .. }))
            )
        })
        .max_by_key(|bin| bin.syntax().text_range().start());
    let neighbor = boundary.and_then(|bin| {
        let Some(ast::BinaryOp::CmpOp(ast::CmpOp::Ord { ordering, strict })) = bin.op_kind() else {
            return None;
        };
        context.flip = Some(bin.syntax().text_range());
        let value = match context.block(&body.stmt_list()?, true)? {
            Flow::Return(value) => value,
            Flow::Next => return None,
        };
        Some((format!("with `{}`", operator(ordering, !strict)), value))
    });
    Some(ExpectedHint { changed, neighbor })
}

/// What the other operands of the changed comparison's `&&`/`||` do with the
/// inputs chosen for the comparison alone (#21814).
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Siblings {
    /// They leave the answer to the comparison, or to an input that is open.
    Leave,
    /// One of them reads a chosen input in a way ripr cannot evaluate.
    Unread,
    /// One of them decides the whole condition, whatever the comparison says.
    Decide,
}

/// How the operands beside the seam's comparison read `inputs`.
pub(super) fn siblings(
    seam: &RepoSeam,
    signature: &OwnerSignature,
    source: &str,
    inputs: &[(String, String)],
) -> Siblings {
    read_siblings(seam, signature, source, inputs).unwrap_or(Siblings::Leave)
}

/// The seam's own comparison under `within`. It starts at the seam's offset;
/// an enclosing comparison may start there too, so the one the seam's text
/// ends with is the seam's.
fn seam_comparison(
    within: &ra_ap_syntax::SyntaxNode,
    seam: &RepoSeam,
    offset: TextSize,
) -> Option<ast::BinExpr> {
    let changed_text = one_spaced(seam.expression());
    within
        .descendants()
        .filter_map(ast::BinExpr::cast)
        .filter(|bin| bin.syntax().text_range().contains(offset))
        .filter(|bin| {
            matches!(bin.op_kind(), Some(ast::BinaryOp::CmpOp(_)))
                && changed_text.ends_with(&one_spaced(&bin.syntax().text().to_string()))
        })
        .max_by_key(|bin| bin.syntax().text_range().len())
}

/// The seam's own condition in the parsed file: the widest expression at its
/// offset that its text ends with (the text may start with `if`).
pub(super) fn seam_node(file: &SourceFile, seam: &RepoSeam) -> Option<ra_ap_syntax::SyntaxNode> {
    let offset = TextSize::try_from(seam.byte_offset()).ok()?;
    let seam_text = one_spaced(seam.expression());
    file.syntax()
        .descendants()
        .filter(|node| ast::Expr::can_cast(node.kind()) && node.text_range().contains(offset))
        .filter(|node| seam_text.ends_with(&one_spaced(&node.text().to_string())))
        .max_by_key(|node| node.text_range().len())
}

/// Whether the seam's condition is one part of a longer `&&`/`||` condition,
/// and whether it holds such an operator itself.
pub(super) fn logical_extent(seam: &RepoSeam, source: &str) -> Option<(bool, bool)> {
    let indexed = crate::analysis::facts::rust_source_text(source.as_bytes());
    let file = parse_clean_source_file(indexed.text.as_ref())?.tree();
    let is_logical = |node: ra_ap_syntax::SyntaxNode| {
        ast::BinExpr::cast(node)
            .is_some_and(|bin| matches!(bin.op_kind(), Some(ast::BinaryOp::LogicOp(_))))
    };
    let own = seam_node(&file, seam)?;
    let is_part = own
        .ancestors()
        .skip(1)
        .find(|node| {
            !ast::ParenExpr::can_cast(node.kind()) && !ast::PrefixExpr::can_cast(node.kind())
        })
        .is_some_and(is_logical);
    Some((is_part, own.descendants().any(is_logical)))
}

fn read_siblings(
    seam: &RepoSeam,
    signature: &OwnerSignature,
    source: &str,
    inputs: &[(String, String)],
) -> Option<Siblings> {
    let indexed = crate::analysis::facts::rust_source_text(source.as_bytes());
    let file = parse_clean_source_file(indexed.text.as_ref())?.tree();
    let offset = TextSize::try_from(seam.byte_offset()).ok()?;
    let owner = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| function.syntax().text_range().contains(offset))
        .max_by_key(|function| function.syntax().text_range().start())?;
    let own = seam_comparison(owner.syntax(), seam, offset)?;
    let context = Context {
        file: &file,
        owner: Some((&owner, signature)),
        inputs: inputs
            .iter()
            .map(|(name, text)| (name.clone(), text.clone(), input_value(text, &file)))
            .collect(),
        allow_paths: false,
        flip: None,
        text_methods: false,
        negate: None,
        compares: Some(own.syntax().text_range()),
    };
    let mut effect = Siblings::Leave;
    let mut child = own.syntax().clone();
    while let Some(parent) = child.parent() {
        if let Some(bin) = ast::BinExpr::cast(parent.clone()) {
            let ast::BinaryOp::LogicOp(op) = bin.op_kind()? else {
                break;
            };
            let sibling = [bin.lhs()?, bin.rhs()?]
                .into_iter()
                .find(|side| *side.syntax() != child)?;
            // The comparison counts only where `&& sibling` holds, or where
            // `|| sibling` does not.
            effect = effect.max(context.reaches(&sibling, op == ast::LogicOp::And));
        } else if !ast::ParenExpr::can_cast(parent.kind())
            && !ast::PrefixExpr::can_cast(parent.kind())
        {
            break;
        }
        child = parent;
    }
    Some(effect)
}

/// A path condition's value for `inputs` (`(binding, value text)`), when
/// the evaluator decides it: comparisons of written parameters and literals
/// combined with `&&`, `||`, `!` and parentheses.
pub(super) fn condition_value(
    file: &SourceFile,
    condition: &ast::Expr,
    inputs: &[(String, String)],
) -> Option<bool> {
    let context = Context {
        file,
        owner: None,
        inputs: inputs
            .iter()
            .map(|(name, text)| (name.clone(), text.clone(), input_value(text, file)))
            .collect(),
        allow_paths: false,
        flip: None,
        text_methods: false,
        negate: None,
        compares: None,
    };
    context.condition(condition)
}

/// [`condition_value`] that also decides `starts_with`, `ends_with` and
/// `contains` with one plain char or string literal argument, and
/// `is_empty()`, called on a parameter fed a plain string literal. The
/// caller must have established that each such parameter is declared `&str`.
pub(in crate::analysis) fn condition_value_with_text_methods(
    file: &SourceFile,
    condition: &ast::Expr,
    inputs: &[(String, String)],
) -> Option<bool> {
    let context = Context {
        file,
        owner: None,
        inputs: inputs
            .iter()
            .map(|(name, text)| (name.clone(), text.clone(), input_value(text, file)))
            .collect(),
        allow_paths: false,
        flip: None,
        text_methods: true,
        negate: None,
        compares: None,
    };
    context.condition(condition)
}

fn one_spaced(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn operator(ordering: ast::Ordering, strict: bool) -> &'static str {
    match (ordering, strict) {
        (ast::Ordering::Less, true) => "<",
        (ast::Ordering::Less, false) => "<=",
        (ast::Ordering::Greater, true) => ">",
        (ast::Ordering::Greater, false) => ">=",
    }
}

impl Context<'_> {
    /// A block's flow. `value` says whether the block's tail is the value
    /// the owner returns (the body, or a branch in tail position); in a
    /// statement position only a `return` tail returns, and any other tail
    /// value is discarded, so it refuses.
    fn block(&self, list: &ast::StmtList, value: bool) -> Option<Flow> {
        if list.attrs().next().is_some() {
            return None;
        }
        for statement in list.statements() {
            let ast::Stmt::ExprStmt(statement) = statement else {
                return None;
            };
            let expr = statement.expr()?;
            if has_attrs(&expr) {
                return None;
            }
            if let Flow::Return(value) = self.statement(&expr)? {
                return Some(Flow::Return(value));
            }
        }
        match list.tail_expr() {
            Some(tail) if has_attrs(&tail) => None,
            Some(ast::Expr::ReturnExpr(ret)) => self.result(&ret.expr()?).map(Flow::Return),
            Some(tail) if value => self.tail(&tail).map(Flow::Return),
            Some(_) => None,
            None => Some(Flow::Next),
        }
    }

    /// An expression statement: an `if` or a `return`.
    fn statement(&self, expr: &ast::Expr) -> Option<Flow> {
        match expr {
            ast::Expr::IfExpr(if_expr) => self.if_flow(if_expr, false),
            ast::Expr::ReturnExpr(ret) => self.result(&ret.expr()?).map(Flow::Return),
            ast::Expr::BlockExpr(block) if block.modifier().is_none() => {
                self.block(&block.stmt_list()?, false)
            }
            _ => None,
        }
    }

    fn if_flow(&self, if_expr: &ast::IfExpr, value: bool) -> Option<Flow> {
        if if_expr.attrs().next().is_some() {
            return None;
        }
        let then = if_expr.then_branch()?;
        if self.condition(&if_expr.condition()?)? {
            return self.block(&then.stmt_list()?, value);
        }
        match if_expr.else_branch() {
            None => Some(Flow::Next),
            Some(ast::ElseBranch::Block(block)) => self.block(&block.stmt_list()?, value),
            Some(ast::ElseBranch::IfExpr(nested)) => self.if_flow(&nested, value),
        }
    }

    /// The constant a tail expression evaluates to.
    fn tail(&self, expr: &ast::Expr) -> Option<String> {
        match expr {
            ast::Expr::IfExpr(if_expr) => match self.if_flow(if_expr, true)? {
                Flow::Return(value) => Some(value),
                Flow::Next => None,
            },
            ast::Expr::BlockExpr(block) if block.modifier().is_none() => {
                match self.block(&block.stmt_list()?, true)? {
                    Flow::Return(value) => Some(value),
                    Flow::Next => None,
                }
            }
            ast::Expr::MatchExpr(match_expr) => self.match_value(match_expr),
            ast::Expr::ReturnExpr(ret) => self.result(&ret.expr()?),
            ast::Expr::ParenExpr(paren) => self.tail(&paren.expr()?),
            other => self.result(other),
        }
    }

    /// The arm a `match` on a written parameter takes, evaluated.
    fn match_value(&self, match_expr: &ast::MatchExpr) -> Option<String> {
        let scrutinee = self.param_value(&match_expr.expr()?)?;
        for arm in match_expr.match_arm_list()?.arms() {
            if arm.guard().is_some() || arm.attrs().next().is_some() {
                return None;
            }
            let pat = arm.pat()?;
            if self.pattern_matches(&pat, &scrutinee)? {
                return self.tail(&arm.expr()?);
            }
        }
        None
    }

    /// Whether `pat` matches `value`; `None` when not decided.
    fn pattern_matches(&self, pat: &ast::Pat, value: &Val) -> Option<bool> {
        match pat {
            ast::Pat::OrPat(or) => {
                for alternative in or.pats() {
                    if self.pattern_matches(&alternative, value)? {
                        return Some(true);
                    }
                }
                Some(false)
            }
            ast::Pat::WildcardPat(_) => Some(true),
            ast::Pat::LiteralPat(_) | ast::Pat::PathPat(_) => {
                let theirs = pattern_value(pat, self.file)?;
                pattern_same(&theirs, value)
            }
            _ => None,
        }
    }

    /// Whether `expr` can be `wanted` with the written inputs: `Decide` when it
    /// cannot. Each operand is read by itself, so an open one hides no other.
    fn reaches(&self, expr: &ast::Expr, wanted: bool) -> Siblings {
        let parts = || match expr {
            ast::Expr::ParenExpr(paren) => Some(self.reaches(&paren.expr()?, wanted)),
            ast::Expr::PrefixExpr(prefix) if prefix.op_kind()? == ast::UnaryOp::Not => {
                Some(self.reaches(&prefix.expr()?, !wanted))
            }
            ast::Expr::BinExpr(bin) => {
                let ast::BinaryOp::LogicOp(op) = bin.op_kind()? else {
                    return None;
                };
                let left = self.reaches(&bin.lhs()?, wanted);
                let right = self.reaches(&bin.rhs()?, wanted);
                // `a && b` is true only with both, and false with either.
                Some(if (op == ast::LogicOp::And) == wanted {
                    left.max(right)
                } else {
                    left.min(right)
                })
            }
            _ => None,
        };
        parts().unwrap_or_else(|| match self.condition(expr) {
            Some(value) if value == wanted => Siblings::Leave,
            Some(_) => Siblings::Decide,
            None => self.unread(expr),
        })
    }

    /// An operand ripr cannot evaluate: an input still open may satisfy it.
    fn unread(&self, expr: &ast::Expr) -> Siblings {
        let written = |name: &str| {
            self.inputs
                .iter()
                .any(|(input, _, _)| unraw(input) == unraw(name))
        };
        let open = self.owner.is_some_and(|(_, signature)| {
            signature
                .params
                .iter()
                .filter_map(|param| param.name.as_deref())
                .any(|name| !written(name) && mentions(expr.syntax(), name))
        });
        let mut names = self.inputs.iter().map(|(name, _, _)| name.as_str());
        // A local may hold an input: `let n = s.len();`.
        let body = self.owner.and_then(|(owner, _)| owner.body());
        let reads = names.any(|name| mentions(expr.syntax(), name))
            || body.is_some_and(|body| {
                let mut locals = body.syntax().descendants().filter_map(ast::Name::cast);
                locals.any(|local| mentions(expr.syntax(), local.text()))
            });
        if reads && !open {
            Siblings::Unread
        } else {
            Siblings::Leave
        }
    }

    /// The length of a string the stub writes: its bytes, or its characters
    /// for `chars().count()`.
    fn written_length(&self, call: &ast::MethodCallExpr) -> Option<i128> {
        self.compares?;
        let plain = |call: &ast::MethodCallExpr| {
            let no_arguments = call.arg_list()?.args().next().is_none();
            (no_arguments && call.generic_arg_list().is_none())
                .then(|| Some((call.receiver()?, call.name_ref()?.text().to_string())))?
        };
        let (mut receiver, method) = plain(call)?;
        let chars = method == "count";
        if chars {
            let ast::Expr::MethodCallExpr(inner) = receiver else {
                return None;
            };
            let (inner, view) = plain(&inner)?;
            if view != "chars" {
                return None;
            }
            receiver = inner;
        } else if !matches!(method.as_str(), "len" | "is_empty") {
            return None;
        }
        let Val::Text(text) = self.param_value(&receiver)? else {
            return None;
        };
        let text = text.strip_prefix('"')?.strip_suffix('"')?;
        let length = if chars {
            text.chars().count()
        } else {
            text.len()
        };
        i128::try_from(length).ok()
    }

    fn condition(&self, expr: &ast::Expr) -> Option<bool> {
        match expr {
            ast::Expr::ParenExpr(paren) => self.condition(&paren.expr()?),
            ast::Expr::PrefixExpr(prefix) => {
                if prefix.op_kind()? != ast::UnaryOp::Not {
                    return None;
                }
                self.condition(&prefix.expr()?).map(|value| !value)
            }
            ast::Expr::Literal(_) | ast::Expr::PathExpr(_) => match self.operand(expr)? {
                Val::Bool(value) => Some(value),
                _ => None,
            },
            ast::Expr::MethodCallExpr(call) if self.text_methods => self.text_method(call),
            ast::Expr::MethodCallExpr(call) if call.name_ref()?.text() == "is_empty" => {
                self.written_length(call).map(|length| length == 0)
            }
            ast::Expr::BinExpr(bin) => {
                let (lhs, rhs) = (bin.lhs()?, bin.rhs()?);
                match bin.op_kind()? {
                    ast::BinaryOp::LogicOp(ast::LogicOp::And) => {
                        Some(self.condition(&lhs)? && self.condition(&rhs)?)
                    }
                    ast::BinaryOp::LogicOp(ast::LogicOp::Or) => {
                        Some(self.condition(&lhs)? || self.condition(&rhs)?)
                    }
                    ast::BinaryOp::CmpOp(op) => {
                        let op = match op {
                            ast::CmpOp::Ord { ordering, strict }
                                if self.flip == Some(bin.syntax().text_range()) =>
                            {
                                ast::CmpOp::Ord {
                                    ordering,
                                    strict: !strict,
                                }
                            }
                            other => other,
                        };
                        let holds = compare(op, &self.operand(&lhs)?, &self.operand(&rhs)?)?;
                        Some(holds != (self.negate == Some(bin.syntax().text_range())))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// A literal or a written parameter, as a value.
    fn operand(&self, expr: &ast::Expr) -> Option<Val> {
        match expr {
            ast::Expr::ParenExpr(paren) => self.operand(&paren.expr()?),
            ast::Expr::Literal(_) => literal_value(&expr.syntax().text().to_string(), expr),
            ast::Expr::PathExpr(_) => self.param_value(expr),
            ast::Expr::MethodCallExpr(call) if call.name_ref()?.text() != "is_empty" => {
                self.written_length(call).map(Val::Int)
            }
            ast::Expr::PrefixExpr(prefix) if prefix.op_kind()? == ast::UnaryOp::Neg => {
                let ast::Expr::Literal(_) = prefix.expr()? else {
                    return None;
                };
                match self.operand(&prefix.expr()?)? {
                    Val::Int(value) => Some(Val::Int(-value)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// #20277: a [`TEXT_METHODS`] call on a parameter fed a plain string
    /// literal, with a plain char or string literal argument.
    fn text_method(&self, call: &ast::MethodCallExpr) -> Option<bool> {
        if ast::HasGenericArgs::generic_arg_list(call).is_some() {
            return None;
        }
        let Val::Text(receiver) = self.param_value(&call.receiver()?)? else {
            return None;
        };
        let haystack = receiver.strip_prefix('"')?.strip_suffix('"')?;
        let method = call.name_ref()?.text().to_string();
        let arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
        match (method.as_str(), arguments.as_slice()) {
            ("is_empty", []) => Some(haystack.is_empty()),
            ("starts_with" | "ends_with" | "contains", [argument]) => {
                let Val::Text(pattern) =
                    literal_value(&argument.syntax().text().to_string(), argument)?
                else {
                    return None;
                };
                let needle = pattern
                    .strip_prefix('"')
                    .and_then(|rest| rest.strip_suffix('"'))
                    .or_else(|| {
                        pattern
                            .strip_prefix('\'')
                            .and_then(|rest| rest.strip_suffix('\''))
                            .filter(|ch| ch.chars().count() == 1)
                    })?;
                Some(match method.as_str() {
                    "starts_with" => haystack.starts_with(needle),
                    "ends_with" => haystack.ends_with(needle),
                    _ => haystack.contains(needle),
                })
            }
            _ => None,
        }
    }

    /// The value of a written parameter named by a bare path.
    fn param_value(&self, expr: &ast::Expr) -> Option<Val> {
        let name = self.param_name(expr)?;
        let input = self
            .inputs
            .iter()
            .find(|(input, _, _)| unraw(input) == unraw(&name));
        match input {
            Some((_, text, value)) => value
                .clone()
                .or_else(|| self.named_constant(text).map(Val::Int)),
            None if self.is_parameter(&name) => None,
            None => self.named_constant(&name).map(Val::Int),
        }
    }

    fn is_parameter(&self, name: &str) -> bool {
        self.owner.is_some_and(|(_, signature)| {
            signature
                .params
                .iter()
                .any(|param| param.name.as_deref().map(unraw) == Some(unraw(name)))
        })
    }

    fn param_name(&self, expr: &ast::Expr) -> Option<String> {
        let ast::Expr::PathExpr(path) = expr else {
            return None;
        };
        let path = path.path()?;
        if path.qualifier().is_some() {
            return None;
        }
        Some(path.segment()?.name_ref()?.text().to_string())
    }

    /// The text that stands for a returned expression.
    fn result(&self, expr: &ast::Expr) -> Option<String> {
        let Some(comparison) = self.compares else {
            return self.constant(expr);
        };
        if let Some(value) = self.condition(expr) {
            return Some(value.to_string());
        }
        if let Some((value, _)) = self.arithmetic(expr) {
            return Some(value.to_string());
        }
        if let Some(constant) = self.constant(expr) {
            return Some(constant);
        }
        // A call back into the owner reads the comparison again.
        let (owner, _) = self.owner?;
        if mentions(expr.syntax(), owner.name()?.text()) {
            return None;
        }
        let range = expr.syntax().text_range();
        (!range.contains_range(comparison)).then(|| format!("the expression at {range:?}"))
    }

    /// Integer arithmetic on literals, constants and written parameters, with
    /// the range of its type when an operand shows it. `None` where a step
    /// leaves that range: the code panics or wraps there.
    fn arithmetic(&self, expr: &ast::Expr) -> Option<(i128, Option<(i128, i128)>)> {
        let within = |value: i128, range: Option<(i128, i128)>| {
            range
                .is_none_or(|(low, high)| (low..=high).contains(&value))
                .then_some((value, range))
        };
        match expr {
            ast::Expr::ParenExpr(paren) => self.arithmetic(&paren.expr()?),
            ast::Expr::PrefixExpr(prefix) if prefix.op_kind()? == ast::UnaryOp::Neg => {
                let (value, range) = self.arithmetic(&prefix.expr()?)?;
                within(value.checked_neg()?, range)
            }
            ast::Expr::CastExpr(cast) => {
                let (value, _) = self.arithmetic(&cast.expr()?)?;
                let ty = cast.ty()?.syntax().text().to_string();
                is_integer_type(&ty)
                    .then(|| within(value, Some(type_range(&ty))))
                    .flatten()
            }
            ast::Expr::BinExpr(bin) => {
                let ast::BinaryOp::ArithOp(op) = bin.op_kind()? else {
                    return None;
                };
                let (lhs, left) = self.arithmetic(&bin.lhs()?)?;
                let (rhs, right) = self.arithmetic(&bin.rhs()?)?;
                let range = left.or(right);
                let value = match op {
                    ast::ArithOp::Add => lhs.checked_add(rhs),
                    ast::ArithOp::Sub => lhs.checked_sub(rhs),
                    ast::ArithOp::Mul => lhs.checked_mul(rhs),
                    ast::ArithOp::Div => lhs.checked_div(rhs),
                    ast::ArithOp::Rem => {
                        // `MIN % -1` panics like `MIN / -1`: the quotient
                        // leaves the type although the remainder is 0.
                        within(lhs.checked_div(rhs)?, range)?;
                        lhs.checked_rem(rhs)
                    }
                    _ => None,
                };
                within(value?, range)
            }
            _ => {
                let Val::Int(value) = self.operand(expr)? else {
                    return None;
                };
                let length = matches!(expr, ast::Expr::MethodCallExpr(_));
                let range = self.param_name(expr).and_then(|name| {
                    let (_, signature) = self.owner?;
                    let param = signature
                        .params
                        .iter()
                        .find(|param| param.name.as_deref().map(unraw) == Some(unraw(&name)))?;
                    let ty = param.ty.trim();
                    is_integer_type(ty).then(|| type_range(ty))
                });
                Some((value, range.or(length.then(|| type_range("usize")))))
            }
        }
    }

    /// The value of `NAME`, `NAME + 1` or `NAME - 1` for a constant this file
    /// shows, while two results are compared.
    fn named_constant(&self, text: &str) -> Option<i128> {
        self.compares?;
        let (owner, _) = self.owner?;
        let mut words = text.split_whitespace();
        let value = root_constant(self.file, owner, words.next()?)?;
        match (words.next(), words.next(), words.next()) {
            (None, None, None) => Some(value),
            (Some("+"), Some(step), None) => value.checked_add(parse_integer(step)?),
            (Some("-"), Some(step), None) => value.checked_sub(parse_integer(step)?),
            _ => None,
        }
    }

    /// The text of a constant expression, as the test writes it.
    fn constant(&self, expr: &ast::Expr) -> Option<String> {
        match expr {
            ast::Expr::Literal(_) => {
                let text = expr.syntax().text().to_string();
                literal_value(&text, expr)?;
                Some(text)
            }
            ast::Expr::PrefixExpr(prefix) if prefix.op_kind()? == ast::UnaryOp::Neg => {
                let ast::Expr::Literal(_) = prefix.expr()? else {
                    return None;
                };
                self.constant(&prefix.expr()?)
                    .map(|text| format!("-{text}"))
            }
            ast::Expr::ParenExpr(paren) => self.constant(&paren.expr()?),
            // #17454: integer arithmetic on written inputs, as its value
            // (`n * 2` for `n = 10` reads `20`). Only when an operand shows
            // the type the result is computed in: two literals alone take
            // their type from context this evaluator does not read.
            // A parameter whose written type is not an integer primitive
            // (`type Id = u8`) hides its range, and a later cast would
            // stand in for it: no value is named. A backstop: no stub writes
            // a value for such a parameter today.
            ast::Expr::BinExpr(_) | ast::Expr::CastExpr(_) => {
                let (_, signature) = self.owner?;
                let hidden = expr
                    .syntax()
                    .descendants()
                    .filter_map(ast::Expr::cast)
                    .filter_map(|leaf| self.param_name(&leaf))
                    .any(|name| {
                        signature
                            .params
                            .iter()
                            .find(|param| param.name.as_deref().map(unraw) == Some(unraw(&name)))
                            .is_none_or(|param| !is_integer_type(param.ty.trim()))
                    });
                // A file that declares or imports a name spelled like an
                // integer primitive (`type u32 = u8;`) changes what a
                // written type or a cast means: no value is named.
                let respelled = self.file.syntax().descendants().any(|node| {
                    ast::Name::cast(node.clone())
                        .map(|name| is_integer_type(unraw(name.text())))
                        .or_else(|| {
                            ast::UseTree::cast(node)
                                .and_then(|tree| tree.path())
                                .and_then(|path| path.segment())
                                .and_then(|segment| segment.name_ref())
                                .map(|imported| is_integer_type(unraw(imported.text())))
                        })
                        .unwrap_or(false)
                });
                if hidden || respelled {
                    return None;
                }
                let (value, range) = self.arithmetic(expr)?;
                range.map(|_| value.to_string())
            }
            ast::Expr::TupleExpr(tuple) => {
                let fields = tuple
                    .fields()
                    .map(|field| self.constant(&field))
                    .collect::<Option<Vec<_>>>()?;
                Some(match fields.as_slice() {
                    [only] => format!("({only},)"),
                    _ => format!("({})", fields.join(", ")),
                })
            }
            ast::Expr::PathExpr(path) => {
                let path_node = path.path()?;
                if path_node.qualifier().is_none() {
                    let name = path_node.segment()?.name_ref()?.text().to_string();
                    if name == "None" {
                        return Some(name);
                    }
                    if self.compares.is_some()
                        && let Some(Val::Int(value)) = self.param_value(expr)
                    {
                        return Some(value.to_string());
                    }
                    return self
                        .inputs
                        .iter()
                        .find(|(input, _, _)| unraw(input) == unraw(&name))
                        .map(|(_, text, _)| text.clone());
                }
                if !self.allow_paths {
                    return None;
                }
                match pattern_like_path(&path_node, self.file)? {
                    Val::Variant(text) => Some(text),
                    _ => None,
                }
            }
            ast::Expr::CallExpr(call) => {
                let callee = self.param_name(&call.expr()?)?;
                if !matches!(callee.as_str(), "Some" | "Ok" | "Err") {
                    return None;
                }
                let args: Vec<ast::Expr> = call.arg_list()?.args().collect();
                let [only] = args.as_slice() else {
                    return None;
                };
                Some(format!("{callee}({})", self.constant(only)?))
            }
            _ => None,
        }
    }
}

/// A literal's value: integers by parsed value, bools, and char or string
/// literals without escapes or raw prefix. Floats and byte literals are not
/// values here.
fn literal_value(text: &str, expr: &ast::Expr) -> Option<Val> {
    let ast::Expr::Literal(literal) = expr else {
        return None;
    };
    if text.chars().any(char::is_control) {
        return None;
    }
    match literal.kind() {
        ast::LiteralKind::IntNumber(_) => parse_integer(text).map(Val::Int),
        ast::LiteralKind::Bool(value) => Some(Val::Bool(value)),
        ast::LiteralKind::Char(_) | ast::LiteralKind::String(_) => {
            let plain = (text.starts_with('\'') || text.starts_with('"')) && !text.contains('\\');
            plain.then(|| Val::Text(text.to_string()))
        }
        _ => None,
    }
}

/// The value an input text names: an integer, a bool, a plain char or
/// string literal, or a unit variant of a file-local enum.
fn input_value(text: &str, file: &SourceFile) -> Option<Val> {
    let text = text.trim();
    if text.chars().any(char::is_control) {
        return None;
    }
    if text.starts_with(|c: char| c.is_ascii_digit() || c == '-') {
        return parse_integer(text).map(Val::Int);
    }
    match text {
        "true" => return Some(Val::Bool(true)),
        "false" => return Some(Val::Bool(false)),
        _ => {}
    }
    if text.starts_with('\'') || text.starts_with('"') {
        return (!text.contains('\\')).then(|| Val::Text(text.to_string()));
    }
    let (enum_name, variant) = text.split_once("::")?;
    let ident = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| crate::analysis::is_name_letter(c) || c == '_')
    };
    if !ident(enum_name) || !ident(variant) || enum_name == "Self" {
        return None;
    }
    unit_variants(file, enum_name)?
        .iter()
        .any(|known| known == variant)
        .then(|| Val::Variant(text.to_string()))
}

/// The value of a literal or path pattern.
fn pattern_value(pat: &ast::Pat, file: &SourceFile) -> Option<Val> {
    match pat {
        ast::Pat::LiteralPat(literal) => {
            let text = pat.syntax().text().to_string();
            match literal.literal()?.kind() {
                ast::LiteralKind::IntNumber(_) => parse_integer(&text).map(Val::Int),
                ast::LiteralKind::Bool(value) => Some(Val::Bool(value)),
                ast::LiteralKind::Char(_) | ast::LiteralKind::String(_) => {
                    let plain = (text.starts_with('\'') || text.starts_with('"'))
                        && !text.contains('\\')
                        && !text.chars().any(char::is_control);
                    plain.then_some(Val::Text(text))
                }
                _ => None,
            }
        }
        ast::Pat::PathPat(path) => pattern_like_path(&path.path()?, file),
        _ => None,
    }
}

/// A two-segment path naming a unit variant of the one file-local enum of
/// that name.
fn pattern_like_path(path: &ast::Path, file: &SourceFile) -> Option<Val> {
    let qualifier = path.qualifier()?;
    if qualifier.qualifier().is_some() {
        return None;
    }
    let generic = |segment: ast::PathSegment| {
        segment
            .syntax()
            .children()
            .any(|child| ast::GenericArgList::can_cast(child.kind()))
    };
    let (outer, inner) = (qualifier.segment()?, path.segment()?);
    if generic(outer.clone()) || generic(inner.clone()) {
        return None;
    }
    let enum_name = outer.name_ref()?.text().to_string();
    let variant = inner.name_ref()?.text().to_string();
    if enum_name == "Self" {
        return None;
    }
    unit_variants(file, &enum_name)?
        .contains(&variant)
        .then(|| Val::Variant(format!("{enum_name}::{variant}")))
}

/// Whether an expression carries an outer attribute (`#[cfg(..)] return 1;`).
fn has_attrs(expr: &ast::Expr) -> bool {
    expr.syntax()
        .children()
        .any(|child| child.kind() == SyntaxKind::ATTR)
}

/// Whether a pattern's value matches, which compares variants
/// structurally (unlike `==`, which may be a hand-written `PartialEq`).
fn pattern_same(pattern: &Val, value: &Val) -> Option<bool> {
    match (pattern, value) {
        (Val::Variant(a), Val::Variant(b)) => {
            let enum_of = |text: &str| text.split("::").next().map(str::to_string);
            (enum_of(a) == enum_of(b)).then_some(a == b)
        }
        _ => same(pattern, value),
    }
}

/// Whether two values are equal under `==`, when that is decided.
fn same(a: &Val, b: &Val) -> Option<bool> {
    match (a, b) {
        (Val::Int(a), Val::Int(b)) => Some(a == b),
        (Val::Bool(a), Val::Bool(b)) => Some(a == b),
        (Val::Text(a), Val::Text(b)) => Some(a == b),
        // A variant's `==` may be a hand-written `PartialEq`; only a match
        // pattern compares variants structurally.
        _ => None,
    }
}

fn compare(op: ast::CmpOp, a: &Val, b: &Val) -> Option<bool> {
    use ast::{CmpOp, Ordering};
    match op {
        CmpOp::Eq { negated } => same(a, b).map(|equal| equal != negated),
        CmpOp::Ord { ordering, strict } => {
            let (Val::Int(a), Val::Int(b)) = (a, b) else {
                return None;
            };
            Some(match (ordering, strict) {
                (Ordering::Less, true) => a < b,
                (Ordering::Less, false) => a <= b,
                (Ordering::Greater, true) => a > b,
                (Ordering::Greater, false) => a >= b,
            })
        }
    }
}
