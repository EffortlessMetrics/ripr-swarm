//! RIPR-SPEC-0243 rule 10 payloads that compare the thrown message by
//! equality: a `node:assert` `throws` / `rejects` validation object or
//! built-in error instance, and an AVA `t.throws` / `t.throwsAsync`
//! expectation object (#17576).
//!
//! The payload text is read back into the message it pins and the class
//! check, if any, that rides with it. A message payload discriminates a
//! message change; when the thrown message is the same on both versions only
//! the class check can tell them apart.

use super::*;

/// How a payload checks the thrown error's class next to its message.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ClassCheck {
    /// No class check: `{ message: "x" }`.
    None,
    /// `error.name` must equal this text: a `name` key of a `node:assert`
    /// validation object, or the class of a built-in error instance
    /// (`new TypeError("x")` compares `name` and `message`).
    Name(String),
    /// AVA `instanceOf`: the thrown error must be an instance of this class.
    InstanceOf(String),
}

/// The message an exact payload pins and its class check.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PinnedError {
    message: String,
    class: ClassCheck,
}

/// Read `{ ..., message: "x", ... }` (with an optional literal `name` or a
/// bare `instanceOf` class) or `new <BuiltinError>("x")`.
fn pinned_error(text: &str) -> Option<PinnedError> {
    let tokens = tokenize(text)?;
    if let [
        LineToken::Other(new),
        LineToken::Other(class),
        LineToken::Other(open),
        LineToken::Literal(message),
        LineToken::Other(close),
    ] = tokens.as_slice()
        && new == "new"
        && open == "("
        && close == ")"
    {
        // Only a built-in class has a known `name` and keeps the message
        // it is given; a user class may rewrite either.
        return BUILTIN_ERROR_CLASSES
            .contains(&class.as_str())
            .then(|| PinnedError {
                message: message.clone(),
                class: ClassCheck::Name(class.clone()),
            });
    }
    let message = object_message_value(text)?;
    let class = match (
        top_level_value(&tokens, "name"),
        top_level_value(&tokens, "instanceOf"),
    ) {
        (None, None) => ClassCheck::None,
        (Some(LineToken::Literal(name)), None) => ClassCheck::Name(name.clone()),
        (None, Some(LineToken::Other(class))) => ClassCheck::InstanceOf(class.clone()),
        // Anything else is a check this reading does not model.
        _ => return None,
    };
    Some(PinnedError { message, class })
}

/// The token after `key:` at the top level of an object literal.
fn top_level_value<'a>(tokens: &'a [LineToken], key: &str) -> Option<&'a LineToken> {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            LineToken::Other(open) if open == "{" || open == "[" || open == "(" => depth += 1,
            LineToken::Other(close) if close == "}" || close == "]" || close == ")" => {
                depth = depth.checked_sub(1)?;
            }
            LineToken::Other(name) | LineToken::Literal(name)
                if depth == 1
                    && name == key
                    && matches!(tokens.get(index + 1), Some(LineToken::Other(colon)) if colon == ":") =>
            {
                return tokens.get(index + 2);
            }
            _ => {}
        }
    }
    None
}

/// Whether an exact-message payload still pins this change (rule 4 with
/// rule 10's equality reading).
pub(super) fn exact_message_payload_credits(text: &str, facts: &ErrorChangeFacts) -> bool {
    let Some(pinned) = pinned_error(text) else {
        return false;
    };
    let classes = (
        facts.old_builtin_class.as_deref(),
        facts.new_builtin_class.as_deref(),
    );
    if facts.message_only {
        // The same class is thrown on both sides of a message change. A
        // `name` that neither side's built-in class carries fails on both.
        if let (ClassCheck::Name(name), (Some(old), Some(new))) = (&pinned.class, classes)
            && old != name
            && new != name
        {
            return false;
        }
        // Likewise an `instanceOf` that neither side's built-in class is and
        // that is not one of its built-in ancestors (`Error`, `Object`): a
        // built-in error is no instance of a sibling or of a user class, so
        // the check fails on both.
        if let (ClassCheck::InstanceOf(class), (Some(old), Some(new))) = (&pinned.class, classes)
            && class != "Error"
            && class != "Object"
            && old != class
            && new != class
        {
            return false;
        }
        // `node:assert` and AVA compare the message with strict equality.
        // Another site of the owner that may throw the pinned message lets
        // the test pass on both versions without reaching this one (#18868).
        return (facts.separates(|candidate| candidate == pinned.message)
            || facts.separates_shape(&pinned.message))
            && !facts.another_site_may_throw(&pinned.message);
    }
    // A change before the throw site (`if (a) throw ...` to `if (b) throw
    // ...`) keeps the existing reading. A built-in class swap (#17989) never
    // does: both versions carry the same message, so only a class check can
    // credit it.
    // Only a swap of the thrown built-in class goes to the class check. A
    // rewrite that keeps the class and the message (`"a b"` to `"a " +
    // "b"`) keeps the existing reading: the payload's message still pins
    // the line's mutants (verdict corpus `nodetest-charge-rejects-message`).
    let class_differs = matches!(classes, (Some(old), Some(new)) if old != new);
    if !facts.builtin_class_only
        && (!facts.throw_prefix_unchanged || !thrown_message_unchanged(facts) || !class_differs)
    {
        // A new throw of another text is not the error that the check saw.
        return !facts.adds_throw_of_other_message(|message| message == pinned.message);
    }
    // The change lies inside the thrown expression and the thrown message
    // is the same on both versions (`new TypeError("x")` to
    // `new RangeError("x")`): only the class check can separate them.
    match (&pinned.class, classes) {
        (ClassCheck::Name(name), (Some(old), Some(new))) => (old == name) != (new == name),
        (ClassCheck::InstanceOf(class), _) => facts.builtin_sibling_swap_pinned(class),
        _ => false,
    }
}

/// Both sides read the same thrown message, as plain text or as the same
/// pieces around the same interpolations.
fn thrown_message_unchanged(facts: &ErrorChangeFacts) -> bool {
    same_readable_message(facts.old_message.as_deref(), facts.new_message.as_deref())
        || (facts.old_shape.is_some() && facts.old_shape == facts.new_shape)
}

#[cfg(test)]
mod tests;
