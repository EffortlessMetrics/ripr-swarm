//! Token-level reading of the Python modules a pytest run loads, for the
//! `src/`-layout verify-confidence cap (#15619, #17314).
//!
//! The Python lexer, not a line scan, decides what is code: strings,
//! comments, bracket and backslash continuations and one-line compound
//! statements (`try: import acme`) are all handled by the tokenizer, so text
//! inside a string never hides or invents an import. A module the lexer
//! rejects yields no facts, and the caller treats that as a need.

use rustpython_parser::{Mode, StringKind, Tok, lexer::lex};

/// What one module's code says about imports and `sys.path`.
#[derive(Debug, Default)]
pub(super) struct ImportFacts {
    /// The first dotted segment of every absolute module an `import` or
    /// `from ... import` statement names.
    pub(super) heads: Vec<String>,
    /// A relative import (`from . import x`, `from .helper import x`).
    pub(super) relative: bool,
    /// One entry per `import_module(` / `__import__(` call: the head of a
    /// complete plain string-literal argument, or `None` for anything else.
    pub(super) dynamic: Vec<Option<String>>,
    /// The name `pytest_plugins` appears in code (not only in a string).
    pub(super) pytest_plugins: bool,
    /// A `sys.path.insert`/`append`/`extend` call with a plain string
    /// argument naming a `src` directory.
    pub(super) adds_src_to_path: bool,
}

/// Scan `source`, or `None` when the lexer rejects it.
pub(super) fn scan(source: &str) -> Option<ImportFacts> {
    let mut tokens = Vec::new();
    for token in lex(source, Mode::Module) {
        let (token, _) = token.ok()?;
        tokens.push(token);
    }
    let mut facts = ImportFacts::default();
    let mut at = 0;
    while at < tokens.len() {
        at = match &tokens[at] {
            Tok::From => read_from(&tokens, at + 1, &mut facts),
            Tok::Import => read_import(&tokens, at + 1, &mut facts),
            Tok::Name { name } => {
                match name.as_str() {
                    "pytest_plugins" => facts.pytest_plugins = true,
                    "import_module" | "__import__" => {
                        if matches!(tokens.get(at + 1), Some(Tok::Lpar)) {
                            facts.dynamic.push(literal_argument_head(&tokens, at + 2));
                        }
                    }
                    "sys" if path_edit_names_src(&tokens, at + 1) => {
                        facts.adds_src_to_path = true;
                    }
                    _ => {}
                }
                at + 1
            }
            _ => at + 1,
        };
    }
    Some(facts)
}

/// `from <module> import ...`: record the module head (or a relative import)
/// and return the index after the matching `import` keyword.
fn read_from(tokens: &[Tok], mut at: usize, facts: &mut ImportFacts) -> usize {
    let mut dots = false;
    while matches!(tokens.get(at), Some(Tok::Dot | Tok::Ellipsis)) {
        dots = true;
        at += 1;
    }
    if dots {
        facts.relative = true;
    } else if let Some(Tok::Name { name }) = tokens.get(at) {
        facts.heads.push(name.clone());
    }
    while let Some(token) = tokens.get(at) {
        at += 1;
        if matches!(token, Tok::Import | Tok::Newline | Tok::Semi) {
            break;
        }
    }
    at
}

/// `import a.b, c as d`: record each module head and return the index after
/// the statement's last name.
fn read_import(tokens: &[Tok], mut at: usize, facts: &mut ImportFacts) -> usize {
    let mut expect_module = true;
    while let Some(token) = tokens.get(at) {
        match token {
            Tok::Name { name } if expect_module => {
                facts.heads.push(name.clone());
                expect_module = false;
            }
            Tok::Comma => expect_module = true,
            Tok::Name { .. } | Tok::Dot | Tok::As => {}
            _ => break,
        }
        at += 1;
    }
    at
}

/// The module head of a call argument starting at `at` when it is one
/// complete plain string literal (`"json"` followed by `)` or `,`).
/// Concatenation, prefixes, escapes or any expression yield `None`.
fn literal_argument_head(tokens: &[Tok], at: usize) -> Option<String> {
    let Some(Tok::String {
        value,
        kind: StringKind::String,
        ..
    }) = tokens.get(at)
    else {
        return None;
    };
    if !matches!(tokens.get(at + 1), Some(Tok::Rpar | Tok::Comma)) || value.contains('\\') {
        return None;
    }
    value
        .split('.')
        .next()
        .filter(|head| !head.is_empty())
        .map(str::to_string)
}

/// After a `sys` name at `at - 1`: whether `.path.insert(`, `.path.append(`
/// or `.path.extend(` follows and a plain string argument names a `src`
/// directory. `print(sys.path)` or an edit naming another directory is not
/// evidence.
fn path_edit_names_src(tokens: &[Tok], at: usize) -> bool {
    let is_name = |index: usize, wanted: &[&str]| matches!(tokens.get(index), Some(Tok::Name { name }) if wanted.contains(&name.as_str()));
    let edits = matches!(tokens.get(at), Some(Tok::Dot))
        && is_name(at + 1, &["path"])
        && matches!(tokens.get(at + 2), Some(Tok::Dot))
        && is_name(at + 3, &["insert", "append", "extend"])
        && matches!(tokens.get(at + 4), Some(Tok::Lpar));
    if !edits {
        return false;
    }
    let mut depth = 0_usize;
    for token in &tokens[at + 4..] {
        match token {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return false;
                }
            }
            Tok::String {
                value,
                kind: StringKind::String | StringKind::RawString,
                ..
            } if names_src_dir(value) => return true,
            _ => {}
        }
    }
    false
}

/// Whether a path string ends in a `src` directory (`src`, `./src`,
/// `/abs/project/src/`).
fn names_src_dir(value: &str) -> bool {
    let value = value.trim_end_matches(['/', '\\']);
    value == "src" || value.ends_with("/src") || value.ends_with("\\src")
}
