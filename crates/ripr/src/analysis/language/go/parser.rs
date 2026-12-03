use std::ops::{ControlFlow, Range};
use tree_sitter::{ParseOptions, Parser};

// The byte cap applies before entering C. Node and region caps bound the
// projection after parsing. The syntax tree stays within the private Go adapter.
pub(super) const MAX_BYTES: usize = 1024 * 1024;
pub(super) const MAX_NODES: usize = 100_000;
pub(super) const MAX_REGIONS: usize = 256;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Complete,
    Partial {
        damage: Vec<Range<usize>>,
        intact_siblings: Vec<Range<usize>>,
    },
    Limited(Limit),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Limit {
    SourceBytes,
    TreeNodes,
    Regions,
    Cancelled,
    ParserUnavailable,
}

pub(super) fn bounded_tree(
    source: &str,
    cancelled: impl Fn() -> bool,
) -> Result<tree_sitter::Tree, Limit> {
    if source.len() > MAX_BYTES {
        return Err(Limit::SourceBytes);
    }
    if cancelled() {
        return Err(Limit::Cancelled);
    }
    let mut parser = Parser::new();
    if parser
        .set_language(&tree_sitter_go::LANGUAGE.into())
        .is_err()
    {
        return Err(Limit::ParserUnavailable);
    }
    let mut progress = |_: &tree_sitter::ParseState| {
        if cancelled() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let options = ParseOptions::new().progress_callback(&mut progress);
    let bytes = source.as_bytes();
    let tree = parser.parse_with_options(
        &mut |offset, _| bytes.get(offset..).unwrap_or_default(),
        None,
        Some(options),
    );
    let Some(tree) = tree else {
        return Err(Limit::Cancelled);
    };
    if cancelled() {
        return Err(Limit::Cancelled);
    }
    let root = tree.root_node();
    if root.descendant_count() > MAX_NODES {
        return Err(Limit::TreeNodes);
    }
    Ok(tree)
}

pub(super) fn parse(source: &str, cancelled: impl Fn() -> bool) -> Outcome {
    let tree = match bounded_tree(source, &cancelled) {
        Ok(tree) => tree,
        Err(limit) => return Outcome::Limited(limit),
    };
    let root = tree.root_node();
    if !root.has_error() {
        return Outcome::Complete;
    }
    // Walk damaged branches iteratively. Keep the outer ERROR range (or
    // zero-width missing token) and only clean named top-level siblings.
    let mut damage = Vec::new();
    let mut intact_siblings = Vec::new();
    let mut cursor = root.walk();
    loop {
        if cancelled() {
            return Outcome::Limited(Limit::Cancelled);
        }
        let node = cursor.node();
        if node.is_error() || node.is_missing() {
            damage.push(node.byte_range());
        } else if node.has_error() && cursor.goto_first_child() {
            continue;
        } else if cursor.depth() == 1 && node.is_named() && !node.has_error() {
            intact_siblings.push(node.byte_range());
        }
        if damage.len() + intact_siblings.len() > MAX_REGIONS {
            return Outcome::Limited(Limit::Regions);
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Outcome::Partial {
                    damage,
                    intact_siblings,
                };
            }
        }
    }
}
