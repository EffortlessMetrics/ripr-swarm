//! Whether the code before the diff builds and compares a receiver the way the
//! code after it does (#20375, RIPR-SPEC-0158).
//!
//! The receiver readers know the new code only. This one puts the owner's file
//! back to its old text and sets the two syntax trees against each other. It
//! compares declarations rather than changed lines: a diff that adds an item
//! below the owner marks the owner's own closing brace as added, and a deleted
//! declaration has no line in the new file at all.

use super::RustIndex;
use super::record::attribute_keeps_fields;
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::facts::{FunctionContainer, FunctionSummary};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, SyntaxToken,
    ast::{self, HasName},
};
use std::collections::BTreeSet;

/// The owner's file after and before the diff.
pub(in crate::analysis::classify) struct ReceiverSides {
    self_ty: String,
    owner: String,
    new: ast::SourceFile,
    old: ast::SourceFile,
}

impl ReceiverSides {
    /// `None` when the owner is not an inherent method, or one of the two texts
    /// cannot be read.
    pub(in crate::analysis::classify) fn read(
        index: &RustIndex,
        owner: &FunctionSummary,
        changed: &ChangedFile,
    ) -> Option<Self> {
        let FunctionContainer::Inherent { self_ty } = &owner.item.container else {
            return None;
        };
        let source = &index.files().get(&owner.file)?.source;
        let old = reconstruct_old_source(source, changed)?;
        Some(Self {
            self_ty: self_ty.clone(),
            owner: owner.name.clone(),
            new: parse_clean_source_file(source)?.tree(),
            old: parse_clean_source_file(&old)?.tree(),
        })
    }

    /// Whether the two versions give `test_body` the same receiver and the same
    /// constants, and differ in the owner only by its one comparison, whose old
    /// line is `before`.
    pub(in crate::analysis::classify) fn differ_only_in_comparison(
        &self,
        line: usize,
        before: &str,
        test_body: &str,
    ) -> bool {
        let Some(new_owner) = self.methods(&self.new, &self.owner).find(|function| {
            let range = function.syntax().text_range();
            let start = line_of(&self.new, range.start());
            (start..=line_of(&self.new, range.end())).contains(&line)
        }) else {
            return false;
        };
        let heading = |function: &ast::Fn| (path_of(function.syntax()), head_of(function.syntax()));
        let new_heading = heading(&new_owner);
        let mut old_owners = self
            .methods(&self.old, &self.owner)
            .filter(|function| heading(function) == new_heading);
        let (Some(old_owner), None) = (old_owners.next(), old_owners.next()) else {
            return false;
        };
        let compact = |text: &str| text.split_whitespace().collect::<String>();
        let old_is_one_comparison = only_comparison(&old_owner)
            .is_some_and(|old| compact(before).contains(&compact(&tokens(old.syntax()))));
        if !old_is_one_comparison || only_comparison(&new_owner).is_none() {
            return false;
        }

        let mut names = identifiers_in(test_body);
        let (new, old) = (
            self.anchors(&self.new, &new_owner, &names),
            self.anchors(&self.old, &old_owner, &names),
        );
        for anchor in new.iter().chain(&old) {
            names.extend(identifiers(anchor));
        }
        self.declarations(&self.new, &new_owner, &new, &names)
            == self.declarations(&self.old, &old_owner, &old, &names)
    }

    /// The inherent functions of the receiver's type called `name`.
    fn methods<'a>(
        &'a self,
        file: &ast::SourceFile,
        name: &'a str,
    ) -> impl Iterator<Item = ast::Fn> + 'a {
        file.syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(move |function| {
                function.name().is_some_and(|found| found.text() == name)
                    && self.is_inherent(function)
            })
    }

    fn is_inherent(&self, function: &ast::Fn) -> bool {
        function
            .syntax()
            .ancestors()
            .skip(1)
            .find_map(ast::Item::cast)
            .is_some_and(|item| match item {
                ast::Item::Impl(block) => {
                    block.trait_().is_none()
                        && block
                            .self_ty()
                            .is_some_and(|ty| tokens(ty.syntax()).trim() == self.self_ty)
                }
                _ => false,
            })
    }

    /// The declarations the answer starts from: the owner, the type, and every
    /// inherent function of the type that `test_names` holds the name of.
    fn anchors(
        &self,
        file: &ast::SourceFile,
        owner: &ast::Fn,
        test_names: &BTreeSet<String>,
    ) -> Vec<SyntaxNode> {
        let mut anchors = vec![owner.syntax().clone()];
        for node in file.syntax().descendants() {
            let is_anchor = match ast::Item::cast(node.clone()) {
                Some(ast::Item::Struct(item)) => {
                    item.name().is_some_and(|name| name.text() == self.self_ty)
                }
                Some(ast::Item::Fn(function)) => {
                    function
                        .name()
                        .is_some_and(|name| test_names.contains(&*name.text()))
                        && self.is_inherent(&function)
                }
                _ => false,
            };
            if is_anchor && node != *owner.syntax() {
                anchors.push(node);
            }
        }
        anchors
    }

    /// Every item other than `owner` that can give one of `names` a meaning,
    /// each with the modules and blocks around it. Blank lines, comments and
    /// attributes that keep an item as it is are left out, and so is the order.
    fn declarations(
        &self,
        file: &ast::SourceFile,
        owner: &ast::Fn,
        anchors: &[SyntaxNode],
        names: &BTreeSet<String>,
    ) -> Vec<(Vec<String>, String)> {
        let mut found: Vec<(Vec<String>, String)> = file
            .syntax()
            .descendants()
            .filter(|node| node != owner.syntax())
            .filter(|node| {
                let Some(item) = ast::Item::cast(node.clone()) else {
                    return false;
                };
                let named = |name: Option<ast::Name>| {
                    name.is_some_and(|name| names.contains(&*name.text()))
                };
                match item {
                    ast::Item::Fn(function) => {
                        named(function.name()) && self.is_inherent(&function)
                    }
                    ast::Item::Struct(item) => named(item.name()),
                    ast::Item::Enum(item) => named(item.name()),
                    ast::Item::Union(item) => named(item.name()),
                    ast::Item::TypeAlias(item) => named(item.name()),
                    ast::Item::Trait(item) => named(item.name()),
                    ast::Item::Const(item) => named(item.name()),
                    ast::Item::Static(item) => named(item.name()),
                    ast::Item::MacroRules(item) => named(item.name()),
                    ast::Item::MacroDef(item) => named(item.name()),
                    // An import or a macro call reaches the names beside it
                    // and below it.
                    ast::Item::Use(_) | ast::Item::ExternCrate(_) | ast::Item::MacroCall(_) => {
                        surrounds_any(node, anchors) && may_declare(node, names)
                    }
                    _ => false,
                }
            })
            .map(|node| (path_of(&node), tokens(&node)))
            .collect();
        found.sort();
        let file_attributes = file
            .syntax()
            .children()
            .filter_map(ast::Attr::cast)
            .filter(|attribute| !attribute_keeps_fields(attribute))
            .map(|attribute| (Vec::new(), tokens(attribute.syntax())));
        found.extend(file_attributes);
        found
    }
}

fn line_of(file: &ast::SourceFile, at: ra_ap_syntax::TextSize) -> usize {
    let text = file.syntax().text().to_string();
    text[..usize::from(at)].matches('\n').count() + 1
}

/// The comparison a function's whole body is.
fn only_comparison(function: &ast::Fn) -> Option<ast::BinExpr> {
    let body = function.body()?.stmt_list()?;
    if body.statements().next().is_some()
        || body
            .syntax()
            .children()
            .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    let mut tail = body.tail_expr()?;
    while let ast::Expr::ParenExpr(inner) = tail {
        tail = inner.expr()?;
    }
    match tail {
        ast::Expr::BinExpr(comparison) => Some(comparison),
        _ => None,
    }
}

/// The code tokens of `node`, outside the child nodes `left_out` picks: no
/// blanks, no comments and no attribute that keeps an item as it is.
fn code_tokens(node: &SyntaxNode, left_out: fn(SyntaxKind) -> bool) -> Vec<SyntaxToken> {
    let mut found = Vec::new();
    for child in node.children_with_tokens() {
        if let Some(token) = child.as_token() {
            if !token.kind().is_trivia() {
                found.push(token.clone());
            }
        } else if let Some(child) = child.as_node() {
            let keeps_item = ast::Attr::cast(child.clone())
                .is_some_and(|attribute| attribute_keeps_fields(&attribute));
            if !keeps_item && !left_out(child.kind()) {
                found.extend(code_tokens(child, |_| false));
            }
        }
    }
    found
}

fn spelled(tokens: &[SyntaxToken]) -> String {
    let texts: Vec<&str> = tokens.iter().map(SyntaxToken::text).collect();
    texts.join(" ")
}

fn tokens(node: &SyntaxNode) -> String {
    spelled(&code_tokens(node, |_| false))
}

/// An item without its body: `impl Quota`, `mod limits`, or a signature.
fn head_of(item: &SyntaxNode) -> String {
    spelled(&code_tokens(item, |kind| {
        matches!(
            kind,
            SyntaxKind::BLOCK_EXPR | SyntaxKind::ITEM_LIST | SyntaxKind::ASSOC_ITEM_LIST
        )
    }))
}

/// The heads of the items around `node`, innermost first.
fn path_of(node: &SyntaxNode) -> Vec<String> {
    node.ancestors()
        .skip(1)
        .filter(|ancestor| ast::Item::can_cast(ancestor.kind()))
        .map(|ancestor| head_of(&ancestor))
        .collect()
}

fn identifiers(node: &SyntaxNode) -> impl Iterator<Item = String> {
    code_tokens(node, |_| false)
        .into_iter()
        .filter(|token| token.kind() == SyntaxKind::IDENT)
        .map(|token| token.text().to_string())
}

/// Every word of `text`. A word that is no name only makes the comparison read
/// more declarations.
fn identifiers_in(text: &str) -> BTreeSet<String> {
    text.split(|ch: char| !ch.is_alphanumeric() && ch != '_')
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether the file, module or block that holds `item` also holds an anchor.
fn surrounds_any(item: &SyntaxNode, anchors: &[SyntaxNode]) -> bool {
    item.ancestors()
        .skip(1)
        .find(|ancestor| {
            matches!(
                ancestor.kind(),
                SyntaxKind::SOURCE_FILE | SyntaxKind::MODULE | SyntaxKind::BLOCK_EXPR
            )
        })
        .is_some_and(|scope| {
            anchors
                .iter()
                .any(|anchor| scope.text_range().contains_range(anchor.text_range()))
        })
}

/// Whether an import or a macro call mentions one of `names`, or may bring any
/// name in (a glob, `#[macro_use]`).
fn may_declare(item: &SyntaxNode, names: &BTreeSet<String>) -> bool {
    code_tokens(item, |_| false).iter().any(|token| {
        token.kind() == SyntaxKind::STAR
            || token.text() == "macro_use"
            || names.contains(token.text())
    })
}
