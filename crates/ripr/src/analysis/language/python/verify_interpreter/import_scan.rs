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
    /// Every `sys.path.insert`/`append`/`extend` entry whose path the scan
    /// can rebuild from its literals, `__file__` and module-level path names
    /// (see [`PathEdit`]).
    pub(super) path_edits: Vec<PathEdit>,
}

/// The directory a `sys.path` edit adds, rebuilt lexically from the call.
#[derive(Clone, Debug, PartialEq, Eq)]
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
    for token in lex(source, Mode::Module) {
        let (token, _) = token.ok()?;
        tokens.push(token);
    }
    let mut facts = ImportFacts::default();
    let vars = read_path_vars(&tokens);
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
                    "sys" => facts
                        .path_edits
                        .extend(read_path_edits(&tokens, at + 1, &vars)),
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

/// After a `sys` name at `at - 1`: when `.path.insert(`, `.path.append(` or
/// `.path.extend(` follows, the directories the call adds, each rebuilt by
/// [`read_entry`]. `print(sys.path)` and an entry the reading does not follow
/// add nothing.
fn read_path_edits(tokens: &[Tok], at: usize, vars: &PathVars) -> Vec<PathEdit> {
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
    // and `c`. Only a list or tuple literal is read, each item an entry;
    // `('src')` without a comma is a plain string.
    let extend = is_name(at + 3, &["extend"]);
    if extend && !matches!(tokens.get(at + 5), Some(Tok::Lsqb | Tok::Lpar)) {
        return Vec::new();
    }
    // The bracket whose top-level commas separate entries: the call's own
    // parenthesis for `insert`/`append` (the index of `insert` carries no
    // path and is dropped), the list or tuple for `extend`.
    let open = if extend { at + 5 } else { at + 4 };
    let mut depth = 0_usize;
    let mut start = open + 1;
    let mut slices = Vec::new();
    let mut comma = false;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    slices.push(&tokens[start..index]);
                    break;
                }
            }
            Tok::Comma if depth == 1 => {
                comma = true;
                slices.push(&tokens[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if extend && matches!(tokens.get(open), Some(Tok::Lpar)) && !comma {
        return Vec::new();
    }
    slices
        .into_iter()
        .filter_map(|slice| read_entry(slice, vars))
        // The path-based finder ignores a non-string `sys.path` entry, so a
        // `Path` object not wrapped in `str(...)` adds nothing.
        .filter(|value| !value.path_object)
        .map(|value| value.edit)
        .collect()
}

/// A path expression this reading follows, and whether it is a `Path`
/// object rather than a `str`.
#[derive(Clone, Debug)]
struct PathValue {
    edit: PathEdit,
    path_object: bool,
}

/// Module-level names bound once to a path expression
/// (`ROOT = Path(__file__).resolve().parent.parent`). A name bound more than
/// once, inside a block, or to anything else maps to `None`.
type PathVars = std::collections::HashMap<String, Option<PathValue>>;

/// Read the module's simple top-level path assignments, in order, so a later
/// one may build on an earlier one (`SRC = ROOT / 'src'`).
fn read_path_vars(tokens: &[Tok]) -> PathVars {
    let bindings = count_bindings(tokens);
    let mut vars = PathVars::new();
    let mut indent = 0_usize;
    let mut depth = 0_usize;
    let mut at = 0;
    while at < tokens.len() {
        match &tokens[at] {
            Tok::Indent => indent += 1,
            Tok::Dedent => indent = indent.saturating_sub(1),
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.saturating_sub(1),
            Tok::Name { name }
                if depth == 0
                    && matches!(tokens.get(at + 1), Some(Tok::Equal))
                    && (at == 0
                        || matches!(
                            tokens[at - 1],
                            Tok::Newline | Tok::Indent | Tok::Dedent | Tok::Semi
                        )) =>
            {
                let end = (at + 2..tokens.len())
                    .find(|&index| matches!(tokens[index], Tok::Newline | Tok::Semi))
                    .unwrap_or(tokens.len());
                // Trusted only when this is the name's one binding anywhere
                // in the module (see `count_bindings`).
                let value = if indent == 0
                    && !vars.contains_key(name)
                    && bindings.get(name).copied() == Some(1)
                {
                    read_entry(&tokens[at + 2..end], &vars)
                } else {
                    None
                };
                vars.insert(name.clone(), value);
                at = end;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    vars
}

/// How many times each name is bound anywhere in the module, counted
/// generously: a name left of a top-level `=` in its statement (tuple and
/// annotated targets included), before an augmented assignment or `:=`,
/// between `for` and `in`, after `as`, `def`, `class`, `global`, `nonlocal`,
/// `del` or `import`, and a `def` or `lambda` parameter. Over-counting only
/// makes a name untrusted.
fn count_bindings(tokens: &[Tok]) -> std::collections::HashMap<String, usize> {
    let mut counts = std::collections::HashMap::<String, usize>::new();
    let mut bump = |name: &str| *counts.entry(name.to_string()).or_default() += 1;
    // Statement-level targets: names left of the last top-level `=`.
    let mut start = 0;
    let mut depth = 0_usize;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.saturating_sub(1),
            Tok::Newline | Tok::Semi | Tok::Indent | Tok::Dedent if depth == 0 => {
                let statement = &tokens[start..index];
                let mut level = 0_usize;
                let mut last_equal = None;
                for (offset, token) in statement.iter().enumerate() {
                    match token {
                        Tok::Lpar | Tok::Lsqb | Tok::Lbrace => level += 1,
                        Tok::Rpar | Tok::Rsqb | Tok::Rbrace => level = level.saturating_sub(1),
                        Tok::Equal if level == 0 => last_equal = Some(offset),
                        _ => {}
                    }
                }
                for token in &statement[..last_equal.unwrap_or(0)] {
                    if let Tok::Name { name } = token {
                        bump(name);
                    }
                }
                start = index + 1;
            }
            _ => {}
        }
    }
    // Every other binding form, by neighbouring tokens.
    let mut in_for_target = false;
    let mut in_params = 0_usize;
    let mut in_lambda = false;
    for (index, token) in tokens.iter().enumerate() {
        let previous = index.checked_sub(1).and_then(|at| tokens.get(at));
        let next = tokens.get(index + 1);
        match token {
            Tok::For => in_for_target = true,
            Tok::In => in_for_target = false,
            Tok::Lambda => in_lambda = true,
            Tok::Colon if in_lambda => in_lambda = false,
            Tok::Lpar if in_params > 0 => in_params += 1,
            Tok::Lpar
                if matches!(previous, Some(Tok::Name { .. }))
                    && index >= 2
                    && matches!(tokens[index - 2], Tok::Def) =>
            {
                in_params = 1;
            }
            Tok::Rpar if in_params > 0 => in_params -= 1,
            Tok::Name { name } => {
                let bound = in_for_target
                    || in_params > 0
                    || in_lambda
                    || matches!(
                        previous,
                        Some(
                            Tok::As
                                | Tok::Def
                                | Tok::Class
                                | Tok::Global
                                | Tok::Nonlocal
                                | Tok::Del
                                | Tok::Import
                        )
                    )
                    || matches!(
                        next,
                        Some(
                            Tok::ColonEqual
                                | Tok::PlusEqual
                                | Tok::MinusEqual
                                | Tok::StarEqual
                                | Tok::SlashEqual
                                | Tok::DoubleSlashEqual
                                | Tok::PercentEqual
                                | Tok::DoubleStarEqual
                                | Tok::AmperEqual
                                | Tok::VbarEqual
                                | Tok::CircumflexEqual
                                | Tok::LeftShiftEqual
                                | Tok::RightShiftEqual
                                | Tok::AtEqual
                        )
                    );
                if bound {
                    bump(name);
                }
            }
            _ => {}
        }
    }
    counts
}

/// Rebuild one path expression from its tokens: plain string literals as
/// components, a `__file__` base with `dirname`/`parent`/`parents[n]` steps,
/// known path helpers, and names from `vars`. Anything else (another name,
/// an operator other than `/`, an f-string, adjacent literals, a parent step
/// after a literal or without `__file__`) yields `None`.
fn read_entry(tokens: &[Tok], vars: &PathVars) -> Option<PathValue> {
    let mut parts: Vec<String> = Vec::new();
    let mut from_file = false;
    let mut based = false;
    let mut ups = 0_usize;
    let mut stringified = false;
    let mut path_object = false;
    let mut parents_pending = false;
    let mut last_was_literal = false;
    for token in tokens {
        let literal = matches!(
            token,
            Tok::String {
                kind: StringKind::String | StringKind::RawString,
                ..
            }
        );
        match token {
            Tok::String {
                value,
                kind: StringKind::String | StringKind::RawString,
                ..
            } => {
                // `'.' 'src'` is one implicitly concatenated literal (`.src`),
                // not two path components.
                if last_was_literal {
                    return None;
                }
                parts.push(value.clone());
            }
            // An f-string or bytes path is not rebuilt.
            Tok::String { .. } => return None,
            // `"src" + "/x"`, `"%s" % x` and the like build a path this
            // reading does not evaluate.
            Tok::Plus | Tok::Percent | Tok::Star | Tok::Colon | Tok::If => return None,
            // `parents[n]` is `n + 1` steps up from the file.
            Tok::Int { value } if parents_pending => {
                ups += value.to_string().parse::<usize>().ok()? + 1;
                parents_pending = false;
            }
            Tok::Name { name } => match name.as_str() {
                "__file__" if !based => from_file = true,
                // A parent step applies to what precedes it; after a literal
                // (`dirname('alias')`, `Path('src').parent`) it is not read.
                "dirname" | "parent" if parts.is_empty() => ups += 1,
                "parents" if parts.is_empty() => parents_pending = true,
                // These return a `str` path, so a `Path` inside them is fine.
                "join" | "abspath" | "realpath" | "normpath" | "fspath" | "str" => {
                    stringified = true;
                }
                "Path" | "PurePath" | "PosixPath" | "WindowsPath" => {
                    path_object |= !stringified;
                }
                "os" | "path" | "pathlib" | "posixpath" | "ntpath" | "resolve" | "absolute" => {}
                other => {
                    // A bound name is a base, so it must come first.
                    let Some(Some(value)) = vars.get(other) else {
                        return None;
                    };
                    if based || from_file || ups > 0 || !parts.is_empty() {
                        return None;
                    }
                    based = true;
                    path_object |= value.path_object && !stringified;
                    parts.clone_from(&value.edit.parts);
                    if let Some(up) = value.edit.from_module_dir {
                        from_file = true;
                        ups = up + 1;
                    }
                }
            },
            _ => {}
        }
        if parents_pending && !matches!(token, Tok::Name { .. } | Tok::Lsqb | Tok::Int { .. }) {
            return None;
        }
        last_was_literal = literal;
    }
    if parents_pending {
        return None;
    }
    let from_module_dir = if from_file {
        // `dirname(__file__)` / `Path(__file__).parent` is the module's own
        // directory; each further step goes one level up. A bare `__file__`
        // with no step names the file, not a directory.
        Some(ups.checked_sub(1)?)
    } else if ups > 0 || parts.is_empty() {
        // A parent step without a `__file__` base, or no path at all.
        return None;
    } else {
        None
    };
    Some(PathValue {
        edit: PathEdit {
            from_module_dir,
            parts,
        },
        path_object,
    })
}
