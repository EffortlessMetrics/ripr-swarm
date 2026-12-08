//! Terminal-safe rendering of repository text.
//!
//! The character policy (`needs_terminal_escape`) lives in
//! `agent/loop_commands.rs`, which `xtask` includes by path; this module is the
//! library-only escape built on it, importable from any layer (reports, stderr
//! notices in analysis, workflow encoders).

use crate::agent::loop_commands::needs_terminal_escape;

/// Make a finished human report safe to print to a terminal. Repository text
/// (assertion source, test names, observed values) reaches the report verbatim,
/// so a hostile repository could otherwise carry ESC/CSI/OSC sequences (clear
/// the screen, retitle the window), BEL, a bare CR that overwrites a line, or a
/// bidi override that reorders what the reader sees. Every control character
/// except `\n` and `\t`, and the bidi/invisible formatting characters, renders
/// as `\u{XX}`. Machine formats (JSON, SARIF) keep the raw value, escaped by
/// their own encoders.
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

pub(crate) fn terminal_safe(text: String) -> String {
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

/// Make a serialized JSON document safe to print to a terminal without
/// breaking it. serde_json already escapes ASCII controls; C1 controls and
/// bidi characters stay raw inside strings, so they are spelled as `\uXXXX`,
/// which a JSON parser reads back as the same characters. Use this, not
/// [`terminal_safe`], for machine-readable documents printed to stderr.
pub(crate) fn json_terminal_safe(json: String) -> String {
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
