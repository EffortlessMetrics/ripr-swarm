use std::ops::{ControlFlow, Range};
use tree_sitter::{Node, ParseOptions, Parser};

// The byte cap applies before entering C. Node and region caps bound the
// projection after parsing. No tree or node crosses the module boundary.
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
pub(super) enum Limit {
    SourceBytes,
    TreeNodes,
    Regions,
    Cancelled,
    ParserUnavailable,
}

fn with_root<T>(
    source: &str,
    cancelled: &impl Fn() -> bool,
    project: impl FnOnce(Node<'_>) -> T,
) -> Result<T, Limit> {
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
    Ok(project(root))
}

pub(super) fn parse(source: &str, cancelled: impl Fn() -> bool) -> Outcome {
    with_root(source, &cancelled, |root| syntax_outcome(root, &cancelled))
        .unwrap_or_else(Outcome::Limited)
}

fn syntax_outcome(root: Node<'_>, cancelled: &impl Fn() -> bool) -> Outcome {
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

/// Parser-backed information needed for a file role. The caller already owns
/// the bounded source bytes. The projection borrows slices of those bytes.
pub(super) struct FileHeader<'a> {
    pub(super) package: &'a str,
    pub(super) package_span: Range<usize>,
    pub(super) before_package: &'a str,
    pub(super) bad_syntax: bool,
    pub(super) directives: super::build_context::Directives,
    pub(super) imports_c: bool,
}

pub(super) fn file_header<'a>(
    source: &'a str,
    cancelled: &impl Fn() -> bool,
) -> Result<Option<FileHeader<'a>>, Limit> {
    with_root(source, cancelled, |root| header_from_tree(root, source))
}

fn header_from_tree<'a>(root: Node<'_>, source: &'a str) -> Option<FileHeader<'a>> {
    let mut cursor = root.walk();
    let mut children = root.named_children(&mut cursor);
    let mut directives = super::build_context::Directives::default();
    let mut previous_end = 0;
    let mut separated_through = 0;
    let mut legacy_separated_through = 0;
    let mut in_legacy_header = true;
    let clause = loop {
        let child = children.next()?;
        let gap = &source[previous_end..child.start_byte()];
        if gap.bytes().filter(|&b| b == b'\n').take(2).count() == 2 {
            separated_through = child.start_byte();
            if in_legacy_header {
                legacy_separated_through = separated_through;
            }
        }
        if child.kind() != "comment" {
            break child;
        }
        // go/build stops collecting the legacy header at the first block
        // comment. A later blank line cannot make a legacy directive active.
        if source[child.byte_range()].starts_with("/*") {
            in_legacy_header = false;
        }
        directives.observe(source, child.byte_range());
        previous_end = child.end_byte();
    };
    directives.finish(separated_through, legacy_separated_through);
    if clause.kind() != "package_clause" || clause.has_error() {
        return None;
    }
    let mut package_cursor = clause.walk();
    let package_span = clause
        .named_children(&mut package_cursor)
        .find(|n| n.kind() == "package_identifier" && !n.is_missing())
        .map(|n| n.byte_range())?;
    let package = source
        .get(package_span.clone())
        .filter(|s| !s.is_empty() && *s != "_")?;
    // The grammar accepts top-level statements for snippets. Whole Go files
    // permit imports followed by declarations. Comments can occur throughout.
    let mut imports_c = false;
    let mut declarations_started = false;
    let bad_syntax = root.has_error()
        || !children.all(|node| match node.kind() {
            "comment" => true,
            "import_declaration" => {
                imports_c |= has_c_import(node, source);
                !declarations_started
            }
            "const_declaration"
            | "var_declaration"
            | "type_declaration"
            | "function_declaration"
            | "method_declaration" => {
                declarations_started = true;
                true
            }
            _ => false,
        });
    Some(FileHeader {
        package,
        package_span,
        before_package: &source[..clause.start_byte()],
        bad_syntax,
        directives,
        imports_c,
    })
}

fn has_c_import(declaration: Node<'_>, source: &str) -> bool {
    fn is_c_spec(spec: Node<'_>, source: &str) -> bool {
        spec.child_by_field_name("path")
            .and_then(|p| source.get(p.byte_range()))
            .is_some_and(|path| {
                matches!(
                    path,
                    "\"C\"" | "`C`" | r#""\103""# | r#""\x43""# | r#""\u0043""# | r#""\U00000043""#
                )
            })
    }
    let mut cursor = declaration.walk();
    declaration
        .named_children(&mut cursor)
        .any(|child| match child.kind() {
            "import_spec" => is_c_spec(child, source),
            "import_spec_list" => {
                let mut list = child.walk();
                child
                    .named_children(&mut list)
                    .any(|spec| spec.kind() == "import_spec" && is_c_spec(spec, source))
            }
            _ => false,
        })
}
