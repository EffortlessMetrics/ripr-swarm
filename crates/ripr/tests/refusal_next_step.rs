//! Refusal and error messages name a next step (project goal: "every refusal or
//! abstention says why and gives the next step").
//!
//! Two halves, both honest about what they can see:
//!
//! 1. **Source floor.** Every string literal that feeds a `CommandError`,
//!    `Err(..)` or `map_err(..)` and reads like an error (it names a failure
//!    word) must also carry an action cue (a command, a flag, or an imperative
//!    clause such as "pass ..." or "run ..."). The existing literals that do not
//!    are listed, one fragment per source file, under
//!    `policy/refusal-next-step.d/`. A new message without a cue fails; a
//!    fragment entry whose message now has a cue (or was deleted) also fails, so
//!    fixing a message means deleting its line. This is a presence floor, not a
//!    judgment that the cue is the right one; the live half and review own that.
//!    The scan covers the facade source tree and its explicitly lowered cache
//!    owner. Each `#[cfg(test)]` item is skipped, not everything after the first
//!    one. A message is read from its own call, so it cannot borrow a neighbour's
//!    cue (#14163).
//! 2. **Live floor.** A table of real bad invocations of the built binary. Each
//!    must exit with its documented code, print on stderr, and carry the cue.
//!
//! Blessing never adds: `RIPR_PRUNE_REFUSAL_BASELINE=1` rewrites fragments to
//! drop entries that no longer offend, and nothing else.

use ra_ap_syntax::{
    AstNode, Edition, SourceFile,
    ast::{self, HasAttrs, HasName},
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

const FRAGMENT_DIR: &str = "policy/refusal-next-step.d";

// These production owners moved out of the facade without losing their source
// floor. Keep the real owner in each key; a same-named facade literal is distinct.
const LOWERED_SOURCE_OWNERS: &[&str] = &[
    "crates/ripr-contract/src/analysis/command_words.rs",
    "crates/ripr-contract/src/analysis/disk_spelling.rs",
    "crates/ripr-contract/src/analysis/input_boundary.rs",
    "crates/ripr-contract/src/analysis/path_glob.rs",
    "crates/ripr-contract/src/analysis/read_limit_disclosure.rs",
    "crates/ripr-contract/src/analysis/router.rs",
    "crates/ripr-contract/src/analysis/source_text.rs",
    "crates/ripr-contract/src/analysis/trace_env.rs",
    "crates/ripr-contract/src/analysis/work_counts.rs",
    "crates/ripr-contract/src/bounded_input.rs",
    "crates/ripr-contract/src/cache_integrity.rs",
];

/// Words that mark a literal as describing a failure or refusal.
const REASON_CUES: &[&str] = &[
    "failed",
    "cannot",
    "can't",
    "could not",
    "couldn't",
    "not found",
    "requires",
    "invalid",
    "unknown",
    "unsupported",
    "refus",
    "must ",
    "missing",
    "does not",
    "doesn't",
    "is not",
    "isn't",
    "no ",
    "unavailable",
    "declin",
    "unreadable",
    "too large",
    "exceed",
    "rejected",
    "malformed",
    "stale",
    "expected",
];

/// Imperative openers. They count only at the start of a clause (after `;`,
/// `: `, `. `, ` - `, `, `, `(` or at the start), so "check root ... is not a
/// directory" does not satisfy the cue by its first word.
const ACTION_OPENERS: &[&str] = &[
    "run ",
    "rerun",
    "re-run",
    "pass ",
    "use ",
    "try ",
    "set ",
    "add ",
    "check ",
    "see ",
    "next",
    "fix",
    "give ",
    "name ",
    "install",
    "create",
    "provide",
    "remove",
    "choose",
    "select",
    "retry",
    "edit",
    "open ",
    "enable",
    "inspect",
    "specify",
    "supply",
    "ensure",
    "make sure",
    "commit",
    "stage",
    "fetch",
    "update",
    "regenerate",
    "rebuild ",
    "delete",
    "rename",
    "move ",
    "point ",
    "upgrade",
    "restart",
    "wait",
    "raise",
    "lower",
    "increase",
    "reduce",
    "unset",
    "export",
    "start ",
    "re-create",
    "recreate",
    "re-generate",
    "refresh",
    "replace",
    "pick ",
    "supply ",
    "adjust",
    "reduce",
    "split",
    "narrow",
    "build ",
    "clear",
    "close",
    "grant",
    "keep ",
    "continue",
    "resume",
    "repair",
    "repeat",
    "report",
    "ask ",
    "read ",
    "write ",
    "make ",
    "confirm",
    "verify",
    "wire",
    "bind",
    "re-bind",
    "rebind",
    "approve",
    "accept",
    "tell ",
    "merge",
    "rebase",
    "reset",
    "stop ",
    "skip",
    "drop ",
    "save ",
    "send ",
    "share",
    "attach",
    "treat ",
    "prefer ",
    "if ",
    "when ",
    "or ",
    "instead",
];

/// Anywhere-in-text cues that already name the route.
const ANYWHERE_CUES: &[&str] = &[
    "`ripr ",
    "ripr --help",
    "--help",
    "instead",
    "next step",
    "next:",
];

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn workspace_root() -> PathBuf {
    crate_dir().join("../..")
}

/// "..., then pass .." and "free memory, then save again": the second
/// imperative of a sequence starts after `, then`. A bare "start then save"
/// inside a failure sentence is not a sequence of steps.
fn follows_then(prefix: &str) -> bool {
    let trimmed = prefix.trim_end_matches(' ');
    trimmed.len() != prefix.len() && (trimmed.ends_with(", then") || trimmed.ends_with("; then"))
}

fn is_clause_start(prefix: &str) -> bool {
    let trimmed = prefix.trim_end_matches(' ');
    if trimmed.is_empty() {
        return true;
    }
    let had_space = trimmed.len() != prefix.len();
    match trimmed.chars().last() {
        Some(';') | Some(':') | Some('(') | Some(',') | Some('.') | Some('—') => true,
        Some('-') => had_space,
        _ => false,
    }
}

/// The text the action cue is judged on. A later literal starts its own
/// clause only when the text before it ends in a `{}` placeholder, so a next
/// step passed to fill the tail (`"read failed: {}", .., "check the path"`)
/// counts, while an argument that fills a subject (`"{} could not be read",
/// "update manifest"`) does not. A `\` line continuation drops the newline
/// and the indentation after it, as the compiler does. The baseline key keeps
/// the plain joined text.
fn cue_text(parts: &[String]) -> String {
    let mut out = String::new();
    for part in parts {
        if !out.is_empty() {
            let tail_placeholder = out.trim_end().ends_with('}');
            out.push_str(if tail_placeholder { "; " } else { " " });
        }
        let mut rest = part.as_str();
        while let Some(at) = rest.find("\\\n") {
            out.push_str(&rest[..at]);
            rest = rest[at + 2..].trim_start();
        }
        out.push_str(rest);
    }
    out.to_lowercase()
}

/// True when `text` (already lowercase) names an action the reader can take.
fn has_action_cue(text: &str) -> bool {
    if ANYWHERE_CUES.iter().any(|cue| text.contains(cue)) {
        return true;
    }
    for opener in ACTION_OPENERS {
        let mut from = 0;
        while let Some(found) = text[from..].find(opener) {
            let at = from + found;
            // A message opens with the failure, so a cue at offset 0 restates it.
            if at != 0 && (is_clause_start(&text[..at]) || follows_then(&text[..at])) {
                return true;
            }
            from = at + opener.len();
            if from >= text.len() {
                break;
            }
        }
    }
    false
}

fn has_reason_cue(text: &str) -> bool {
    REASON_CUES.iter().any(|cue| text.contains(cue))
}

/// Length in bytes of a `'x'` or `'\x'` char literal at `at`, or 0 when the
/// quote there opens a lifetime instead.
fn char_literal_len(bytes: &[u8], at: usize) -> usize {
    if bytes.get(at) != Some(&b'\'') {
        return 0;
    }
    if bytes.get(at + 1) == Some(&b'\\') {
        // `'\n'`, `'\''`, `'\u{1f}'`: closes at the next quote after the escape.
        let mut end = at + 3;
        while end < bytes.len() && end < at + 12 {
            if bytes[end] == b'\'' {
                return end + 1 - at;
            }
            end += 1;
        }
        return 0;
    }
    // One char then the closing quote. Only a non-ASCII char is wider than a
    // byte, so `<'a,'b>` is two lifetimes, not a char literal.
    let widths = match bytes.get(at + 1) {
        Some(first) if !first.is_ascii() => 2..=4,
        _ => 1..=1,
    };
    for width in widths {
        if bytes.get(at + 1 + width) == Some(&b'\'') {
            return width + 2;
        }
    }
    0
}

/// End (exclusive) of the string literal whose opening `"` is at `at`. `hashes`
/// is `Some(n)` for a raw string `r#..#"` with `n` hashes.
fn string_end(bytes: &[u8], at: usize, hashes: Option<usize>) -> usize {
    let mut i = at + 1;
    while i < bytes.len() {
        match hashes {
            None => {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    return i + 1;
                }
            }
            Some(count) => {
                if bytes[i] == b'"'
                    && bytes.len() >= i + 1 + count
                    && bytes[i + 1..i + 1 + count].iter().all(|b| *b == b'#')
                {
                    return i + 1 + count;
                }
            }
        }
        i += 1;
    }
    bytes.len()
}

/// When a raw string opens at `at` (`r"`, `r#"`, `br##"`), its hash count and
/// the offset of its opening quote.
fn raw_string_open(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    if bytes.get(at) != Some(&b'r') {
        return None;
    }
    if at > 0
        && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_')
        && bytes[at - 1] != b'b'
    {
        return None;
    }
    let mut i = at + 1;
    while bytes.get(i) == Some(&b'#') {
        i += 1;
    }
    (bytes.get(i) == Some(&b'"')).then_some((i - at - 1, i))
}

/// One step of a lexical walk over Rust source: what sits at `at`, and where
/// the walk continues. Strings, chars and comments are skipped as units so a
/// brace, paren or quote inside them is never counted as code.
enum Lexeme {
    /// A string literal; the range is its content without the quotes.
    Str(usize, usize),
    /// A comment or char literal.
    Skip,
    /// One byte of code.
    Code(u8),
}

fn lex_at(bytes: &[u8], at: usize) -> (Lexeme, usize) {
    let byte = bytes[at];
    if byte == b'/' && bytes.get(at + 1) == Some(&b'/') {
        let mut end = at;
        while end < bytes.len() && bytes[end] != b'\n' {
            end += 1;
        }
        return (Lexeme::Skip, end);
    }
    if byte == b'/' && bytes.get(at + 1) == Some(&b'*') {
        // Rust block comments nest: `/* a /* b */ c */` is one comment.
        let mut depth = 1usize;
        let mut end = at + 2;
        while end < bytes.len() && depth > 0 {
            if bytes[end] == b'/' && bytes.get(end + 1) == Some(&b'*') {
                depth += 1;
                end += 2;
            } else if bytes[end] == b'*' && bytes.get(end + 1) == Some(&b'/') {
                depth -= 1;
                end += 2;
            } else {
                end += 1;
            }
        }
        return (Lexeme::Skip, end.min(bytes.len()));
    }
    if let Some((hashes, quote)) = raw_string_open(bytes, at) {
        let end = string_end(bytes, quote, Some(hashes));
        return (
            Lexeme::Str(quote + 1, end.saturating_sub(1 + hashes).max(quote + 1)),
            end,
        );
    }
    if byte == b'"' {
        let end = string_end(bytes, at, None);
        return (Lexeme::Str(at + 1, end.saturating_sub(1).max(at + 1)), end);
    }
    let char_len = char_literal_len(bytes, at);
    if char_len > 0 {
        return (Lexeme::Skip, at + char_len);
    }
    (Lexeme::Code(byte), at + 1)
}

/// The string literals inside the call whose opening paren ends just before
/// `start`, one entry per literal (the baseline key joins them with spaces;
/// the cue check reads each as its own phrase). The walk stops at the matching
/// close paren, so a message in expression position (`Err("..".to_string())` as
/// a match arm or tail expression) is judged on its own text and cannot borrow
/// a cue from the next statement. For an incomplete call, `end` caps the walk;
/// a literal that closes at or before `end` is kept, one that would cross it is
/// not used because it could be partial.
fn literal_parts(source: &str, start: usize, end: usize) -> Vec<String> {
    let bytes = source.as_bytes();
    let end = end.min(bytes.len());
    let mut out = Vec::new();
    let mut depth = 1usize;
    let mut at = start;
    while at < end {
        let (lexeme, next) = lex_at(bytes, at);
        match lexeme {
            Lexeme::Str(from, to) if next <= end => {
                out.push(String::from_utf8_lossy(&bytes[from..to.min(bytes.len())]).to_string());
            }
            Lexeme::Str(..) | Lexeme::Skip => {}
            Lexeme::Code(b'(') => depth += 1,
            Lexeme::Code(b')') => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            Lexeme::Code(_) => {}
        }
        at = next;
    }
    out
}

/// Discover code positions and balanced call ends in the same lexical pass.
/// Delimiters in strings, chars and comments never participate.
fn lexical_layout(source: &str) -> (Vec<bool>, BTreeMap<usize, usize>) {
    let bytes = source.as_bytes();
    let mut in_code = vec![false; bytes.len()];
    let mut delimiters = Vec::new();
    let mut call_ends = BTreeMap::new();
    let mut at = 0;
    while at < bytes.len() {
        let (lexeme, next) = lex_at(bytes, at);
        if let Lexeme::Code(byte) = lexeme {
            in_code[at] = true;
            match byte {
                b'(' => delimiters.push((b')', at)),
                b'[' => delimiters.push((b']', at)),
                b'{' => delimiters.push((b'}', at)),
                b')' | b']' | b'}' => {
                    if let Some((close, open)) = delimiters.pop()
                        && close == byte
                    {
                        if byte == b')'
                            && TRIGGERS
                                .iter()
                                .any(|trigger| bytes[..=open].ends_with(trigger.as_bytes()))
                        {
                            call_ends.insert(open, next);
                        }
                    } else {
                        // No unmatched opening delimiter can cross this error.
                        delimiters.clear();
                    }
                }
                _ => {}
            }
        }
        at = next;
    }
    (in_code, call_ends)
}

const TEST_ATTRIBUTE: &str = "#[cfg(test)]";

/// `#[cfg(test)]` compared by its tokens, so comments and spacing inside it
/// do not hide a test-only item, and `cfg(not(test))` never matches.
fn is_test_attr(attr: &ast::Attr) -> bool {
    let tokens: String = attr
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect();
    tokens == TEST_ATTRIBUTE
}

/// True when `node` or any enclosing item carries `#[cfg(test)]`, including
/// a module declared inside a test-only function body.
fn under_test_gate(node: &ra_ap_syntax::SyntaxNode) -> bool {
    node.ancestors().any(|ancestor| {
        ancestor
            .children()
            .filter_map(ast::Attr::cast)
            .any(|attr| is_test_attr(&attr))
    })
}

/// Cut at the syntax item's boundary. Braces in types and expressions within
/// its signature do not terminate the item. Copy a space so adjacent tokens
/// cannot become a new trigger at the cut.
fn without_test_items(source: &str, tree: &ast::SourceFile) -> String {
    let mut out = String::new();
    let mut copied = 0;
    for attr in tree.syntax().descendants().filter_map(ast::Attr::cast) {
        if is_test_attr(&attr)
            && let Some(item) = attr.syntax().parent()
        {
            let range = item.text_range();
            let start = usize::from(range.start());
            if copied <= start {
                out.push_str(&source[copied..start]);
                out.push(' ');
                copied = usize::from(range.end());
            }
        }
    }
    out.push_str(&source[copied..]);
    out
}

const TRIGGERS: &[&str] = &[
    "CommandError::Failure(",
    "CommandError::Decision(",
    "Err(",
    "map_err(",
    "ok_or_else(",
    "ok_or(",
];

/// Triggers that hold the message right after them. A bare `Err(` or `ok_or(`
/// only counts when what follows is a string or a formatted string, so
/// `Err(error)` forwarding does not pick up unrelated literals nearby.
/// `text` after leading whitespace and `//` or `/* */` comments, so a
/// comment that opens a block closure does not hide its message.
fn skip_comments(text: &str) -> &str {
    let mut rest = text.trim_start();
    loop {
        if let Some(line) = rest.strip_prefix("//") {
            rest = line.find('\n').map_or("", |end| &line[end..]).trim_start();
        } else if let Some(block) = rest.strip_prefix("/*") {
            rest = block
                .find("*/")
                .map_or("", |end| &block[end + 2..])
                .trim_start();
        } else {
            return rest;
        }
    }
}

fn message_follows(trigger: &str, after: &str) -> bool {
    let rest = after.trim_start();
    let rest = if trigger == "map_err(" || trigger == "ok_or_else(" {
        // closures: `|error| format!(..)`, `|| "..".to_string()`
        match rest.strip_prefix('|') {
            // A block body counts when the message is its first expression
            // (`|error| { format!(..) }`): rustfmt picks that shape for a long
            // message, and before #16394 the scan never read it.
            Some(inner) => match inner.find('|') {
                Some(close) => {
                    let body = inner[close + 1..].trim_start();
                    match body.strip_prefix('{') {
                        Some(block) => skip_comments(block),
                        None => body,
                    }
                }
                None => return false,
            },
            None => return false,
        }
    } else {
        rest
    };
    rest.starts_with('"')
        || rest.starts_with("format!(")
        || rest.starts_with("String::from(")
        || rest.starts_with("CommandError::")
        || trigger.starts_with("CommandError")
}

/// The `(file, key)` pairs whose message reads like an error but has no cue.
fn offenders_in(relative: &str, source: &str) -> BTreeSet<String> {
    let tree = SourceFile::parse(source, Edition::CURRENT).tree();
    offenders_in_production(relative, &without_test_items(source, &tree))
}

fn offenders_in_production(relative: &str, body: &str) -> BTreeSet<String> {
    const INCOMPLETE_CALL_LIMIT: usize = 2_000;
    let (in_code, call_ends) = lexical_layout(body);
    let mut keys = BTreeSet::new();
    for trigger in TRIGGERS {
        let mut from = 0;
        while let Some(found) = body[from..].find(trigger) {
            let at = from + found;
            from = at + trigger.len();
            // `strip_prefix("Err(")` and a comment naming `map_err(` are text
            // about a trigger, not a trigger.
            if !in_code[at] {
                continue;
            }
            if !message_follows(trigger, &body[from..]) {
                continue;
            }
            let end = call_ends
                .get(&(from - 1))
                .copied()
                .unwrap_or_else(|| (from + INCOMPLETE_CALL_LIMIT).min(body.len()));
            let parts = literal_parts(body, from, end);
            let text = parts.join(" ");
            if text.chars().count() < 12 {
                continue;
            }
            let lower = text.to_lowercase();
            if !has_reason_cue(&lower) || has_action_cue(&cue_text(&parts)) {
                continue;
            }
            keys.insert(format!("{relative}|{}", text.trim_end().replace('\n', " ")));
        }
    }
    keys
}

/// Every `.rs` file under `dir`, paired with whether its text is scanned.
/// Test-named files and `tests`/`testing` directories are not scanned, but
/// they stay in the module graph: a production-looking file reached only
/// through one of them is test-only too (#16361 review).
fn source_files(dir: &Path, scan: bool, out: &mut Vec<(PathBuf, bool)>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|error| format!("read {}: {error}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("read entry in {}: {error}", dir.display()))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            let scan = scan && name != "tests" && name != "testing";
            source_files(&path, scan, out)?;
        } else if name.ends_with(".rs") {
            let scan = scan && name != "tests.rs" && !name.ends_with("_tests.rs");
            out.push((path, scan));
        }
    }
    Ok(())
}

/// The directory that holds the files of `path`'s child modules:
/// `a/mod.rs`, `lib.rs` and `main.rs` own their own directory, `a/b.rs`
/// owns `a/b/`.
fn child_module_dir(path: &Path) -> PathBuf {
    let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_default();
    if matches!(stem.as_str(), "mod" | "lib" | "main") {
        parent
    } else {
        parent.join(stem)
    }
}

/// Rust resolves a top-level literal #[path] beside the declaring file, even
/// in foo.rs where a default child would instead live in foo/. Inside an
/// inline module both forms start in that module's directory.
fn module_target(
    file: &Path,
    loaded_by_path: bool,
    module: &ast::Module,
) -> Option<(PathBuf, bool)> {
    let attr = module
        .attrs()
        .find(|attr| attr.simple_name().as_deref() == Some("path"));
    let parent_module = module
        .syntax()
        .ancestors()
        .skip(1)
        .find_map(ast::Module::cast);
    let dir = if let Some(parent) = parent_module {
        module_target(file, loaded_by_path, &parent)?.0
    } else if attr.is_some() || loaded_by_path {
        file.parent()?.to_owned()
    } else {
        child_module_dir(file)
    };

    if let Some(attr) = attr {
        let ast::Meta::KeyValueMeta(meta) = attr.meta()? else {
            return None;
        };
        let ast::Expr::Literal(literal) = meta.expr()? else {
            return None;
        };
        let ast::LiteralKind::String(string) = literal.kind() else {
            return None;
        };
        // Compare actual paths, including explicit names containing "..".
        let target = dir
            .join(string.value().ok()?.as_ref())
            .canonicalize()
            .ok()?;
        Some((target, true))
    } else {
        Some((
            dir.join(module.name()?.text().trim_start_matches("r#")),
            false,
        ))
    }
}

/// Rust can load the same file conventionally or through #[path]. Its
/// default child directory depends on how the declaring file was loaded.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ModuleFile {
    path: PathBuf,
    by_path: bool,
}

#[derive(Default)]
struct ModuleChildren {
    ordinary: Vec<ModuleFile>,
    test: Vec<ModuleFile>,
    test_dirs: Vec<PathBuf>,
}

fn module_children(file: &ModuleFile, tree: &ast::SourceFile) -> ModuleChildren {
    let mut children = ModuleChildren::default();
    for module in tree.syntax().descendants().filter_map(ast::Module::cast) {
        if module.semicolon_token().is_none() {
            continue;
        }
        let Some((target, explicit)) = module_target(&file.path, file.by_path, &module) else {
            continue;
        };
        let test_only = under_test_gate(module.syntax());
        let dest = if test_only {
            &mut children.test
        } else {
            &mut children.ordinary
        };
        if explicit {
            dest.push(ModuleFile {
                path: target,
                by_path: true,
            });
        } else {
            if test_only {
                children.test_dirs.push(target.clone());
            }
            for path in [target.with_extension("rs"), target.join("mod.rs")] {
                dest.push(ModuleFile {
                    path,
                    by_path: false,
                });
            }
        }
    }
    children
}

/// Walk physical module paths, keeping the loading mode until their children
/// have been visited. A file may be imported in both modes.
fn reachable_modules(
    roots: &[ModuleFile],
    modules: &BTreeMap<ModuleFile, ModuleChildren>,
    with_tests: bool,
) -> BTreeSet<ModuleFile> {
    let mut seen = BTreeSet::new();
    let mut todo = roots.to_vec();
    while let Some(file) = todo.pop() {
        if seen.insert(file.clone())
            && let Some(children) = modules.get(&file)
        {
            todo.extend(children.ordinary.iter().cloned());
            if with_tests {
                todo.extend(children.test.iter().cloned());
            }
        }
    }
    seen
}

fn fragment_name(relative: &str) -> String {
    format!("{}.txt", relative.replace(['/', '\\'], "__"))
}

fn current_offenders(src: &Path) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let src = src
        .canonicalize()
        .map_err(|error| format!("resolve {}: {error}", src.display()))?;
    let mut all_files = Vec::new();
    source_files(&src, true, &mut all_files)?;
    let mut modules = BTreeMap::new();
    let mut found = Vec::new();
    for (path, scan) in &all_files {
        let relative = format!(
            "crates/ripr/src/{}",
            path.strip_prefix(&src)
                .map_err(|error| format!("relative path: {error}"))?
                .to_string_lossy()
                .replace('\\', "/")
        );
        // Lossy, so an invalid-UTF-8 fixture cannot abort the floor.
        let bytes =
            std::fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))?;
        let source = String::from_utf8_lossy(&bytes).into_owned();
        let tree = SourceFile::parse(&source, Edition::CURRENT).tree();
        for by_path in [false, true] {
            let file = ModuleFile {
                path: path.to_owned(),
                by_path,
            };
            let children = module_children(&file, &tree);
            modules.insert(file, children);
        }
        if !scan {
            continue;
        }
        let keys = offenders_in_production(&relative, &without_test_items(&source, &tree));
        if !keys.is_empty() {
            found.push((path, relative, keys));
        }
    }
    // Include standalone sources when identifying the declared module trees.
    // Only scanned files can be standalone roots; an unscanned test file must
    // not make the files it declares look like production. Its declarations
    // count only once it is itself reached, so a dangling test file cannot
    // hide a real root by naming it (#16361 review).
    let scanned: BTreeSet<&PathBuf> = all_files
        .iter()
        .filter(|(_, scan)| *scan)
        .map(|(path, _)| path)
        .collect();
    let named_by = |parents: &dyn Fn(&ModuleFile) -> bool| -> BTreeSet<PathBuf> {
        modules
            .iter()
            .filter(|(file, _)| parents(file))
            .flat_map(|(_, children)| {
                children
                    .test
                    .iter()
                    .chain(&children.ordinary)
                    .map(|child| child.path.clone())
            })
            .collect()
    };
    let roots_for = |named: &BTreeSet<PathBuf>| -> Vec<ModuleFile> {
        let mut roots: Vec<_> = scanned
            .iter()
            .filter(|file| !named.contains(**file))
            .map(|path| ModuleFile {
                path: (*path).clone(),
                by_path: false,
            })
            .collect();
        roots.extend(["lib.rs", "main.rs"].map(|name| ModuleFile {
            path: src.join(name),
            by_path: false,
        }));
        roots
    };
    // A standalone file is loaded conventionally, so only that mode's
    // declarations count before the walk; a `#[path]` loading mode counts once
    // the walk actually reaches it.
    let standalone = |file: &ModuleFile| scanned.contains(&file.path) && !file.by_path;
    let mut named = named_by(&standalone);
    let mut roots = roots_for(&named);
    loop {
        let reached = reachable_modules(&roots, &modules, true);
        // `named` only grows, so this reaches a fixed point.
        let next = named_by(&|file| standalone(file) || reached.contains(file));
        if next.is_subset(&named) {
            break;
        }
        named.extend(next);
        roots = roots_for(&named);
    }
    let all = reachable_modules(&roots, &modules, true);
    // A conventionally declared test-only module owns its directory, including
    // fixture files without a mod declaration. A literal #[path] owns just the
    // file it names. Production declarations may still reach either location.
    let test_dirs: BTreeSet<_> = all
        .iter()
        .filter_map(|file| modules.get(file))
        .flat_map(|children| children.test_dirs.iter().map(PathBuf::as_path))
        .collect();
    let in_test_dir = |path: &Path| path.ancestors().any(|dir| test_dirs.contains(dir));
    roots.retain(|root| !in_test_dir(&root.path));
    let production: BTreeSet<_> = reachable_modules(&roots, &modules, false)
        .into_iter()
        .map(|file| file.path)
        .collect();
    let declared: BTreeSet<_> = all.into_iter().map(|file| file.path).collect();
    Ok(found
        .into_iter()
        .filter(|(path, _, _)| {
            production.contains(*path) || (!declared.contains(*path) && !in_test_dir(path))
        })
        .map(|(_, relative, keys)| (relative, keys))
        .collect())
}

fn current_workspace_offenders(root: &Path) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let mut out = current_offenders(&root.join("crates/ripr/src"))?;
    for &relative in LOWERED_SOURCE_OWNERS {
        let path = root.join(relative);
        let source = std::fs::read_to_string(&path)
            .map_err(|error| format!("read {}: {error}", path.display()))?;
        let keys = offenders_in(relative, &source);
        if !keys.is_empty() {
            out.insert(relative.to_string(), keys);
        }
    }
    Ok(out)
}

fn baseline() -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let dir = workspace_root().join(FRAGMENT_DIR);
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(_) => return Ok(out),
    };
    for entry in entries {
        let entry = entry.map_err(|error| format!("read {FRAGMENT_DIR}: {error}"))?;
        let text = std::fs::read_to_string(entry.path())
            .map_err(|error| format!("read {}: {error}", entry.path().display()))?;
        for line in text.lines() {
            let line = line.trim_end();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((file, _)) = line.split_once('|') else {
                return Err(format!(
                    "{} has a line without `file|message`: {line}",
                    entry.path().display()
                ));
            };
            out.entry(file.to_string())
                .or_default()
                .insert(line.to_string());
        }
    }
    Ok(out)
}

#[test]
fn error_messages_name_a_next_step_or_are_baselined() -> Result<(), String> {
    let current = current_workspace_offenders(&workspace_root())?;
    let accepted = baseline()?;
    let prune = std::env::var("RIPR_PRUNE_REFUSAL_BASELINE").is_ok_and(|value| value == "1");

    let mut added = Vec::new();
    let mut stale = Vec::new();
    for (file, keys) in &current {
        let known = accepted.get(file);
        for key in keys {
            if !known.is_some_and(|set| set.contains(key)) {
                added.push(key.clone());
            }
        }
    }
    for (file, keys) in &accepted {
        let now = current.get(file);
        for key in keys {
            if !now.is_some_and(|set| set.contains(key)) {
                stale.push(key.clone());
            }
        }
    }

    if prune && added.is_empty() {
        let dir = workspace_root().join(FRAGMENT_DIR);
        for (file, keys) in &accepted {
            let kept: Vec<&String> = keys
                .iter()
                .filter(|key| current.get(file).is_some_and(|set| set.contains(*key)))
                .collect();
            let path = dir.join(fragment_name(file));
            if kept.is_empty() {
                let _ = std::fs::remove_file(&path);
            } else {
                let body: String = kept.iter().map(|key| format!("{key}\n")).collect();
                std::fs::write(&path, body)
                    .map_err(|error| format!("write {}: {error}", path.display()))?;
            }
        }
        return Ok(());
    }

    if added.is_empty() && stale.is_empty() {
        return Ok(());
    }
    let mut report = String::new();
    if !added.is_empty() {
        report.push_str(
            "These error messages describe a failure but name no next step. Say what the\nreader should do (pass a path, run a command, set a flag), then re-run:\n",
        );
        for key in &added {
            report.push_str(&format!("  + {key}\n"));
        }
    }
    if !stale.is_empty() {
        report.push_str(&format!(
            "These baseline lines no longer offend (fixed or deleted). Remove them from\n{FRAGMENT_DIR}/, or run with RIPR_PRUNE_REFUSAL_BASELINE=1:\n"
        ));
        for key in &stale {
            report.push_str(&format!("  - {key}\n"));
        }
    }
    Err(report)
}

struct Case {
    args: &'static [&'static str],
    exit: i32,
    /// Distinctive text proving the refusal under test fired.
    reason: &'static str,
}

const LIVE_CASES: &[Case] = &[
    Case {
        args: &["check", "--diff", "/ripr-missing.patch"],
        exit: 2,
        reason: "failed to read diff file",
    },
    Case {
        args: &["bogus"],
        exit: 2,
        reason: "unknown command",
    },
    Case {
        args: &["check", "--root", "Cargo.toml"],
        exit: 2,
        reason: "is not a directory",
    },
    Case {
        args: &["check", "--base", "no-such-ref-xyz"],
        exit: 2,
        reason: "does not resolve",
    },
    Case {
        args: &["check", "--format", "nope"],
        exit: 2,
        reason: "unknown format",
    },
    Case {
        args: &["check", "--mode", "nope"],
        exit: 2,
        reason: "unknown mode",
    },
    Case {
        args: &["check", "--unknown-flag"],
        exit: 2,
        reason: "unknown check argument",
    },
    Case {
        args: &["check", "--staged"],
        exit: 2,
        reason: "`git diff --cached | ripr check --diff -`",
    },
    Case {
        args: &["check", "--cached"],
        exit: 2,
        reason: "source is still read from the working tree",
    },
    Case {
        args: &["gate", "evaluate"],
        exit: 2,
        reason: "requires at least one",
    },
    Case {
        args: &["init", "--ci", "nope"],
        exit: 2,
        reason: "unknown init --ci provider",
    },
    Case {
        args: &["pilot", "--root", "/ripr-missing-root"],
        exit: 2,
        reason: "is not a directory",
    },
    Case {
        args: &["repair", "nope"],
        exit: 3,
        reason: "names no gap",
    },
    Case {
        args: &["agent", "card", "--seam-id", "nope"],
        exit: 3,
        reason: "was not found",
    },
    Case {
        args: &["agent", "stub", "--seam-id", "nope"],
        exit: 3,
        reason: "was not found",
    },
    Case {
        args: &["agent", "packet", "--seam-id", "nope"],
        exit: 2,
        reason: "requires --json",
    },
    Case {
        args: &["agent", "verify"],
        exit: 2,
        reason: "requires --before",
    },
    Case {
        args: &["agent", "verify-execute"],
        exit: 2,
        reason: "requires --json",
    },
    Case {
        args: &["status", "--attempt", "repair-attempt-short"],
        exit: 2,
        reason: "suffix must contain",
    },
    Case {
        args: &[
            "agent",
            "receipt",
            "--seam-id",
            "x",
            "--verify-json",
            "v.json",
            "--json",
            "--attempt",
            "bogus",
        ],
        exit: 2,
        reason: "must start with",
    },
    Case {
        args: &["status", "--attempt", "nope"],
        exit: 2,
        reason: "must start with",
    },
    // An unresolvable pr-evidence revision names the flag that carried it. It
    // used to print `bad base/head revision` with a Debug-formatted git argv.
    Case {
        args: &["pr-evidence", "--base", "no-such-ref-xyz", "--head", "HEAD"],
        exit: 2,
        reason: "pr-evidence --base `no-such-ref-xyz` does not resolve to a commit",
    },
    Case {
        args: &["pr-evidence", "--base", "HEAD", "--head", "no-such-ref-xyz"],
        exit: 2,
        reason: "pr-evidence --head `no-such-ref-xyz` does not resolve to a commit",
    },
];

/// Drop inherited `GIT_*` selectors (for example a hook's `GIT_INDEX_FILE` or
/// `GIT_DIR`), so the scratch setup and the binary answer for the scratch
/// directory and cannot touch the caller's repository. `cargo xtask precommit`
/// runs this test and can itself run from a Git hook (#19956).
fn without_inherited_git_selectors(command: &mut Command) -> &mut Command {
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            command.env_remove(key);
        }
    }
    command
}

fn scratch_repo(tag: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-refusal-next-step-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).map_err(|error| format!("create scratch: {error}"))?;
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"scratch\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .map_err(|error| format!("write manifest: {error}"))?;
    std::fs::write(
        dir.join("src/lib.rs"),
        "pub fn f(x: i32) -> i32 {\n    x + 1\n}\n",
    )
    .map_err(|error| format!("write lib: {error}"))?;
    for args in [
        vec!["init", "-q", "."],
        vec!["config", "user.email", "t@example.com"],
        vec!["config", "user.name", "t"],
        vec!["add", "-A"],
        vec![
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "-q",
            "-m",
            "init",
        ],
    ] {
        let mut git = Command::new("git");
        git.args(&args).current_dir(&dir);
        let status = without_inherited_git_selectors(&mut git)
            .status()
            .map_err(|error| format!("git {args:?}: {error}"))?;
        if !status.success() {
            return Err(format!("git {args:?} failed in scratch repo"));
        }
    }
    Ok(dir)
}

#[test]
fn live_refusals_name_a_next_step() -> Result<(), String> {
    let repo = scratch_repo("live")?;
    let mut failures = Vec::new();
    for case in LIVE_CASES {
        let mut ripr = Command::new(env!("CARGO_BIN_EXE_ripr"));
        ripr.args(case.args).current_dir(&repo);
        let output = without_inherited_git_selectors(&mut ripr)
            .output()
            .map_err(|error| format!("run ripr {:?}: {error}", case.args))?;
        let label = format!("ripr {}", case.args.join(" "));
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        let lower = stderr.to_lowercase();
        if output.status.code() != Some(case.exit) {
            failures.push(format!(
                "{label}: exit {:?}, wanted {}",
                output.status.code(),
                case.exit
            ));
            continue;
        }
        if !lower.contains(case.reason) {
            failures.push(format!(
                "{label}: stderr lost the reason `{}` (instrument check): {stderr}",
                case.reason
            ));
            continue;
        }
        // The cue is judged on the refusal itself, not on progress lines.
        let refusal: String = stderr
            .lines()
            .filter(|line| !line.starts_with("ripr progress:"))
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase();
        if !has_action_cue(&refusal) {
            failures.push(format!("{label}: no next step in: {stderr}"));
        }
    }
    let _ = std::fs::remove_dir_all(&repo);
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

/// Keys reported for a synthetic source file, without the `file|` prefix.
fn offender_messages(source: &str) -> Vec<String> {
    offenders_in("x.rs", source)
        .into_iter()
        .map(|key| key.trim_start_matches("x.rs|").to_string())
        .collect()
}

#[test]
fn scan_distinguishes_uncued_messages_after_character_110() {
    let prefix = format!("missing {}", "é".repeat(102));
    assert_eq!(prefix.chars().count(), 110);
    let first = format!("{prefix} alpha");
    let second = format!("{prefix} beta");
    let source = format!(r#"fn f() {{ Err("{first}"); Err("{second}"); }}"#);
    let keys = offenders_in("x.rs", &source);
    let accepted = offenders_in("x.rs", &format!(r#"fn f() {{ Err("{first}"); }}"#));
    assert_eq!(keys.intersection(&accepted).count(), 1);
    assert_eq!(
        keys.difference(&accepted).collect::<Vec<_>>(),
        vec![&format!("x.rs|{second}")]
    );
}

#[test]
fn scan_distinguishes_uncued_arguments_after_byte_2000() {
    let prefix = format!("widget is missing {}", "é".repeat(1_050));
    let call = |label: &str| format!(r#"Err(format!("{prefix} {{}}", "{label}"))"#);
    let first = call("alpha");
    let second = call("beta");
    assert!(first.find("alpha").is_some_and(|at| at > 2_000));
    let fixture = |calls: &str| format!("fn live() -> Result<(), String> {{ {calls} }}");
    let keys = offenders_in(
        "x.rs",
        &fixture(&format!("let _: Result<(), String> = {first}; {second}")),
    );
    let baselined = offenders_in("x.rs", &fixture(&first));
    assert_eq!(keys.intersection(&baselined).count(), 1);
    let full_prefix = format!("x.rs|{prefix} {{}} ");
    let not_baselined: Vec<_> = keys
        .difference(&baselined)
        .map(|key| key.strip_prefix(&full_prefix))
        .collect();
    assert_eq!(not_baselined, [Some("beta")]);
}

#[test]
fn scan_does_not_borrow_literals_from_the_next_statement() {
    let source = r##"
fn live() -> Result<(), String> {
    let _: Result<(), String> =
        Err(format!("widget is missing {}", /* ) */ [r#"widget (alpha)"#][0]));
    let _ = "install the widget";
    Ok(())
}
"##;
    assert_eq!(
        offender_messages(source),
        ["widget is missing {} widget (alpha)"]
    );
}

#[test]
fn scan_bounds_an_incomplete_call_without_truncating_the_next_call() {
    let long = format!("{}; install the widget", "é".repeat(1_050));
    let source = format!(
        r#"
fn incomplete() {{ let _ = Err("widget is missing", "{long}"; }}
fn following() -> Result<(), &'static str> {{ Err("other widget is missing") }}
"#
    );
    assert_eq!(
        offender_messages(&source),
        ["other widget is missing", "widget is missing"]
    );
}

#[test]
fn scan_keeps_a_literal_that_closes_exactly_at_the_fallback_cut() {
    // The literal spans exactly the 2,000 fallback bytes after the open paren.
    let body = format!(
        "widget is missing {}",
        "x".repeat(1_998 - "widget is missing ".len())
    );
    let source = format!(r#"fn incomplete() {{ let _ = Err("{body}"; }} fn after() {{}}"#);
    assert_eq!(offender_messages(&source), [body]);
}

#[test]
fn scan_skips_the_body_after_a_braced_const_argument() {
    let source = r#"
#[cfg(test)]
fn helper() -> Buf<{ 1 + 3 }> {
    Err("test-only widget is missing")
}
fn live() { Err("production widget is missing"); }
"#;
    assert_eq!(offender_messages(source), ["production widget is missing"]);
}

fn scan_module_fixture(
    files: &[(&str, &str)],
) -> Result<BTreeSet<String>, Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    let src = fixture.path().join("src");
    for (name, body) in files {
        let path = src.join(name);
        std::fs::create_dir_all(path.parent().ok_or("missing fixture parent")?)?;
        std::fs::write(path, body)?;
    }
    Ok(current_offenders(&src)?.into_values().flatten().collect())
}

#[test]
fn scan_keeps_lowered_cache_refusals_under_their_actual_owner()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let facade = root.join("crates/ripr/src");
    let contract = root.join("crates/ripr-contract/src");
    std::fs::create_dir_all(&facade)?;
    std::fs::create_dir_all(&contract)?;
    std::fs::write(
        facade.join("lib.rs"),
        r#"fn f() { Err("shared widget is missing"); }"#,
    )?;
    // Every lowered owner is read; only the cache owner holds messages here.
    for relative in LOWERED_SOURCE_OWNERS {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, "")?;
    }
    let owner = contract.join("cache_integrity.rs");
    std::fs::write(
        &owner,
        r#"
fn f() { Err("shared widget is missing"); }
fn added() { Err("new cache widget is missing"); }
#[cfg(test)]
fn helper() { Err("test cache widget is missing"); }
"#,
    )?;
    let keys: BTreeSet<_> = current_workspace_offenders(root)?
        .into_values()
        .flatten()
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from([
            "crates/ripr/src/lib.rs|shared widget is missing".to_string(),
            "crates/ripr-contract/src/cache_integrity.rs|shared widget is missing".to_string(),
            "crates/ripr-contract/src/cache_integrity.rs|new cache widget is missing".to_string(),
        ])
    );
    // Fixing the lower message removes only its own key; the facade cannot
    // supply continued baseline credit for the previous owner.
    std::fs::write(
        &owner,
        r#"fn f() { Err("shared widget is missing; pass a cache path"); }"#,
    )?;
    let keys: BTreeSet<_> = current_workspace_offenders(root)?
        .into_values()
        .flatten()
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from(["crates/ripr/src/lib.rs|shared widget is missing".to_string()])
    );
    // An unavailable moved owner is a failed census, never an empty pass.
    std::fs::remove_file(&owner)?;
    let error = match current_workspace_offenders(root) {
        Ok(keys) => return Err(format!("missing lower owner was accepted: {keys:?}").into()),
        Err(error) => error,
    };
    assert!(error.contains("cache_integrity.rs"), "{error}");
    Ok(())
}

#[test]
fn scan_excludes_only_the_named_test_path() -> Result<(), Box<dyn std::error::Error>> {
    let keys = scan_module_fixture(&[
        (
            "lib.rs",
            r#"mod host; mod shared; mod moved; #[path = "relocated/entry.rs"] mod extra;"#,
        ),
        ("relocated/entry.rs", "mod rows;"),
        (
            "relocated/rows.rs",
            r#"fn f() { Err("live relocated row is missing"); }"#,
        ),
        (
            "host.rs",
            r#"
            #[cfg(test)] #[path = "support.rs"] mod moved;
            #[cfg(test)] #[path = "relocated/rows.rs"] mod duplicate;
            #[path = "shared.rs"] #[cfg(test)] mod alias;
            mod nested { #[path = "alt/mod.rs"] #[cfg(test)] mod helpers; }
        "#,
        ),
        (
            "support.rs",
            r#"fn f() { Err("support widget is missing"); }"#,
        ),
        (
            "host/nested/alt/mod.rs",
            r#"fn f() { Err("nested helper is missing"); }"#,
        ),
        (
            "host/nested/alt/sibling.rs",
            r#"fn f() { Err("other nested widget is missing"); }"#,
        ),
        (
            "shared.rs",
            r#"fn f() { Err("shared widget is missing"); }"#,
        ),
        ("moved.rs", r#"fn f() { Err("live widget is missing"); }"#),
        (
            "host/moved.rs",
            r#"fn f() { Err("other widget is missing"); }"#,
        ),
    ])?;
    assert_eq!(
        keys,
        BTreeSet::from([
            "crates/ripr/src/host/moved.rs|other widget is missing".into(),
            "crates/ripr/src/host/nested/alt/sibling.rs|other nested widget is missing".into(),
            "crates/ripr/src/moved.rs|live widget is missing".into(),
            "crates/ripr/src/shared.rs|shared widget is missing".into(),
            "crates/ripr/src/relocated/rows.rs|live relocated row is missing".into(),
        ])
    );
    Ok(())
}

#[test]
fn scan_excludes_nested_test_rows_and_keeps_production_rows()
-> Result<(), Box<dyn std::error::Error>> {
    let keys = scan_module_fixture(&[
        ("lib.rs", "mod rows; mod nested { #[cfg(test)] mod rows; }"),
        (
            "nested/rows/fixture.rs",
            r#"fn f() { Err("test fixture row is missing"); }"#,
        ),
        ("rows.rs", r#"fn f() { Err("production row is missing"); }"#),
        (
            "nested/rows.rs",
            r#"fn f() { Err("test row is missing"); }"#,
        ),
    ])?;
    assert_eq!(
        keys,
        BTreeSet::from(["crates/ripr/src/rows.rs|production row is missing".into(),])
    );
    Ok(())
}

#[test]
fn scan_follows_modules_declared_by_an_unscanned_test_file()
-> Result<(), Box<dyn std::error::Error>> {
    // A test-named file is not scanned, but the module it declares is reached
    // only through a test-only path, so it is test-only too.
    let test_only = scan_module_fixture(&[
        (
            "lib.rs",
            r#"#[cfg(test)] #[path = "driver_tests.rs"] mod driver;"#,
        ),
        ("driver_tests.rs", "mod helper;"),
        (
            "helper.rs",
            r#"fn f() { Err("fixture widget is missing"); }"#,
        ),
    ])?;
    assert_eq!(test_only, BTreeSet::new());
    // Control: a production declaration of the same file keeps it visible.
    let shared = scan_module_fixture(&[
        (
            "lib.rs",
            r#"mod helper; #[cfg(test)] #[path = "driver_tests.rs"] mod driver;"#,
        ),
        ("driver_tests.rs", "mod helper;"),
        (
            "helper.rs",
            r#"fn f() { Err("fixture widget is missing"); }"#,
        ),
    ])?;
    assert_eq!(
        shared,
        BTreeSet::from(["crates/ripr/src/helper.rs|fixture widget is missing".into()])
    );
    Ok(())
}

#[test]
fn scan_keeps_a_root_named_only_by_an_unreached_test_file() -> Result<(), Box<dyn std::error::Error>>
{
    // An unreferenced test file names a real binary; that dangling edge must
    // not demote the binary from root, or its test-only child looks
    // undeclared and gets scanned.
    let keys = scan_module_fixture(&[
        ("lib.rs", ""),
        ("driver_tests.rs", r#"#[path = "bin/tool.rs"] mod dormant;"#),
        (
            "bin/tool.rs",
            r#"fn main() {} #[cfg(test)] #[path = "tool/probe.rs"] mod probe;"#,
        ),
        (
            "bin/tool/probe.rs",
            r#"fn f() -> Result<(), &'static str> { Err("fixture widget is missing") }"#,
        ),
    ])?;
    assert_eq!(keys, BTreeSet::new());
    Ok(())
}

#[test]
fn scan_matches_cfg_test_by_tokens_not_spelling() {
    let source = r#"
#[cfg(/* tests only */ test)]
fn helper() { Err("commented test widget is missing"); }
#[cfg(not(test))]
fn negated() { Err("negated widget is missing"); }
fn live() { Err("production widget is missing"); }
"#;
    assert_eq!(
        offender_messages(source),
        ["negated widget is missing", "production widget is missing"]
    );
}

#[test]
fn scan_keeps_a_module_inside_a_test_only_function_out_of_production()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = r#"fn f() { Err("fixture widget is missing"); }"#;
    let gated = scan_module_fixture(&[
        (
            "lib.rs",
            r#"#[cfg(test)] fn setup() { #[path = "fixture.rs"] mod fixture; }"#,
        ),
        ("fixture.rs", fixture),
    ])?;
    assert_eq!(gated, BTreeSet::new());
    // Control: the same declaration in an ordinary function is production.
    let ordinary = scan_module_fixture(&[
        (
            "lib.rs",
            r#"fn setup() { #[path = "fixture.rs"] mod fixture; }"#,
        ),
        ("fixture.rs", fixture),
    ])?;
    assert_eq!(
        ordinary,
        BTreeSet::from(["crates/ripr/src/fixture.rs|fixture widget is missing".into()])
    );
    Ok(())
}

#[test]
fn scan_ignores_an_unused_path_loading_mode() -> Result<(), Box<dyn std::error::Error>> {
    // `host.rs` is loaded conventionally, so its `mod entry;` is
    // `host/entry.rs`. Its unused `#[path]` mode would name the standalone
    // `src/entry.rs`, which must stay a root so its test module is excluded.
    let keys = scan_module_fixture(&[
        ("lib.rs", "mod host;"),
        ("host.rs", "mod entry;"),
        ("host/entry.rs", ""),
        ("entry.rs", "#[cfg(test)] mod fixtures;"),
        (
            "entry/fixtures.rs",
            r#"fn f() { Err("test fixture widget is missing"); }"#,
        ),
    ])?;
    assert_eq!(keys, BTreeSet::new());
    Ok(())
}

#[test]
fn scan_survives_an_invalid_utf8_test_fixture() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    let src = fixture.path().join("src");
    std::fs::create_dir_all(src.join("tests"))?;
    std::fs::write(
        src.join("lib.rs"),
        r#"fn f() { Err("production widget is missing"); }"#,
    )?;
    std::fs::write(src.join("tests/bad_utf8.rs"), [0xff, 0xfe, b'\n'])?;
    let keys: BTreeSet<String> = current_offenders(&src)?.into_values().flatten().collect();
    assert_eq!(
        keys,
        BTreeSet::from(["crates/ripr/src/lib.rs|production widget is missing".into()])
    );
    Ok(())
}

#[test]
fn scan_sees_production_code_below_a_test_only_item() {
    // #14163: the scan used to stop at the first `#[cfg(test)]`, so a
    // test-only import near the top of a file hid every message below it.
    let source = r#"
#[cfg(test)]
use crate::testing::helper;

fn parse() -> Result<(), String> {
    return Err("widget requires --size <n>".to_string());
}

#[cfg(test)]
mod tests {
    fn brace_in_text() -> Result<(), String> {
        let _open = '{';
        let _text = "}} not the end of the module {";
        Err("test-only message is not found".to_string())
    }
}

fn after_tests() -> Result<(), String> {
    Err("gadget is not a directory".to_string())
}
"#;
    assert_eq!(
        offender_messages(source),
        vec![
            "gadget is not a directory".to_string(),
            "widget requires --size <n>".to_string(),
        ]
    );
}

#[test]
fn scan_hides_a_test_only_item_whose_signature_holds_a_semicolon() {
    // A `;` inside `[u8; 4]` or a call's parens is not the end of the item,
    // so the test-only body below it stays hidden from the production scan.
    let source = r#"
#[cfg(test)]
fn helper(_bytes: [u8; 4]) -> Result<(), String> {
    Err("test-only helper message is not found".to_string())
}

#[cfg(test)]
const TABLE: [&str; 2] = [
    "test-only table entry",
    { let _x = 1; "test-only block entry" },
];

fn after() -> Result<(), String> {
    Err("gadget is not a directory".to_string())
}
"#;
    assert_eq!(
        offender_messages(source),
        vec!["gadget is not a directory".to_string()]
    );
}

#[test]
fn scan_treats_a_nested_block_comment_as_one_comment() {
    // Rust block comments nest, so the inner `*/` does not end the outer one.
    let source = r#"
/* outer /* inner */
fn retired() -> Result<(), String> {
    Err("commented-out message is not found".to_string())
}
*/
fn live() -> Result<(), String> {
    Err("gadget is not a directory".to_string())
}
"#;
    assert_eq!(
        offender_messages(source),
        vec!["gadget is not a directory".to_string()]
    );
}

#[test]
fn test_only_child_modules_names_out_of_line_test_modules() {
    let source = r##"
#[cfg(test)]
mod rows;
#[cfg(test)]
#[doc(hidden)]
pub(crate) mod helpers ;
#[cfg(test)]
mod inline_tests {}
mod production;
mod nested {
    mod inner {
        #[cfg(test)]
        mod rows;
    }
    #[cfg(test)]
    mod helpers;
}
// #[cfg(test)] mod commented;
const NOTE: &str = "#[cfg(test)] mod quoted;";
"##;
    let tree = SourceFile::parse(source, Edition::CURRENT).tree();
    let children = module_children(
        &ModuleFile {
            path: "src/lib.rs".into(),
            by_path: false,
        },
        &tree,
    );
    let test_files: Vec<_> = children.test.into_iter().map(|file| file.path).collect();
    assert_eq!(
        test_files,
        [
            "src/rows.rs",
            "src/rows/mod.rs",
            "src/helpers.rs",
            "src/helpers/mod.rs",
            "src/nested/inner/rows.rs",
            "src/nested/inner/rows/mod.rs",
            "src/nested/helpers.rs",
            "src/nested/helpers/mod.rs"
        ]
        .map(PathBuf::from)
    );
    assert_eq!(
        child_module_dir(Path::new("src/a/b.rs")),
        PathBuf::from("src/a/b")
    );
    assert_eq!(
        child_module_dir(Path::new("src/a/mod.rs")),
        PathBuf::from("src/a")
    );
    assert_eq!(
        child_module_dir(Path::new("src/lib.rs")),
        PathBuf::from("src")
    );
}

#[test]
fn scan_judges_an_expression_position_message_on_its_own_text() {
    // #14163: reading on to the next `;` let a message with no next step
    // borrow the cue of the statement after it.
    let source = r#"
fn pick(kind: u8) -> Result<u8, String> {
    match kind {
        0 => Err("first kind is not supported".to_string()),
        1 => Err("second kind is not supported; pass `--kind 2`".to_string()),
        other => Ok(other),
    }
}
"#;
    assert_eq!(
        offender_messages(source),
        vec!["first kind is not supported".to_string()]
    );
}

#[test]
fn scan_ignores_a_trigger_named_inside_a_string_or_comment() {
    let source = r#"
fn strip(text: &str) -> Option<&str> {
    // map_err("this comment is not found by the scan")
    text.strip_prefix("Err(").map(|missing_value_text| "")
}
"#;
    assert_eq!(offender_messages(source), Vec::<String>::new());
}

#[test]
fn scan_keeps_a_cued_message_and_a_lifetime_does_not_open_a_char() {
    let source = r#"
fn load<'a,'b>(left: &'a str, right: &'b str) -> Result<&'a str, String> {
    if left == right {
        return Err(format!("{left} is not a directory; pass `--root <dir>`"));
    }
    Err(format!("{right} is not readable and no route is named"))
}
"#;
    assert_eq!(
        offender_messages(source),
        vec!["{right} is not readable and no route is named".to_string()]
    );
}

#[test]
fn scan_reads_a_message_inside_a_block_closure() {
    // #16394: rustfmt wraps a long message as `|error| { format!(..) }`, and
    // the scan used to stop at the `{`, so such messages were never judged.
    let source = r#"
fn load(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|error| {
        format!("read the widget manifest {path} failed: {error}")
    })?;
    std::fs::read_to_string(path).map_err(|error| {
        // A leading comment does not hide the message either.
        format!("read the sprocket manifest {path} failed: {error}")
    })?;
    std::fs::read_to_string(path).map_err(|error| {
        format!("read the gadget manifest {path} failed: {error}; pass a readable path")
    })
}
"#;
    assert_eq!(
        offender_messages(source),
        vec![
            "read the sprocket manifest {path} failed: {error}".to_string(),
            "read the widget manifest {path} failed: {error}".to_string(),
        ]
    );
}

#[test]
fn action_cue_reads_continuations_separate_literals_and_then() {
    // #16394: a `\` continuation keeps its next-line opener at a clause
    // start, a next step passed as its own format argument starts a clause,
    // and "free memory, then save again" names the second step after `then`.
    let continued = "widget limit exceeded. \\\n              Pass `--limit` to raise it";
    assert!(has_action_cue(&cue_text(&[continued.to_string()])));
    assert!(has_action_cue(&cue_text(&[
        "failed to read the widget: {}".to_string(),
        "check that the path exists".to_string(),
    ])));
    assert!(has_action_cue(
        "could not start the worker; free memory, then save again"
    ));
    assert!(!has_action_cue(
        "the worker could not start then save failed"
    ));
    // An argument that fills a subject placeholder is not a next step.
    assert!(!has_action_cue(&cue_text(&[
        "{} could not be read".to_string(),
        "update manifest".to_string(),
    ])));
    // "rebuilding failed" reports a failure; it does not ask for a rebuild.
    assert!(!has_action_cue("cache unavailable; rebuilding failed"));
    assert!(has_action_cue(
        "cache unavailable; rebuild it with `cargo build`"
    ));
    // A plain message still needs a cue of its own.
    assert!(!has_action_cue(&cue_text(&[
        "failed to read the widget: {}".to_string(),
        "is not readable".to_string(),
    ])));
}

#[test]
fn action_cue_requires_a_clause_start_not_a_stray_word() {
    // The cue must not be satisfied by a failure sentence that merely begins
    // with a cue-shaped word.
    assert!(!has_action_cue("check root cargo.toml is not a directory"));
    assert!(!has_action_cue("if the root is missing, nothing runs"));
    assert!(has_action_cue(
        "root is not a directory; pass the directory that contains it"
    ));
    assert!(has_action_cue(
        "no finding matched x: run `ripr check` to list them"
    ));
    assert!(has_action_cue("base does not resolve. check the spelling"));
}

/// Structured remedy (#11790): the machine-readable refusal documents carry a
/// `remedy` derived from the same prose the guard above checks. Each case runs
/// the built binary on a real bad invocation and asserts the remedy is
/// grounded in the document's own message: a stated command is a verbatim
/// substring of it, and `none` carries no command, tool or flags.
struct JsonCase {
    args: &'static [&'static str],
    exit: i32,
    /// JSON pointer of the refusal prose and of its remedy in the document.
    message_pointer: &'static str,
    remedy_pointer: &'static str,
}

const JSON_CASES: &[JsonCase] = &[
    JsonCase {
        args: &["check", "--base", "no-such-ref-xyz", "--format", "json"],
        exit: 2,
        message_pointer: "/run_limitations/0/message",
        remedy_pointer: "/run_limitations/0/remedy",
    },
    JsonCase {
        args: &["agent", "card", "--seam-id", "nope", "--json"],
        exit: 3,
        message_pointer: "/error/message",
        remedy_pointer: "/error/remedy",
    },
    JsonCase {
        args: &["agent", "stub", "--seam-id", "nope", "--json"],
        exit: 3,
        message_pointer: "/refusal/reason",
        remedy_pointer: "/refusal/remedy",
    },
];

#[test]
fn json_refusals_carry_a_grounded_structured_remedy() -> Result<(), String> {
    let repo = scratch_repo("json")?;
    let mut failures = Vec::new();
    for case in JSON_CASES {
        let label = format!("ripr {}", case.args.join(" "));
        let mut ripr = Command::new(env!("CARGO_BIN_EXE_ripr"));
        ripr.args(case.args).current_dir(&repo);
        let output = without_inherited_git_selectors(&mut ripr)
            .output()
            .map_err(|error| format!("run {label}: {error}"))?;
        if output.status.code() != Some(case.exit) {
            failures.push(format!(
                "{label}: exit {:?}, wanted {}",
                output.status.code(),
                case.exit
            ));
            continue;
        }
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let document: serde_json::Value = match serde_json::from_str(&stdout) {
            Ok(document) => document,
            Err(error) => {
                failures.push(format!("{label}: stdout is not JSON ({error}): {stdout}"));
                continue;
            }
        };
        let (Some(message), Some(remedy)) = (
            document
                .pointer(case.message_pointer)
                .and_then(|value| value.as_str()),
            document.pointer(case.remedy_pointer),
        ) else {
            failures.push(format!(
                "{label}: missing {} or {}: {stdout}",
                case.message_pointer, case.remedy_pointer
            ));
            continue;
        };
        let kind = remedy.get("kind").and_then(|value| value.as_str());
        let command = remedy.get("command").and_then(|value| value.as_str());
        let tool = remedy.get("tool").and_then(|value| value.as_str());
        let flags = remedy
            .get("flags")
            .and_then(|value| value.as_array())
            .map(Vec::len);
        let grounded = match kind {
            Some("command") => command.is_some_and(|command| message.contains(command)),
            Some("mcp_tool") => tool.is_some_and(|tool| message.contains(tool)),
            Some("flags") => flags.is_some_and(|count| count > 0),
            Some("none") => command.is_none() && tool.is_none() && flags == Some(0),
            _ => false,
        };
        let has_fields = [
            "alternatives",
            "fill_in",
            "retry_stated",
            "env",
            "conditional",
            "prose_has_more",
        ]
        .iter()
        .all(|field| remedy.get(*field).is_some());
        if !grounded || !has_fields {
            failures.push(format!(
                "{label}: ungrounded remedy {remedy} for: {message}"
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&repo);
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}
