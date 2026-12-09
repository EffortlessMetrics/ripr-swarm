use std::collections::BTreeSet;
use tree_sitter::Node;

use super::{Binding, Block, Kind, ScopeFacts, parser::Limit};

pub(super) fn collect<'s>(
    source: &'s str,
    root: Node<'_>,
    cancelled: impl Fn() -> bool,
) -> Result<ScopeFacts<'s>, Limit> {
    let mut collector = Collector {
        facts: ScopeFacts {
            source,
            blocks: vec![Block {
                span: 0..source.len(),
                ..Block::default()
            }],
            damage: Vec::new(),
            damaged_callbacks: Default::default(),
            ambiguous_keys: BTreeSet::new(),
            incomplete_package: false,
            uses: BTreeSet::new(),
        },
        definitions: BTreeSet::new(),
    };
    let mut package_seen = false;
    let mut pending = vec![(root, 0)];
    while let Some((node, parent)) = pending.pop() {
        if cancelled() {
            return Err(Limit::Cancelled);
        }
        if node.parent().is_some_and(|p| p.kind() == "source_file") {
            // The Go grammar also accepts stand-alone statement snippets.
            // In a file, only declarations after the package clause are admissible.
            let legal_item = match node.kind() {
                "comment" => true,
                "package_clause" => !package_seen,
                "import_declaration"
                | "function_declaration"
                | "method_declaration"
                | "type_declaration"
                | "var_declaration"
                | "const_declaration" => package_seen,
                _ => false,
            };
            package_seen |= node.kind() == "package_clause" && !node.has_error();
            if legal_item
                && node.has_error()
                && let Some(callbacks) = super::super::parser::damaged_test_callbacks(node, source)
            {
                collector
                    .facts
                    .damaged_callbacks
                    .insert(node.start_byte(), callbacks);
            } else if !legal_item || node.has_error() {
                collector.damaged_item(node);
                if !legal_item {
                    collector.facts.incomplete_package = true;
                }
                if collector.facts.damage.len() > super::parser::MAX_REGIONS {
                    return Err(Limit::Regions);
                }
                continue;
            }
        } else if node.kind() == "func_literal" && node.has_error() {
            // Only a top-level function with isolated, independently scoped
            // callback bodies reaches this branch. Never inspect its damaged closure.
            collector.facts.damage.push(node.byte_range());
            if collector.facts.damage.len() > super::parser::MAX_REGIONS {
                return Err(Limit::Regions);
            }
            continue;
        }
        let block = collector.visit(node, parent);
        if matches!(
            node.kind(),
            "import_declaration" | "package_clause" | "comment"
        ) {
            continue;
        }
        let start = pending.len();
        pending.extend(
            node.children(&mut node.walk())
                .filter(|child| child.is_named() || child.is_missing())
                .map(|child| (child, block)),
        );
        pending[start..].reverse();
    }
    collector.facts.incomplete_package |= !package_seen;
    collector
        .facts
        .uses
        .retain(|span| !collector.definitions.contains(span));
    Ok(collector.facts)
}

struct Collector<'s> {
    facts: ScopeFacts<'s>,
    definitions: BTreeSet<(usize, usize)>,
}

impl Collector<'_> {
    fn block(&mut self, node: Node<'_>, parent: usize) -> usize {
        let id = self.facts.blocks.len();
        self.facts.blocks[parent].children.push(id);
        self.facts.blocks.push(Block {
            span: node.byte_range(),
            parent: Some(parent),
            ..Block::default()
        });
        id
    }

    fn bind(&mut self, name: Node<'_>, scope: usize, kind: Kind, visible_from: usize) {
        let spelling = &self.facts.source[name.byte_range()];
        if spelling == "_" || (scope == 0 && kind == Kind::Function && spelling == "init") {
            self.definitions
                .insert((name.start_byte(), name.end_byte()));
            return;
        }
        let block = &mut self.facts.blocks[scope];
        let bindings = block.declarations.entry(spelling).or_default();
        if kind == Kind::Short && !bindings.is_empty() {
            return;
        }
        self.definitions
            .insert((name.start_byte(), name.end_byte()));
        bindings.push(Binding {
            kind,
            declaration: name.byte_range(),
            block: block.span.clone(),
            visible_from,
        });
    }

    fn names(&mut self, spec: Node<'_>, scope: usize, kind: Kind, start: usize) {
        for name in spec
            .children_by_field_name("name", &mut spec.walk())
            .filter(|n| n.is_named() && n.kind() != "comment")
        {
            self.bind(name, scope, kind, start);
        }
    }

    fn damaged_item(&mut self, node: Node<'_>) {
        self.facts.damage.push(node.byte_range());
        // An isolated error inside a function body cannot introduce a package binding.
        if super::super::parser::damage_in_body(node) {
            if node.kind() == "function_declaration" {
                self.names(node, 0, Kind::Function, 0);
            }
        } else {
            self.facts.incomplete_package = true;
        }
    }

    fn visit(&mut self, node: Node<'_>, parent: usize) -> usize {
        let mut scope = parent;
        match node.kind() {
            "function_declaration" | "method_declaration" | "func_literal" => {
                if node.kind() == "function_declaration" {
                    self.names(node, parent, Kind::Function, 0);
                }
                scope = self.block(node, parent);
                self.generics(node, scope);
            }
            "block" => {
                scope = self.block(node, parent);
                if let Some(func) = node.parent().filter(|p| {
                    matches!(
                        p.kind(),
                        "function_declaration" | "method_declaration" | "func_literal"
                    )
                }) {
                    for (field, kind) in [
                        ("receiver", Kind::Receiver),
                        ("parameters", Kind::Parameter),
                        ("result", Kind::Result),
                    ] {
                        if let Some(list) = func
                            .child_by_field_name(field)
                            .filter(|n| n.kind() == "parameter_list")
                        {
                            for param in list.named_children(&mut list.walk()) {
                                self.names(param, scope, kind, node.start_byte());
                            }
                        }
                    }
                }
            }
            "if_statement"
            | "for_statement"
            | "type_switch_statement"
            | "expression_switch_statement"
            | "expression_case"
            | "communication_case"
            | "type_case"
            | "default_case" => {
                scope = self.block(node, parent);
                // Each clause gets its own variable after the case colon.
                if let Some(alias) = node
                    .parent()
                    .filter(|p| p.kind() == "type_switch_statement")
                    .and_then(|p| p.child_by_field_name("alias"))
                    && let Some(colon) = node.children(&mut node.walk()).find(|n| n.kind() == ":")
                {
                    self.left_names(alias, scope, Kind::TypeSwitch, colon.end_byte());
                }
            }
            "type_spec" | "type_alias" => {
                if let Some(name) = node.child_by_field_name("name") {
                    self.bind(
                        name,
                        parent,
                        Kind::Type,
                        if parent == 0 { 0 } else { name.start_byte() },
                    );
                }
                if node.child_by_field_name("type_parameters").is_some() {
                    scope = self.block(node, parent);
                    self.generics(node, scope);
                }
            }
            "var_spec" | "const_spec" => {
                let kind = if node.kind() == "var_spec" {
                    Kind::Var
                } else {
                    Kind::Const
                };
                self.names(
                    node,
                    parent,
                    kind,
                    if parent == 0 { 0 } else { node.end_byte() },
                );
            }
            "short_var_declaration" | "range_clause" | "receive_statement" => {
                if node.children(&mut node.walk()).any(|n| n.kind() == ":=")
                    && let Some(left) = node.child_by_field_name("left")
                {
                    let kind = match node.kind() {
                        "range_clause" => Kind::Range,
                        "receive_statement" => Kind::Receive,
                        _ => Kind::Short,
                    };
                    self.left_names(left, parent, kind, node.end_byte());
                }
            }
            "keyed_element" => self.composite_key(node),
            "parameter_declaration" | "variadic_parameter_declaration" => {
                // Includes names on function types and interface method signatures.
                for name in node.children_by_field_name("name", &mut node.walk()) {
                    self.definitions
                        .insert((name.start_byte(), name.end_byte()));
                }
            }
            "identifier" | "type_identifier" | "package_identifier"
                if self.facts.source.get(node.byte_range()) != Some("_")
                    && !nonlexical_name(node) =>
            {
                self.facts.uses.insert((node.start_byte(), node.end_byte()));
            }
            _ => {}
        }
        scope
    }

    fn composite_key(&mut self, element: Node<'_>) {
        let Some(key) = element.child_by_field_name("key") else {
            return;
        };
        let Some(name) = key
            .named_children(&mut key.walk())
            .find(|n| n.kind() == "identifier")
        else {
            return;
        };
        let ty = element
            .parent()
            .and_then(|body| body.parent())
            .and_then(|literal| literal.child_by_field_name("type"));
        let span = (name.start_byte(), name.end_byte());
        match ty.map(|ty| ty.kind()) {
            Some("struct_type") => {
                self.definitions.insert(span);
            }
            Some("array_type" | "implicit_length_array_type" | "slice_type" | "map_type") => {}
            _ => {
                self.facts.ambiguous_keys.insert(span);
            }
        }
    }

    fn left_names(&mut self, left: Node<'_>, scope: usize, kind: Kind, start: usize) {
        for name in left
            .named_children(&mut left.walk())
            .filter(|n| n.kind() == "identifier")
        {
            self.bind(name, scope, kind, start);
        }
    }

    fn generics(&mut self, owner: Node<'_>, scope: usize) {
        let Some(name) = owner.child_by_field_name("name") else {
            return;
        };
        if let Some(list) = owner.child_by_field_name("type_parameters") {
            for param in list.named_children(&mut list.walk()) {
                self.names(param, scope, Kind::TypeParameter, name.end_byte());
            }
        }
        let Some(receiver) = owner.child_by_field_name("receiver") else {
            return;
        };
        for param in receiver.named_children(&mut receiver.walk()) {
            let Some(mut ty) = param.child_by_field_name("type") else {
                continue;
            };
            while matches!(ty.kind(), "pointer_type" | "parenthesized_type") {
                let Some(inner) = ty
                    .named_children(&mut ty.walk())
                    .find(|n| n.kind() != "comment")
                else {
                    break;
                };
                ty = inner;
            }
            if let Some(args) = ty.child_by_field_name("type_arguments") {
                for elem in args.named_children(&mut args.walk()) {
                    if let Some(arg) = elem
                        .named_children(&mut elem.walk())
                        .find(|n| n.kind() == "type_identifier")
                    {
                        self.bind(arg, scope, Kind::TypeParameter, name.end_byte());
                    }
                }
            }
        }
    }
}

fn nonlexical_name(node: Node<'_>) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    parent.kind() == "qualified_type" && parent.child_by_field_name("name") == Some(node)
}
