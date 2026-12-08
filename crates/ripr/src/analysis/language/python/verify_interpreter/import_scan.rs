//! Token-level reading of the Python modules a pytest run loads, for the
//! `src/`-layout verify-confidence cap (#15619, #17314).
//!
//! The Python lexer, not a line scan, decides what is code: strings,
//! comments, bracket and backslash continuations and one-line compound
//! statements (`try: import acme`) are all handled by the tokenizer, so text
//! inside a string never hides or invents an import. A module the lexer
//! rejects yields no facts, and the caller treats that as a need.

use rustpython_parser::{Mode, Parse, StringKind, Tok, ast, lexer::lex};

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
    /// The plugin name appears in code or is a literal key written on this module.
    pub(super) pytest_plugins: bool,
    /// Every `sys.path.insert`/`append`/`extend` call whose path the scan
    /// can rebuild from its literals and `__file__` (see [`PathEdit`]).
    pub(super) path_edits: Vec<PathEdit>,
}

/// The directory a `sys.path` edit adds, rebuilt lexically from the call.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct PathEdit {
    /// `Some(n)` when the path starts at the module's own directory, `n`
    /// levels up (`dirname(__file__)` or `Path(__file__).parent` is 0); `None`
    /// when it is relative to the working directory pytest runs in.
    pub(super) from_module_dir: Option<usize>,
    /// The plain string literals of the call, in order (`"..", "src"`).
    pub(super) parts: Vec<String>,
}

/// Scan `source`, or `None` when the lexer rejects it.
pub(super) fn scan(source: &str) -> Option<ImportFacts> {
    let mut tokens = Vec::new();
    let mut possible_keys = Vec::new();
    for token in lex(source, Mode::Module) {
        let (token, span) = token.ok()?;
        if matches!(tokens.last(), Some(Tok::Lsqb | Tok::Comma))
            && matches!(
                &token,
                Tok::String {
                    kind: StringKind::String | StringKind::RawString | StringKind::Unicode,
                    ..
                }
            )
        {
            possible_keys.push((tokens.len(), span));
        }
        tokens.push(token);
    }
    // Parse only a single text literal at a recognized write position. Its
    // source span retains the prefix and quotes, so Python string decoding
    // distinguishes an escaped underscore from a raw backslash.
    let mut facts = ImportFacts::default();
    for (at, span) in possible_keys {
        if writes_plugin_key(&tokens[..at], &tokens[at + 1..]) {
            let ast::Expr::Constant(literal) =
                ast::Expr::parse(&source[span], "<plugin key>").ok()?
            else {
                return None;
            };
            facts.pytest_plugins |=
                matches!(literal.value, ast::Constant::Str(key) if key == "pytest_plugins");
        }
    }
    let mut at = 0;
    while at < tokens.len() {
        at = match &tokens[at] {
            // `yield from <expr>` is not an import; scan its expression.
            Tok::From if at > 0 && matches!(tokens[at - 1], Tok::Yield) => at + 1,
            Tok::From => read_from(&tokens, at + 1, &mut facts),
            // The lexer keeps an f-string whole, so a dynamic import inside
            // a replacement field is not tokenized: count it as unresolved.
            Tok::String {
                value,
                kind: StringKind::FString | StringKind::RawFString,
                ..
            } => {
                if value.contains("__import__") || value.contains("import_module") {
                    facts.dynamic.push(None);
                }
                at + 1
            }
            Tok::Import => read_import(&tokens, at + 1, &mut facts),
            Tok::Name { name } => {
                match name.as_str() {
                    "pytest_plugins" => facts.pytest_plugins = true,
                    "import_module" | "__import__" => {
                        if matches!(tokens.get(at + 1), Some(Tok::Lpar)) {
                            facts.dynamic.push(literal_argument_head(&tokens, at + 2));
                        }
                    }
                    "sys" => facts.path_edits.extend(read_path_edits(&tokens, at + 1)),
                    _ => {}
                }
                at + 1
            }
            _ => at + 1,
        };
    }
    Some(facts)
}

/// Recognize literal writes to the current module's plugin attribute. Aliased
/// receivers and computed keys would require name or value resolution.
fn writes_plugin_key(before: &[Tok], after: &[Tok]) -> bool {
    match after {
        [Tok::Rsqb, Tok::Equal, ..] => match before {
            [
                prefix @ ..,
                Tok::Name { name },
                Tok::Lpar,
                Tok::Rpar,
                Tok::Lsqb,
            ] if name == "globals" => !matches!(prefix.last(), Some(Tok::Dot)),
            [module @ .., Tok::Dot, Tok::Name { name }, Tok::Lsqb] if name == "__dict__" => {
                before_current_module(module)
                    .is_some_and(|prefix| !matches!(prefix.last(), Some(Tok::Dot)))
            }
            _ => false,
        },
        [Tok::Comma, ..] => {
            let Some((Tok::Comma, module)) = before.split_last() else {
                return false;
            };
            matches!(before_current_module(module),
                Some([prefix @ .., Tok::Name { name }, Tok::Lpar])
                    if name == "setattr" && !matches!(prefix.last(), Some(Tok::Dot)))
        }
        _ => false,
    }
}

/// Return the tokens before an exact `sys.modules[__name__]` receiver.
fn before_current_module(tokens: &[Tok]) -> Option<&[Tok]> {
    match tokens {
        [
            prefix @ ..,
            Tok::Name { name: sys },
            Tok::Dot,
            Tok::Name { name: modules },
            Tok::Lsqb,
            Tok::Name { name: key },
            Tok::Rsqb,
        ] if sys == "sys" && modules == "modules" && key == "__name__" => Some(prefix),
        _ => None,
    }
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

/// After a `sys` name at `at - 1`: when `.path.insert(`, `.path.append(` or
/// `.path.extend(` follows, the directories the call adds, rebuilt from their
/// plain string literals and any `__file__` base. `print(sys.path)`, a call
/// with no literal, and an entry the reading does not follow add nothing.
fn read_path_edits(tokens: &[Tok], at: usize) -> Vec<PathEdit> {
    let is_name = |index: usize, wanted: &[&str]| matches!(tokens.get(index), Some(Tok::Name { name }) if wanted.contains(&name.as_str()));
    let edits = matches!(tokens.get(at), Some(Tok::Dot))
        && is_name(at + 1, &["path"])
        && matches!(tokens.get(at + 2), Some(Tok::Dot))
        && is_name(at + 3, &["insert", "append", "extend"])
        && matches!(tokens.get(at + 4), Some(Tok::Lpar));
    if !edits {
        return Vec::new();
    }
    // `extend` adds each item of its argument: `extend("src")` adds `s`, `r`
    // and `c`. Only a list literal argument is rebuilt (`('src')` is a plain
    // string), and each of its items is a separate entry
    // (`extend(['vendor', 'src'])`).
    let extend = is_name(at + 3, &["extend"]);
    if extend && !matches!(tokens.get(at + 5), Some(Tok::Lsqb)) {
        return Vec::new();
    }
    // Commas at this depth separate entries: the call's own arguments for
    // `insert`/`append` (the index of `insert` carries no literal and is
    // dropped), the literal's items for `extend`.
    let entry_depth = if extend { 2 } else { 1 };
    let mut depth = 0_usize;
    let mut entries = Vec::new();
    let mut entry = EntryReading::default();
    for token in &tokens[at + 4..] {
        match token {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => {
                if depth == entry_depth {
                    entries.extend(std::mem::take(&mut entry).finish());
                }
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            Tok::Comma if depth == entry_depth => {
                entries.extend(std::mem::take(&mut entry).finish());
            }
            Tok::String {
                value,
                kind: StringKind::String | StringKind::RawString,
                ..
            } => {
                // `'.' 'src'` is one implicitly concatenated literal (`.src`),
                // not two path components.
                if entry.last_was_literal {
                    entry.unresolved = true;
                }
                entry.parts.push(value.clone());
                entry.last_was_literal = true;
                continue;
            }
            // An f-string or bytes path is not rebuilt.
            Tok::String { .. } => entry.unresolved = true,
            // `"src" + "/x"`, `"%s" % x` and the like build a path this
            // reading does not evaluate.
            Tok::Plus | Tok::Percent | Tok::Star | Tok::Colon | Tok::If => entry.unresolved = true,
            Tok::Name { name } => match name.as_str() {
                "__file__" => entry.from_file = true,
                // A parent step applies to what precedes it; after a literal
                // (`dirname('alias')`, `Path('src').parent`) it is not read.
                "dirname" | "parent" if entry.parts.is_empty() => entry.ups += 1,
                "dirname" | "parent" => entry.unresolved = true,
                // Only known path helpers are transparent. Anything else
                // (`parents[n]`, `getcwd()`, `home()`, `.format`, or a bare
                // variable such as `BASE` or `VENDOR_ROOT`) supplies a base or
                // a value this reading does not follow.
                "os" | "path" | "pathlib" | "posixpath" | "ntpath" | "join" | "abspath"
                | "realpath" | "normpath" | "fspath" | "resolve" | "absolute" | "Path"
                | "PurePath" | "PosixPath" | "WindowsPath" | "str" => {}
                _ => entry.unresolved = true,
            },
            _ => {}
        }
        entry.last_was_literal = false;
    }
    entries
}

/// One `sys.path` entry being read inside a path-edit call.
#[derive(Default)]
struct EntryReading {
    parts: Vec<String>,
    last_was_literal: bool,
    from_file: bool,
    ups: usize,
    unresolved: bool,
}

impl EntryReading {
    /// The entry's directory, or `None` when it has no literal or holds
    /// something the reading does not follow.
    fn finish(self) -> Option<PathEdit> {
        // A parent step without a `__file__` base (`dirname('alias')`) is not
        // read.
        if self.unresolved || self.parts.is_empty() || (self.ups > 0 && !self.from_file) {
            return None;
        }
        let from_module_dir = if self.from_file {
            // `dirname(__file__)` / `Path(__file__).parent` is the module's
            // own directory; each further step goes one level up. A bare
            // `__file__` with no step names the file, not a directory.
            Some(self.ups.checked_sub(1)?)
        } else {
            None
        };
        Some(PathEdit {
            from_module_dir,
            parts: self.parts,
        })
    }
}
