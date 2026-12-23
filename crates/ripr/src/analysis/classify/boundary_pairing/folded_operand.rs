//! #19523: an asserted operand that folds the owner's value to a constant.
//!
//! `assert_eq!(over(q) as u32 * 0, 0)` holds on every version of `over`: the
//! cast and the multiplication by a literal zero keep nothing of the call's
//! result. Such an assertion observes no boundary, so a boundary input in the
//! same test does not pair with it. Only provable collapses are read: a
//! literal `0` multiplier or `&` mask, a literal `1` remainder, and a boolean
//! `&& false` or `|| true`. Every other operand keeps its reading, so this can
//! only withhold credit, and only where the operand's value is the same
//! whatever the owner returns. A name the test binds to a plain owner call
//! (`let r = over(q);`) reads as that call, through a bounded chain of
//! `let` aliases. A zero spelled as a prefix-negated literal (`-0.0`) or as a
//! same-file `const` with a literal initializer (`* ZERO`) is read like the
//! literal (#19595), and so is a test-local zero: an immutable, once-bound
//! `let z = 0u32;` or a `const Z: u32 = 0;` declared in the test body, which
//! shadows a same-named file constant (#19988). A method of an integer cast
//! that answers one value for every receiver is a discarding step too:
//! `.wrapping_mul(0)` and its `saturating`/`checked`/`overflowing` siblings,
//! `.pow(0)` and its siblings, `.clamp(5, 5)` with one literal spelled twice,
//! `.min(0)` on an unsigned cast, and `.checked_shl(n)`/`.checked_shr(n)` with
//! `n` at least the cast type's width (#19988). A closed literal fold is the
//! constant it folds to (`* (1 - 1)`, `const Z: u32 = 1 - 1;`, `.pow(1 - 1)`,
//! `.clamp(1 - 1, 2 - 2)`): only integer literals joined by `+ - * / % & | ^
//! << >>`, parentheses, negation and integer casts fold, with checked
//! arithmetic, so a name, a call, a float or a division by zero is not read
//! (#19988). A name bound to a folded value
//! is a constant, and so is
//! an operand built from such names and literals alone (`a + 0`, `a.min(5)`,
//! `(a, 1)`): an operand that also reaches the owner, or any name or call
//! the scan cannot read, is not. A call spelled through a path
//! (`crate::over(q)`) is the owner only where the caller's call identity
//! resolved every owner-named call of the test to it.

use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{HasArgList, HasGenericArgs, HasName};
use ra_ap_syntax::{AstNode, ast};

/// The names a test body binds to the owner's result.
#[derive(Default)]
pub(super) struct Bindings {
    /// Bound directly to a call of the owner (`let r = over(q);`), so an
    /// operand folding `r` reads as folding the call.
    call: Vec<String>,
    /// Bound once, immutably, to a value that folds a call of the owner
    /// away (`let r = over(q) as u32 * 0;`): the name holds a constant.
    folded: Vec<String>,
    /// Same-file or test-local `const` names, and once-bound immutable
    /// `let` names, with a literal zero initializer.
    zero: Vec<String>,
    /// Whether a call of the owner's name through a path is the owner.
    qualified: bool,
    /// The test body or its file declares or imports an item named like a
    /// primitive integer type (`type u8 = u16;`), so a cast's spelling does
    /// not establish its type and no integer method is read (#20053 review).
    primitive_shadowed: bool,
}

/// Rounds of `let` aliasing and folding read from a test body: a chain of
/// more bindings than this is not followed.
const LET_HOPS: usize = 8;

pub(super) fn result_bindings(
    body: &str,
    owner: &str,
    qualified: bool,
    scope: super::super::argument_fold::FoldScope<'_>,
) -> Bindings {
    if !body.contains(owner) {
        return Bindings::default();
    }
    let wrapped = format!("fn ripr_folded_body() {{ {body}\n}}");
    let Some(parse) = parse_clean_source_file_memoized(&wrapped) else {
        return Bindings::default();
    };
    let tree = parse.tree();
    let lets = || {
        tree.syntax()
            .descendants()
            .filter_map(ast::LetStmt::cast)
            .filter(|binding| binding.let_else().is_none())
    };
    // A name any other pattern rebinds (a second `let`, a loop or closure
    // parameter) may hold something else at the assertion: not read.
    let pattern_count = |name: &str| {
        tree.syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .filter(|pat| pat.name().is_some_and(|bound| bound.text() == name))
            .count()
    };
    let call = lets()
        .filter_map(|binding| {
            let ast::Pat::IdentPat(name) = binding.pat()? else {
                return None;
            };
            let ast::Expr::CallExpr(call) = binding.initializer()? else {
                return None;
            };
            is_owner_call(&call, owner, qualified)
                .then(|| name.name().map(|name| name.text().to_string()))?
        })
        .collect::<Vec<_>>();
    // A `const` declared in the test body shadows the file's constant of the
    // same name: it is a zero exactly when its own initializer is.
    // A zero describes a name only where every mention of the name sits in
    // the declaring block, after the declaration for a `let`: a zero in one
    // block says nothing about a same-named item read in a sibling block
    // (#20053 review).
    let mentions = |name: &str| {
        tree.syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.kind() == ra_ap_syntax::SyntaxKind::IDENT && token.text() == name)
            .map(|token| token.text_range())
            .collect::<Vec<_>>()
    };
    let in_scope = |declaration: &ra_ap_syntax::SyntaxNode,
                    name_range: ra_ap_syntax::TextRange,
                    name: &str,
                    ordered: bool| {
        let Some(block) = declaration
            .ancestors()
            .skip(1)
            .find_map(ast::BlockExpr::cast)
        else {
            return false;
        };
        let block = block.syntax().text_range();
        let declared_end = declaration.text_range().end();
        mentions(name).into_iter().all(|range| {
            range == name_range
                || (block.contains_range(range) && (!ordered || range.start() >= declared_end))
        })
    };
    let body_consts: Vec<(String, bool)> = tree
        .syntax()
        .descendants()
        .filter_map(ast::Const::cast)
        .filter_map(|item| {
            let name_node = item.name()?;
            let name = name_node.text().to_string();
            let is_zero = item.body().is_some_and(|value| is_zero_value(&value))
                && in_scope(item.syntax(), name_node.syntax().text_range(), &name, false);
            Some((name, is_zero))
        })
        .collect();
    let body_const_zero = |name: &str| {
        let mut declared = body_consts.iter().filter(|(bound, _)| bound == name);
        match (declared.next(), declared.next()) {
            (Some((_, is_zero)), None) => Some(*is_zero),
            (None, _) => None,
            // Two body constants of one name: which one is in scope is not read.
            (Some(_), Some(_)) => Some(false),
        }
    };
    let mut zero: std::collections::BTreeSet<String> = tree
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == ra_ap_syntax::SyntaxKind::IDENT)
        .map(|token| token.text().to_string())
        .filter(|name| {
            super::super::argument_fold::is_const_like(name)
                && pattern_count(name) == 0
                && body_const_zero(name)
                    .unwrap_or_else(|| scope.zero_const(name) || scope.folded_const_is_zero(name))
        })
        .collect();
    // `let z = 0u32;`, bound once and immutably, holds zero wherever the
    // name is read (#19988).
    for binding in lets() {
        let Some(ast::Pat::IdentPat(pat)) = binding.pat() else {
            continue;
        };
        let Some(name) = pat.name().map(|name| name.text().to_string()) else {
            continue;
        };
        let name_range = pat.name().map(|name| name.syntax().text_range());
        if pat.mut_token().is_none()
            && pat.ref_token().is_none()
            && pattern_count(&name) == 1
            && body_const_zero(&name).is_none()
            && binding
                .initializer()
                .is_some_and(|value| is_zero_value(&value))
            && name_range.is_some_and(|range| in_scope(binding.syntax(), range, &name, true))
        {
            zero.insert(name);
        }
    }
    let zero = zero.into_iter().collect();
    let primitive_shadowed = declares_integer_type_name(&tree)
        || scope.file_source().is_some_and(|source| {
            parse_clean_source_file_memoized(source)
                .is_none_or(|file| declares_integer_type_name(&file.tree()))
        });
    let mut bound = Bindings {
        call,
        folded: Vec::new(),
        zero,
        qualified,
        primitive_shadowed,
    };
    // Each round reads one more hop of immutable, once-bound names: an alias
    // of a call name stays a call name, a value that folds the call away (or
    // is built from folded names alone) is a folded constant.
    for _ in 0..LET_HOPS {
        let mut grew = false;
        for binding in lets() {
            let Some(ast::Pat::IdentPat(pat)) = binding.pat() else {
                continue;
            };
            let Some(name) = pat.name().map(|name| name.text().to_string()) else {
                continue;
            };
            let Some(initializer) = binding.initializer() else {
                continue;
            };
            if pat.mut_token().is_some()
                || pat.ref_token().is_some()
                || pattern_count(&name) != 1
                || bound.call.contains(&name)
                || bound.folded.contains(&name)
            {
                continue;
            }
            if bare_name(&initializer).is_some_and(|source| bound.call.contains(&source)) {
                bound.call.push(name);
                grew = true;
            } else if collapses_owner_call(&initializer.syntax().text().to_string(), owner, &bound)
            {
                bound.folded.push(name);
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    bound
}

/// The unqualified name `expr` is, through parentheses.
fn bare_name(expr: &ast::Expr) -> Option<String> {
    match expr {
        ast::Expr::ParenExpr(paren) => bare_name(&paren.expr()?),
        ast::Expr::PathExpr(path) => path
            .path()
            .filter(|path| path.qualifier().is_none())
            .and_then(|path| path.segment()?.name_ref())
            .map(|name| name.text().to_string()),
        _ => None,
    }
}

/// Whether `root` is built from names bound to folded values and literals
/// alone, with at least one such name: a call, macro, closure, block, branch,
/// struct literal or any other name keeps the operand open.
fn built_from_folded_names(root: &ast::Expr, bound: &Bindings) -> bool {
    use ra_ap_syntax::SyntaxKind::{
        AWAIT_EXPR, BLOCK_EXPR, CALL_EXPR, CLOSURE_EXPR, FOR_EXPR, IF_EXPR, INDEX_EXPR, LOOP_EXPR,
        MACRO_CALL, MACRO_EXPR, MATCH_EXPR, RECORD_EXPR, RETURN_EXPR, TRY_EXPR, WHILE_EXPR,
    };
    let mut names = 0;
    let open = root.syntax().descendants().any(|node| {
        if matches!(
            node.kind(),
            AWAIT_EXPR
                | BLOCK_EXPR
                | CALL_EXPR
                | CLOSURE_EXPR
                | FOR_EXPR
                | IF_EXPR
                | INDEX_EXPR
                | LOOP_EXPR
                | MACRO_CALL
                | MACRO_EXPR
                | MATCH_EXPR
                | RECORD_EXPR
                | RETURN_EXPR
                | TRY_EXPR
                | WHILE_EXPR
        ) {
            return true;
        }
        let Some(path) = ast::PathExpr::cast(node) else {
            return false;
        };
        match bare_name(&ast::Expr::PathExpr(path)) {
            Some(name) if bound.folded.contains(&name) => {
                names += 1;
                false
            }
            _ => true,
        }
    });
    !open && names > 0
}

/// Whether some owner call named `owner` in `operand` (or a name in `bound`
/// that holds one) reaches the operand's value only through a step that
/// discards it, or the operand is a name bound to such a folded value.
pub(super) fn collapses_owner_call(operand: &str, owner: &str, bound: &Bindings) -> bool {
    let named = |name: &String| operand.contains(name.as_str());
    if !bound.folded.iter().any(named)
        && (!operand.contains(['*', '&', '%', '|', '.'])
            || !operand.contains(owner) && !bound.call.iter().any(named))
    {
        return false;
    }
    let wrapped = format!("fn ripr_folded_operand() {{ let _ = {operand}\n; }}");
    let Some(parse) = parse_clean_source_file_memoized(&wrapped) else {
        return false;
    };
    let Some(root) = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)
        .and_then(|binding| binding.initializer())
    else {
        return false;
    };
    // An operand built from names bound to folded values and literals only.
    if built_from_folded_names(&root, bound) {
        return true;
    }
    let calls = root
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .filter(|call| is_owner_call(call, owner, bound.qualified))
        .map(|call| call.syntax().clone());
    let names = root
        .syntax()
        .descendants()
        .filter_map(ast::PathExpr::cast)
        .filter(|path| {
            path.path().is_some_and(|path| {
                path.qualifier().is_none()
                    && path
                        .segment()
                        .and_then(|segment| segment.name_ref())
                        .is_some_and(|name| bound.call.iter().any(|bound| bound == name.text()))
            })
        })
        .map(|path| path.syntax().clone());
    // Every owner site must be discarded: one folded call beside another
    // that still reaches the value (`(over(q) as u32).min(0) + over(q) as
    // u32`) leaves the operand open (#20053 review).
    let sites: Vec<_> = calls.chain(names).collect();
    !sites.is_empty()
        && sites.into_iter().all(|site| {
            let mut child = site;
            while child != *root.syntax() {
                let Some(parent) = child.parent() else {
                    return false;
                };
                if let Some(binary) = ast::BinExpr::cast(parent.clone())
                    && step_discards(&binary, &child, bound)
                {
                    return true;
                }
                if let Some(method) = ast::MethodCallExpr::cast(parent.clone())
                    && !bound.primitive_shadowed
                    && method_discards(&method, &child)
                {
                    return true;
                }
                child = parent;
            }
            false
        })
}

fn is_owner_call(call: &ast::CallExpr, owner: &str, qualified: bool) -> bool {
    matches!(call.expr(), Some(ast::Expr::PathExpr(path)) if path.path().is_some_and(|path| {
        (qualified || path.qualifier().is_none())
            && path.segment().and_then(|segment| segment.name_ref()).is_some_and(|name| name.text() == owner)
    }))
}

/// Whether `binary`, with the owner-bearing operand `child`, has the same
/// value for every value of that operand.
fn step_discards(
    binary: &ast::BinExpr,
    child: &ra_ap_syntax::SyntaxNode,
    bound: &Bindings,
) -> bool {
    use ast::BinaryOp::{ArithOp, LogicOp};
    let Some(op) = binary.op_kind() else {
        return false;
    };
    let (Some(lhs), Some(rhs)) = (binary.lhs(), binary.rhs()) else {
        return false;
    };
    let other = if lhs.syntax() == child { rhs } else { lhs };
    let literal = literal_text(&other);
    match op {
        ArithOp(ast::ArithOp::Mul | ast::ArithOp::BitAnd) => {
            literal.as_deref() == Some("0")
                || const_int_value(&other) == Some(0)
                || bare_name(&other).is_some_and(|name| bound.zero.contains(&name))
        }
        // `x % 1` is 0 only with the call on the left and an integer one:
        // a float `x % 1.0` keeps the fraction.
        ArithOp(ast::ArithOp::Rem) => {
            binary.lhs().is_some_and(|lhs| lhs.syntax() == child)
                && ((literal.as_deref() == Some("1") && is_integer_literal(&other))
                    || const_int_value(&other) == Some(1))
        }
        LogicOp(ast::LogicOp::And) => literal.as_deref() == Some("false"),
        LogicOp(ast::LogicOp::Or) => literal.as_deref() == Some("true"),
        _ => false,
    }
}

/// Whether the method call `method`, whose receiver is `child`, answers one
/// value for every receiver value (#19988). The receiver must be a cast to a
/// primitive integer type, so the method is that type's own: `(over(q) as
/// u32).pow(0)` is always 1. A float cast is never read (`clamp` keeps a NaN).
fn method_discards(method: &ast::MethodCallExpr, child: &ra_ap_syntax::SyntaxNode) -> bool {
    let Some(receiver) = method.receiver() else {
        return false;
    };
    if receiver.syntax() != child || method.generic_arg_list().is_some() {
        return false;
    }
    let Some(ty) = integer_cast_type(&receiver) else {
        return false;
    };
    let Some(name) = method.name_ref().map(|name| name.text().to_string()) else {
        return false;
    };
    let arguments: Vec<ast::Expr> = method
        .arg_list()
        .map(|list| list.args().collect())
        .unwrap_or_default();
    let integer = |expr: &ast::Expr| {
        if is_integer_literal(expr) {
            literal_text(expr)
        } else {
            const_int_value(expr).map(|value| value.to_string())
        }
    };
    match (name.as_str(), arguments.as_slice()) {
        (
            "wrapping_mul" | "saturating_mul" | "checked_mul" | "overflowing_mul" | "pow"
            | "wrapping_pow" | "saturating_pow" | "checked_pow" | "overflowing_pow",
            [factor],
        ) => integer(factor).as_deref() == Some("0"),
        ("min", [bound]) => ty.starts_with('u') && integer(bound).as_deref() == Some("0"),
        ("clamp", [low, high]) => {
            // One literal spelled twice: a sign or suffix difference is not read.
            let spelled = |expr: &ast::Expr| {
                let literal = match expr {
                    ast::Expr::PrefixExpr(prefix)
                        if prefix.op_kind() == Some(ast::UnaryOp::Neg) =>
                    {
                        matches!(prefix.expr(), Some(ast::Expr::Literal(_)))
                    }
                    other => matches!(other, ast::Expr::Literal(_)),
                };
                literal.then(|| expr.syntax().text().to_string().replace(['_', ' '], ""))
            };
            (spelled(low).is_some() && spelled(low) == spelled(high))
                || (const_int_value(low).is_some()
                    && const_int_value(low) == const_int_value(high)
                    && !(matches!(unsigned_operand(low), Some(ast::Expr::Literal(_)))
                        && matches!(unsigned_operand(high), Some(ast::Expr::Literal(_)))))
        }
        ("checked_shl" | "checked_shr", [shift]) => {
            let width: u128 = match ty.as_str() {
                "u8" | "i8" => 8,
                "u16" | "i16" => 16,
                "u32" | "i32" => 32,
                "u64" | "i64" => 64,
                "u128" | "i128" => 128,
                // `usize`/`isize` width depends on the target.
                _ => return false,
            };
            integer(shift)
                .and_then(|value| value.parse::<u128>().ok())
                .is_some_and(|value| value >= width)
        }
        _ => false,
    }
}

/// Whether `file` declares, or imports by name, an item spelled like a
/// primitive integer type: such an item shadows the primitive in casts.
fn declares_integer_type_name(file: &ast::SourceFile) -> bool {
    file.syntax().descendants().any(|node| {
        let name = if let Some(item) = ast::TypeAlias::cast(node.clone()) {
            item.name().map(|name| name.text().to_string())
        } else if let Some(item) = ast::Struct::cast(node.clone()) {
            item.name().map(|name| name.text().to_string())
        } else if let Some(item) = ast::Enum::cast(node.clone()) {
            item.name().map(|name| name.text().to_string())
        } else if let Some(item) = ast::Union::cast(node.clone()) {
            item.name().map(|name| name.text().to_string())
        } else if let Some(item) = ast::Trait::cast(node.clone()) {
            item.name().map(|name| name.text().to_string())
        } else if let Some(rename) = ast::Rename::cast(node.clone()) {
            rename.name().map(|name| name.text().to_string())
        } else if let Some(tree) = ast::UseTree::cast(node) {
            tree.path()
                .filter(|_| tree.rename().is_none() && tree.use_tree_list().is_none())
                .and_then(|path| path.segment()?.name_ref())
                .map(|name| name.text().to_string())
        } else {
            None
        };
        name.is_some_and(|name| is_integer_type_name(&name))
    })
}

fn is_integer_type_name(name: &str) -> bool {
    matches!(
        name,
        "u8" | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
    )
}

/// The primitive integer type `expr` (in parentheses or not) is cast to.
fn integer_cast_type(expr: &ast::Expr) -> Option<String> {
    let mut expr = expr.clone();
    while let ast::Expr::ParenExpr(paren) = &expr {
        expr = paren.expr()?;
    }
    let ast::Expr::CastExpr(cast) = expr else {
        return None;
    };
    let ast::Type::PathType(path) = cast.ty()? else {
        return None;
    };
    let path = path.path()?;
    if path.qualifier().is_some() {
        return None;
    }
    let name = path.segment()?.name_ref()?.text().to_string();
    is_integer_type_name(&name).then_some(name)
}

/// `expr` without its parentheses and prefix negations (`-0.0`, `(-1)`): the
/// sign of zero and the sign of a one never change what a discarding step
/// reads (#19595). A negated boolean is no literal.
fn unsigned_operand(expr: &ast::Expr) -> Option<ast::Expr> {
    let mut expr = expr.clone();
    let mut negated = false;
    loop {
        match &expr {
            ast::Expr::ParenExpr(paren) => expr = paren.expr()?,
            ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Neg) => {
                negated = true;
                expr = prefix.expr()?;
            }
            _ => break,
        }
    }
    let boolean = matches!(&expr, ast::Expr::Literal(literal)
        if matches!(literal.kind(), ast::LiteralKind::Bool(_)));
    (!(negated && boolean)).then_some(expr)
}

/// Whether `expr` holds zero: a literal zero in any spelling, or a closed
/// literal fold to zero (#19988).
fn is_zero_value(expr: &ast::Expr) -> bool {
    literal_text(expr).as_deref() == Some("0") || const_int_value(expr) == Some(0)
}

/// The value of a closed integer fold (#19988): integer literals joined by
/// `+ - * / % & | ^ << >>`, parentheses, prefix negation and casts to a
/// primitive integer type, with checked `i128` arithmetic. A name, a call, a
/// float, a boolean, an overflow or a division by zero is not read, so the
/// fold never claims a value the expression may not hold.
fn const_int_value(expr: &ast::Expr) -> Option<i128> {
    use ast::{ArithOp, BinaryOp, UnaryOp};
    match expr {
        ast::Expr::ParenExpr(paren) => const_int_value(&paren.expr()?),
        ast::Expr::Literal(_) => {
            // `1f32` lexes as an integer token and `0x0g` parses leniently,
            // so the spelling checks decide what a literal is.
            if is_integer_literal(expr) {
                literal_text(expr)?.parse::<i128>().ok()
            } else {
                None
            }
        }
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(UnaryOp::Neg) => {
            const_int_value(&prefix.expr()?)?.checked_neg()
        }
        ast::Expr::CastExpr(cast) => {
            let ast::Type::PathType(path) = cast.ty()? else {
                return None;
            };
            let path = path.path()?;
            if path.qualifier().is_some() {
                return None;
            }
            let name = path.segment()?.name_ref()?.text().to_string();
            if !is_integer_type_name(&name) {
                return None;
            }
            let value = const_int_value(&cast.expr()?)?;
            // A cast that wraps or truncates changes the value (`-1i32 as
            // u32` is not -1): fold only when the cast is the identity for
            // this value. Pointer-width types use their guaranteed minimum
            // width, so the reading holds on every target.
            let (min, max): (i128, i128) = match name.as_str() {
                "i8" => (i128::from(i8::MIN), i128::from(i8::MAX)),
                "i16" => (i128::from(i16::MIN), i128::from(i16::MAX)),
                "i32" => (i128::from(i32::MIN), i128::from(i32::MAX)),
                "i64" => (i128::from(i64::MIN), i128::from(i64::MAX)),
                "i128" => (i128::MIN, i128::MAX),
                "u8" => (0, i128::from(u8::MAX)),
                "u16" => (0, i128::from(u16::MAX)),
                "u32" => (0, i128::from(u32::MAX)),
                "u64" => (0, i128::from(u64::MAX)),
                "u128" => (0, i128::MAX),
                "isize" => (i128::from(i16::MIN), i128::from(i16::MAX)),
                "usize" => (0, i128::from(u16::MAX)),
                _ => return None,
            };
            (min..=max).contains(&value).then_some(value)
        }
        ast::Expr::BinExpr(binary) => {
            let lhs = const_int_value(&binary.lhs()?)?;
            let rhs = const_int_value(&binary.rhs()?)?;
            match binary.op_kind()? {
                BinaryOp::ArithOp(ArithOp::Add) => lhs.checked_add(rhs),
                BinaryOp::ArithOp(ArithOp::Sub) => lhs.checked_sub(rhs),
                BinaryOp::ArithOp(ArithOp::Mul) => lhs.checked_mul(rhs),
                BinaryOp::ArithOp(ArithOp::Div) => lhs.checked_div(rhs),
                BinaryOp::ArithOp(ArithOp::Rem) => lhs.checked_rem(rhs),
                BinaryOp::ArithOp(ArithOp::BitAnd) => Some(lhs & rhs),
                BinaryOp::ArithOp(ArithOp::BitOr) => Some(lhs | rhs),
                BinaryOp::ArithOp(ArithOp::BitXor) => Some(lhs ^ rhs),
                BinaryOp::ArithOp(ArithOp::Shl) => lhs.checked_shl(u32::try_from(rhs).ok()?),
                BinaryOp::ArithOp(ArithOp::Shr) => lhs.checked_shr(u32::try_from(rhs).ok()?),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether `expr` is an integer literal, in parentheses or not (`1`, `1u8`,
/// `0x1`), never a float (`1.0`, `1e0`, `1f32`).
fn is_integer_literal(expr: &ast::Expr) -> bool {
    let Some(ast::Expr::Literal(literal)) = unsigned_operand(expr) else {
        return false;
    };
    // The lexer reads `1f32` as an integer token with a float suffix; `0x1f32`
    // is a hexadecimal integer.
    let text = literal.syntax().text().to_string();
    let hexadecimal = text.starts_with("0x");
    matches!(literal.kind(), ast::LiteralKind::IntNumber(_))
        && (hexadecimal || !(text.ends_with("f32") || text.ends_with("f64")))
}

/// The value of a literal operand as a normal spelling (`0u32`, `0_u32`,
/// `0x0`, `0b0`, `0o0` and `0.0` all read `0`; `0x1` and `1.0` read `1`), or
/// `None` for any other expression. A float other than zero and one reads
/// as `float`, which no step treats as a discarding operand.
fn literal_text(expr: &ast::Expr) -> Option<String> {
    const INTEGER_SUFFIXES: [&str; 12] = [
        "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
    ];
    let ast::Expr::Literal(literal) = unsigned_operand(expr)? else {
        return None;
    };
    let text = literal.syntax().text().to_string();
    if text == "true" || text == "false" {
        return Some(text);
    }
    let text = text.replace('_', "");
    for (prefix, radix) in [("0x", 16), ("0b", 2), ("0o", 8)] {
        if let Some(rest) = text.strip_prefix(prefix) {
            // No radix digit is `u` or `i`, so the suffix starts there.
            let (digits, suffix) = rest.split_at(rest.find(['u', 'i']).unwrap_or(rest.len()));
            if !suffix.is_empty() && !INTEGER_SUFFIXES.contains(&suffix) {
                return None;
            }
            return u128::from_str_radix(digits, radix)
                .ok()
                .map(|value| value.to_string());
        }
    }
    let (number, float_suffix) = match text.strip_suffix("f32").or(text.strip_suffix("f64")) {
        Some(number) => (number, true),
        None => (text.as_str(), false),
    };
    if float_suffix || number.contains(['.', 'e', 'E']) {
        return number.parse::<f64>().ok().map(|value| {
            if value == 0.0 {
                "0".to_string()
            } else if (value - 1.0).abs() < f64::EPSILON {
                "1".to_string()
            } else {
                "float".to_string()
            }
        });
    }
    let end = text
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(text.len());
    let (digits, suffix) = text.split_at(end);
    (!digits.is_empty() && (suffix.is_empty() || INTEGER_SUFFIXES.contains(&suffix))).then(|| {
        let trimmed = digits.trim_start_matches('0');
        if trimmed.is_empty() { "0" } else { trimmed }.to_string()
    })
}

#[cfg(test)]
mod tests;
