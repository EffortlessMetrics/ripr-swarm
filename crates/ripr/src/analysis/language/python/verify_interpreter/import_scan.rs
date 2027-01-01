//! Token-level reading of the Python modules a pytest run loads, for the
//! `src/`-layout verify-confidence cap (#15619, #17314).
//!
//! The Python lexer, not a line scan, decides what is code: strings,
//! comments, bracket and backslash continuations and one-line compound
//! statements (`try: import acme`) are all handled by the tokenizer, so text
//! inside a string never hides or invents an import. A module the lexer
//! rejects yields no facts, and the caller treats that as a need.

use crate::analysis::language::python::rustpython_substrate::{
    Mode, Parse, StringKind, Tok, ast, lexer::lex,
};

/// What one module's code says about imports and `sys.path`.
#[derive(Debug, Default)]
pub(super) struct ImportFacts {
    /// The first dotted segment of every absolute module an `import` or
    /// `from ... import` statement names.
    pub(super) heads: Vec<String>,
    /// The full dotted module path of each absolute `from ... import` and each
    /// `import a.b` clause (not `import a as b` with only `a` captured).
    pub(super) module_paths: Vec<String>,
    /// A relative import (`from . import x`, `from .helper import x`).
    pub(super) relative: bool,
    /// One entry per `import_module(` / `__import__(` call: the head of a
    /// complete plain string-literal argument, or `None` for anything else.
    pub(super) dynamic: Vec<Option<String>>,
    /// The plugin name appears in code or is a literal key written on this module.
    pub(super) pytest_plugins: bool,
    /// Every `sys.path.insert`/`append`/`extend` entry whose path the scan
    /// can rebuild from its literals, `__file__` and module-level path names
    /// (see [`PathEdit`]).
    pub(super) path_edits: Vec<PathEdit>,
    /// The code names Django settings for the process (#17400): a plain
    /// `"DJANGO_SETTINGS_MODULE"` string literal at a write position (see
    /// [`writes_environ_key`]) or a `settings.configure(` call. A read such
    /// as `os.environ["DJANGO_SETTINGS_MODULE"]` or `os.getenv(...)`, or the
    /// name inside a message, configures nothing (#17837). Counted only
    /// where importing the module runs it (#18643): at module level or in a
    /// class body, or in a module-level function such code calls by its bare
    /// name. A function nothing calls on import, a method, and an
    /// `if __name__ == "__main__":` suite do not configure an imported module.
    pub(super) django_settings: bool,
    /// As [`Self::django_settings`], with the `__main__` guard's suite also
    /// run: what the module does when it is the script (`python manage.py`).
    pub(super) django_settings_as_script: bool,
    /// As [`Self::django_settings`], with every module-level `pytest_*`
    /// function also run: pytest calls a `conftest.py`'s hook functions
    /// (`pytest_configure`, `pytest_sessionstart`) before it runs a test.
    pub(super) django_settings_as_conftest: bool,
    /// The code calls `django.setup(` (#17837), which loads the installed
    /// apps. Plain `python -m unittest` never does that on its own. Counted
    /// only where importing the module runs it, as for
    /// [`Self::django_settings`] (#18643).
    pub(super) django_setup: bool,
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
    scan_with_local_imports(source, |_| false)
}

/// Local imports can run code that replaces a conftest path variable before
/// an edit uses it. Ordinary module scans only consume the import facts.
pub(super) fn scan_with_local_imports(
    source: &str,
    is_local: impl Fn(&str) -> bool,
) -> Option<ImportFacts> {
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
    let mut imports = Vec::new();
    let mut edits = Vec::new();
    let mut regions = ImportRegions::read(&tokens);
    let mut at = 0;
    while at < tokens.len() {
        let start = at;
        let heads = facts.heads.len();
        let dynamic = facts.dynamic.len();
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
            Tok::String {
                value,
                kind: StringKind::String | StringKind::RawString | StringKind::Unicode,
                ..
            } => {
                if value == "DJANGO_SETTINGS_MODULE" && writes_environ_key(&tokens, at) {
                    regions.states(at, DjangoFact::Settings);
                }
                at + 1
            }
            Tok::Name { name } => {
                match name.as_str() {
                    "pytest_plugins" => facts.pytest_plugins = true,
                    "import_module" | "__import__" => {
                        if matches!(tokens.get(at + 1), Some(Tok::Lpar)) {
                            facts.dynamic.push(literal_argument_head(&tokens, at + 2));
                        }
                    }
                    "sys" => edits.push(at + 1),
                    "django" => {
                        if matches!(
                            (tokens.get(at + 1), tokens.get(at + 2), tokens.get(at + 3)),
                            (Some(Tok::Dot), Some(Tok::Name { name }), Some(Tok::Lpar))
                                if name == "setup"
                        ) && !matches!(
                            at.checked_sub(1).map(|before| &tokens[before]),
                            Some(Tok::Dot)
                        ) {
                            regions.states(at, DjangoFact::Setup);
                        }
                    }
                    "settings" => {
                        if matches!(
                            (tokens.get(at + 1), tokens.get(at + 2), tokens.get(at + 3)),
                            (Some(Tok::Dot), Some(Tok::Name { name }), Some(Tok::Lpar))
                                if name == "configure"
                        ) {
                            regions.states(at, DjangoFact::Settings);
                        }
                    }
                    _ => {}
                }
                at + 1
            }
            _ => at + 1,
        };
        if facts.heads[heads..].iter().any(|head| is_local(head))
            || facts.dynamic[dynamic..]
                .iter()
                .any(|head| head.as_deref().is_none_or(&is_local))
            || (matches!(tokens[start], Tok::From)
                && matches!(tokens.get(start + 1), Some(Tok::Dot | Tok::Ellipsis)))
        {
            imports.push(start);
        }
    }
    facts.django_settings = regions.runs(Loaded::Imported, DjangoFact::Settings);
    facts.django_settings_as_script = regions.runs(Loaded::Script, DjangoFact::Settings);
    facts.django_settings_as_conftest = regions.runs(Loaded::Conftest, DjangoFact::Settings);
    facts.django_setup = regions.runs(Loaded::Imported, DjangoFact::Setup);
    if !edits.is_empty() {
        let vars = read_path_vars(&tokens, &imports);
        for edit in edits {
            // A top-level edit runs once, in order, so only the module
            // before it decides what its names hold.
            let sys_at = edit - 1;
            let prefix;
            let vars = if runs_in_order(&tokens, sys_at) {
                let before = imports.partition_point(|&import| import < sys_at);
                let mut read = read_path_vars(&tokens[..sys_at], &imports[..before]);
                // A binding no local import cuts short reaches the edit.
                for (valid_at, _) in read.values_mut() {
                    if valid_at.end == sys_at {
                        valid_at.end = edit + 1;
                    }
                }
                prefix = read;
                &prefix
            } else {
                &vars
            };
            facts
                .path_edits
                .extend(read_path_edits(&tokens, edit, vars));
        }
    }
    Some(facts)
}

/// How the module is loaded, which decides what runs beyond plain import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Loaded {
    Imported,
    /// Run as `__main__`: the guard's suite runs too.
    Script,
    /// A `conftest.py`: pytest also calls its `pytest_*` hook functions.
    Conftest,
}

/// Where a token sits relative to what importing the module executes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Region {
    /// Module level or a class body: runs on import.
    Import,
    /// The suite of `if __name__ == "__main__":`: runs only as the script.
    MainGuard,
    /// The body of the outermost enclosing `def`, by index into the function
    /// list: runs only when something calls the function.
    Function(usize),
}

/// Which Django fact a token states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DjangoFact {
    /// A settings write or `settings.configure(` call.
    Settings,
    /// A `django.setup(` call.
    Setup,
}

/// One outermost function: its name, the bare names its body calls, and
/// which Django facts its body states.
#[derive(Debug, Default)]
struct FunctionBody {
    name: String,
    /// Defined at module level, not in a class body or a nested block.
    top_level: bool,
    calls: Vec<String>,
    settings: bool,
    setup: bool,
}

impl FunctionBody {
    fn states(&self, fact: DjangoFact) -> bool {
        match fact {
            DjangoFact::Settings => self.settings,
            DjangoFact::Setup => self.setup,
        }
    }
}

/// The region of every token, plus the bare-name calls made on import and
/// under the `__main__` guard (#18643). Indentation tokens bound a suite; a
/// one-line suite (`def f(): ...`) ends at its logical newline. A function
/// reached only through an attribute, a decorator, a lambda or another
/// module is not followed, so its settings write does not count.
#[derive(Debug, Default)]
struct ImportRegions {
    regions: Vec<Region>,
    functions: Vec<FunctionBody>,
    import_calls: Vec<String>,
    guard_calls: Vec<String>,
    import_settings: bool,
    guard_settings: bool,
    import_setup: bool,
    guard_setup: bool,
}

impl ImportRegions {
    fn read(tokens: &[Tok]) -> Self {
        let mut read = Self::default();
        let mut depth = 0usize;
        // The region of the open non-import suite and the depth of its header.
        let mut open: Option<(Region, usize)> = None;
        // The header's own logical line, then the wait for its `Indent`.
        let mut header = false;
        let mut awaiting_suite = false;
        for (at, token) in tokens.iter().enumerate() {
            // The lexer runs without comment and blank-line tokens, so the
            // token after a header's newline is the suite's `Indent` or the
            // next statement.
            if awaiting_suite {
                awaiting_suite = false;
                if !matches!(token, Tok::Indent) {
                    open = None;
                }
            }
            match token {
                Tok::Indent => depth += 1,
                Tok::Dedent => {
                    depth = depth.saturating_sub(1);
                    if open.is_some_and(|(_, header_depth)| depth <= header_depth) {
                        open = None;
                    }
                }
                Tok::Newline if header => {
                    header = false;
                    awaiting_suite = true;
                }
                Tok::Def if open.is_none() => {
                    let name = match tokens.get(at + 1) {
                        Some(Tok::Name { name }) => name.clone(),
                        _ => String::new(),
                    };
                    read.functions.push(FunctionBody {
                        name,
                        top_level: depth == 0,
                        ..FunctionBody::default()
                    });
                    open = Some((Region::Function(read.functions.len() - 1), depth));
                    header = true;
                }
                Tok::If if open.is_none() && is_main_guard(&tokens[at + 1..]) => {
                    open = Some((Region::MainGuard, depth));
                    header = true;
                }
                Tok::Name { name }
                    if matches!(tokens.get(at + 1), Some(Tok::Lpar))
                        && !matches!(
                            at.checked_sub(1).map(|at| &tokens[at]),
                            Some(Tok::Dot | Tok::Def)
                        ) =>
                {
                    match open {
                        None => read.import_calls.push(name.clone()),
                        Some((Region::MainGuard, _)) => read.guard_calls.push(name.clone()),
                        Some((Region::Function(function), _)) => {
                            read.functions[function].calls.push(name.clone());
                        }
                        Some((Region::Import, _)) => {}
                    }
                }
                _ => {}
            }
            read.regions
                .push(open.map_or(Region::Import, |(region, _)| region));
        }
        read
    }

    /// The token at `at` states `fact`.
    fn states(&mut self, at: usize, fact: DjangoFact) {
        let (function, guard, import) = match self.regions.get(at) {
            Some(Region::Function(function)) => (Some(*function), false, false),
            Some(Region::MainGuard) => (None, true, false),
            Some(Region::Import) | None => (None, false, true),
        };
        match fact {
            DjangoFact::Settings => {
                if let Some(function) = function {
                    self.functions[function].settings = true;
                }
                self.guard_settings |= guard;
                self.import_settings |= import;
            }
            DjangoFact::Setup => {
                if let Some(function) = function {
                    self.functions[function].setup = true;
                }
                self.guard_setup |= guard;
                self.import_setup |= import;
            }
        }
    }

    /// Whether loading the module the given way runs code stating `fact`.
    fn runs(&self, loaded: Loaded, fact: DjangoFact) -> bool {
        let (on_import, under_guard) = match fact {
            DjangoFact::Settings => (self.import_settings, self.guard_settings),
            DjangoFact::Setup => (self.import_setup, self.guard_setup),
        };
        if on_import || (loaded == Loaded::Script && under_guard) {
            return true;
        }
        let mut pending: Vec<&str> = self.import_calls.iter().map(String::as_str).collect();
        match loaded {
            Loaded::Imported => {}
            Loaded::Script => pending.extend(self.guard_calls.iter().map(String::as_str)),
            Loaded::Conftest => pending.extend(
                self.functions
                    .iter()
                    .filter(|function| function.top_level && function.name.starts_with("pytest_"))
                    .map(|function| function.name.as_str()),
            ),
        }
        let mut seen = vec![false; self.functions.len()];
        while let Some(called) = pending.pop() {
            for (index, function) in self.functions.iter().enumerate() {
                // A bare name reaches a module-level function, never a method.
                if function.top_level && function.name == called && !seen[index] {
                    if function.states(fact) {
                        return true;
                    }
                    seen[index] = true;
                    pending.extend(function.calls.iter().map(String::as_str));
                }
            }
        }
        false
    }
}

/// `__name__ == "__main__":` in either operand order, right after `if`,
/// bare or in one pair of parentheses.
fn is_main_guard(after_if: &[Tok]) -> bool {
    let is_name = |token: &Tok| matches!(token, Tok::Name { name } if name == "__name__");
    let is_main = |token: &Tok| {
        matches!(
            token,
            Tok::String {
                value,
                kind: StringKind::String | StringKind::RawString | StringKind::Unicode,
                ..
            } if value == "__main__"
        )
    };
    // `if (__name__ == "__main__"):` wraps the same test in parentheses.
    let test = match after_if {
        [
            Tok::Lpar,
            left,
            Tok::EqEqual,
            right,
            Tok::Rpar,
            Tok::Colon,
            ..,
        ] => Some((left, right)),
        [left, Tok::EqEqual, right, Tok::Colon, ..] => Some((left, right)),
        _ => None,
    };
    test.is_some_and(|(left, right)| {
        (is_name(left) && is_main(right)) || (is_main(left) && is_name(right))
    })
}

/// Whether the string literal at `at` is the key of a process-environment
/// write (#17837):
///
/// - `environ["KEY"] = ...` (an `os.environ` subscript assignment);
/// - `environ.setdefault("KEY", ...)`;
/// - `"KEY": ...` in the dict literal passed straight to `environ.update(`.
///
/// A read (`environ["KEY"]`, `environ.get("KEY")`, `getenv("KEY")`,
/// `"KEY" in environ`) or any other position is not a write. Neither is
/// `os.putenv("KEY", ...)`: it changes the process environment without
/// updating `os.environ`, which is what Django reads. Aliased
/// receivers (`env = os.environ`) are not followed, so they keep the lower
/// confidence.
fn writes_environ_key(tokens: &[Tok], at: usize) -> bool {
    let name_is = |index: Option<usize>, wanted: &str| matches!(index.and_then(|index| tokens.get(index)), Some(Tok::Name { name }) if name == wanted);
    let before = |back: usize| at.checked_sub(back);
    let after = |ahead: usize| tokens.get(at + ahead);
    // environ["KEY"] = value
    if matches!(before(1).map(|index| &tokens[index]), Some(Tok::Lsqb))
        && name_is(before(2), "environ")
        && matches!(after(1), Some(Tok::Rsqb))
        && matches!(after(2), Some(Tok::Equal))
    {
        return true;
    }
    let receiver_method = |lpar: Option<usize>, method: &str| {
        matches!(lpar.map(|index| &tokens[index]), Some(Tok::Lpar))
            && name_is(lpar.and_then(|index| index.checked_sub(1)), method)
            && matches!(
                lpar.and_then(|index| index.checked_sub(2))
                    .map(|index| &tokens[index]),
                Some(Tok::Dot)
            )
            && name_is(lpar.and_then(|index| index.checked_sub(3)), "environ")
    };
    // environ.setdefault("KEY", value)
    if matches!(after(1), Some(Tok::Comma)) && receiver_method(before(1), "setdefault") {
        return true;
    }
    // environ.update({"KEY": value, ...}): the innermost open bracket is the
    // dict brace, opened directly inside the update call.
    if !matches!(after(1), Some(Tok::Colon)) {
        return false;
    }
    let mut depth = 0usize;
    for index in (0..at).rev() {
        match &tokens[index] {
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth += 1,
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace if depth > 0 => depth -= 1,
            Tok::Lbrace => {
                return (index + 1 == at
                    || matches!(tokens[index + 1..at].last(), Some(Tok::Comma)))
                    && receiver_method(index.checked_sub(1), "update");
            }
            Tok::Lpar | Tok::Lsqb | Tok::Newline => return false,
            _ => {}
        }
    }
    false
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
    } else {
        let (next, module) = read_dotted_module(tokens, at);
        at = next;
        if let Some(module) = module {
            if let Some(head) = module.split('.').next().filter(|head| !head.is_empty()) {
                facts.heads.push(head.to_string());
            }
            facts.module_paths.push(module.clone());
            while let Some(token) = tokens.get(at) {
                if matches!(token, Tok::Import) {
                    at = read_from_import_names(tokens, at + 1, &module, facts);
                    break;
                }
                at += 1;
                if matches!(token, Tok::Newline | Tok::Semi) {
                    break;
                }
            }
            return at;
        }
    }
    while let Some(token) = tokens.get(at) {
        at += 1;
        if matches!(token, Tok::Import | Tok::Newline | Tok::Semi) {
            break;
        }
    }
    at
}

/// `from <module> import <name>`: each imported top-level name may name a
/// submodule (`from tests import helpers` → `tests/helpers.py`).
fn read_from_import_names(
    tokens: &[Tok],
    mut at: usize,
    module: &str,
    facts: &mut ImportFacts,
) -> usize {
    while let Some(token) = tokens.get(at) {
        match token {
            Tok::Name { name } => {
                facts.module_paths.push(format!("{module}.{name}"));
                at += 1;
            }
            Tok::Star => at += 1,
            Tok::Comma => at += 1,
            Tok::As => at += 2,
            Tok::Newline | Tok::Semi => break,
            _ => at += 1,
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
            Tok::Name { .. } if expect_module => {
                let (next, module) = read_dotted_module(tokens, at);
                at = next;
                if let Some(module) = module {
                    if let Some(head) = module.split('.').next().filter(|head| !head.is_empty()) {
                        facts.heads.push(head.to_string());
                    }
                    facts.module_paths.push(module);
                }
                expect_module = false;
                continue;
            }
            Tok::Comma => expect_module = true,
            Tok::Name { .. } | Tok::Dot | Tok::As => {}
            _ => break,
        }
        at += 1;
    }
    at
}

/// Read a dotted absolute module name starting at `at` and return the index
/// after the last segment plus the path (`tests.helpers`), or `None` when
/// nothing names a module.
fn read_dotted_module(tokens: &[Tok], mut at: usize) -> (usize, Option<String>) {
    let Some(Tok::Name { name }) = tokens.get(at) else {
        return (at, None);
    };
    let mut module = name.clone();
    at += 1;
    while matches!(tokens.get(at), Some(Tok::Dot))
        && let Some(Tok::Name { name }) = tokens.get(at + 1)
    {
        module.push('.');
        module.push_str(name);
        at += 2;
    }
    (at, Some(module))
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

/// Whether the statement holding the token at `at` runs exactly once, when
/// module execution reaches it, with nothing on its line rebinding names
/// around it: it is at the top level, and its whole logical line holds no
/// token that defers, repeats, conditions or binds (`def`, `lambda`,
/// `while`, `for` including a comprehension's, `if` including a conditional
/// expression's, `class`, `async`, `:=`). A later assignment then cannot
/// change what it read.
fn runs_in_order(tokens: &[Tok], at: usize) -> bool {
    let mut indent = 0_usize;
    for token in &tokens[..at] {
        match token {
            Tok::Indent => indent += 1,
            Tok::Dedent => indent = indent.saturating_sub(1),
            _ => {}
        }
    }
    let line_start = tokens[..at]
        .iter()
        .rposition(|token| matches!(token, Tok::Newline | Tok::Indent | Tok::Dedent))
        .map_or(0, |index| index + 1);
    let line_end = tokens[at..]
        .iter()
        .position(|token| matches!(token, Tok::Newline))
        .map_or(tokens.len(), |offset| at + offset);
    indent == 0
        && is_whole_statement(tokens, at)
        && !tokens[line_start..line_end].iter().any(|token| {
            matches!(
                token,
                Tok::Def
                    | Tok::Lambda
                    | Tok::While
                    | Tok::For
                    | Tok::If
                    | Tok::Class
                    | Tok::Async
                    | Tok::ColonEqual
            )
        })
}

/// Whether the `sys` name at `at` starts an expression statement that is
/// only the `sys.path` call: it opens its logical line or follows `;`, and
/// the call's closing parenthesis ends the statement. Inside a larger
/// statement, such as an assignment whose right-hand side or later targets
/// run before the edit, the module text before `at` is half a statement and
/// cannot say what the names hold when the edit runs.
fn is_whole_statement(tokens: &[Tok], at: usize) -> bool {
    let starts = at
        .checked_sub(1)
        .and_then(|before| tokens.get(before))
        .is_none_or(|token| matches!(token, Tok::Newline | Tok::Indent | Tok::Dedent | Tok::Semi));
    if !starts {
        return false;
    }
    let Some(open) = tokens
        .iter()
        .skip(at)
        .position(|token| matches!(token, Tok::Lpar))
        .map(|offset| at + offset)
    else {
        return false;
    };
    let mut depth = 0_usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return tokens.get(index + 1).is_none_or(|token| {
                        matches!(token, Tok::Newline | Tok::Semi | Tok::EndOfFile)
                    });
                }
            }
            _ => {}
        }
    }
    false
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
        .filter_map(|slice| read_entry(slice, vars, at))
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
/// (`ROOT = Path(__file__).resolve().parent.parent`), with the token range
/// where the binding can be used. A name bound more than once, inside a block, or to
/// anything else maps to `None`.
type PathVars = std::collections::HashMap<String, (std::ops::Range<usize>, Option<PathValue>)>;

/// Read the module's simple top-level path assignments, in order, so a later
/// one may build on an earlier one (`SRC = ROOT / 'src'`).
fn read_path_vars(tokens: &[Tok], imports: &[usize]) -> PathVars {
    let trusted = trusted_path_names(tokens);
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
                // Trusted only when this is the name's one binding and every
                // other appearance is a read (see `trusted_path_names`).
                let value = if indent == 0 && !vars.contains_key(name) && trusted.contains(name) {
                    read_entry(&tokens[at + 2..end], &vars, at)
                } else {
                    None
                };
                let end_of_binding = imports
                    .get(imports.partition_point(|&import| import <= at))
                    .copied()
                    .unwrap_or(tokens.len());
                vars.insert(name.clone(), (at + 1..end_of_binding, value));
                at = end;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    vars
}

/// Names that reflection can rebind without naming them as a token:
/// `globals()['ROOT'] = ...`, `vars().update(ROOT=...)`,
/// `setattr(sys.modules[__name__], 'ROOT', ...)`, `exec('ROOT = ...')`.
/// Frame and builtins access (`sys._getframe().f_globals`,
/// `getattr(builtins, 'glob' + 'als')`) reaches the same namespace.
const REFLECTION: &[&str] = &[
    "globals",
    "vars",
    "locals",
    "setattr",
    "delattr",
    "getattr",
    "exec",
    "eval",
    "__dict__",
    "__globals__",
    "modules",
    "_getframe",
    "f_globals",
    "f_locals",
    "builtins",
    "__builtins__",
    "__import__",
    "import_module",
];

/// The names whose one binding is a module-level `NAME = expr` and whose
/// every other appearance is classified as a read. The classification fails
/// closed: a name appearing anywhere this reading does not recognise as a
/// read (an import list, a `case` pattern, a `for` or `with` target, a tuple
/// or annotated target, an augmented assignment, a parameter, `global`,
/// `del`, a keyword argument, a walrus, a comprehension, a lambda, ...) is
/// not trusted, nor is a name spelled inside any string literal. A module
/// that reflects on its own namespace or star-imports trusts no name.
///
/// Recognised reads lie in: the right side of a `NAME = expr` statement, a
/// `sys.path` edit's arguments, an `if`/`elif`/`while` condition, an
/// `assert` or `return` expression, or an expression statement; and only
/// when that span holds no `=`, `:=`, `for`, `lambda` or `yield`.
fn trusted_path_names(tokens: &[Tok]) -> std::collections::HashSet<String> {
    let mut trusted = std::collections::HashSet::new();
    let reflects = tokens.iter().enumerate().any(|(index, token)| match token {
        Tok::Name { name } => REFLECTION.contains(&name.as_str()),
        Tok::Star => index > 0 && matches!(tokens[index - 1], Tok::Import),
        _ => false,
    });
    if reflects {
        return trusted;
    }
    let mut readable = vec![false; tokens.len()];
    let mut mark = |range: std::ops::Range<usize>| {
        let pure = tokens[range.clone()].iter().all(|token| {
            !matches!(
                token,
                Tok::Equal | Tok::ColonEqual | Tok::For | Tok::Lambda | Tok::Yield
            )
        });
        if pure {
            for flag in &mut readable[range] {
                *flag = true;
            }
        }
    };
    // Statements that are nothing but plain string literals: docstrings,
    // which write nothing. An f-string statement can bind through `:=` in a
    // field, so it is not one.
    let mut docstrings = vec![false; tokens.len()];
    // Simple assignment targets, by token index, with their indentation.
    let mut targets = std::collections::HashMap::<usize, usize>::new();
    let mut indent = 0_usize;
    let mut at_start = true;
    let mut index = 0;
    while index < tokens.len() {
        match &tokens[index] {
            Tok::Indent => {
                indent += 1;
                index += 1;
                continue;
            }
            Tok::Dedent => {
                indent = indent.saturating_sub(1);
                index += 1;
                continue;
            }
            Tok::Newline | Tok::Semi => {
                at_start = true;
                index += 1;
                continue;
            }
            _ => {}
        }
        if !at_start {
            index += 1;
            continue;
        }
        at_start = false;
        let start = index;
        // The statement's end, and its top-level `=`, `:` and augmented
        // assignment tokens.
        let mut depth = 0_usize;
        let mut end = tokens.len();
        let mut top_level_assign = false;
        let mut first_colon = None;
        for (offset, token) in tokens.iter().enumerate().skip(start) {
            match token {
                Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
                Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.saturating_sub(1),
                Tok::Newline | Tok::Semi if depth == 0 => {
                    end = offset;
                    break;
                }
                Tok::Colon if depth == 0 => {
                    first_colon.get_or_insert(offset);
                }
                Tok::Equal
                | Tok::ColonEqual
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
                    if depth == 0 =>
                {
                    top_level_assign = true;
                }
                _ => {}
            }
        }
        if tokens[start..end].iter().all(|token| {
            matches!(
                token,
                Tok::String {
                    kind: StringKind::String | StringKind::RawString,
                    ..
                }
            )
        }) {
            for flag in &mut docstrings[start..end] {
                *flag = true;
            }
        }
        match &tokens[start] {
            Tok::Name { .. } if matches!(tokens.get(start + 1), Some(Tok::Equal)) => {
                targets.insert(start, indent);
                mark(start + 2..end);
            }
            Tok::If | Tok::Elif | Tok::While => {
                if let Some(colon) = first_colon {
                    mark(start + 1..colon);
                }
            }
            Tok::Assert | Tok::Return => mark(start + 1..end),
            Tok::Name { .. } | Tok::Lpar | Tok::String { .. }
                if !top_level_assign && first_colon.is_none() =>
            {
                mark(start..end);
            }
            _ => {}
        }
        index = end;
    }
    // `sys.path` edit arguments.
    for (index, token) in tokens.iter().enumerate() {
        let is_name = |at: usize, wanted: &[&str]| matches!(tokens.get(at), Some(Tok::Name { name }) if wanted.contains(&name.as_str()));
        if !matches!(token, Tok::Name { name } if name == "sys")
            || !matches!(tokens.get(index + 1), Some(Tok::Dot))
            || !is_name(index + 2, &["path"])
            || !matches!(tokens.get(index + 3), Some(Tok::Dot))
            || !is_name(index + 4, &["insert", "append", "extend"])
            || !matches!(tokens.get(index + 5), Some(Tok::Lpar))
        {
            continue;
        }
        let mut depth = 0_usize;
        for (close, token) in tokens.iter().enumerate().skip(index + 5) {
            match token {
                Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
                Tok::Rpar | Tok::Rsqb | Tok::Rbrace => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        mark(index + 6..close);
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    // Classify every appearance; an attribute after `.` is not the name.
    let mut bindings = std::collections::HashMap::<&str, Vec<usize>>::new();
    let mut unread = std::collections::HashSet::<&str>::new();
    for (index, token) in tokens.iter().enumerate() {
        let Tok::Name { name } = token else {
            continue;
        };
        if index > 0 && matches!(tokens[index - 1], Tok::Dot) {
            continue;
        }
        if let Some(&indent) = targets.get(&index) {
            bindings.entry(name).or_default().push(indent);
        } else if !readable[index] {
            unread.insert(name);
        }
    }
    // A name spelled inside any string may be written by reflection this
    // reading does not see (`ns['ROOT'] = ...`), so it is not trusted. A
    // docstring writes nothing, and the bare-name fields of an f-string
    // (`f'{ROOT}/src'`) are reads, so only an f-string's text counts.
    let mut strings: Vec<&str> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let Tok::String { value, kind, .. } = token else {
            continue;
        };
        if docstrings[index] {
            continue;
        }
        match (kind, fstring_segments(value)) {
            (StringKind::FString | StringKind::RawFString, Some(segments)) => {
                strings.extend(segments.into_iter().filter_map(|segment| match segment {
                    FStringSegment::Text(text) => Some(text),
                    FStringSegment::Field(_) => None,
                }));
            }
            _ => strings.push(value.as_str()),
        }
    }
    for (name, indents) in bindings {
        if indents == [0]
            && !unread.contains(name)
            && !strings.iter().any(|text| text.contains(name))
        {
            trusted.insert(name.to_string());
        }
    }
    trusted
}

/// One piece of an f-string's source text.
enum FStringSegment<'a> {
    Text(&'a str),
    Field(&'a str),
}

/// Split an f-string's source text into literal text and replacement
/// fields, when every field is one bare name (`{ROOT}`) and no brace is
/// escaped. Anything else (`{ROOT!r}`, `{ROOT:>4}`, `{a.b}`, `{{`) is `None`.
fn fstring_segments(text: &str) -> Option<Vec<FStringSegment<'_>>> {
    let mut segments = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let Some(open) = rest.find(['{', '}']) else {
            segments.push(FStringSegment::Text(rest));
            break;
        };
        if rest[open..].starts_with('}') {
            return None;
        }
        if open > 0 {
            segments.push(FStringSegment::Text(&rest[..open]));
        }
        let after = &rest[open + 1..];
        let close = after.find(['{', '}'])?;
        if !after[close..].starts_with('}') {
            return None;
        }
        let field = &after[..close];
        let mut chars = field.chars();
        let identifier = chars
            .next()
            .is_some_and(|first| first == '_' || first.is_alphabetic())
            && chars.all(|next| next == '_' || next.is_alphanumeric());
        if !identifier {
            return None;
        }
        segments.push(FStringSegment::Field(field));
        rest = &after[close + 1..];
    }
    Some(segments)
}

/// Rebuild one path expression from its tokens: plain string literals as
/// components, a `__file__` base with `dirname`/`parent`/`parents[n]` steps,
/// known path helpers, and names from `vars`. Anything else (another name,
/// an operator other than `/`, an f-string, adjacent literals, a parent step
/// after a literal or without `__file__`, a list, tuple, set or dict, a name
/// bound at or after `use_at`) yields `None`.
fn read_entry(tokens: &[Tok], vars: &PathVars, use_at: usize) -> Option<PathValue> {
    let mut parts: Vec<String> = Vec::new();
    let mut from_file = false;
    let mut based = false;
    let mut ups = 0_usize;
    let mut stringified = false;
    let mut path_object = false;
    // `parents[n]` is read only as exactly `parents`, `[`, an integer, `]`:
    // the number of those tokens still expected.
    let mut parents_pending = 0_u8;
    let mut last_was_literal = false;
    // For each open bracket, whether it groups (a tuple or parenthesized
    // expression) rather than calls or subscripts.
    let mut groups: Vec<bool> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let previous = index.checked_sub(1).and_then(|at| tokens.get(at));
        let call = matches!(tokens.get(index + 1), Some(Tok::Lpar));
        let attribute = matches!(previous, Some(Tok::Dot));
        let module = matches!(tokens.get(index + 1), Some(Tok::Dot));
        let applies = matches!(
            previous,
            Some(Tok::Name { .. } | Tok::Rpar | Tok::Rsqb | Tok::String { .. })
        );
        if parents_pending > 0 {
            let expected = match parents_pending {
                3 => matches!(token, Tok::Lsqb),
                2 => matches!(token, Tok::Int { .. }),
                _ => matches!(token, Tok::Rsqb),
            };
            if !expected {
                return None;
            }
            parents_pending -= 1;
        }
        let literal = matches!(
            token,
            Tok::String {
                kind: StringKind::String
                    | StringKind::RawString
                    | StringKind::FString
                    | StringKind::RawFString,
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
            // `f'{ROOT}/src'`: a path name joined to literal text by `/`.
            Tok::String {
                value,
                kind: StringKind::FString | StringKind::RawFString,
                ..
            } => {
                if last_was_literal || based || from_file || ups > 0 || !parts.is_empty() {
                    return None;
                }
                let (field, rest) = match fstring_segments(value)?.as_slice() {
                    [FStringSegment::Field(field), FStringSegment::Text(rest)] => {
                        (*field, rest.strip_prefix('/')?)
                    }
                    _ => return None,
                };
                if rest.is_empty() {
                    return None;
                }
                let Some((valid_at, Some(value))) = vars.get(field) else {
                    return None;
                };
                if !valid_at.contains(&use_at) {
                    return None;
                }
                // `ROOT = ''` formats `f'{ROOT}/src'` as `/src`, not as
                // `src`: only a value with a base and no empty component
                // joins to the path the parts spell.
                if value.edit.parts.iter().any(String::is_empty)
                    || (value.edit.from_module_dir.is_none() && value.edit.parts.is_empty())
                {
                    return None;
                }
                based = true;
                parts.clone_from(&value.edit.parts);
                parts.push(rest.to_string());
                if let Some(up) = value.edit.from_module_dir {
                    from_file = true;
                    ups = up.checked_add(1)?;
                }
                // Formatting yields a `str`, whatever the name held.
                stringified = true;
            }
            // A bytes path is not rebuilt.
            Tok::String { .. } => return None,
            // `"src" + "/x"`, `"%s" % x` and the like build a path this
            // reading does not evaluate.
            Tok::Plus | Tok::Percent | Tok::Star | Tok::Colon | Tok::If => return None,
            // A list, set or dict is not a path; `[` after a value subscripts.
            Tok::Lsqb if !applies => return None,
            Tok::Lbrace => return None,
            Tok::Lpar | Tok::Lsqb => groups.push(matches!(token, Tok::Lpar) && !applies),
            Tok::Rpar | Tok::Rsqb => {
                groups.pop();
            }
            // A comma outside any call (`SRC = 'src', 'lib'`) or inside a
            // grouping parenthesis (`('src',)`) builds a tuple.
            Tok::Comma if groups.last().copied().unwrap_or(true) => return None,
            // `parents[n]` is `n + 1` steps up from the file.
            Tok::Int { value } if parents_pending == 1 => {
                let n = value.to_string().parse::<usize>().ok()?;
                ups = ups.checked_add(n)?.checked_add(1)?;
            }
            // A helper is read only in its own role: a function when called,
            // an attribute after `.`, a module before `.`. Anything else with
            // that spelling (`path = 'vendor'`, `os.path.join(path, 'src')`)
            // is a variable.
            Tok::Name { name } => match name.as_str() {
                "__file__" if !based => from_file = true,
                // A parent step applies to what precedes it; after a literal
                // (`dirname('alias')`, `Path('src').parent`) it is not read.
                "dirname" if call && parts.is_empty() => ups = ups.checked_add(1)?,
                "parent" if attribute && parts.is_empty() => ups = ups.checked_add(1)?,
                "parents" if attribute && parts.is_empty() => parents_pending = 3,
                // These return a `str` path, so a `Path` inside them is fine.
                "join" | "abspath" | "realpath" | "normpath" | "fspath" | "str" if call => {
                    stringified = true;
                }
                "Path" | "PurePath" | "PosixPath" | "WindowsPath" if call => {
                    path_object |= !stringified;
                }
                "os" | "path" | "pathlib" | "posixpath" | "ntpath" if module => {}
                "resolve" | "absolute" if attribute && call => {}
                other => {
                    // A bound name is a base, so it must come first.
                    // An intervening local import may have rebound the name.
                    let Some((valid_at, Some(value))) = vars.get(other) else {
                        return None;
                    };
                    if !valid_at.contains(&use_at) {
                        return None;
                    }
                    if based || from_file || ups > 0 || !parts.is_empty() {
                        return None;
                    }
                    based = true;
                    path_object |= value.path_object && !stringified;
                    parts.clone_from(&value.edit.parts);
                    if let Some(up) = value.edit.from_module_dir {
                        from_file = true;
                        ups = up.checked_add(1)?;
                    }
                }
            },
            _ => {}
        }
        last_was_literal = literal;
    }
    if parents_pending > 0 {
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
