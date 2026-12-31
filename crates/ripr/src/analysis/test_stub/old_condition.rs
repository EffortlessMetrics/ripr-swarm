//! #21814: the condition a changed comparison replaced, read from the diff.
//!
//! `ripr check` knows both sides of the change; the stub producer sees only
//! the new source. This module names the old side in the form
//! `ripr agent stub --was` takes: the old comparison, or `false`/`true` when
//! the condition was added.
//!
//! The diff and the new file give back the old file exactly, so the old side
//! is proved, not guessed: undoing one edit of the condition in the new
//! function has to give the old function, token for token. An input chosen
//! from the two conditions then tells the two functions apart unless both
//! branches give the same result. A second edit in the function (swapped
//! branches, a removed `let`, a clamp turned into a guard) or a changed
//! constant leaves the old side [`OldSide::Unknown`], and the caller shows no
//! input value.

use super::super::classify::evaluated_const_declaration_line;
use super::super::facts::cfg_predicates::attribute_is_plain_test_gate;
use super::super::facts::rust_source_text;
use super::super::seams::{RepoSeam, SeamKind};
use super::super::syntax::parse_clean_source_file;
use super::separating::parse_condition;
use super::{one_line, spaced_tokens};
use crate::analysis_outcome::ChangedLineIndex;
use ra_ap_syntax::ast::{self, HasName};
use ra_ap_syntax::{AstNode, NodeOrToken, SourceFile, SyntaxKind, SyntaxNode, TextRange, TextSize};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

/// What the diff says about the condition a seam's comparison replaced.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum OldSide {
    /// Not established.
    Unknown,
    /// The whole function is new, or the seam is no condition: the boundary
    /// value is the input to try.
    NoOldCode,
    /// The replaced condition, as `--was` takes it.
    Was(String),
}

/// The change one finding reports, as far as it names the old condition.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ConditionChange<'a> {
    pub(crate) root: &'a Path,
    /// The changed constant and its old declaration, when the finding is
    /// about that declaration.
    pub(crate) constant: Option<(&'a str, &'a str)>,
    /// `None` when the diff is not at hand.
    pub(crate) diff: Option<&'a ChangedLineIndex>,
}

/// The old side of `seam` for one finding's change.
pub(crate) fn old_side(change: ConditionChange<'_>, seam: &RepoSeam, source: &str) -> OldSide {
    if seam.kind() != SeamKind::PredicateBoundary {
        return OldSide::NoOldCode;
    }
    read(change, seam, source).unwrap_or(OldSide::Unknown)
}

fn read(change: ConditionChange<'_>, seam: &RepoSeam, source: &str) -> Option<OldSide> {
    let diff = change.diff?;
    // Predicate seams are measured in this normalized text.
    let source = rust_source_text(source.as_bytes());
    let new = parse_clean_source_file(source.text.as_ref())?.tree();
    let path = index_path(change.root, seam.file());
    let old_text = match diff.lines_of(&path) {
        Some(added) => old_file(source.text.as_ref(), added, diff.removed_lines_of(&path)),
        None => source.text.to_string(),
    };
    let old = parse_clean_source_file(&old_text)?.tree();
    let target = target(&new, seam)?;
    let owner = target.ancestors().find_map(ast::Fn::cast)?;
    let place = place_of(&owner)?;
    let [_] = functions_at(&new, &place).as_slice() else {
        return None;
    };
    let before = functions_at(&old, &place);
    let before = match before.as_slice() {
        [] => {
            return is_new_function(&new, &old, &path, change, diff).then_some(OldSide::NoOldCode);
        }
        [before] => before,
        _ => return None,
    };
    let edit = Edit {
        new: tokens(owner.syntax()),
        old: tokens(before.syntax()),
    };
    let was = match change.constant {
        // Only the constant changed; the function reads as it did.
        Some((name, declaration)) => {
            // Read anywhere else, the constant changed more than the condition.
            let elsewhere = edit.new.iter().any(|token| {
                !target.text_range().contains_range(token.range)
                    && identifiers(&token.text).any(|word| word == name)
            });
            (!elsewhere && edit.without(None, None))
                .then(|| with_old_constant(seam, name, declaration))??
        }
        None => match edit.replaced(&target, before.syntax()) {
            Some(was) => was,
            None => edit.added(&target)?.to_string(),
        },
    };
    let constants = Constants {
        change,
        diff,
        path: &path,
        // The function itself is known to differ.
        new: Names::of(&new, Some(owner.syntax())),
        old: Names::of(&old, Some(before.syntax())),
        others: OnceCell::new(),
    };
    let names = [&edit.new, &edit.old]
        .into_iter()
        .flat_map(|tokens| tokens.windows(2))
        // The name a function is declared by reads nothing.
        .filter(|pair| pair[0].text != "fn")
        .flat_map(|pair| identifiers(&pair[1].text))
        .map(str::to_string);
    constants
        .unchanged(names.collect())
        .then_some(OldSide::Was(was))
}

/// `file` as the index spells it: root-relative, from normal components.
fn index_path(root: &Path, file: &Path) -> String {
    let relative = file
        .strip_prefix(root)
        .unwrap_or(file)
        .components()
        .filter(|component| matches!(component, Component::Normal(_)))
        .collect::<PathBuf>();
    crate::analysis::stable_path_text(&relative)
}

/// The file before the change: the new file without its added lines and with
/// each removed line back at its place.
fn old_file(new: &str, added: &BTreeSet<usize>, removed: &[(usize, String)]) -> String {
    let mut back = BTreeMap::<usize, Vec<&str>>::new();
    for (line, text) in removed {
        back.entry(*line).or_default().push(text);
    }
    let mut old = Vec::new();
    for (index, text) in new.lines().enumerate() {
        old.extend(back.remove(&(index + 1)).unwrap_or_default());
        if !added.contains(&(index + 1)) {
            old.push(text);
        }
    }
    old.extend(back.into_values().flatten());
    let mut old = old.join("\n");
    old.push('\n');
    old
}

/// The seam's condition in the new file.
fn target(new: &SourceFile, seam: &RepoSeam) -> Option<SyntaxNode> {
    let offset = TextSize::try_from(seam.byte_offset()).ok()?;
    let text = spaced_tokens(seam_condition(seam)?.syntax());
    new.syntax()
        .descendants()
        .filter(|node| {
            node.text_range().contains_inclusive(offset)
                && ast::Expr::can_cast(node.kind())
                && spaced_tokens(node) == text
        })
        .min_by_key(|node| node.text_range().len())
}

/// The seam's expression, which may be the head of an `if`.
fn seam_condition(seam: &RepoSeam) -> Option<ast::Expr> {
    let text = seam.expression().trim();
    parse_condition(text.strip_prefix("if ").unwrap_or(text)).map(unwrapped)
}

/// Where a function sits: the heads of the items around it, then its name.
fn place_of(function: &ast::Fn) -> Option<Vec<String>> {
    let mut place = vec![function.name()?.text().to_string()];
    for node in function.syntax().ancestors().skip(1) {
        let named = |name: Option<ast::Name>| name.map(|name| name.text().to_string());
        if let Some(item) = ast::Impl::cast(node.clone()) {
            // The head only: a large `impl` is not read once per function.
            let head = item
                .syntax()
                .children_with_tokens()
                .take_while(|element| element.kind() != SyntaxKind::ASSOC_ITEM_LIST)
                .filter(|element| {
                    !matches!(element.kind(), SyntaxKind::WHITESPACE | SyntaxKind::COMMENT)
                })
                .map(|element| match element {
                    NodeOrToken::Node(node) => spaced_tokens(&node),
                    NodeOrToken::Token(token) => token.text().to_string(),
                })
                .collect::<Vec<_>>();
            place.push(head.join(" "));
        } else if let Some(item) = ast::Module::cast(node.clone()) {
            place.push(named(item.name())?);
        } else if let Some(item) = ast::Trait::cast(node.clone()) {
            place.push(named(item.name())?);
        } else if let Some(item) = ast::Fn::cast(node) {
            place.push(named(item.name())?);
        }
    }
    Some(place)
}

fn functions_at(file: &SourceFile, place: &[String]) -> Vec<ast::Fn> {
    file.syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function.name().map(|name| name.text().to_string()).as_ref() == place.first()
        })
        .filter(|function| place_of(function).as_deref() == Some(place))
        .collect()
}

/// Whether a function with no old form at its place is new: every function of
/// the old file is still at its place, so none was renamed or moved here, and
/// no other Rust file in the diff lost one.
fn is_new_function(
    new: &SourceFile,
    old: &SourceFile,
    path: &str,
    change: ConditionChange<'_>,
    diff: &ChangedLineIndex,
) -> bool {
    // The index holds no lines of a deleted file, which may be the old home.
    !diff.deleted_files().any(|path| path.ends_with(".rs"))
        && keeps_functions(old, new)
        && diff
            .changed_files()
            .filter(|(other, _)| *other != path && !diff.removed_lines_of(other).is_empty())
            .all(|(other, added)| {
                let removed = diff.removed_lines_of(other);
                if !removed
                    .iter()
                    .any(|(_, text)| identifiers(text).any(|word| word == "fn"))
                {
                    return true;
                }
                let (new, old) = both_texts(change, diff, other, added);
                parse_clean_source_file(&new)
                    .zip(parse_clean_source_file(&old))
                    .is_some_and(|(new, old)| keeps_functions(&old.tree(), &new.tree()))
            })
}

/// Whether `new` has as many functions as `old` at each place `old` has any.
fn keeps_functions(old: &SourceFile, new: &SourceFile) -> bool {
    let new = places(new);
    places(old)
        .iter()
        .all(|(place, count)| new.get(place).is_some_and(|kept| kept >= count))
}

/// How many functions of `file` sit at each place, other than its tests: a
/// test does not become the function it tests.
fn places(file: &SourceFile) -> BTreeMap<Option<Vec<String>>, usize> {
    let mut places = BTreeMap::new();
    for function in file.syntax().descendants().filter_map(ast::Fn::cast) {
        if !function.syntax().ancestors().any(|node| is_test(&node)) {
            *places.entry(place_of(&function)).or_default() += 1;
        }
    }
    places
}

/// Whether `node` is gated on `cfg(test)` or marked as a test, such as
/// `#[test]` or `#[tokio::test]`. An attribute that only mentions `test`, such as
/// `#[cfg_attr(test, ...)]`, sits on code that ships.
fn is_test(node: &SyntaxNode) -> bool {
    node.children().filter_map(ast::Attr::cast).any(|attr| {
        let text = attr.syntax().text().to_string();
        let path = text.trim_start_matches("#[").split(['(', ']']).next();
        attribute_is_plain_test_gate(&text)
            || path.is_some_and(|path| path.rsplit(':').next().map(str::trim) == Some("test"))
    })
}

/// Another file of the diff after and before the change.
fn both_texts(
    change: ConditionChange<'_>,
    diff: &ChangedLineIndex,
    path: &str,
    added: &BTreeSet<usize>,
) -> (String, String) {
    let text = std::fs::read(change.root.join(path)).unwrap_or_default();
    let new = rust_source_text(&text).text.into_owned();
    let old = old_file(&new, added, diff.removed_lines_of(path));
    (new, old)
}

/// What the names a function reads stood for before and after the change.
struct Constants<'a> {
    change: ConditionChange<'a>,
    diff: &'a ChangedLineIndex,
    /// The function's file, as the diff spells it.
    path: &'a str,
    new: Names,
    old: Names,
    /// The diff's other Rust files after and before the change, read once.
    others: OnceCell<Vec<(String, String)>>,
}

impl Constants<'_> {
    /// Whether every constant in `names`, and every one those are made of,
    /// is the same before and after, other than the one the finding is about.
    fn unchanged(&self, names: BTreeSet<String>) -> bool {
        let reported = self.change.constant.map(|(name, _)| name);
        let mut seen = BTreeSet::new();
        let mut queue = names.into_iter().collect::<Vec<_>>();
        while let Some(name) = queue.pop() {
            if Some(name.as_str()) == reported || !seen.insert(name.clone()) {
                continue;
            }
            let here = self.new.declarations(&name);
            if here != self.old.declarations(&name)
                || !self.new.imports(&name).eq(self.old.imports(&name))
            {
                return false;
            }
            // `use limits::CAP as MAX` reads what `CAP` stands for.
            let read = here
                .iter()
                .chain(self.new.aliases(&name))
                .flat_map(|text| identifiers(text))
                .map(str::to_string)
                .collect::<Vec<_>>();
            // Another constant made of the changed one changed with it.
            if read.iter().any(|word| Some(word.as_str()) == reported) {
                return false;
            }
            queue.extend(read);
            let constant = name
                .trim_start_matches('_')
                .starts_with(|c: char| c.is_ascii_uppercase())
                && !name.contains(|c: char| c.is_ascii_lowercase());
            if here.is_empty() {
                let Some(elsewhere) = self.elsewhere(&name, constant) else {
                    return false;
                };
                queue.extend(elsewhere);
            }
        }
        true
    }

    /// The names that the declarations of `name` in the diff's other files
    /// read. `None` when the diff changes one of those declarations, or may.
    fn elsewhere(&self, name: &str, constant: bool) -> Option<Vec<String>> {
        // The index holds no lines of a deleted file, which may have held it.
        if constant && self.diff.deleted_files().any(|path| path.ends_with(".rs")) {
            return None;
        }
        let mut read = Vec::new();
        // Any other name matters only as a `const fn`.
        let read_as = match constant {
            true => name.to_string(),
            false => format!("fn {name}"),
        };
        let others = self.others.get_or_init(|| {
            self.diff
                .changed_files()
                .filter(|(path, _)| *path != self.path && path.ends_with(".rs"))
                .map(|(path, added)| both_texts(self.change, self.diff, path, added))
                .collect()
        });
        for (new, old) in others {
            let glob = constant && old.contains("::*");
            if !glob && !new.contains(&read_as) && !old.contains(&read_as) {
                continue;
            }
            let new = Names::of(&parse_clean_source_file(new)?.tree(), None);
            let old = Names::of(&parse_clean_source_file(old)?.tree(), None);
            if new.declarations(name) != old.declarations(name)
                || !new.aliases(name).eq(old.aliases(name))
                // An import that is gone may have been how the function's file
                // reached the constant. One that is only added seldom is.
                || constant
                    && !old
                        .imports(name)
                        .all(|import| new.imports(name).any(|kept| kept == import))
            {
                return None;
            }
            read.extend(
                new.declarations(name)
                    .iter()
                    .chain(new.aliases(name))
                    .flat_map(|text| identifiers(text))
                    .map(str::to_string),
            );
        }
        Some(read)
    }
}

/// What a file declares and imports, read once.
struct Names {
    /// The text of each constant, static and `const fn`, by name.
    declared: BTreeMap<String, Vec<String>>,
    imports: Vec<String>,
}

impl Names {
    /// The names of `file`, other than those declared by `except`.
    fn of(file: &SourceFile, except: Option<&SyntaxNode>) -> Self {
        let mut declared = BTreeMap::<String, Vec<String>>::new();
        let mut imports = Vec::new();
        for node in file.syntax().descendants() {
            if ast::Use::can_cast(node.kind()) {
                imports.push(spaced_tokens(&node));
                continue;
            }
            let constant = ast::Const::can_cast(node.kind())
                || ast::Static::can_cast(node.kind())
                || ast::Fn::cast(node.clone())
                    .is_some_and(|function| function.const_token().is_some());
            if constant
                && Some(&node) != except
                && let Some(name) = node.children().find_map(ast::Name::cast)
            {
                declared
                    .entry(name.text().to_string())
                    .or_default()
                    .push(spaced_tokens(&node));
            }
        }
        Self { declared, imports }
    }

    fn declarations(&self, name: &str) -> &[String] {
        self.declared.get(name).map_or(&[], Vec::as_slice)
    }

    /// The imports that give another item the name `name`.
    fn aliases<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a String> {
        self.imports.iter().filter(move |text| {
            identifiers(text)
                .collect::<Vec<_>>()
                .windows(2)
                .any(|pair| pair == ["as", name])
        })
    }

    /// The imports that name `name` or may bring in any name.
    fn imports<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a String> {
        self.imports
            .iter()
            .filter(move |text| text.contains('*') || identifiers(text).any(|word| word == name))
    }
}

fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
}

struct Token {
    text: String,
    range: TextRange,
}

fn tokens(node: &SyntaxNode) -> Vec<Token> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !matches!(token.kind(), SyntaxKind::WHITESPACE | SyntaxKind::COMMENT))
        .map(|token| Token {
            text: token.text().to_string(),
            range: token.text_range(),
        })
        .collect()
}

/// The new and the old function as tokens.
struct Edit {
    new: Vec<Token>,
    old: Vec<Token>,
}

impl Edit {
    /// Whether the new function without the code in `dropped`, except the
    /// part in `kept`, is the old one.
    fn without(&self, dropped: Option<TextRange>, kept: Option<TextRange>) -> bool {
        self.new
            .iter()
            .filter(|token| {
                !dropped
                    .iter()
                    .any(|range| range.contains_range(token.range))
                    || kept.is_some_and(|range| range.contains_range(token.range))
            })
            .map(|token| &token.text)
            .eq(self.old.iter().map(|token| &token.text))
    }

    /// The old condition in `target`'s place, when it is all that changed.
    fn replaced(&self, target: &SyntaxNode, old: &SyntaxNode) -> Option<String> {
        let range = target.text_range();
        let start = self
            .new
            .iter()
            .position(|token| range.contains_range(token.range))?;
        let end = self
            .new
            .iter()
            .rposition(|token| range.contains_range(token.range))?
            + 1;
        let after = self.new.len() - end;
        let until = self.old.len().checked_sub(after)?;
        let same = |new: &[Token], old: &[Token]| {
            new.iter()
                .map(|token| &token.text)
                .eq(old.iter().map(|token| &token.text))
        };
        let place = self.old.get(start..until)?;
        if !same(&self.new[..start], &self.old[..start])
            || !same(&self.new[end..], &self.old[until..])
            || same(&self.new[start..end], place)
        {
            return None;
        }
        let range = TextRange::new(place.first()?.range.start(), place.last()?.range.end());
        let was = old
            .descendants()
            .find(|node| node.text_range() == range && ast::Expr::can_cast(node.kind()))
            .and_then(ast::Expr::cast)
            .map(unwrapped)?;
        // Code the change put behind the condition is no old condition.
        let block = matches!(
            was,
            ast::Expr::IfExpr(_)
                | ast::Expr::MatchExpr(_)
                | ast::Expr::BlockExpr(_)
                | ast::Expr::MacroExpr(_)
        );
        (!block).then(|| was_text(&was.syntax().text().to_string()))?
    }

    /// The constant an added condition stands in for: what it would have to
    /// be for the new function to do what the old one did.
    fn added(&self, target: &SyntaxNode) -> Option<bool> {
        let mut negated = false;
        let mut child = target.clone();
        let was = loop {
            let parent = child.parent()?;
            if let Some(prefix) = ast::PrefixExpr::cast(parent.clone()) {
                if prefix.op_kind()? != ast::UnaryOp::Not {
                    return None;
                }
                negated = !negated;
            } else if let Some(binary) = ast::BinExpr::cast(parent.clone()) {
                let ast::BinaryOp::LogicOp(op) = binary.op_kind()? else {
                    return None;
                };
                let other = [binary.lhs()?, binary.rhs()?]
                    .into_iter()
                    .find(|side| *side.syntax() != child)?;
                if self.without(Some(parent.text_range()), Some(other.syntax().text_range())) {
                    break op == ast::LogicOp::And;
                }
            } else if let Some(branch) = ast::IfExpr::cast(parent.clone()) {
                if *branch.condition()?.syntax() != child {
                    return None;
                }
                break self.added_branch(&branch)?;
            } else if ast::MatchGuard::can_cast(parent.kind()) {
                let arm = parent.parent()?;
                if self.without(Some(parent.text_range()), None) {
                    break true;
                }
                if self.without(Some(arm.text_range()), None) {
                    break false;
                }
                return None;
            } else if !ast::ParenExpr::can_cast(parent.kind()) {
                return None;
            }
            child = parent;
        };
        Some(was != negated)
    }

    /// Which branch of an added `if` the old function took: `true` for the
    /// one its condition guards.
    fn added_branch(&self, branch: &ast::IfExpr) -> Option<bool> {
        let range = branch.syntax().text_range();
        let ran = |block: &ast::BlockExpr| {
            let inner = block.stmt_list().and_then(|list| {
                Some(TextRange::new(
                    list.l_curly_token()?.text_range().end(),
                    list.r_curly_token()?.text_range().start(),
                ))
            });
            self.without(Some(range), Some(block.syntax().text_range()))
                || inner.is_some_and(|inner| {
                    !inner.is_empty() && self.without(Some(range), Some(inner))
                })
        };
        let then = ran(&branch.then_branch()?);
        let otherwise = match branch.else_branch() {
            Some(ast::ElseBranch::Block(block)) => ran(&block),
            Some(ast::ElseBranch::IfExpr(next)) => {
                self.without(Some(range), Some(next.syntax().text_range()))
            }
            None => false,
        };
        match (then, otherwise) {
            (true, true) => return None,
            (false, false) => {}
            (then, _) => return Some(then),
        }
        // Neither branch is old code, so the whole `if` is new. With code of
        // its own behind `else`, no condition would bring the old result back.
        if branch.else_branch().is_some() {
            return None;
        }
        let node = branch.syntax();
        let dropped = match (
            node.parent().and_then(ast::IfExpr::cast),
            node.parent().and_then(ast::ExprStmt::cast),
        ) {
            (Some(outer), _) => {
                TextRange::new(outer.else_token()?.text_range().start(), range.end())
            }
            (None, Some(statement)) => statement.syntax().text_range(),
            (None, None) => range,
        };
        self.without(Some(dropped), None).then_some(false)
    }
}

/// The seam's condition with the changed constant spelled as its old value.
fn with_old_constant(seam: &RepoSeam, name: &str, before: &str) -> Option<String> {
    if crate::domain::declared_const_name(before) != Some(name) {
        return None;
    }
    let replacement = evaluated_const_declaration_line(before)
        .map(|value| value.to_string())
        .or_else(|| {
            let parse = parse_clean_source_file(before.trim())?;
            let value = parse.tree().syntax().children().find_map(|item| {
                ast::Const::cast(item.clone())
                    .and_then(|item| item.body())
                    .or_else(|| ast::Static::cast(item).and_then(|item| item.body()))
            })?;
            let simple = match &value {
                ast::Expr::Literal(_) => true,
                ast::Expr::PrefixExpr(prefix) => {
                    matches!(prefix.expr(), Some(ast::Expr::Literal(_)))
                }
                _ => false,
            };
            simple.then(|| value.syntax().text().to_string())
        })?;
    let condition = seam_condition(seam)?;
    let mut text = condition.syntax().text().to_string();
    let start = condition.syntax().text_range().start();
    let reads = condition
        .syntax()
        .descendants()
        .filter_map(ast::PathExpr::cast)
        .filter(|path| path.syntax().text() == name)
        .map(|path| path.syntax().text_range() - start)
        .collect::<Vec<_>>();
    if reads.is_empty() {
        return None;
    }
    for range in reads.into_iter().rev() {
        text.replace_range(std::ops::Range::<usize>::from(range), &replacement);
    }
    was_text(&text)
}

fn unwrapped(mut expr: ast::Expr) -> ast::Expr {
    while let ast::Expr::ParenExpr(paren) = &expr {
        match paren.expr() {
            Some(inner) => expr = inner,
            None => break,
        }
    }
    expr
}

/// `text` on one line, as a `--was` value. A string literal whose own spaces
/// that would change names nothing.
fn was_text(text: &str) -> Option<String> {
    let line = one_line(text);
    let tokens = |text: &str| Some(spaced_tokens(parse_condition(text)?.syntax()));
    (tokens(&line)? == tokens(text)?).then_some(line)
}
