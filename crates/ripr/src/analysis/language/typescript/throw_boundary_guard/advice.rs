//! What a repair should ask for at a limit the edit makes throw (#21886).
//!
//! `if (n > 50) throw new RangeError("too big")` changed to `n >= 50` throws at
//! 50, so `expect(load(50)).toBe(expected)` cannot pass there. The check that
//! tells the versions apart names the thrown error.

use super::*;

/// The `toThrow` argument for the changed limit's own input: the literal
/// message of a built-in error, else the thrown class, else nothing. `None`
/// when the edit does not make exactly that input start to throw.
pub(crate) fn ts_boundary_throw_argument(
    owner: &TypeScriptOwner,
    line_text: &str,
    (line, old): (usize, &str),
) -> Option<String> {
    let (current, before) = (line_text.trim(), old.trim());
    [("<", "<="), (">", ">=")]
        .into_iter()
        .any(|(strict, inclusive)| before.replacen(strict, inclusive, 1) == current)
        .then_some(())?;
    let guard = changed_throw_guard(owner, line_text, (line, old), None)?;
    guard_boundary(line_text, owner)?;
    let message = guard.message.filter(|message| !message.is_empty());
    Some(match message {
        Some(message) => serde_json::to_string(&message).ok()?,
        None => guard.class.unwrap_or_default(),
    })
}
