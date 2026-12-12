//! Production declarations only. A named receiver is written syntax, not a
//! claim about its method set or a call's eventual implementation.
use super::parser;
use ripr_contract::cache_integrity::semantic_digest_for_bytes;
use std::{collections::BTreeMap, fmt, ops::Range, sync::Arc};
use tree_sitter::Node;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

pub(super) const SCHEMA: &str = "go-owners/1:tree-sitter/0.27.1:go-grammar/0.25.0";

/// Share long package paths and file discriminators across declarations.
#[derive(Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct Id {
    package: Arc<str>,
    pub(super) path: String,
    pub(super) file: Option<Arc<str>>,
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}::{}", self.package, self.path)?;
        if let Some(file) = &self.file {
            write!(f, "@{file}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Kind {
    Function {
        init_ordinal: Option<usize>,
    },
    Method {
        receiver: Range<usize>,
        base: Range<usize>,
        pointer: bool,
    },
}

/// Half-open UTF-8 bytes with one-based physical line and byte column.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Span {
    pub(super) bytes: Range<usize>,
    pub(super) line: usize,
    pub(super) column: usize,
}

impl From<Node<'_>> for Span {
    fn from(node: Node<'_>) -> Self {
        let point = node.start_position();
        Self {
            bytes: node.byte_range(),
            line: point.row + 1,
            column: point.column + 1,
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Fact {
    pub(super) id: Id,
    pub(super) kind: Kind,
    pub(super) name: Range<usize>,
    pub(super) exported: bool,
    pub(super) parameters: Vec<Range<usize>>,
    pub(super) declaration: Span,
    pub(super) body: Span,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Limit {
    Damaged,
    InterfaceMethod,
    Bodyless,
    UnsupportedDeclaration,
    Duplicate,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct FileOwners {
    pub(super) source_digest: String,
    pub(super) rows: Vec<Fact>,
    pub(super) limits: Vec<(Limit, Range<usize>)>,
}

pub(super) fn collect(
    source: &str,
    package: Arc<str>,
    cancelled: impl Fn() -> bool,
) -> Result<FileOwners, parser::Limit> {
    let tree = parser::bounded_tree(source, &cancelled)?;
    let mut rows = Vec::new();
    let mut limits = Vec::new();
    let mut init = 0;
    let mut cursor = tree.walk();
    'walk: loop {
        if cancelled() {
            return Err(parser::Limit::Cancelled);
        }
        let node = cursor.node();
        let top = cursor.depth() == 1;
        match node.kind() {
            "function_declaration" | "method_declaration" if top => {
                match declaration(source, node, package.clone(), &mut init) {
                    Ok(fact) => rows.push(fact),
                    Err(limit) => limits.push((limit, node.byte_range())),
                }
            }
            "method_elem" => limits.push((Limit::InterfaceMethod, node.byte_range())),
            _ if top && node.has_error() => limits.push((Limit::Damaged, node.byte_range())),
            // Inspect interface specifications but never descend into a
            // function body, statement, field initializer or function literal.
            _ if (!top || node.kind() == "type_declaration") && cursor.goto_first_child() => {
                continue;
            }
            _ => {}
        }
        if rows.len() + limits.len() > parser::MAX_REGIONS {
            return Err(parser::Limit::Regions);
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    let mut paths = BTreeMap::new();
    for row in &rows {
        paths
            .entry(row.id.path.clone())
            .and_modify(|duplicate| *duplicate = true)
            .or_insert(false);
    }
    rows.retain(|row| {
        if paths.get(&row.id.path) == Some(&true) {
            limits.push((Limit::Duplicate, row.declaration.bytes.clone()));
            return false;
        }
        true
    });
    Ok(FileOwners {
        source_digest: semantic_digest_for_bytes(SCHEMA, source.as_bytes()),
        rows,
        limits,
    })
}

fn declaration(
    source: &str,
    node: Node<'_>,
    package: Arc<str>,
    init: &mut usize,
) -> Result<Fact, Limit> {
    let name = node.child_by_field_name("name").ok_or(Limit::Damaged)?;
    let spelling = &source[name.byte_range()];
    let initializer = node.kind() == "function_declaration" && spelling == "init";
    // A damaged but recognizable init still occupies its ordinal.
    if initializer {
        *init += 1;
    }
    if node.has_error() || node.is_missing() {
        return Err(Limit::Damaged);
    }
    let body = node.child_by_field_name("body").ok_or(Limit::Bodyless)?;
    if spelling == "_" {
        return Err(Limit::UnsupportedDeclaration);
    }
    let mut parameters = Vec::new();
    let (kind, path) = if node.kind() == "method_declaration" {
        let receiver = node.child_by_field_name("receiver").ok_or(Limit::Damaged)?;
        let (base, pointer) =
            receiver_type(receiver, &mut parameters).ok_or(Limit::UnsupportedDeclaration)?;
        let ty = &source[base.clone()];
        if ty == "_" {
            return Err(Limit::UnsupportedDeclaration);
        }
        let path = format!("{ty}{}.{spelling}", arity(parameters.len()));
        (
            Kind::Method {
                receiver: receiver.byte_range(),
                base,
                pointer,
            },
            path,
        )
    } else {
        if let Some(list) = node.child_by_field_name("type_parameters") {
            for param in list.named_children(&mut list.walk()) {
                parameters.extend(
                    param
                        .children_by_field_name("name", &mut param.walk())
                        .map(|n| n.byte_range()),
                );
            }
        }
        let path = if initializer {
            if !parameters.is_empty()
                || node.child_by_field_name("result").is_some()
                || node.child_by_field_name("parameters").is_none_or(|list| {
                    list.named_children(&mut list.walk())
                        .any(|n| n.kind() != "comment")
                })
            {
                return Err(Limit::UnsupportedDeclaration);
            }
            format!("init#{init}")
        } else {
            format!("{spelling}{}", arity(parameters.len()))
        };
        (
            Kind::Function {
                init_ordinal: initializer.then_some(*init),
            },
            path,
        )
    };
    Ok(Fact {
        id: Id {
            package,
            path,
            file: None,
        },
        kind,
        name: name.byte_range(),
        exported: spelling
            .chars()
            .next()
            .is_some_and(|c| c.general_category() == GeneralCategory::UppercaseLetter),
        parameters,
        declaration: node.into(),
        body: body.into(),
    })
}

fn arity(count: usize) -> String {
    if count == 0 {
        String::new()
    } else {
        format!("[#{count}]")
    }
}

fn only_child(node: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = node.walk();
    let mut children = node
        .named_children(&mut cursor)
        .filter(|n| n.kind() != "comment");
    let child = children.next()?;
    children.next().is_none().then_some(child)
}

fn receiver_type(
    receiver: Node<'_>,
    parameters: &mut Vec<Range<usize>>,
) -> Option<(Range<usize>, bool)> {
    let parameter = only_child(receiver)?;
    if parameter.kind() != "parameter_declaration"
        || parameter
            .children_by_field_name("name", &mut parameter.walk())
            .count()
            > 1
    {
        return None;
    }
    let mut ty = parameter.child_by_field_name("type")?;
    let mut pointer = false;
    loop {
        match ty.kind() {
            "pointer_type" if !pointer => pointer = true,
            "parenthesized_type" => {}
            _ => break,
        }
        ty = only_child(ty)?;
    }
    if ty.kind() == "generic_type" {
        let arguments = ty.child_by_field_name("type_arguments")?;
        for elem in arguments
            .named_children(&mut arguments.walk())
            .filter(|n| n.kind() != "comment")
        {
            let arg = only_child(elem)?;
            if arg.kind() != "type_identifier" {
                return None;
            }
            parameters.push(arg.byte_range());
        }
        ty = ty.child_by_field_name("type")?;
    }
    (ty.kind() == "type_identifier").then(|| (ty.byte_range(), pointer))
}
