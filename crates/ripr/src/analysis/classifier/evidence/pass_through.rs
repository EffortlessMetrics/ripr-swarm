//! #20202: wrappers that only forward the changed owner's value.

use super::{plain_parameter_names, split_top_level_commas, whole_body_text};
use crate::analysis::facts::FunctionSummary;

/// #20202: the helper-chain callers, from the one that calls `owner`
/// upward, whose whole body is a call of the function below them with their
/// own plain parameters in declaration order (`fn checkout(price: u32) ->
/// u32 { discount(price) }`, also through a path such as
/// `wscore::discount(price)`). Such a wrapper returns exactly the owner's
/// value for the same inputs, so an assertion that masks the wrapper's value
/// masks the owner's. The walk stops at the first hop that does anything
/// else: a receiver, a macro or multi-site hop, a test or non-free caller,
/// reordered, dropped or computed arguments, or any other statement.
pub(super) fn pass_through_wrapper_names(
    owner: &FunctionSummary,
    chain: Option<&crate::analysis::classify::HelperChain>,
) -> Vec<String> {
    use crate::analysis::facts::{FunctionContainer, FunctionSourceRole};
    let mut names = Vec::new();
    let Some(chain) = chain else {
        return names;
    };
    let Some(mut callee_parameters) = plain_parameter_names(owner.body.as_str()) else {
        return names;
    };
    let mut callee = owner.name.clone();
    for hop in &chain.hops {
        let caller = &hop.caller;
        if hop.through_macro
            || hop.multi_site
            || hop.receiver.is_some()
            || caller.source_role != FunctionSourceRole::Production
            || caller.item.container != FunctionContainer::Free
            || caller.item.has_self_param
            || caller.name == owner.name
        {
            break;
        }
        let Some(parameters) = plain_parameter_names(caller.body.as_str()) else {
            break;
        };
        let Some(tail) = whole_body_text(caller.body.as_str()) else {
            break;
        };
        let Some((head, rest)) = tail.split_once('(') else {
            break;
        };
        let mut segments = head.trim().split("::").map(str::trim).collect::<Vec<_>>();
        let named = segments.pop() == Some(callee.as_str())
            && segments.iter().all(|segment| {
                !segment.is_empty()
                    && segment
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            });
        let Some(arguments) = rest.strip_suffix(')').and_then(|inside| {
            if inside.trim().is_empty() {
                Some(Vec::new())
            } else {
                split_top_level_commas(inside)
            }
        }) else {
            break;
        };
        if !named
            || parameters.is_empty()
            || parameters.len() != callee_parameters.len()
            || arguments != parameters
        {
            break;
        }
        names.push(caller.name.clone());
        callee = caller.name.clone();
        callee_parameters = parameters;
    }
    names
}

/// `text` with each whole-identifier occurrence of `from` spelled `to`.
pub(super) fn replace_identifier(text: &str, from: &str, to: &str) -> String {
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (at, _) in text.match_indices(from) {
        // The neighbours come from the whole text, so a match right after
        // an earlier one (`checkoutcheckout`) still sees that it is glued.
        let before = text[..at].chars().next_back();
        let after = text[at + from.len()..].chars().next();
        out.push_str(&text[copied..at]);
        if before.is_some_and(is_ident) || after.is_some_and(is_ident) {
            out.push_str(from);
        } else {
            out.push_str(to);
        }
        copied = at + from.len();
    }
    out.push_str(&text[copied..]);
    out
}

#[cfg(test)]
mod tests;
