//! The action line of a selected test gap (#14173, #20589).
//!
//! The finding digest states the concrete instruction as its `Next step`
//! line. `Start here` used to open with a pointer to it (`Safe next action:
//! follow the Next step below; ...`) and print the instruction eight lines
//! lower. The instruction now takes the pointer's place, directly under
//! `State:`, and the digest no longer repeats it, so the first thing a reader
//! meets is what to do. The line keeps its `Next step` label and bytes, so
//! the later lines that say "the Next step above" still name a line that is
//! above them.
//!
//! This is placement only. The digest decides whether a `Next step` exists
//! and what it says; nothing here writes or rewords an instruction.

/// The action line for a selected gap whose digest prints no `Next step`: it
/// names the digest lines a reader can act from.
pub(super) const NO_NEXT_STEP_LINE: &str = "  Safe next action: look at the reason and related test below before changing a test; this is static advisory evidence only\n";

/// True for the digest's `Next step` line in either prefix form.
fn is_next_step_line(line: &str) -> bool {
    line.starts_with("  Next step: ") || line.starts_with("  Next step — ")
}

/// True when a rendered finding digest carries a `Next step` line.
#[cfg(test)]
pub(super) fn digest_prints_next_step(digest: &str) -> bool {
    digest.lines().any(is_next_step_line)
}

/// Take the first `Next step` line out of a rendered finding digest and
/// return it, newline included, together with its wrapped continuation lines
/// (the digest wraps a long step onto four-space lines). `None`, with the
/// digest untouched, when the digest prints none.
pub(super) fn take_next_step_line(digest: &mut String) -> Option<String> {
    let mut offset = 0;
    let mut span: Option<(usize, usize)> = None;
    for line in digest.split_inclusive('\n') {
        match span {
            None if is_next_step_line(line) => span = Some((offset, offset + line.len())),
            None => {}
            Some((start, _)) if line.starts_with("    ") => {
                span = Some((start, offset + line.len()));
            }
            Some(_) => break,
        }
        offset += line.len();
    }
    let (start, end) = span?;
    let mut taken = digest[start..end].to_string();
    digest.replace_range(start..end, "");
    if !taken.ends_with('\n') {
        taken.push('\n');
    }
    Some(taken)
}

#[cfg(test)]
mod tests;
