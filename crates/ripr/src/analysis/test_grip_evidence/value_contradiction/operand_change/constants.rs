//! #21014: the constants the evaluated text names.
//!
//! `assert_eq!(rate(LIMIT), 7)` and `if n >= LIMIT { LIMIT } else { n }` are read
//! by the value `const LIMIT: u64 = 5;` gives. A constant is read when the
//! owner's file or the test's body declares its name once, under a type this
//! module holds, and the diff leaves its lines alone: a constant the diff
//! changes has another value on the old version.

use super::super::const_argument::names_the_file_constant;
use super::body_owner::Declared;
use super::{
    BTreeMap, Operand, OperandFiles, Reading, Scope, Version, count_name_tokens,
    parse_clean_source_file_memoized,
};
use crate::analysis::facts::{FunctionSummary, TestFact as TestSummary};
use ra_ap_syntax::{
    AstNode, SyntaxNode, SyntaxToken, ast,
    ast::{HasAttrs, HasGenericParams, HasName},
};

/// The constants an evaluation may read, by the path that names them: `LIMIT`,
/// `limits::LIMIT` for one in a module of the file, or `Rate::LIMIT` for one in
/// an `impl` of the file.
#[derive(Default)]
pub(super) struct Constants(BTreeMap<String, (Declared, ast::Expr)>);

impl Constants {
    /// The constants of the owner's file, which a function it calls may name
    /// too, and those that `test` declares. `baseline` is the owner's old text.
    pub(super) fn read(
        owner: &FunctionSummary,
        baseline: &str,
        test: &TestSummary,
        files: OperandFiles<'_>,
    ) -> Self {
        let in_owner = |name: &str| {
            count_name_tokens(&owner.body, name) + count_name_tokens(baseline, name) > 0
        };
        let in_test = |name: &str| count_name_tokens(&test.body, name) > 0;
        let mut read = Self::default();
        if let Some((source, changed)) = files.owner_source.zip(files.owner_file_changed_lines)
            && let Some(parse) = parse_clean_source_file_memoized(source)
        {
            let file = parse.tree();
            let file = file.syntax();
            for (name, declared, value, item) in declared_once(file) {
                // In the test, the name is this constant only where the file
                // says so.
                let one_meaning = !in_test(&name)
                    || test.file == owner.file && names_the_file_constant(test, source, &name);
                if one_meaning
                    && let Some(path) = path_of(&item, &name, file)
                    && !touches(source, &item, changed)
                {
                    read.0.insert(path, (declared, value));
                }
            }
        }
        if let Some(parse) = parse_clean_source_file_memoized(&test.body) {
            let body = parse.tree();
            for (name, declared, value, item) in declared_once(body.syntax()) {
                // The owner does not see the test's constant, so a name both
                // use has two meanings. So has one read outside the block that
                // declares it.
                if in_owner(&name) || !every_use_sees(&item, &name, body.syntax()) {
                    read.0.remove(&name);
                } else {
                    read.0.insert(name, (declared, value));
                }
            }
        }
        read
    }
}

impl Reading<'_> {
    /// The value of the constant `name`.
    pub(super) fn constant(&self, name: &str, version: Version, depth: usize) -> Option<Operand> {
        let (declared, value) = self.constants.0.get(name)?;
        declared.hold(self.eval(value, version, Scope::Owner(&BTreeMap::new()), depth + 1)?)
    }
}

/// Whether every mention of `name` in `root` is in the block that declares
/// `item`.
fn every_use_sees(item: &SyntaxNode, name: &str, root: &SyntaxNode) -> bool {
    item.parent().is_some_and(|block| {
        root.descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.text() == name)
            .all(|token| block.text_range().contains_range(token.text_range()))
    })
}

/// Each constant of `root` whose name nothing else in it declares or imports.
fn declared_once(
    root: &SyntaxNode,
) -> impl Iterator<Item = (String, Declared, ast::Expr, SyntaxNode)> {
    root.descendants()
        .filter_map(ast::Const::cast)
        .filter(|item| item.attrs().next().is_none())
        .filter_map(|item| {
            let name = item.name()?.text().to_string();
            let declared = Declared::read(&item.ty()?);
            let value = item.body()?;
            (declared.is_typed() && has_one_meaning(root, &name))
                .then(|| (name, declared, value, item.syntax().clone()))
        })
}

/// The path the top of `file` names `item` by: `name` for an item there,
/// `limits::name` in a module that stands there and `Rate::name` in an inherent
/// `impl` of a type of the file. `None` for any other place, and where the name
/// before the `::` may mean something else.
pub(super) fn path_of(item: &SyntaxNode, name: &str, file: &SyntaxNode) -> Option<String> {
    let around = item.parent()?;
    if around == *file {
        return Some(name.to_string());
    }
    let around = around.parent()?;
    if around.parent()? != *file {
        return None;
    }
    let of = if let Some(module) = ast::Module::cast(around.clone()) {
        module
            .attrs()
            .next()
            .is_none()
            .then(|| module.name())??
            .text()
            .to_string()
    } else {
        let of = ast::Impl::cast(around)?;
        let plain = of.attrs().next().is_none()
            && of.trait_().is_none()
            && of.generic_param_list().is_none();
        plain.then(|| of.self_ty())??.syntax().text().to_string()
    };
    has_one_meaning(file, &of).then(|| format!("{of}::{name}"))
}

/// Whether `root` declares `name` once, and imports it only from the module
/// above (`use super::LIMIT;`). A macro that spells it may declare it too.
pub(super) fn has_one_meaning(root: &SyntaxNode, name: &str) -> bool {
    let mut declarations = 0;
    for token in root
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.text() == name)
    {
        if token
            .parent()
            .is_some_and(|parent| ast::Name::can_cast(parent.kind()))
        {
            declarations += 1;
        } else if !may_mean_the_one(&token) {
            return false;
        }
    }
    declarations == 1
}

/// Whether a use of the name leaves it one meaning.
fn may_mean_the_one(token: &SyntaxToken) -> bool {
    let around = |of: fn(SyntaxNode) -> bool| token.parent_ancestors().any(of);
    if around(|node| ast::MacroRules::can_cast(node.kind())) {
        return false;
    }
    token
        .parent_ancestors()
        .filter_map(ast::UseTree::cast)
        .last()
        .is_none_or(|import| {
            import
                .path()
                .and_then(|path| path.first_segment()?.super_token())
                .is_some()
        })
}

/// Whether the diff changes a line of `item`.
pub(super) fn touches(source: &str, item: &SyntaxNode, changed: &[usize]) -> bool {
    let line = |offset| {
        source
            .get(..usize::from(offset))
            .map(|before| before.matches('\n').count() + 1)
    };
    let range = item.text_range();
    match (line(range.start()), line(range.end())) {
        (Some(first), Some(last)) => changed.iter().any(|at| (first..=last).contains(at)),
        _ => true,
    }
}
