//! Parser-backed observation of one existing inline cfg-test module.
//!
//! Cfg recognition is the shared [`crate::analysis::cfg_predicates`]
//! authority. Unsupported forms (out-of-line, unparseable, ambiguous,
//! nested-without-unique-name) fail closed.

use std::ops::Range;

use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, NodeOrToken, SyntaxKind, SyntaxNode};

use super::{
    InlineTestRegionError, InlineTestRegionRejectReason, digest_bytes, split_byte_order_mark,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ObservedInlineTestRegion {
    pub(crate) module_path: String,
    pub(crate) cfg_basis_digest: String,
    pub(crate) header_anchor_digest: String,
    pub(crate) header_range: Range<usize>,
    pub(crate) body_range: Range<usize>,
}

pub(crate) fn observe_inline_test_region(
    source: &str,
    module_name: &str,
) -> Result<ObservedInlineTestRegion, InlineTestRegionError> {
    let Some(parse) = crate::analysis::parse_clean_source_file(source) else {
        return Err(InlineTestRegionError::Unsupported {
            reason: InlineTestRegionRejectReason::Unparseable,
        });
    };
    let mut matches = Vec::new();
    for module in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .filter(has_module_item_ancestry)
    {
        let Some(observed) = observe_module(source, &module) else {
            continue;
        };
        if observed.module_path.rsplit("::").next() == Some(module_name) {
            matches.push(observed);
        }
    }
    match matches.len() {
        1 => Ok(matches.remove(0)),
        0 => Err(InlineTestRegionError::Unsupported {
            reason: InlineTestRegionRejectReason::MissingRegion,
        }),
        _ => Err(InlineTestRegionError::Unsupported {
            reason: InlineTestRegionRejectReason::AmbiguousRegion,
        }),
    }
}

fn observe_module(source: &str, module: &ast::Module) -> Option<ObservedInlineTestRegion> {
    let list = module.item_list()?;
    module.name()?;
    let (body_start, body_end) = item_list_body_offsets(&list)?;
    if body_end < body_start || body_end > source.len() {
        return None;
    }
    let mut attributes: Vec<String> = module
        .attrs()
        .map(|attr| attr.syntax().text().to_string())
        .collect();
    attributes.extend(item_list_inner_attribute_texts(&list));
    if !crate::analysis::cfg_predicates::attributes_require_test(attributes.iter()) {
        return None;
    }
    let header_start = usize::from(module.syntax().text_range().start());
    let header_end = body_start;
    let header = source.get(header_start..header_end)?;
    Some(ObservedInlineTestRegion {
        module_path: module_path(module.syntax()),
        cfg_basis_digest: digest_bytes(attributes.join("\n").as_bytes()),
        header_anchor_digest: digest_bytes(header.as_bytes()),
        header_range: header_start..header_end,
        body_range: body_start..body_end,
    })
}

fn item_list_inner_attribute_texts(list: &ast::ItemList) -> Vec<String> {
    list.syntax()
        .children()
        .filter_map(ast::Attr::cast)
        .map(|attr| attr.syntax().text().to_string())
        .filter(|text| text.trim_start().starts_with("#!["))
        .collect()
}

/// File-level or nested-module items only. A `mod` inside a function, const,
/// or other statement list is not a rustc test-harness subject.
fn has_module_item_ancestry(module: &ast::Module) -> bool {
    let mut current = module.syntax().parent();
    while let Some(node) = current {
        if ast::SourceFile::cast(node.clone()).is_some() {
            return true;
        }
        if ast::Module::cast(node.clone()).is_some() || ast::ItemList::cast(node.clone()).is_some()
        {
            current = node.parent();
            continue;
        }
        return false;
    }
    false
}

fn item_list_body_offsets(list: &ast::ItemList) -> Option<(usize, usize)> {
    let mut open_end = None;
    let mut close_start = None;
    for element in list.syntax().children_with_tokens() {
        match element.kind() {
            ra_ap_syntax::T!['{'] => {
                open_end = Some(usize::from(element.text_range().end()));
            }
            ra_ap_syntax::T!['}'] => {
                close_start = Some(usize::from(element.text_range().start()));
            }
            _ => {}
        }
    }
    Some((open_end?, close_start?))
}

fn module_path(node: &SyntaxNode) -> String {
    let mut names = Vec::new();
    let mut current = Some(node.clone());
    while let Some(node) = current {
        if let Some(module) = ast::Module::cast(node.clone())
            && let Some(name) = module.name()
        {
            names.push(name.text().to_string());
        }
        current = node.parent();
    }
    names.reverse();
    if names.is_empty() {
        "unknown".to_string()
    } else {
        names.join("::")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ObservedItemKind {
    /// A `fn` carrying a recognised test attribute.
    TestFn,
    /// Any other `fn`, such as a helper.
    Fn,
    Use,
    NestedModule,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BodyElementKind {
    Item(ObservedItemKind),
    Comment,
    Whitespace,
    /// Anything else between the braces (an inner attribute, a stray token).
    Other,
}

/// One element of a module body between its braces, in source order. Items
/// carry their own attributes and attached comments; detached comments and
/// whitespace between items are elements of their own, so no body byte is
/// dropped.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BodyElement {
    pub(crate) kind: BodyElementKind,
    pub(crate) text: String,
}

/// Top-level items and trivia of a Rust source file, in source order. Used
/// for pure-insertion validation of external test-surface files (#8710). A
/// leading byte-order mark is no element; the validator compares it.
pub(crate) fn source_file_body(source: &str) -> Result<Vec<BodyElement>, InlineTestRegionError> {
    let (_, text) = split_byte_order_mark(source);
    let Some(parse) = crate::analysis::parse_clean_source_file(text) else {
        return Err(InlineTestRegionError::Unsupported {
            reason: InlineTestRegionRejectReason::Unparseable,
        });
    };
    Ok(file_body_elements(parse.tree().syntax()))
}

fn file_body_elements(file: &SyntaxNode) -> Vec<BodyElement> {
    file.children_with_tokens()
        .map(|element| match element {
            NodeOrToken::Node(node) => BodyElement {
                kind: ast::Item::cast(node.clone()).map_or(BodyElementKind::Other, |item| {
                    BodyElementKind::Item(item_kind(&item))
                }),
                text: node.text().to_string(),
            },
            NodeOrToken::Token(token) => BodyElement {
                kind: match token.kind() {
                    SyntaxKind::WHITESPACE => BodyElementKind::Whitespace,
                    SyntaxKind::COMMENT => BodyElementKind::Comment,
                    _ => BodyElementKind::Other,
                },
                text: token.text().to_string(),
            },
        })
        .collect()
}

pub(crate) fn named_module_body(
    source: &str,
    expected_module_path: &str,
) -> Result<Vec<BodyElement>, InlineTestRegionError> {
    let Some(parse) = crate::analysis::parse_clean_source_file(source) else {
        return Err(InlineTestRegionError::Unsupported {
            reason: InlineTestRegionRejectReason::Unparseable,
        });
    };
    let mut matches = Vec::new();
    for module in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .filter(has_module_item_ancestry)
    {
        if module_path(module.syntax()) != expected_module_path {
            continue;
        }
        let Some(list) = module.item_list() else {
            continue;
        };
        matches.push(body_elements(&list));
    }
    match matches.len() {
        1 => Ok(matches.remove(0)),
        0 => Err(InlineTestRegionError::Unsupported {
            reason: InlineTestRegionRejectReason::MissingRegion,
        }),
        _ => Err(InlineTestRegionError::Unsupported {
            reason: InlineTestRegionRejectReason::AmbiguousRegion,
        }),
    }
}

fn body_elements(list: &ast::ItemList) -> Vec<BodyElement> {
    list.syntax()
        .children_with_tokens()
        .filter(|element| {
            !matches!(
                element.kind(),
                ra_ap_syntax::T!['{'] | ra_ap_syntax::T!['}']
            )
        })
        .map(|element| match element {
            NodeOrToken::Node(node) => BodyElement {
                kind: ast::Item::cast(node.clone()).map_or(BodyElementKind::Other, |item| {
                    BodyElementKind::Item(item_kind(&item))
                }),
                text: node.text().to_string(),
            },
            NodeOrToken::Token(token) => BodyElement {
                kind: match token.kind() {
                    SyntaxKind::WHITESPACE => BodyElementKind::Whitespace,
                    SyntaxKind::COMMENT => BodyElementKind::Comment,
                    _ => BodyElementKind::Other,
                },
                text: token.text().to_string(),
            },
        })
        .collect()
}

fn item_kind(item: &ast::Item) -> ObservedItemKind {
    let node = item.syntax();
    if let Some(function) = ast::Fn::cast(node.clone()) {
        let attributes = function
            .attrs()
            .map(|attr| attr.syntax().text().to_string())
            .collect::<Vec<_>>();
        if crate::analysis::attributes_define_test(attributes.iter().map(String::as_str)) {
            ObservedItemKind::TestFn
        } else {
            ObservedItemKind::Fn
        }
    } else if ast::Use::cast(node.clone()).is_some() {
        ObservedItemKind::Use
    } else if ast::Module::cast(node.clone()).is_some() {
        ObservedItemKind::NestedModule
    } else {
        ObservedItemKind::Other
    }
}
