use std::ops::{ControlFlow, Range};
use tree_sitter::{Node, ParseOptions, Parser};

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

/// Parser-backed information needed for a file role. The caller already owns
/// the bounded source bytes. The projection borrows slices of those bytes.
pub(super) struct FileHeader<'a> {
    pub(super) package: &'a str,
    pub(super) package_span: Range<usize>,
    pub(super) before_package: &'a str,
    pub(super) bad_syntax: bool,
    pub(super) damaged_bodies_only: bool,
    pub(super) directives: super::build_context::Directives,
    pub(super) imports_c: bool,
}

pub(super) fn file_header<'a>(
    source: &'a str,
    cancelled: &impl Fn() -> bool,
) -> Result<Option<FileHeader<'a>>, Limit> {
    let tree = bounded_tree(source, cancelled)?;
    Ok(header_from_tree(tree.root_node(), source))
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
    let legal_items = children.all(|node| match node.kind() {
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
        bad_syntax: root.has_error() || !legal_items,
        damaged_bodies_only: legal_items && only_damaged_bodies(root),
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

/// A damaged function body cannot introduce an import or a package-level name.
pub(super) fn only_damaged_bodies(root: Node<'_>) -> bool {
    let mut cursor = root.walk();
    let mut children = root.children(&mut cursor);
    root.has_error()
        && !root.is_error()
        && children.all(|node| !node.has_error() || damage_in_body(node))
}

pub(super) fn damage_in_body(node: Node<'_>) -> bool {
    if !matches!(node.kind(), "function_declaration" | "method_declaration") {
        return false;
    }
    let Some(body) = node.child_by_field_name("body") else {
        return false;
    };
    body.has_error()
        && node
            .children(&mut node.walk())
            .all(|child| child == body || !child.has_error())
}

/// Recover independent statements only if every damaged statement is a direct
/// Run call with damage inside a delimited callback body. Its intact parameter
/// must shadow the outer parameter: malformed code inside this skipped closure
/// cannot then reassign the outer binding. Every edge enclosing the damage is checked.
pub(super) fn damaged_test_callbacks(
    function: Node<'_>,
    source: &str,
) -> Option<Vec<Range<usize>>> {
    if function.kind() != "function_declaration" {
        return None;
    }
    let parameter = single_name(function.child_by_field_name("parameters")?)?;
    let name = &source[parameter.byte_range()];
    let body = damaged_child(function, "block")?;
    let statements = damaged_child(body, "statement_list")?;
    let mut result = Vec::new();
    for stmt in statements
        .children(&mut statements.walk())
        .filter(Node::has_error)
    {
        if stmt.kind() != "expression_statement" {
            return None;
        }
        let call = damaged_child(stmt, "call_expression")?;
        let args = damaged_child(call, "argument_list")?;
        let function = call.child_by_field_name("function")?;
        let operand = function.child_by_field_name("operand")?;
        let field = function.child_by_field_name("field")?;
        if function.kind() != "selector_expression"
            || operand.kind() != "identifier"
            || &source[operand.byte_range()] != name
            || &source[field.byte_range()] != "Run"
        {
            return None;
        }
        let literal = damaged_child(args, "func_literal")?;
        let params = literal.child_by_field_name("parameters")?;
        if &source[single_name(params)?.byte_range()] != name {
            return None;
        }
        let inner = damaged_child(literal, "block")?;
        let first = inner.child(0)?;
        let last = inner.child(inner.child_count().checked_sub(1)?)?;
        if first.kind() != "{" || first.is_missing() || last.kind() != "}" || last.is_missing() {
            return None;
        }
        result.push(literal.byte_range());
        if result.len() > MAX_REGIONS {
            return None;
        }
    }
    (!result.is_empty()).then_some(result)
}

fn damaged_child<'a>(parent: Node<'a>, kind: &str) -> Option<Node<'a>> {
    let mut cursor = parent.walk();
    let mut damaged = parent.children(&mut cursor).filter(Node::has_error);
    let child = damaged.next()?;
    (child.kind() == kind && damaged.next().is_none()).then_some(child)
}

fn single_name(parameters: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = parameters.walk();
    let mut items = parameters
        .named_children(&mut cursor)
        .filter(|n| n.kind() != "comment");
    let parameter = items.next()?;
    if items.next().is_some() || parameter.kind() != "parameter_declaration" {
        return None;
    }
    let mut cursor = parameter.walk();
    let mut names = parameter
        .children_by_field_name("name", &mut cursor)
        .filter(|n| n.kind() == "identifier");
    let name = names.next()?;
    names.next().is_none().then_some(name)
}
