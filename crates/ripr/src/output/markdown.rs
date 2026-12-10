/// Shell disclosure shown before generated command fences (#2628).
///
/// The command strings come from `agent::loop_commands::shell_arg`, which
/// quotes for the shell family of the running host (#7729): POSIX single
/// quotes off Windows, double quotes on it. [`command_shell_disclosure`]
/// picks the host-appropriate text so the prose never claims a shell the
/// printed commands do not parse in. On both hosts a fenced command is
/// paired with a PowerShell translation derived by [`powershell_command`]
/// when the translation differs ([`powershell_form`]). Shared here — beside
/// the translation it describes — so the fenced command surfaces do not fork
/// one disclosure per module.
pub(crate) const COMMAND_SHELL_DISCLOSURE: &str = "Commands are written for Bash, with POSIX single-quote quoting and `>` redirection. A PowerShell form follows a command only when PowerShell needs a different one: doubled-quote escaping, the `&` call operator before a quoted program path, or a guarded BOM-free UTF-8 write in place of `>`. A command with no PowerShell form after it runs unchanged in PowerShell, unless a line says its PowerShell form is unavailable. cmd.exe is not supported. On Windows, use either Git Bash or PowerShell. WSL bash is not a drop-in substitute: paths keep their Windows drive-letter prefix, which WSL resolves as a relative path.\n\n";

/// Host-appropriate variant of [`COMMAND_SHELL_DISCLOSURE`] for Windows
/// hosts (#7729): the renderer double-quotes there, so the commands paste
/// into cmd.exe and PowerShell (and Git Bash for paths without `$` or
/// backtick content), and saying cmd.exe is unsupported would be false.
/// #8152 review: PowerShell expands `$` and backtick inside double quotes
/// just as Git Bash does, so a value carrying those characters keeps the
/// single-quote form instead of the unsafe double-quoted one.
pub(crate) const COMMAND_SHELL_DISCLOSURE_WINDOWS: &str = "Commands are written for the Windows console: arguments are double-quoted, the one form cmd.exe, PowerShell, and Git Bash all honor for spaced paths. A value carrying `$` or backtick keeps the single-quote form instead — both Git Bash and PowerShell would expand it inside double quotes — so paste that value in Git Bash or PowerShell, not cmd.exe (cmd.exe passes single quotes through as literal characters); the same routing applies to a value carrying `%`, which cmd.exe expands even inside double quotes. An interior `\"` in an argument is kept by cmd.exe and PowerShell but dropped by Git Bash (`\"` cannot occur in a Windows filename, so this touches only exotic non-path arguments). A PowerShell form follows a command only when PowerShell needs a different one: the `&` call operator before a quoted program path, or a guarded BOM-free UTF-8 write in place of `>`. A command that begins with a `NAME=value` environment assignment is Bash syntax only: PowerShell writes it differently (`$env:NAME = 'value'`, which its PowerShell form already does), and cmd.exe rejects it as an unrecognized command. Paste the PowerShell form, or in cmd.exe run `set NAME=value` on its own line first and then the command without the assignment. A command with no PowerShell form after it runs unchanged in cmd.exe and PowerShell, unless a line says its PowerShell form is unavailable. Values containing control characters keep an explicit bash escape form; paste those in Git Bash or PowerShell. WSL bash is not a drop-in substitute: paths keep their Windows drive-letter prefix, which WSL resolves as a relative path.\n\n";

/// One-line shell note for the `ripr status` polling surface (#13242).
///
/// The quickstart wires agents to poll plain `ripr status --root .`, and on
/// Windows the per-poll note used to be the full [`COMMAND_SHELL_DISCLOSURE_WINDOWS`]
/// paragraph (~1,300 chars, 73% of a real poll's output). Each poll is a fresh
/// process, so a within-process "show it once" cannot work without making the
/// read-only status command write marker state; instead the default poll
/// carries one line that keeps the host shell boundary claim and names the
/// documented route back to the full disclosure (the global `-v`/`--verbose`
/// flag, which renders [`agent_status_shell_disclosure`]'s legacy text). The
/// command-specific PowerShell fence or unavailable line below the command is
/// unaffected and still renders per command.
pub(crate) fn status_poll_shell_note(windows_host: bool) -> &'static str {
    if windows_host {
        "Commands are written for the Windows console: arguments are double-quoted, the one form cmd.exe, PowerShell, and Git Bash all honor. A `powershell` fence follows only when PowerShell needs a different form. Full shell-quoting disclosure (`$`/backtick/`%` values, `NAME=value` prefixes, WSL limits): rerun with `-v`/`--verbose`.\n\n"
    } else {
        "Commands are written for Bash; cmd.exe is not supported. A `powershell` fence follows only when PowerShell needs a different form. Full shell-quoting disclosure: rerun with `-v`/`--verbose`.\n\n"
    }
}

/// Shell note for the `ripr status` markdown surface (#13242). With `verbose`
/// this returns the legacy bytes exactly: the full host disclosure for a
/// command with a second form, the #11570 short note ("runs unchanged in
/// PowerShell") for one that does not. Without it, [`status_poll_shell_note`]'
/// one-liner keeps repeat polls small on both hosts while the boundary claim
/// stays in the output.
/// `windows_host` is a parameter (the `shell_arg_for`/`powershell_command_for`
/// pattern, #4378/#8152) so both hosts' notes are pinned on any machine.
pub(crate) fn agent_status_shell_disclosure(
    same_as_bash: bool,
    windows_host: bool,
    verbose: bool,
) -> &'static str {
    if !verbose {
        return status_poll_shell_note(windows_host);
    }
    if windows_host {
        return COMMAND_SHELL_DISCLOSURE_WINDOWS;
    }
    if same_as_bash {
        "This command is written for Bash and runs unchanged in PowerShell. cmd.exe is not supported.\n\n"
    } else {
        COMMAND_SHELL_DISCLOSURE
    }
}

/// The shell disclosure for the running host (#7729).
pub(crate) fn command_shell_disclosure() -> &'static str {
    if cfg!(windows) {
        COMMAND_SHELL_DISCLOSURE_WINDOWS
    } else {
        COMMAND_SHELL_DISCLOSURE
    }
}

/// One-line claim for a command whose PowerShell form was translated
/// (`PowershellForm::Translated`), host-aware (#7729).
pub(crate) fn translated_form_claim() -> &'static str {
    if cfg!(windows) {
        "The first form uses Windows double-quote quoting, which cmd.exe, PowerShell, and Git Bash all accept for paths without `$` or backtick content."
    } else {
        "The first form is written for Bash; cmd.exe is not supported."
    }
}

/// One-line claim for a command that runs unchanged in PowerShell
/// (`PowershellForm::SameAsBash`), host-aware (#7729).
pub(crate) fn unchanged_form_claim() -> &'static str {
    if cfg!(windows) {
        "It runs unchanged in cmd.exe, PowerShell, and Git Bash."
    } else {
        "It runs unchanged in Bash and PowerShell; cmd.exe is not supported."
    }
}

pub(crate) fn render_string_section(out: &mut String, title: &str, values: &[String]) {
    out.push_str(&format!("\n## {title}\n\n"));
    if values.is_empty() {
        out.push_str("- none\n");
    } else {
        for value in values {
            out.push_str(&format!("- {}\n", markdown_text(value)));
        }
    }
}

pub(crate) fn markdown_text(value: &str) -> String {
    value.replace('\\', "\\\\")
}

/// Render `text` as one CommonMark inline code span, delimiters included.
///
/// Untrusted text (paths, changed expressions, owner and test names) reaches
/// PR comments and step summaries through code spans. A backslash does not
/// escape a backtick inside a code span, so a lone backtick in the text used
/// to close a single-backtick span early and let `@mention` or raw HTML after
/// it render live. Here the delimiter is a backtick run one longer than the
/// longest run inside the text, so no run inside can close the span. Line
/// endings become spaces so the span stays on one line and a blank line
/// cannot end the paragraph. One space pads each side when the text starts or
/// ends with a backtick, or when it starts and ends with a space (CommonMark
/// strips exactly one such space pair). Empty text renders as `` ` ` ``.
///
/// Ordinary text without backticks renders as `` `text` ``, byte-identical to
/// the plain `format!("`{text}`")` it replaces. The result is for block and
/// list contexts; a GFM table cell additionally needs `|` escaped as `\|`.
pub(crate) fn code_span(text: &str) -> String {
    let text = one_line(text);
    if text.is_empty() {
        return "` `".to_string();
    }
    let mut longest_run = 0usize;
    let mut run = 0usize;
    for ch in text.chars() {
        if ch == '`' {
            run += 1;
            longest_run = longest_run.max(run);
        } else {
            run = 0;
        }
    }
    let fence = "`".repeat(longest_run + 1);
    let edge_backtick = text.starts_with('`') || text.ends_with('`');
    let stripped_space_pair =
        text.starts_with(' ') && text.ends_with(' ') && text.chars().any(|ch| ch != ' ');
    let pad = if edge_backtick || stripped_space_pair {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// Content of `text` when the whole of it is exactly one inline code span as
/// [`code_span`] renders it, else `None`. It inverts [`code_span`] for text
/// without line endings, so a renderer reading a section back from a posted
/// comment body recovers the original value, backticks included.
pub(crate) fn code_span_content(text: &str) -> Option<String> {
    let fence_len = text.chars().take_while(|ch| *ch == '`').count();
    if fence_len == 0 || text.len() < fence_len * 2 {
        return None;
    }
    // Backticks are one byte each, so byte offsets from the fence length are
    // exact; `get` refuses a split inside a multi-byte character.
    let fence = text.get(..fence_len)?;
    let inner = text.get(fence_len..text.len() - fence_len)?;
    let closing = text.get(text.len() - fence_len..)?;
    if closing != fence || inner.is_empty() || inner.ends_with('`') {
        return None;
    }
    // A run of exactly `fence_len` backticks inside would close the span early.
    let mut run = 0usize;
    for ch in inner.chars().chain(std::iter::once(' ')) {
        if ch == '`' {
            run += 1;
        } else {
            if run == fence_len {
                return None;
            }
            run = 0;
        }
    }
    let content = match inner
        .strip_prefix(' ')
        .and_then(|rest| rest.strip_suffix(' '))
    {
        Some(stripped) if inner.chars().any(|ch| ch != ' ') => stripped,
        _ => inner,
    };
    Some(content.to_string())
}

/// [`code_span`] for a GFM table cell: every `|` becomes `\|`, so a pipe in
/// the text cannot split the cell. GFM unescapes `\|` inside the cell before
/// it parses the code span, so the span still shows a bare `|`.
pub(crate) fn table_code_span(text: &str) -> String {
    code_span(text).replace('|', "\\|")
}

/// Untrusted prose for a Markdown block (a comment section or a paragraph):
/// neutralises `@mention` and raw HTML outside real code spans/blocks while
/// preserving other Markdown formatting. Source offsets avoid AST reformatting.
pub(crate) fn prose(text: &str) -> String {
    let mut current = text.to_string();
    loop {
        let rendered = prose_once(&current);
        if rendered == current {
            return rendered;
        }
        // Escaping an HTML block can turn following indented code into prose.
        // Reparse until code protection is valid in the emitted context too.
        // Each changed pass consumes an unescaped backtick, HTML opener or
        // mention prefix; escapes are never reversed, so this terminates.
        current = rendered;
    }
}

fn prose_once(text: &str) -> String {
    use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};

    let parser = Parser::new_ext(text, Options::ENABLE_TABLES);
    let mut protected = Vec::new();
    // Reference definitions do not emit events. Preserve their destination and
    // title, but still neutralize the label just like its visible reference.
    for (_, definition) in parser.reference_definitions().iter() {
        let source = &text[definition.span.clone()];
        let mut chars = source.char_indices();
        while let Some((offset, ch)) = chars.next() {
            if ch == '\\' {
                chars.next();
            } else if ch == ']' && source[offset..].starts_with("]:") {
                protected.extend(reference_label_code_ranges(
                    &source[..offset + 1],
                    definition.span.start,
                ));
                protected.push(definition.span.start + offset + 2..definition.span.end);
                break;
            }
        }
    }

    let mut labels: Vec<(usize, Option<LinkType>)> = Vec::new();
    // Inline spans cannot cross CommonMark block boundaries or GFM table cells.
    // The parser's ranges are UTF-8 byte boundaries in this exact source.
    for (event, range) in parser.into_offset_iter() {
        match event {
            Event::Start(tag @ (Tag::Link { .. } | Tag::Image { .. })) => {
                if let Some((end, _)) = labels.last_mut() {
                    *end = (*end).max(range.end);
                }
                let (prefix_len, protected_type) = match tag {
                    Tag::Link { link_type, .. }
                        if matches!(link_type, LinkType::Inline | LinkType::Reference) =>
                    {
                        (1, Some(link_type))
                    }
                    Tag::Image {
                        link_type: LinkType::Reference,
                        ..
                    } => (2, Some(LinkType::Reference)),
                    Tag::Image { .. } => (2, None),
                    _ => (1, None),
                };
                labels.push((range.start + prefix_len, protected_type));
            }
            Event::End(TagEnd::Link | TagEnd::Image) => {
                if let Some((end, Some(link_type))) = labels.pop() {
                    // Child events cover the visible label, including markup.
                    // Protect inline destination/title syntax or code within a
                    // reference identifier. Copying the whole link would leave
                    // visible label HTML/mentions live.
                    if link_type == LinkType::Inline {
                        protected.push(end..range.end);
                    } else {
                        protected.extend(reference_label_code_ranges(&text[end..range.end], end));
                    }
                }
            }
            _ => {
                if let Some((end, _)) = labels.last_mut() {
                    *end = (*end).max(range.end);
                }
                if matches!(event, Event::Code(_) | Event::Start(Tag::CodeBlock(_))) {
                    protected.push(range);
                }
            }
        }
    }
    copy_protected(text, protected, false)
}

/// Copy `protected` byte ranges of `text` verbatim and neutralise the rest.
fn copy_protected(
    text: &str,
    mut protected: Vec<std::ops::Range<usize>>,
    literal_markup: bool,
) -> String {
    protected.sort_unstable_by_key(|range| range.start);
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for range in protected {
        if range.end <= copied {
            continue;
        }
        if range.start > copied {
            out.push_str(&neutralize(&text[copied..range.start], literal_markup));
        }
        out.push_str(&text[range.start.max(copied)..range.end]);
        copied = range.end;
    }
    out.push_str(&neutralize(&text[copied..], literal_markup));
    out
}

// Reference identifiers are not emitted as inline events. Match the visible
// label's code-sensitive neutralization in both definitions and explicit uses;
// otherwise a shortcut like [`code`] no longer resolves after escaping. Parse
// the bracketed spelling so indentation cannot turn a label into a code block.
fn reference_label_code_ranges(
    label: &str,
    offset: usize,
) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    use pulldown_cmark::{Event, Options, Parser};

    Parser::new_ext(label, Options::ENABLE_TABLES)
        .into_offset_iter()
        .filter_map(move |(event, range)| {
            matches!(event, Event::Code(_)).then_some(offset + range.start..offset + range.end)
        })
}

/// Untrusted prose on one line (a list item or a heading): line endings
/// become spaces so the text cannot start a new block. Like [`prose`], only
/// code spans the Markdown parser confirms stay verbatim (#15127): a lexical
/// backtick pair can straddle a link destination, title or autolink that the
/// parser consumes, which would leave a later tag or mention live.
pub(crate) fn inline_prose(text: &str) -> String {
    inline_prose_with(text, false)
}

/// [`inline_prose`] that also renders `*`, `_`, `[` and `]` literally outside
/// code spans, for free text that must not turn into emphasis or a link.
pub(crate) fn inline_prose_literal(text: &str) -> String {
    inline_prose_with(text, true)
}

/// [`inline_prose_literal`] for a GFM table cell: `|` also becomes `\|`, so
/// repository free text (an owner, a reason) renders neither a link, emphasis
/// nor a new column (#17514).
pub(crate) fn table_cell_literal(text: &str) -> String {
    inline_prose_literal(text).replace('|', "\\|")
}

/// [`inline_prose`] for a GFM table cell: `|` also becomes `\|`.
pub(crate) fn table_cell_text(text: &str) -> String {
    inline_prose(text).replace('|', "\\|")
}

fn inline_prose_with(text: &str, literal_markup: bool) -> String {
    let mut current = one_line(text);
    loop {
        let rendered = inline_prose_once(&current, literal_markup);
        if rendered == current {
            return rendered;
        }
        // Escaping a backtick can change which spans the parser sees, so
        // reparse until stable. Each changed pass escapes a backtick, HTML
        // opener, mention prefix or literal marker and escapes are never
        // reversed, so this terminates.
        current = rendered;
    }
}

fn inline_prose_once(text: &str, literal_markup: bool) -> String {
    use pulldown_cmark::{Event, Options, Parser};

    // Parse in inline context: the text is emitted inside a list item, heading
    // or table cell, so a leading `#`, `>` or indentation must not become a
    // block here. The sentinel shifts every parser offset by its length.
    const SENTINEL: &str = "x ";
    let framed = format!("{SENTINEL}{text}");
    // Keep parser-confirmed code spans verbatim. A run of backticks the parser
    // left as literal text pairs with nothing here, so it also stays as it was;
    // a backtick the parser consumed elsewhere (a link destination, title or
    // autolink) is escaped.
    let protected = Parser::new_ext(&framed, Options::ENABLE_TABLES)
        .into_offset_iter()
        .filter_map(|(event, range)| {
            let start = range.start.checked_sub(SENTINEL.len())?;
            let end = range.end.checked_sub(SENTINEL.len())?;
            let keep = match event {
                Event::Code(_) => true,
                Event::Text(literal) => !literal.is_empty() && literal.chars().all(|ch| ch == '`'),
                _ => false,
            };
            keep.then_some(start..end)
        })
        .collect();
    copy_protected(text, protected, literal_markup)
}

fn one_line(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\r', '\n'], " ")
}

/// Neutralise untrusted prose outside code spans (#4468).
///
/// `@` followed by a username character gains a word joiner (U+2060), so
/// GitHub renders the text but does not notify the named user or team, and
/// `<` becomes `&lt;`, so no raw HTML or autolink renders. Callers copy
/// parser-confirmed code ranges verbatim first; every other backtick is
/// escaped so neutralizing an HTML block cannot
/// create a new span across what used to be a block boundary. A backslash escape
/// is copied as a pair, so an escaped backtick opens no span; `\@` is not a
/// pair, since the escaped `@` still renders as a mention. The result is
/// idempotent, so text read back from a posted body can be rendered again.
fn neutralize(text: &str, literal_markup: bool) -> String {
    let chars = text.chars().collect::<Vec<_>>();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    while let Some(&ch) = chars.get(index) {
        match ch {
            '\\' => match chars.get(index + 1) {
                Some(&next) if next.is_ascii_punctuation() && next != '@' => {
                    out.push(ch);
                    out.push(next);
                    index += 2;
                }
                _ => {
                    out.push(ch);
                    index += 1;
                }
            },
            '`' => {
                out.push_str("\\`");
                index += 1;
            }
            '<' => {
                out.push_str("&lt;");
                index += 1;
            }
            '@' => {
                out.push('@');
                if chars
                    .get(index + 1)
                    .is_some_and(|next| next.is_ascii_alphanumeric() || *next == '-')
                {
                    out.push('\u{2060}');
                }
                index += 1;
            }
            '*' | '_' | '[' | ']' if literal_markup => {
                out.push('\\');
                out.push(ch);
                index += 1;
            }
            _ => {
                out.push(ch);
                index += 1;
            }
        }
    }
    out
}

/// One-line disclosure emitted in place of a PowerShell variant when the bash
/// command is unsupported or compound and no honest translation exists
/// (#2628). Standalone emitters append the sentence period; emitters that
/// name the command append `: <command>`.
pub(crate) const POWERSHELL_UNAVAILABLE_DISCLOSURE: &str =
    "PowerShell form unavailable for unsupported or compound commands";

/// What a generated-command surface prints after a Bash command.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum PowershellForm {
    /// The command runs unchanged in PowerShell; print no second form. A
    /// byte-identical PowerShell block read as a second, different command
    /// (onboarding re-walk F60-12).
    SameAsBash,
    /// PowerShell needs this different form.
    Translated(String),
    /// No honest translation exists (a compound command); print
    /// [`POWERSHELL_UNAVAILABLE_DISCLOSURE`].
    Unavailable,
}

/// Classify [`powershell_command`]'s result for one Bash command. Fenced
/// surfaces and plain-text [`powershell_text_variant`] both consume this
/// tri-state: a translated line, silence when the command is identical, and
/// [`POWERSHELL_UNAVAILABLE_DISCLOSURE`] when no honest translation exists.
pub(crate) fn powershell_form(command: &str) -> PowershellForm {
    match powershell_command(command) {
        None => PowershellForm::Unavailable,
        Some(line) if line == command => PowershellForm::SameAsBash,
        Some(line) => PowershellForm::Translated(line),
    }
}

/// Read `typescript_package_root` from a gap-ledger record or embedded evidence lines.
pub(crate) fn typescript_package_root_from_gap_record(
    record: &serde_json::Value,
) -> Option<String> {
    record
        .get("typescript_package_root")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            record.get("evidence").and_then(|evidence| {
                evidence.as_array().and_then(|lines| {
                    lines
                        .iter()
                        .filter_map(serde_json::Value::as_str)
                        .find_map(|line| {
                            line.strip_prefix("typescript_package_root: ")
                                .map(str::trim)
                                .filter(|value| !value.is_empty())
                                .map(str::to_string)
                        })
                })
            })
        })
}

/// Effective working directory for advisory command context: nested TypeScript
/// packages run from their package root, not the repository root (#5439).
pub(crate) fn command_context_directory(
    workspace_root: &std::path::Path,
    record: &serde_json::Value,
) -> std::path::PathBuf {
    match confined_typescript_package_directory(workspace_root, record) {
        Some(directory) => directory,
        None => workspace_root.to_path_buf(),
    }
}

/// Resolve a ledger `typescript_package_root` (or a Python record's
/// `verify_cwd`, #15302) to a directory under `workspace_root`.
fn confined_typescript_package_directory(
    workspace_root: &std::path::Path,
    record: &serde_json::Value,
) -> Option<std::path::PathBuf> {
    let rel = typescript_package_root_from_gap_record(record).or_else(|| {
        record
            .get("verify_cwd")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    })?;
    confined_nested_directory(workspace_root, &rel)
}

pub(crate) fn confined_nested_directory(
    workspace_root: &std::path::Path,
    rel: &str,
) -> Option<std::path::PathBuf> {
    use std::path::Component;
    if rel == "." {
        return None;
    }
    let rel_path = std::path::Path::new(rel);
    if rel_path.is_absolute()
        || rel_path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return None;
    }
    let joined = workspace_root.join(rel_path);
    let workspace = workspace_root.canonicalize().ok()?;
    let resolved = joined.canonicalize().ok()?;
    if !resolved.is_dir() || !resolved.starts_with(&workspace) {
        return None;
    }
    Some(resolved)
}

/// True when a Python record names a nonblank `verify_cwd` (and no TypeScript
/// package root) that does not resolve to a directory under `workspace_root`.
fn python_verify_cwd_unconfined(
    workspace_root: &std::path::Path,
    record: &serde_json::Value,
) -> bool {
    let declared = record
        .get("verify_cwd")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|value| !value.trim().is_empty());
    declared
        && typescript_package_root_from_gap_record(record).is_none()
        && confined_typescript_package_directory(workspace_root, record).is_none()
}

/// Clipboard verify command for nested TypeScript packages (#5439) and nested
/// Python projects (`verify_cwd`, #15500) when a rooted Bash form exists;
/// otherwise withhold the clipboard value. A Python directory that cannot be
/// confined under `workspace_root` yields nothing, never a root-bound command
/// that cannot find its test.
pub(crate) fn verify_command_clipboard_for_record(
    workspace_root: &std::path::Path,
    record: &serde_json::Value,
    verify: &str,
) -> Option<String> {
    if typescript_package_root_from_gap_record(record).is_none() {
        let cwd = record
            .get("verify_cwd")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())?;
        confined_nested_directory(workspace_root, cwd)?;
    }
    let directory = command_context_directory(workspace_root, record);
    let context = selected_command_context(&directory, verify, verify);
    let bash = context
        .get("verify")
        .and_then(|forms| forms.get("bash"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|command| !command.is_empty())?;
    Some(bash.to_string())
}

/// Advisory command context: verify runs from the nested package directory when
/// known; receipt stays rooted at the workspace (#5439).
pub(crate) fn selected_nested_verify_command_context(
    workspace_root: &std::path::Path,
    record: &serde_json::Value,
    verify: &str,
    receipt: &str,
) -> serde_json::Value {
    let verify_root = command_context_directory(workspace_root, record);
    let mut context = selected_command_context(&verify_root, verify, verify);
    // A Python record's verify command is spelled relative to its nested
    // project (#15302). When that directory cannot be confined under the
    // selected root, a root-rooted form would print a command that cannot
    // find its test: withhold the verify forms instead. `cwd` stays the
    // selected root so the packet still validates and the receipt form holds.
    if python_verify_cwd_unconfined(workspace_root, record)
        && let Some(object) = context.as_object_mut()
    {
        object.insert(
            "verify".to_string(),
            serde_json::json!({
                "bash": null,
                "powershell": null,
                "recovery": "The nested Python project directory named by verify_cwd is missing or outside the selected root; rerun ripr check from this checkout and regenerate the packet.",
            }),
        );
    }
    if record.get("project_verify").is_some()
        && let Ok(typed) =
            serde_json::from_value::<crate::output::gap_decision_ledger::GapRecord>(record.clone())
        && typed.verification_commands.first().map(String::as_str) == Some(verify)
        && let Some(project) =
            crate::output::python_repair_card::ProjectPytestRoute::from_record(&typed)
                .and_then(|route| route.bound(workspace_root))
    {
        context["project_verify"] = project;
    }
    let receipt_context = selected_command_context(workspace_root, receipt, receipt);
    if let Some(object) = context.as_object_mut() {
        object.insert(
            "receipt".to_string(),
            receipt_context
                .get("receipt")
                .cloned()
                .unwrap_or(serde_json::Value::Null),
        );
    }
    context
}

/// Advisory human forms for the current ledger selection. Raw verification
/// and receipt strings retain their identity; this is not a CommandSpec and
/// grants no execution, eligibility, or receipt authority.
pub(crate) fn selected_command_context(
    root: &std::path::Path,
    verify: &str,
    receipt: &str,
) -> serde_json::Value {
    let cwd = root
        .canonicalize()
        .ok()
        .filter(|path| path.is_dir())
        .and_then(|path| crate::output::path::command_root_display(root, &path).ok());
    serde_json::json!({
        "authority": "advisory_display_only",
        "cwd": cwd,
        "verify": rooted_command_forms(cwd.as_deref(), verify),
        "receipt": rooted_command_forms(cwd.as_deref(), receipt),
    })
}

fn rooted_command_forms(cwd: Option<&str>, command: &str) -> serde_json::Value {
    let unavailable = |recovery: &str| {
        serde_json::json!({
            "bash": null, "powershell": null, "recovery": recovery,
        })
    };
    let Some(cwd) = cwd else {
        return unavailable(
            "Selected root is unavailable or cannot be represented losslessly; restore access or use a UTF-8 alias and rerun first-pr with --root naming the existing repository.",
        );
    };
    if cwd.contains(['\r', '\n']) || command.contains(['\r', '\n']) {
        return unavailable(
            "Selected-root command form is unavailable for multiline paths or commands; use a single-line alias or command and regenerate the packet.",
        );
    }
    // Bash argument syntax has its own bounded decision: PowerShell
    // translation eligibility must not suppress valid Bash arguments.
    if command.trim().is_empty() || has_unsupported_shell_syntax(command.trim(), true) {
        return unavailable(
            "Selected-root command form is unavailable for unsupported shell syntax; inspect the raw command in JSON, run it from the selected repository, and preserve its exit status before recording a receipt.",
        );
    }
    let root = crate::agent::loop_commands::shell_arg(cwd);
    serde_json::json!({
        "bash": format!("(cd -P -- {root} && {command})"),
        "powershell": null,
        "recovery": "PowerShell selected-root form is unavailable because generic shell text does not establish native exit-status semantics. In Git Bash (not WSL) or a Unix shell, use the Bash form. In PowerShell, inspect the raw command in JSON, run it from the selected repository, and check its exit status before recording a receipt.",
    })
}

/// Consume a carried presentation context, without interpreting raw command
/// strings again. Returning false preserves the explicit legacy no-context
/// route. A present but incomplete context under-emits instead of falling back
/// to an unrooted command.
pub(crate) fn push_context_command(
    out: &mut String,
    context: Option<&serde_json::Value>,
    step: &str,
    label: &str,
) -> bool {
    let Some(context) = context else {
        return false;
    };
    let forms = context.get(step);
    let bash = forms
        .and_then(|value| value.get("bash"))
        .and_then(serde_json::Value::as_str);
    let powershell = forms
        .and_then(|value| value.get("powershell"))
        .and_then(serde_json::Value::as_str);
    if let Some(command) = bash {
        out.push_str(&format!("{label}: {}\n", code_span(command)));
    }
    if let Some(command) = powershell {
        out.push_str(&format!("{label} (PowerShell): {}\n", code_span(command)));
    }
    if bash.is_none() || powershell.is_none() {
        let recovery = forms.and_then(|value| value.get("recovery"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Command context is unavailable; rerun first-pr with --root naming the existing repository.");
        let unavailable_label = if bash.is_some() {
            format!("{label} (PowerShell)")
        } else {
            label.to_string()
        };
        out.push_str(&format!(
            "{unavailable_label} unavailable: {}\n",
            inline_prose(recovery)
        ));
    }
    true
}

/// Statement that makes PowerShell decode the captured producer stdout as
/// UTF-8. PowerShell decodes native stdout with `[Console]::OutputEncoding`,
/// which is the OEM code page (437, 850, ...) in Windows PowerShell 5.1 and
/// in pwsh without the UTF-8 system locale, so a non-ASCII byte such as the
/// `—` in check JSON was re-encoded as `ΓÇö` before the BOM-free write and
/// broke `agent verify` content commitments. The setter fails without an
/// attached console; the `catch` keeps the command running in that case,
/// where there is also no console code page to misdecode through.
const POWERSHELL_UTF8_STDOUT: &str =
    "try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch {}; ";

/// Saves the session's console encoding before [`POWERSHELL_UTF8_STDOUT`]
/// so the capture can restore it: the setting is process-wide, and a pasted
/// line must not leave later native tools in a long-lived session decoding
/// their OEM output as UTF-8.
const POWERSHELL_SAVE_ENCODING: &str = "$riprEncoding = [Console]::OutputEncoding; ";

/// Restores the saved encoding in a `finally`, so a throwing capture
/// restores it too.
const POWERSHELL_RESTORE_ENCODING: &str =
    " finally { try { [Console]::OutputEncoding = $riprEncoding } catch {} }";

/// Translate a bash-rendered advisory command into its PowerShell form.
///
/// The bash string stays authoritative (`agent::loop_commands::shell_arg`
/// renders it); this derives a copy-pasteable PowerShell equivalent so a
/// Windows reader is not left with bash source that cmd.exe reads as literal
/// quotes and PowerShell rejects at the `'\''` escape (#2628). Translations
/// applied:
///
/// - Compound bash commands (`&&`, `||`, `;`, bare line separators, heredocs,
///   input redirection, command substitution outside quoted regions) return [`None`]:
///   re-tokenizing them as PowerShell would be a second shell parser, so the
///   caller under-emits — bash form plus
///   [`POWERSHELL_UNAVAILABLE_DISCLOSURE`] — instead of shipping a line that
///   is invalid or semantically different (PR #3625 review, devin BUG).
/// - PowerShell single quotes are also literal inside, but its doubling idiom
///   differs: bash closes, escapes, and reopens (`'\''`) where PowerShell
///   doubles in place (`''`). That rewrite applies only outside double-quoted
///   regions. Inside double quotes the same four characters are literal data:
///   a Windows console-form path whose component boundary is `'\''` (an
///   apostrophe-ending name followed by a name that starts with apostrophes)
///   must keep the separator (#8260).
/// - bash `>` redirection becomes a .NET write with BOM-free UTF-8, so Windows
///   PowerShell 5.1 does not produce a UTF-16 or BOM-prefixed file that JSON
///   consumers would reject. The target is rendered as a PowerShell string
///   literal — method-call arguments parse in expression mode, where a bare
///   path is a parse error (PR #3617 review) — and the redirect is detected
///   only outside single- and double-quoted regions, so a quoted `>` inside
///   an argument cannot hijack it. A quote of the other kind is literal data.
///   A second redirect withholds: anything after the first operator is the
///   artifact path, and `>` is not a valid Windows filename character.
/// - The artifact write is guarded: the invocation's output is captured, the
///   write happens only `if ($LASTEXITCODE -eq 0)`, and a nonzero status
///   throws `"ripr exited with code $LASTEXITCODE"`. Without the guard, a
///   nonzero `ripr` exit still published the artifact and exited 0, so a
///   failed step looked complete (PR #3625 review, codex P1). The failure
///   surfaces as `throw`, not `exit`: `throw` aborts a pasted or scripted
///   block — so in a composed fence a failed snapshot stops the sequence
///   before its outcome command — while leaving an interactive session open
///   where `exit` would close it (PR #3625 follow-up review).
/// - The captured text is normalized back to LF before the write:
///   `Out-String` reflows producer stdout to CRLF line endings, which
///   rewrote every byte of a pasted snapshot and broke `agent verify`
///   content commitments (issue #3966). Producers emit LF-only stdout, so
///   collapsing CRLF pairs restores the exact producer bytes the
///   commitment was computed over; the write then preserves them with
///   BOM-free UTF-8. A producer emitting raw CR bytes would need a
///   different transport — none exists on main.
/// - Capture decodes stdout as UTF-8 ([`POWERSHELL_UTF8_STDOUT`]), and the
///   write target resolves against the PowerShell location: .NET resolves a
///   relative path against the process directory, which `Set-Location` does
///   not move, so `cd repo` followed by the pasted line wrote the artifact
///   into the directory PowerShell started in.
///
/// cmd.exe has no translation: it has no quoting form that keeps an argv token
/// literal, so a generated command is deliberately not offered for it. This
/// lives beside the markdown render helpers because every generated-command
/// surface renders both shell variants from this one implementation.
///
/// Test depth: the string pins below run on every lane, and the
/// Windows-gated `powershell_translation_preserves_native_argv_and_artifact_bytes`
/// executes the translated lines under a real `pwsh` on the Windows lane,
/// where a missing `pwsh` fails closed instead of skipping.
pub(crate) fn powershell_command(command: &str) -> Option<String> {
    powershell_command_for(command, cfg!(windows))
}

/// Pure host-parameterised core of [`powershell_command`] (#8152 review), so
/// the Windows-form translation is testable on any machine (the
/// `shell_arg_for` / `human_path_text` pattern, #4378).
fn powershell_command_for(command: &str, windows_form: bool) -> Option<String> {
    // A leading `NAME=value ` assignment scopes one environment variable to
    // the command in Bash (#12150). PowerShell has no such prefix: translate
    // the rest, then set the variable around it and restore the prior value.
    if let Some((name, value, rest)) = split_leading_env_assignment(command) {
        let line = powershell_command_for(rest, windows_form)?;
        return Some(format!(
            "$riprPriorEnv = $env:{name}; $env:{name} = '{value}'; try {{ {line} }} finally {{ $env:{name} = $riprPriorEnv }}"
        ));
    }
    let (command, lifted) = lift_control_arguments(command)?;
    let line = powershell_command_lifted(&command, windows_form)?;
    restore_control_arguments(line, &lifted)
}

/// Split one leading Bash `NAME=value ` environment assignment off `command`.
/// Only an upper-case identifier and a bare `[0-9A-Za-z_.-]` value are
/// recognised, so a quoted or expanding value stays unsupported rather than
/// being translated by guesswork.
fn split_leading_env_assignment(command: &str) -> Option<(&str, &str, &str)> {
    let (assignment, rest) = command.split_once(' ')?;
    let (name, value) = assignment.split_once('=')?;
    let name_ok = name.starts_with(|ch: char| ch.is_ascii_uppercase())
        && name
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_');
    let value_ok = !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'));
    (name_ok && value_ok).then_some((name, value, rest.trim_start()))
}

fn powershell_command_lifted(command: &str, windows_form: bool) -> Option<String> {
    if has_unsupported_shell_syntax_for(command, false, windows_form) {
        return None;
    }
    let command = rewrite_bash_apostrophe_escapes(command);
    let command = powershell_safe_quotes(&command)?;
    if let Some(index) = powershell_redirect_offset(&command) {
        let invocation = invoke_quoted_program(command[..index].trim_end());
        let target = command[index + 1..].trim();
        // A second redirect leaves `>` inside the artifact path, which has
        // no Windows translation (`>` is not a valid filename character
        // there), so the whole form withholds instead of emitting a
        // WriteAllText call that rejects its own path.
        if target.contains('>') {
            return None;
        }
        // #8152 review: in the Windows console form a double-quoted target
        // already parses identically in PowerShell (backslashes literal,
        // `""` one quote, a doubled trailing separator un-doubled by the
        // native argv parser), so it passes through instead of being
        // wrapped again — a wrap would make the quote characters part of
        // the artifact path. The bash form keeps its single-quoted rebuild.
        let output = if windows_form
            && target.len() >= 2
            && target.starts_with('"')
            && target.ends_with('"')
        {
            target.to_string()
        } else {
            powershell_literal(target)
        };
        return Some(format!(
            "{POWERSHELL_SAVE_ENCODING}{POWERSHELL_UTF8_STDOUT}try {{ $ripr = (({invocation}) | Out-String) }}{POWERSHELL_RESTORE_ENCODING}; if ($LASTEXITCODE -eq 0) {{ [System.IO.File]::WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath({output}), $ripr.Replace(\"`r`n\", \"`n\"), [System.Text.UTF8Encoding]::new($false)) }} else {{ throw \"ripr exited with code $LASTEXITCODE\" }}"
        ));
    }
    Some(invoke_quoted_program(&command))
}

/// Placeholder for an argument carrying control or bidi characters while the
/// rest of the command is translated. Alphanumeric, so every boundary check
/// treats it as an ordinary bare word.
const CONTROL_ARGUMENT_PLACEHOLDER: &str = "RIPRCONTROLARG";

/// `shell_arg` spells control and bidi characters as adjacent
/// `"$(printf '\ooo')"` segments between `'...'` runs, which PowerShell would
/// evaluate as subexpressions. Each such argument is lifted out before the
/// rest of the command is translated and comes back as a parenthesized
/// expression, `('' + 'run' + [char]0x1b + 'run')`, which PowerShell passes to
/// the native program as one argument holding the same characters. The leading
/// `''` keeps the `+` a string concatenation even when the argument starts
/// with a control character. An argument this function does not recognise
/// exactly (an unexpected segment, invalid UTF-8) withholds the translation
/// instead of guessing, and so does a control argument in program position or
/// as a redirect target.
fn lift_control_arguments(command: &str) -> Option<(String, Vec<String>)> {
    const MARKER: &str = "\"$(printf '";
    if !command.contains(MARKER) {
        return Some((command.to_string(), Vec::new()));
    }
    let chars: Vec<char> = command.chars().collect();
    let mut out = String::new();
    let mut lifted = Vec::new();
    let mut index = 0;
    let mut seen_token = false;
    while index < chars.len() {
        // A token runs to the next whitespace outside quotes.
        let start = index;
        let mut in_single = false;
        let mut in_double = false;
        while index < chars.len() {
            let ch = chars[index];
            if in_single {
                in_single = ch != '\'';
            } else if in_double {
                in_double = ch != '"';
            } else if ch.is_whitespace() {
                break;
            } else if ch == '\\' && chars.get(index + 1) == Some(&'\'') {
                // The `'\''` idiom: an escaped apostrophe between two runs.
                index += 2;
                continue;
            } else {
                in_single = ch == '\'';
                in_double = ch == '"';
            }
            index += 1;
        }
        let token: String = chars[start..index].iter().collect();
        let is_first = !seen_token;
        seen_token |= !token.is_empty();
        if token.contains(MARKER) {
            // The program is the first token, however much whitespace precedes it.
            if is_first {
                return None;
            }
            let expression = control_argument_expression(&token)?;
            out.push_str(&format!("{CONTROL_ARGUMENT_PLACEHOLDER}{}X", lifted.len()));
            lifted.push(expression);
        } else {
            out.push_str(&token);
        }
        while index < chars.len() && chars[index].is_whitespace() {
            out.push(chars[index]);
            index += 1;
        }
    }
    Some((out, lifted))
}

/// Translate one argument made only of `'...'` runs and
/// `"$(printf '\ooo...')"` segments; anything else is not `shell_arg` output.
fn control_argument_expression(token: &str) -> Option<String> {
    let chars: Vec<char> = token.chars().collect();
    let mut parts = vec!["''".to_string()];
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '\'' {
            // A `'...'` run; `'\''` inside it is a literal apostrophe.
            let mut literal = String::new();
            index += 1;
            loop {
                match chars.get(index)? {
                    '\'' => {
                        if chars.get(index + 1) == Some(&'\\')
                            && chars.get(index + 2) == Some(&'\'')
                            && chars.get(index + 3) == Some(&'\'')
                        {
                            literal.push_str("''");
                            index += 4;
                        } else {
                            index += 1;
                            break;
                        }
                    }
                    ch => {
                        literal.push(*ch);
                        if is_powershell_single_quote_lookalike(*ch) {
                            literal.push(*ch);
                        }
                        index += 1;
                    }
                }
            }
            if !literal.is_empty() {
                parts.push(format!("'{literal}'"));
            }
        } else {
            let rest: String = chars[index..].iter().collect();
            let rest = rest.strip_prefix("\"$(printf '")?;
            let end = rest.find("')\"")?;
            let mut bytes = Vec::new();
            for escape in rest[..end].split('\\').skip(1) {
                if escape.len() != 3 {
                    return None;
                }
                bytes.push(u8::from_str_radix(escape, 8).ok()?);
            }
            if rest[..end].split('\\').next() != Some("") || bytes.is_empty() {
                return None;
            }
            for ch in String::from_utf8(bytes).ok()?.chars() {
                parts.push(if (ch as u32) <= 0xffff {
                    format!("[char]0x{:x}", ch as u32)
                } else {
                    format!("[char]::ConvertFromUtf32(0x{:x})", ch as u32)
                });
            }
            index += "\"$(printf '".chars().count() + rest[..end].chars().count() + "')\"".len();
        }
    }
    Some(format!("({})", parts.join(" + ")))
}

/// Put each lifted argument back in place of its placeholder. A placeholder
/// that did not survive as a bare word (it landed in a quoted artifact path)
/// withholds.
fn restore_control_arguments(line: String, lifted: &[String]) -> Option<String> {
    let mut line = line;
    for (position, expression) in lifted.iter().enumerate() {
        let placeholder = format!("{CONTROL_ARGUMENT_PLACEHOLDER}{position}X");
        let found = line.find(&placeholder)?;
        let before = line[..found].chars().next_back();
        let after = line[found + placeholder.len()..].chars().next();
        if matches!(before, Some('\'') | Some('"'))
            || matches!(after, Some('\'') | Some('"'))
            || line.matches(&placeholder).count() != 1
        {
            return None;
        }
        line = line.replacen(&placeholder, expression, 1);
    }
    Some(line)
}

/// Rewrite bash's close-escape-reopen apostrophe idiom (`'\''`) to PowerShell's
/// doubled quote (`''`), only outside double-quoted regions.
///
/// A global replace also matches the same four characters inside a Windows
/// console-form double-quoted path and drops the separator between an
/// apostrophe-ending component and the next name (#8260). Bash-form
/// double-quoted backslashes already withhold before this rewrite runs.
fn rewrite_bash_apostrophe_escapes(command: &str) -> String {
    let chars: Vec<char> = command.chars().collect();
    let mut out = String::with_capacity(command.len());
    let mut in_double_quote = false;
    let mut index = 0;
    while index < chars.len() {
        if !in_double_quote
            && chars[index] == '\''
            && chars.get(index + 1) == Some(&'\\')
            && chars.get(index + 2) == Some(&'\'')
            && chars.get(index + 3) == Some(&'\'')
        {
            out.push_str("''");
            index += 4;
            continue;
        }
        let ch = chars[index];
        if ch == '"' {
            in_double_quote = !in_double_quote;
        }
        out.push(ch);
        index += 1;
    }
    out
}

/// PowerShell's tokenizer treats U+2018-U+201B as single-quote characters and
/// U+201C-U+201E as double-quote characters, exactly like ASCII `'` and `"`.
/// Bash treats all of them as ordinary data, and `shell_arg` leaves them
/// unescaped inside its `'...'` span. Pasted into PowerShell, a lone `’` in a
/// path or ref (`Steven’s repo`, macOS and Word-style names) therefore closes
/// the literal early: the line fails to parse, and a crafted name such as
/// `x’; calc; ‘y` runs `calc`.
///
/// Inside a single-quoted span the fix is PowerShell's own doubling idiom, which
/// applies to every quote character in the set (a pair of quote characters is
/// one literal character, so doubling `’` yields `’`). A typographic double
/// quote inside a double-quoted span has no such rewrite that bash would read
/// the same way, so the translation withholds there. Outside quotes these
/// characters never reach this function: [`has_unsupported_shell_syntax`] already
/// withholds any unlisted character.
///
/// Runs after the `'\''` rewrite, so `''` inside a span is an escaped
/// apostrophe and stays as is.
fn powershell_safe_quotes(command: &str) -> Option<String> {
    let mut out = String::with_capacity(command.len());
    let mut chars = command.chars().peekable();
    let mut in_single_quote = false;
    let mut in_double_quote = false;
    while let Some(ch) = chars.next() {
        if in_single_quote {
            out.push(ch);
            if ch == '\'' {
                if chars.peek() == Some(&'\'') {
                    out.extend(chars.next());
                } else {
                    in_single_quote = false;
                }
            } else if is_powershell_single_quote_lookalike(ch) {
                out.push(ch);
            }
        } else if in_double_quote {
            if is_powershell_double_quote_lookalike(ch) {
                return None;
            }
            in_double_quote = ch != '"';
            out.push(ch);
        } else {
            in_single_quote = ch == '\'';
            in_double_quote = ch == '"';
            out.push(ch);
        }
    }
    Some(out)
}

/// A non-ASCII character PowerShell reads as a single quote (U+2018-U+201B).
fn is_powershell_single_quote_lookalike(ch: char) -> bool {
    matches!(ch, '\u{2018}'..='\u{201b}')
}

/// A non-ASCII character PowerShell reads as a double quote (U+201C-U+201E).
fn is_powershell_double_quote_lookalike(ch: char) -> bool {
    matches!(ch, '\u{201c}'..='\u{201e}')
}

/// A quoted program path in command position is a string expression in
/// PowerShell, not an invocation: without the call operator the copied line
/// echoes the path and exits 0 without running anything (native proof,
/// #1672 — the recorder never ran, so no stdout marker and no argv record
/// appeared). The quote may follow leading whitespace, which the compound
/// check accepts; the operator still applies and the spacing is preserved.
/// Unquoted program names invoke directly and need no operator.
fn invoke_quoted_program(invocation: &str) -> String {
    if matches!(
        invocation.trim_start().chars().next(),
        Some('\'') | Some('"')
    ) {
        format!("& {invocation}")
    } else {
        invocation.to_string()
    }
}

/// Find the generated ` > ` operator after apostrophe translation. This is
/// only quote-aware boundary selection; unsupported escapes and compound
/// shell forms are rejected before this helper runs. Offsets remain UTF-8
/// byte indices, including when quoted arguments contain non-ASCII text.
fn powershell_redirect_offset(command: &str) -> Option<usize> {
    let mut chars = command.char_indices().peekable();
    let mut in_single_quote = false;
    let mut in_double_quote = false;
    while let Some((index, ch)) = chars.next() {
        if in_single_quote {
            if ch == '\'' {
                if chars.peek().is_some_and(|(_, next)| *next == '\'') {
                    chars.next();
                } else {
                    in_single_quote = false;
                }
            }
        } else if in_double_quote {
            if ch == '"' {
                in_double_quote = false;
            }
        } else if ch == '\'' {
            in_single_quote = true;
        } else if ch == '"' {
            in_double_quote = true;
        } else if ch == '>'
            && command[..index].ends_with(' ')
            && command[index + ch.len_utf8()..].starts_with(' ')
        {
            return Some(index);
        }
    }
    None
}

/// Decide whether a command text is compound or expansion-bearing: forms
/// whose PowerShell translation would need a second shell parser rather than
/// a quoting translation.
///
/// Detected outside single-quoted regions: `;`, `&` and `&&`, `|` and `||`,
/// heredoc `<<`, input redirection `<` — a parse error in PowerShell, which
/// defines no `<` operator (PR #3625 follow-up review) — command substitution
/// `$(`, backtick, and any other backslash escape (PowerShell does not treat
/// backslash as an escape, so `\;` would execute `b` as a separate command,
/// PR #3625 review round 3, devin); inside double quotes, where bash still
/// expands them: `$(` and backtick. The one exception is `\'` outside quotes,
/// which is the close-escape-reopen idiom inside a `'\''`-escaped token and
/// must keep translating. Shell-expansion forms that PowerShell would read
/// differently are withheld too: glob characters (`*`, `?`, `[`, `]`), brace
/// expansion (`{`, `}`), subshell and grouping parentheses, `@` splatting,
/// `~` expansion, `#` comments, `$` expansion anywhere (including inside
/// double quotes), and any `>` that is not the spaced ` > ` redirect operator
/// (`2>err`, `>&2`, `>>`). Anything else outside the allowlist
/// (alphanumerics, whitespace, `.`, `/`, `_`, `-`, `:`) fails closed: an
/// unlisted character withholds the translation, so `--%`, `KEY=value`, and
/// other unsupported tokens never ship a line the shells would read
/// differently. A trailing unbalanced quote withholds as well: the rendered
/// form is malformed there, so there is no honest line to translate. When in
/// doubt the caller under-emits: a false "compound" costs one disclosure
/// line, a false "simple" would publish an invalid or semantically different
/// PowerShell line. Unquoted LF, CRLF, and bare CR are withheld before
/// redirect parsing: a command list must not be folded into one invocation or
/// mistaken for part of an artifact path. Quoted line separators are argument
/// data and keep the normal translation path.
///
/// Share the quote/expansion boundary while allowing literal `=` in Bash
/// arguments only. Rooted Bash forms never admit redirection or assignments
/// before the program; PowerShell retains its existing translation boundary.
///
/// `windows_form` selects the double-quoted-content semantics of the command
/// text the running host renders (#8152 review): off Windows the text is
/// bash source, where a double-quoted backslash keeps its conservative
/// blanket withhold (#3625 review); on Windows the text is the Windows
/// console form, where backslashes are literal path separators, interior
/// quotes are doubled (`""`), and a trailing separator run is doubled before
/// the closing quote. There the guard proves the token safe to run unchanged
/// in PowerShell instead of withholding every backslash path.
fn has_unsupported_shell_syntax(command: &str, rooted_bash: bool) -> bool {
    has_unsupported_shell_syntax_for(command, rooted_bash, cfg!(windows))
}

fn has_unsupported_shell_syntax_for(command: &str, rooted_bash: bool, windows_form: bool) -> bool {
    let chars: Vec<char> = command.chars().collect();
    let mut index = 0;
    let mut in_single_quote = false;
    let mut in_double_quote = false;
    let mut argument_position = false;
    while index < chars.len() {
        let ch = chars[index];
        let next = chars.get(index + 1).copied();
        if in_single_quote {
            if ch == '\'' {
                in_single_quote = false;
            }
            index += 1;
        } else if in_double_quote {
            match ch {
                '"' => {
                    // #8152 review: in the Windows console form a doubled
                    // quote is one literal quote (the renderer's `""`
                    // escaping, which PowerShell reads the same way), so the
                    // pair stays inside the region. In bash source a `""`
                    // pair toggles the region twice and keeps its existing
                    // behavior untouched.
                    if windows_form && next == Some('"') {
                        index += 1;
                    } else {
                        in_double_quote = false;
                    }
                }
                // Bash treats `\$` inside double quotes as literal data, but
                // PowerShell evaluates `$(...)` as a subexpression — the
                // same text changes meaning across shells, so any
                // double-quoted `$` under-emits too: PowerShell would expand
                // `$VAR` and `$()` forms that bash may leave literal, so the
                // same pasted text can run differently across shells.
                '`' => return true,
                '$' => return true,
                '\\' if windows_form => {
                    // Windows console form: backslashes are literal path
                    // separators. The runs that carry meaning are the ones
                    // before a quote: an even run is the renderer's doubled
                    // trailing separator (PowerShell passes it through and
                    // the native argv parser un-doubles it), an odd run is an
                    // argv-escaped quote the shells read differently, so it
                    // under-emits. A run before `$`/backtick still under-
                    // emits through the character checks above.
                    let mut run = 1;
                    while chars.get(index + run) == Some(&'\\') {
                        run += 1;
                    }
                    match chars.get(index + run).copied() {
                        Some('"') if run % 2 == 1 => return true,
                        _ => index += run - 1,
                    }
                }
                // Bash form (windows_form == false): any double-quoted
                // backslash under-emits, unchanged since #3625 review.
                '\\' => return true,
                _ => {}
            }
            index += 1;
        } else {
            if ch.is_ascii_whitespace() && index > 0 {
                argument_position = true;
            }
            match ch {
                '\'' => in_single_quote = true,
                '"' => in_double_quote = true,
                '\\' => match chars.get(index + 1).copied() {
                    // `\'` outside quotes is quoting only as the middle of
                    // the close-escape-reopen idiom `'\''` (`'it'\''s'`),
                    // which `powershell_command` rewrites to `''`. A bare
                    // `a\'b` is one Bash argument but an unmatched quote in
                    // PowerShell, so it withholds.
                    Some('\'')
                        if index > 0
                            && chars[index - 1] == '\''
                            && chars.get(index + 2) == Some(&'\'') =>
                    {
                        index += 1;
                    }
                    // Any other escape (`\;`, `\&`, `\ `, `\\`...) changes
                    // how the shells tokenize the line.
                    Some(_) => return true,
                    None => return true,
                },
                ';' | '\n' | '\r' => return true,
                '>' => {
                    if rooted_bash {
                        return true;
                    }
                    // Only the spaced ` > ` operator translates (detected by
                    // `powershell_redirect_offset`); any other `>` form
                    // (`2>err`, `>&2`, `>>`, `a>b`) tokenizes differently
                    // across shells.
                    let previous = index.checked_sub(1).and_then(|offset| chars.get(offset));
                    if previous != Some(&' ') || next != Some(' ') {
                        return true;
                    }
                }
                '&' => return true,
                '|' => return true,
                '<' => return true,
                '`' => return true,
                '$' => return true,
                '#' if index == 0
                    || chars
                        .get(index - 1)
                        .is_some_and(|character| character.is_whitespace()) =>
                {
                    return true;
                }
                '*' | '?' | '[' | ']' => return true,
                '{' | '}' => return true,
                '(' | ')' => return true,
                '@' => return true,
                '=' if rooted_bash && argument_position => {}
                '~' if index == 0
                    || chars
                        .get(index - 1)
                        .is_some_and(|character| character.is_whitespace()) =>
                {
                    return true;
                }
                _ if ch.is_alphanumeric()
                    || ch.is_ascii_whitespace()
                    || matches!(ch, '.' | '/' | '_' | '-' | ':') => {}
                _ => return true,
            }
            index += 1;
        }
    }
    in_single_quote || in_double_quote
}

/// Render one value as a PowerShell single-quoted string literal.
///
/// A value that is already a single-quoted literal passes through: the bash
/// form quotes every argument that needs quoting, and the `'\''` rewrite in
/// [`powershell_command`] has already made such an interior PowerShell-valid.
/// Anything else is wrapped, doubling any embedded `'` — without the wrapping,
/// `WriteAllText(target/ripr/out.json, ...)` would not parse at the copy site.
fn powershell_literal(value: &str) -> String {
    if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
        return value.to_string();
    }
    powershell_literal_from_value(value)
}

/// Quote raw argument data, including a path whose first and last characters
/// are themselves apostrophes. Only command translation accepts existing syntax.
fn powershell_literal_from_value(value: &str) -> String {
    let mut literal = String::from("'");
    for ch in value.chars() {
        literal.push(ch);
        if ch == '\'' || is_powershell_single_quote_lookalike(ch) {
            literal.push(ch);
        }
    }
    literal.push('\'');
    literal
}

/// The PowerShell form of one generated command for plain-text surfaces, which
/// print a bash command with no fenced PowerShell block. Same translation as
/// the fenced surfaces ([`powershell_form`]); no second quoting implementation.
///
/// - `Some(translated)` when PowerShell needs a different line (an apostrophe
///   or typographic single quote in a path or ref, a `>` redirect).
/// - `None` when the command runs unchanged (`SameAsBash`): print nothing extra
///   so ordinary output stays byte-identical.
/// - `Some(POWERSHELL_UNAVAILABLE_DISCLOSURE)` when no honest translation
///   exists. Callers prefix `(PowerShell)` the same way they prefix a
///   translated line, so a PowerShell reader is not left with silent Bash.
pub(crate) fn powershell_text_variant(command: &str) -> Option<String> {
    match powershell_form(command) {
        PowershellForm::Translated(line) => Some(line),
        PowershellForm::Unavailable => Some(POWERSHELL_UNAVAILABLE_DISCLOSURE.to_string()),
        PowershellForm::SameAsBash => None,
    }
}

#[cfg(test)]
mod tests;

mod windows_python;
pub(crate) use windows_python::windows_python_pytest_forms;
