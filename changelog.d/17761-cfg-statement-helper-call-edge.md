<!-- section: Fixed -->
- A `#[cfg(..)]` attribute on one statement of a Rust test helper no longer
  hides the helper's other, unattributed calls to the owner. The gated
  statement's own calls and assertions still earn nothing, and an attribute on
  the helper itself, an inner attribute or a nested item still refuses the
  helper, so a gated statement never gains credit (#17761).
