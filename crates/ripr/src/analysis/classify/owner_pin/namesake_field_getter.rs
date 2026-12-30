//! Owner pins on added field-reading getters (#22217): admit ordinary test
//! spellings when the method and field share a name, without crediting partial
//! checks or another type's homonym.

use super::{
    TestSummary, is_plain_identifier, let_initializer, owner_call_shape, receiver_is_reassigned,
    receiver_let_bindings,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::ast::{self, AstNode};

fn first_comma_argument(arguments: &str) -> Option<&str> {
    let arguments = arguments.trim();
    if arguments.is_empty() {
        return None;
    }
    let masked = mask_comments_and_strings(arguments);
    let (mut depth, start) = (0usize, 0usize);
    for (at, byte) in masked.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                return Some(arguments[start..at].trim());
            }
            _ => {}
        }
    }
    Some(arguments[start..].trim())
}

/// The first argument of `Type::method(..)` when `method` matches.
pub(super) fn inherent_ufcs_self_argument<'a>(operand: &'a str, method: &str) -> Option<&'a str> {
    let operand = operand.trim();
    let (_, rest) = operand.split_once("::")?;
    let rest = rest.strip_prefix(method)?;
    if !rest.starts_with('(') {
        return None;
    }
    let open = operand.len() - rest.len() + rest.find('(')?;
    let masked = mask_comments_and_strings(operand);
    let close = matching_paren(&masked, open)?;
    if !operand[close + 1..].trim().is_empty() {
        return None;
    }
    first_comma_argument(&operand[open + 1..close])
}

fn matching_paren(masked: &str, open_at: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (at, byte) in masked.as_bytes().iter().enumerate().skip(open_at) {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether `local` is bound once to a whole call of `owner` (`let size = v.size();`).
pub(super) fn let_binds_whole_owner_call<'a>(
    test: &'a TestSummary,
    local: &str,
    owner: &str,
) -> Option<&'a str> {
    if !is_plain_identifier(local) {
        return None;
    }
    let bindings = receiver_let_bindings(test, local)?;
    let [binding] = bindings.as_slice() else {
        return None;
    };
    let masked = mask_comments_and_strings(&test.body);
    let binding_at = binding.as_ptr() as usize - test.body.as_ptr() as usize;
    let let_at = whole_word_offsets(&masked[..binding_at], "let")
        .last()
        .copied()?;
    if contains_as_whole_word(&masked[let_at..binding_at], "mut")
        || masked[..let_at].trim_end().ends_with(']')
    {
        return None;
    }
    if receiver_is_reassigned(&masked, local) {
        return None;
    }
    let init = let_initializer(binding)?;
    owner_call_shape(init, owner).is_some().then_some(init)
}

fn whole_word_offsets(text: &str, word: &str) -> Vec<usize> {
    super::whole_word_offsets(text, word)
}

fn contains_as_whole_word(text: &str, word: &str) -> bool {
    super::contains_as_whole_word(text, word)
}

/// Whether `init` is a literal or unary negation of a numeric literal only.
fn initializer_is_independent_literal(init: &str) -> bool {
    let Some(parse) = parse_clean_source_file(&format!("const RIPR: () = {};", init.trim())) else {
        return false;
    };
    let Some(expression) = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Const::cast)
        .and_then(|constant| constant.body())
    else {
        return false;
    };
    match &expression {
        ast::Expr::Literal(_) => true,
        ast::Expr::PrefixExpr(negated) if negated.op_kind() == Some(ast::UnaryOp::Neg) => {
            matches!(
                negated.expr(),
                Some(ast::Expr::Literal(found))
                    if matches!(
                        found.kind(),
                        ast::LiteralKind::IntNumber(_) | ast::LiteralKind::FloatNumber(_)
                    )
            )
        }
        _ => false,
    }
}

/// Whether the expected operand `name` is a namesake local that does not reach
/// the owner again (for example `let size = 2; assert_eq!(v.size(), size)`).
pub(super) fn namesake_expected_is_independent_local(
    test: &TestSummary,
    expected: &str,
    owner: &str,
) -> bool {
    let expected = expected.trim();
    if expected != owner || !is_plain_identifier(expected) {
        return false;
    }
    let Some(bindings) = receiver_let_bindings(test, expected) else {
        return false;
    };
    let [binding] = bindings.as_slice() else {
        return false;
    };
    let Some(init) = let_initializer(binding) else {
        return false;
    };
    owner_call_shape(init, owner).is_none() && initializer_is_independent_literal(init)
}

/// `recv.field` on the same receiver as `recv.owner()` with no call suffix.
pub(super) fn field_access_matches_method_call(
    field_operand: &str,
    owner_call_operand: &str,
    field_name: &str,
) -> bool {
    let field_operand = field_operand.trim();
    let suffix = format!(".{field_name}");
    let Some(receiver) = field_operand.strip_suffix(&suffix) else {
        return false;
    };
    let receiver = receiver.trim();
    if receiver.is_empty() || !is_plain_identifier(receiver) {
        return false;
    }
    let expected_call = format!("{receiver}.{field_name}()");
    let call = owner_call_operand.trim();
    call == expected_call
        || call
            .strip_prefix(&expected_call)
            .is_some_and(|tail| tail.is_empty())
}

/// Peel `Some(x)` / `Ok(x)` when `x` is the only payload.
pub(super) fn std_constructor_payload(operand: &str) -> Option<&str> {
    let operand = operand.trim();
    for prefix in ["Some(", "Ok("] {
        let Some(_) = operand.strip_prefix(prefix) else {
            continue;
        };
        let masked = mask_comments_and_strings(operand);
        let open = prefix.len() - 1;
        let close = matching_paren(&masked, open)?;
        let inner = operand[prefix.len()..close].trim();
        if !operand[close + 1..].trim().is_empty() {
            return None;
        }
        return Some(inner);
    }
    None
}

/// Peel one leading `*` when nothing else wraps the operand.
pub(super) fn deref_payload(operand: &str) -> Option<&str> {
    let operand = operand.trim();
    let rest = operand.strip_prefix('*')?;
    if rest.trim_start().starts_with('"') {
        return None;
    }
    let inner = rest.trim();
    (!inner.is_empty()).then_some(inner)
}
