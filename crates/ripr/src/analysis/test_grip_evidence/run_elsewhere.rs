//! Whether a test outside the ones read may run an owner whose change the read
//! tests all agree with.
//!
//! The related tests are the ones that name the owner. A test of another
//! function that calls it (`total(3)`, where `total` returns `padded(n) + 1`)
//! runs both versions too and may fail on one of them, wherever the two stand.
//! Such a test is not read, so the change keeps its credit.

use super::super::facts::{FunctionSummary, RustIndex, TestFact};
use super::super::syntax::parse_clean_source_file_memoized;
use super::value_contradiction::count_name_tokens;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxToken, ast,
    ast::{HasAttrs, HasName, HasVisibility},
};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// How many files are read before the callers count as unknown.
const MAX_FILES: usize = 64;

/// Whether a test that `read` does not hold may run `owner`: one in another
/// file that names it or a function that runs it, or one of `read` that runs it
/// through another file. Functions are told apart by name and by whether the
/// file can see them, and a name that is not called may be a value that runs
/// the owner, so both say "may".
pub(in crate::analysis) fn runs_from_another_file(
    owner: &FunctionSummary,
    read: &BTreeSet<&PathBuf>,
    index: &RustIndex,
) -> bool {
    let mut unread: Vec<SourceFile<'_>> = index
        .files()
        .iter()
        .map(|(path, file)| SourceFile {
            path,
            source: file.data().source.as_ref(),
            is_read: read.contains(path),
        })
        .collect();
    let mut mentions: Vec<Mention<'_>> = Vec::new();
    let mut parsed = 0;
    let start = BTreeSet::from([Runner {
        name: owner.name.clone(),
        private_to: None,
    }]);
    let mut runs = start.clone();
    loop {
        let (named, rest): (Vec<_>, Vec<_>) = unread
            .into_iter()
            .partition(|file| runs.iter().any(|runner| file.source.contains(&runner.name)));
        unread = rest;
        parsed += named.len();
        if parsed > MAX_FILES {
            return true;
        }
        let none_new = named.is_empty();
        for file in named {
            let Some(found) = mentions_of(file) else {
                return true;
            };
            mentions.extend(found);
        }
        let known = runs.len();
        runs = closure(runs, &mentions, |_| true);
        if none_new && runs.len() == known {
            break;
        }
    }
    let near = closure(start, &mentions, |mention| mention.file.is_read);
    mentions
        .iter()
        .filter(|mention| !matches!(mention.from, From::Function(_)))
        // The caller asks about the read files' own functions.
        .filter(|mention| !(mention.file.is_read && mention.is_one_of(&near)))
        .any(|mention| mention.is_one_of(&runs))
}

/// Whether an example of a doc comment or a `doc` attribute names `owner` and is
/// none of `tests`: rustdoc runs it, and the index holds only the examples of
/// public functions (RIPR-SPEC-0279).
pub(in crate::analysis) fn an_unread_example_runs(
    owner: &FunctionSummary,
    tests: &[&TestFact],
    index: &RustIndex,
) -> bool {
    index.files().iter().any(|(_, file)| {
        let source = file.data().source.as_ref();
        source.contains("```")
            && source.contains(&owner.name)
            && example_lines(source).any(|line| {
                count_name_tokens(line, &owner.name) > 0
                    && !tests.iter().any(|test| test.body.contains(line.trim()))
            })
    })
}

/// The lines of the examples in `source` that rustdoc runs, without their
/// marks. An attribute that holds an example is one line.
fn example_lines(source: &str) -> impl Iterator<Item = &str> {
    let mut runs = None;
    source.lines().filter_map(move |line| {
        let line = line.trim_start();
        let Some(text) = ["///", "//!"]
            .iter()
            .find_map(|mark| line.strip_prefix(mark))
        else {
            runs = None;
            return (line.contains("doc") && line.contains("```")).then_some(line);
        };
        if let Some(info) = text.trim_start().strip_prefix("```") {
            runs = match runs {
                Some(_) => None,
                None => Some(info.split([',', ' ']).all(|word| {
                    matches!(word, "" | "rust" | "should_panic") || word.starts_with("edition")
                })),
            };
            return None;
        }
        let shown = text.trim_start();
        (runs == Some(true)).then(|| shown.strip_prefix("# ").unwrap_or(shown))
    })
}

/// `runs` with every function that spells one of them, directly or through one
/// another.
fn closure<'a>(
    mut runs: BTreeSet<Runner<'a>>,
    mentions: &[Mention<'a>],
    asked: impl Fn(&Mention<'a>) -> bool,
) -> BTreeSet<Runner<'a>> {
    loop {
        let more: Vec<Runner<'a>> = mentions
            .iter()
            .filter_map(|mention| match &mention.from {
                From::Function(from) if !runs.contains(from) => Some((mention, from)),
                _ => None,
            })
            .filter(|(mention, _)| asked(mention) && mention.is_one_of(&runs))
            .map(|(_, from)| from.clone())
            .collect();
        if more.is_empty() {
            return runs;
        }
        runs.extend(more);
    }
}

/// One file of the workspace.
#[derive(Clone, Copy)]
struct SourceFile<'a> {
    path: &'a Path,
    source: &'a str,
    /// Whether it is the owner's file or a file of the read tests.
    is_read: bool,
}

impl SourceFile<'_> {
    /// Whether a function `of` keeps to itself can be named here: in that file
    /// and in the modules below it, which spell `super` or `crate` for it. The
    /// modules of a crate's first file stand beside it.
    fn sees_private_items(&self, of: &Path) -> bool {
        if self.path == of {
            return true;
        }
        let beside = of.parent().unwrap_or(Path::new(""));
        let text = |part: Option<&OsStr>| part.and_then(OsStr::to_str).unwrap_or("").to_string();
        let stem = text(of.file_stem());
        let stands_beside = matches!(stem.as_str(), "lib" | "main" | "mod")
            || matches!(
                text(beside.file_name()).as_str(),
                "tests" | "examples" | "benches" | "bin"
            );
        let below = if stands_beside {
            beside.to_path_buf()
        } else {
            beside.join(stem)
        };
        self.path.starts_with(below)
            && (self.source.contains("super") || self.source.contains("crate"))
    }
}

/// A function that runs the owner.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Runner<'a> {
    name: String,
    /// The file of a function that is not `pub`.
    private_to: Option<&'a Path>,
}

/// One name a file spells.
struct Mention<'a> {
    name: String,
    from: From<'a>,
    file: SourceFile<'a>,
}

impl Mention<'_> {
    fn is_one_of(&self, runs: &BTreeSet<Runner<'_>>) -> bool {
        runs.iter().any(|runner| {
            runner.name == self.name
                && runner
                    .private_to
                    .is_none_or(|of| self.file.sees_private_items(of))
        })
    }
}

/// What spells a name.
enum From<'a> {
    Test,
    Function(Runner<'a>),
    /// A constant, a renaming import, a macro, a trait's method, which an
    /// operator or a macro may call, or a value that is not called.
    Unknown,
}

/// The names `file` spells that may be a function. `None` when it does not
/// parse.
fn mentions_of(file: SourceFile<'_>) -> Option<Vec<Mention<'_>>> {
    let parse = parse_clean_source_file_memoized(file.source)?;
    let mentions = parse
        .tree()
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT)
        .filter_map(|token| {
            Some(Mention {
                from: spelled_by(&token, file.path)?,
                name: token.text().to_string(),
                file,
            })
        });
    Some(mentions.collect())
}

/// What spells `token`, or `None` when it cannot be a function: a declaration,
/// a plain import, a field or a local of the function around it.
fn spelled_by<'a>(token: &SyntaxToken, file: &'a Path) -> Option<From<'a>> {
    if token
        .parent()
        .is_some_and(|parent| ast::Name::can_cast(parent.kind()))
    {
        return None;
    }
    let mut next = beside(token, SyntaxToken::next_token);
    let (first, second) = (next.next(), next.next());
    let called = first == Some(SyntaxKind::L_PAREN);
    // `total::<u8>(3)`; a macro's `::` may be two tokens.
    let is_path = first == Some(SyntaxKind::COLON2)
        || (first == Some(SyntaxKind::COLON) && second == Some(SyntaxKind::COLON));
    let is_field = first == Some(SyntaxKind::COLON)
        || beside(token, SyntaxToken::prev_token).next() == Some(SyntaxKind::DOT);
    if is_field && !called && !is_path {
        return None;
    }
    if is_local(token) {
        return None;
    }
    for node in token.parent_ancestors() {
        if let Some(import) = ast::UseTree::cast(node.clone()) {
            return import.rename().map(|_| From::Unknown);
        }
        let Some(function) = ast::Fn::cast(node) else {
            continue;
        };
        if function
            .attrs()
            .any(|attribute| attribute.syntax().text().to_string().contains("test"))
        {
            return Some(From::Test);
        }
        let of_trait = function
            .syntax()
            .ancestors()
            .find_map(ast::Impl::cast)
            .is_some_and(|block| block.trait_().is_some());
        if of_trait || !called {
            return Some(From::Unknown);
        }
        let is_private = function.visibility().is_none()
            && !function
                .syntax()
                .ancestors()
                .any(|node| ast::Trait::can_cast(node.kind()));
        return Some(function.name().map_or(From::Unknown, |name| {
            From::Function(Runner {
                name: name.text().to_string(),
                private_to: is_private.then_some(file),
            })
        }));
    }
    Some(From::Unknown)
}

/// The kinds of the tokens beside `token` that are not spaces or comments.
fn beside(
    token: &SyntaxToken,
    step: impl Fn(&SyntaxToken) -> Option<SyntaxToken>,
) -> impl Iterator<Item = SyntaxKind> {
    std::iter::successors(step(token), step)
        .map(|beside| beside.kind())
        .filter(|kind| !kind.is_trivia())
}

/// Whether `token` reads a parameter or an earlier `let` of the functions
/// around it. A pattern that is not one plain name is not looked at.
pub(super) fn is_local(token: &SyntaxToken) -> bool {
    let binds = |pattern: Option<ast::Pat>| {
        matches!(pattern, Some(ast::Pat::IdentPat(pattern))
            if pattern.name().is_some_and(|name| name.text() == token.text()))
    };
    // An item inside a function does not see the function's locals.
    for node in token.parent_ancestors() {
        if let Some(block) = ast::StmtList::cast(node.clone()) {
            let earlier = block
                .syntax()
                .children()
                .filter_map(ast::LetStmt::cast)
                .filter(|binding| binding.syntax().text_range().end() <= token.text_range().start())
                .any(|binding| binds(binding.pat()));
            if earlier {
                return true;
            }
        }
        if let Some(function) = ast::Fn::cast(node) {
            return function
                .param_list()
                .is_some_and(|list| list.params().any(|parameter| binds(parameter.pat())));
        }
    }
    false
}
