//! Terminal-safe rendering of repository text.
//!
//! The character policy (`needs_terminal_escape`) lives in
//! `agent/loop_commands.rs`, which `xtask` includes by path; this module is the
//! library-only escape built on it, importable from any layer (reports, stderr
//! notices in analysis, workflow encoders).

use crate::agent::loop_commands::needs_terminal_escape;

/// Spell control and bidi characters so one logical printer entry cannot
/// expand into extra terminal rows. Unlike [`terminal_safe`], this also
/// escapes `\n` and `\t`. Machine formats keep the raw value.
pub(crate) fn single_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    for ch in text.chars() {
        if ch.is_control() || needs_terminal_escape(ch) {
            changed = true;
            out.push_str(&format!("\\u{{{:02x}}}", ch as u32));
        } else {
            out.push(ch);
        }
    }
    if changed { out } else { text.to_string() }
}

/// Spell a path for one line of human prose (#16455): a line break or tab in
/// a tracked file name renders as `\r`, `\n` or `\t`, so the name's tail
/// cannot print as its own line that reads like `ripr` output or a command.
/// Every other character, including `\` on Unix, is kept, so an ordinary path
/// renders byte for byte. Machine formats keep the raw value. Renderers reach
/// it through `crate::output::path::prose_path_text`.
pub(crate) fn prose_path_text(path: &str) -> String {
    if !path.contains(['\r', '\n', '\t']) {
        return path.to_string();
    }
    path.replace('\r', "\\r")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

/// Opens the runner's older workflow-command form.
const BRACKET_COMMAND: &str = "##[";

/// Make a finished human report safe to print to a terminal. Repository text
/// (assertion source, test names, observed values) reaches the report verbatim,
/// so a hostile repository could otherwise carry ESC/CSI/OSC sequences (clear
/// the screen, retitle the window), BEL, a bare CR that overwrites a line, or a
/// bidi override that reorders what the reader sees. Every control character
/// except `\n` and `\t`, and the bidi/invisible formatting characters, renders
/// as `\u{XX}`. Machine formats (JSON, SARIF) keep the raw value, escaped by
/// their own encoders.
///
/// A line whose text after leading whitespace starts with `::` also has that
/// first `:` spelled `\u{3a}` (#17467). Repository text can carry a real
/// newline (a multi-line string literal in a probed expression, an observed
/// value), and a CI log runner reads such a line as a workflow command
/// (`::error ...::`, `::add-mask::`, `::stop-commands::`). GitHub's runner trims
/// leading whitespace before matching, so indenting the line is not enough.
/// No line ripr writes itself starts with `::`, so only a repository-supplied
/// line can change. Use [`terminal_safe_inline`] for a fragment that is placed
/// inside a line, such as workflow-command data.
///
/// The runner also accepts the older `##[command]` form, and reads that one
/// anywhere in a line, so its first `#` is spelled `\u{23}` wherever it stands.
pub(crate) fn terminal_safe(text: String) -> String {
    let text = inert_workflow_command_lines(terminal_safe_inline(text));
    if text.contains(BRACKET_COMMAND) {
        text.replace(BRACKET_COMMAND, "\\u{23}#[")
    } else {
        text
    }
}

/// The character escape of [`terminal_safe`] without its line-start guard, for
/// text that is placed after other text on the same line (the data of a
/// workflow command that ripr emits on purpose, a location inside a message).
pub(crate) fn terminal_safe_inline(text: String) -> String {
    if !text.chars().any(needs_terminal_escape) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if needs_terminal_escape(ch) {
            out.push_str(&format!("\\u{{{:02x}}}", ch as u32));
        } else {
            out.push(ch);
        }
    }
    out
}

/// True when a CI runner would read `line` as a workflow command: after
/// leading whitespace, it starts with `::`.
fn reads_as_workflow_command(line: &str) -> bool {
    line.trim_start().starts_with("::")
}

/// Spell the first `:` of every line that [`reads_as_workflow_command`] as
/// `\u{3a}`, keeping its leading whitespace and every other character.
fn inert_workflow_command_lines(text: String) -> String {
    if !text.split('\n').any(reads_as_workflow_command) {
        return text;
    }
    let mut out = String::with_capacity(text.len() + 8);
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let body = line.trim_start();
        match body.strip_prefix(':') {
            Some(rest) if reads_as_workflow_command(line) => {
                out.push_str(line.strip_suffix(body).unwrap_or_default());
                out.push_str("\\u{3a}");
                out.push_str(rest);
            }
            _ => out.push_str(line),
        }
    }
    out
}

/// Make a serialized JSON document safe to print to a terminal without
/// breaking it. serde_json already escapes ASCII controls; C1 controls and
/// bidi characters stay raw inside strings, so they are spelled as `\uXXXX`,
/// which a JSON parser reads back as the same characters. Use this, not
/// [`terminal_safe`], for machine-readable documents printed to stderr.
pub(crate) fn json_terminal_safe(json: String) -> String {
    // `#` occurs only inside a JSON string, where its escape reads back the
    // same.
    let json = if json.contains(BRACKET_COMMAND) {
        json.replace(BRACKET_COMMAND, "\\u0023#[")
    } else {
        json
    };
    if !json.chars().any(needs_terminal_escape) {
        return json;
    }
    let mut out = String::with_capacity(json.len());
    for ch in json.chars() {
        if needs_terminal_escape(ch) {
            // JSON \u escapes are UTF-16 code units: astral characters need a
            // surrogate pair, not one five-digit escape.
            let mut units = [0u16; 2];
            for unit in ch.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(kani)]
#[path = "terminal_text_kani.rs"]
mod kani_proofs;

#[cfg(test)]
mod tests;
