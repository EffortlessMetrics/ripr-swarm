//! Syntax-only intent for changed Go expressions. Enclosing branches are
//! recorded as prerequisites, never as evidence of execution or observation.
use super::{
    GoAdapter,
    coordinates::{self, Coordinate, Site},
    imports::ProjectFile,
    parser,
    scope::{Enclosing, Kind, Owner, ScopeFacts},
    workspace,
};
use crate::analysis::{
    cancellation,
    go_package::{Ownership, selection::SelectionError},
};
use crate::config::GoBuildContext;
use crate::domain::{ProbeFamily, SourceCurrentness};
use std::{collections::BTreeMap, ops::Range, path::Path};
use tree_sitter::Node;

type Bytes = Range<usize>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Slot {
    /// Zero-based position after expanding grouped names.
    pub(super) index: usize,
    pub(super) declaration: Bytes,
    pub(super) name: Option<Bytes>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Branch {
    Case {
        switch: Bytes,
        clause: Bytes,
        label: Bytes,
        type_switch: bool,
    },
    Conditional {
        guard: Bytes,
        positive: bool,
    },
    Loop {
        statement: Bytes,
    },
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Observation {
    DistinguishPredicate {
        operator: Option<Bytes>,
        literal: Option<Bytes>,
    },
    CompareResult(Slot),
    // Syntax only, including a shadowed `nil`. The obligation is to check
    // the actual error slot. Neither spelling proves a runtime value.
    CheckError {
        slot: Slot,
        nil_spelling: bool,
    },
    DistinguishArm,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Fact {
    pub(super) coordinate: Coordinate,
    pub(super) required: Observation,
    pub(super) prerequisites: Vec<Branch>,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Reason {
    ResultShape,
    ResultType,
    SwitchArm,
    Closure,
    UnsupportedControl,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Report {
    pub(super) key: coordinates::Key,
    pub(super) facts: Vec<Fact>,
    pub(super) limited: Vec<(Bytes, Reason)>,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Error {
    Selection(SelectionError),
    Parser(parser::Limit),
    Coordinates(coordinates::Limit),
    Unavailable,
}

type Inspect = fn(
    &BTreeMap<String, Vec<u8>>,
    Option<&GoBuildContext>,
    &str,
    SourceCurrentness,
    &[Bytes],
) -> Result<Report, Error>;
const _: Inspect = inspect;

fn cancelled() -> bool {
    cancellation::checkpoint_typed().is_err()
}

/// The caller supplies exact edit ranges and the side that owns these
/// bytes. Build the complete inventory before selecting intersecting rows.
pub(super) fn inspect(
    files: &BTreeMap<String, Vec<u8>>,
    context: Option<&GoBuildContext>,
    path: &str,
    side: SourceCurrentness,
    edits: &[Bytes],
) -> Result<Report, Error> {
    if edits.len() > parser::MAX_REGIONS {
        return Err(Error::Parser(parser::Limit::Regions));
    }
    let snapshot =
        workspace::owner_project::inspect_snapshot(files, context).map_err(Error::Selection)?;
    let declarations = snapshot
        .files
        .get(Path::new(path))
        .and_then(|f| f.owners.as_ref())
        .and_then(|r| r.as_ref().ok())
        .ok_or(Error::Unavailable)?;
    let workspace::Selected { roles, packages } =
        workspace::select(files, context).map_err(Error::Selection)?;
    let Some(Ownership::Module(package)) = packages.sources.get(path).map(|f| &f.ownership) else {
        return Err(Error::Unavailable);
    };
    let source = files
        .get(path)
        .and_then(|b| std::str::from_utf8(b).ok())
        .ok_or(Error::Unavailable)?;
    let project = workspace::binding_project(&packages, &roles, files).map_err(Error::Selection)?;
    let tree = parser::bounded_tree(source, cancelled).map_err(Error::Parser)?;
    let root = tree.root_node();
    let imports = GoAdapter::imports_from_tree(
        path,
        Some(ProjectFile {
            file: path,
            captured_source: source,
            package,
            revision: &packages.currentness,
        }),
        source,
        root,
        |written| project.signature_target(package, written),
        cancelled,
    )
    .map_err(Error::Parser)?;
    let scopes = ScopeFacts::collect_from_tree(source, root, cancelled).map_err(Error::Parser)?;
    let resolve = |node: Node<'_>| match scopes.owner_at(node.byte_range(), |name| {
        project.enclosing(path, package, &imports, name)
    }) {
        Owner::Enclosing(Enclosing::Absent) => Resolution::Unshadowed,
        Owner::Declared(binding) if binding.kind == Kind::Result => {
            Resolution::Result(binding.declaration.clone())
        }
        _ => Resolution::Other,
    };
    let mut inventory = Inventory::default();
    for owner in &declarations.rows {
        let bytes = &owner.declaration.bytes;
        let decl = root
            .named_descendant_for_byte_range(bytes.start, bytes.end)
            .filter(|n| n.byte_range() == *bytes)
            .ok_or(Error::Unavailable)?;
        let body = decl.child_by_field_name("body").ok_or(Error::Unavailable)?;
        let results = signature(decl, source, &resolve);
        if results.len() > parser::MAX_REGIONS {
            return Err(Error::Parser(parser::Limit::Regions));
        }
        inventory.walk(body, source, &results, &resolve)?;
    }
    let sites = inventory
        .rows
        .iter()
        .map(|row| row.site.clone())
        .collect::<Vec<_>>();
    let index = coordinates::index(&snapshot, Path::new(path), source, side, &sites)
        .map_err(Error::Coordinates)?;
    let mut hits = std::collections::BTreeSet::new();
    for edit in edits {
        for row in index
            .intersecting(&index.key, edit.clone())
            .map_err(Error::Coordinates)?
        {
            // A range can be inside an expression but touch only an
            // intervening comment or whitespace. Require a real leaf token.
            let bytes = &row.site.bytes;
            let start = edit.start.max(bytes.start);
            let end = edit.end.min(bytes.end);
            let i = inventory.tokens.partition_point(|token| token.end <= start);
            if inventory
                .tokens
                .get(i)
                .is_some_and(|token| token.start < end)
            {
                hits.insert((bytes.start, bytes.end));
            }
        }
    }
    let touched = |span: &Bytes| {
        edits
            .iter()
            .any(|edit| edit.start < span.end && span.start < edit.end)
    };
    inventory.limited.retain(|(span, _)| touched(span));
    let mut facts = Vec::new();
    for coordinate in index.rows {
        let bytes = &coordinate.site.bytes;
        if !hits.contains(&(bytes.start, bytes.end)) {
            continue;
        }
        let i = inventory
            .rows
            .iter()
            .position(|row| row.site == coordinate.site)
            .ok_or(Error::Unavailable)?;
        let row = inventory.rows.swap_remove(i);
        if row.trigger.as_ref().is_some_and(|span| !touched(span)) {
            continue;
        }
        // A closure nested inside a return expression has its own signature.
        // Never reinterpret an edit inside it as an outer return value.
        if inventory.limited.iter().any(|(span, why)| {
            *why == Reason::Closure && bytes.start <= span.start && span.end <= bytes.end
        }) {
            continue;
        }
        facts.push(Fact {
            coordinate,
            required: row.required,
            prerequisites: row.prerequisites,
        });
    }
    Ok(Report {
        key: index.key,
        facts,
        limited: inventory.limited,
    })
}

enum Resolution {
    Unshadowed,
    Result(Bytes),
    Other,
}

enum ResultKind {
    Value,
    Error,
    Unknown,
}

fn signature(
    decl: Node<'_>,
    source: &str,
    resolve: &impl Fn(Node<'_>) -> Resolution,
) -> Vec<(Slot, ResultKind)> {
    let Some(result) = decl.child_by_field_name("result") else {
        return Vec::new();
    };
    let mut slots = Vec::new();
    let mut add = |param: Node<'_>, name: Option<Bytes>, ty: Node<'_>| {
        let kind = match ty.kind() {
            "type_identifier" => match (&source[ty.byte_range()], resolve(ty)) {
                ("error", Resolution::Unshadowed) => ResultKind::Error,
                (
                    "int" | "int8" | "int16" | "int32" | "int64" | "uint" | "uint8" | "uint16"
                    | "uint32" | "uint64" | "uintptr" | "byte" | "rune" | "bool" | "string"
                    | "float32" | "float64" | "complex64" | "complex128" | "any",
                    Resolution::Unshadowed,
                ) => ResultKind::Value,
                _ => ResultKind::Unknown,
            },
            "pointer_type" | "slice_type" | "array_type" | "map_type" | "channel_type"
            | "function_type" | "struct_type" => ResultKind::Value,
            _ => ResultKind::Unknown,
        };
        slots.push((
            Slot {
                index: slots.len(),
                name,
                declaration: param.byte_range(),
            },
            kind,
        ));
    };
    if result.kind() != "parameter_list" {
        add(result, None, result);
    } else {
        for param in children(result) {
            let Some(ty) = param.child_by_field_name("type") else {
                return Vec::new();
            };
            let mut cursor = param.walk();
            let mut names = param.children_by_field_name("name", &mut cursor).peekable();
            if names.peek().is_none() {
                add(param, None, ty);
            }
            for name in names {
                add(param, Some(name.byte_range()), ty);
            }
        }
    }
    slots
}

fn children(node: Node<'_>) -> Vec<Node<'_>> {
    node.named_children(&mut node.walk())
        .filter(|n| n.kind() != "comment")
        .collect()
}

fn previous(node: Node<'_>) -> Option<Node<'_>> {
    std::iter::successors(node.prev_named_sibling(), |n| n.prev_named_sibling())
        .find(|n| n.kind() != "comment")
}

struct Candidate {
    site: Site,
    trigger: Option<Bytes>,
    required: Observation,
    prerequisites: Vec<Branch>,
}

#[derive(Default)]
struct Inventory {
    rows: Vec<Candidate>,
    limited: Vec<(Bytes, Reason)>,
    active: Vec<(u32, Branch)>,
    tokens: Vec<Bytes>,
}

impl Inventory {
    fn check(&self) -> Result<(), Error> {
        if cancelled() {
            return Err(Error::Parser(parser::Limit::Cancelled));
        }
        if self.rows.len() + self.limited.len() > parser::MAX_REGIONS || self.active.len() > 64 {
            return Err(Error::Parser(parser::Limit::Regions));
        }
        Ok(())
    }

    fn add(
        &mut self,
        node: Node<'_>,
        family: ProbeFamily,
        role: &'static str,
        required: Observation,
        trigger: Option<Bytes>,
    ) -> Result<(), Error> {
        // The same expression in a different result slot changes which
        // observation is required, even when its source spelling is identical.
        let role = match &required {
            Observation::CompareResult(slot) | Observation::CheckError { slot, .. } => {
                format!("{role}_{}", slot.index)
            }
            _ => role.to_owned(),
        };
        self.rows.push(Candidate {
            site: Site {
                bytes: node.byte_range(),
                family,
                role,
            },
            trigger,
            required,
            prerequisites: self
                .active
                .iter()
                .map(|(_, branch)| branch.clone())
                .collect(),
        });
        self.check()
    }

    fn walk(
        &mut self,
        body: Node<'_>,
        source: &str,
        slots: &[(Slot, ResultKind)],
        resolve: &impl Fn(Node<'_>) -> Resolution,
    ) -> Result<(), Error> {
        let mut cursor = body.walk();
        loop {
            self.check()?;
            let node = cursor.node();
            let depth = cursor.depth();
            if node.child_count() == 0 && !node.is_extra() && node.kind() != "comment" {
                self.tokens.push(node.byte_range());
            }
            while self.active.last().is_some_and(|(d, _)| *d >= depth) {
                self.active.pop();
            }
            if let Some(parent) = node.parent().filter(|p| p.kind() == "if_statement")
                && let Some(guard) = parent.child_by_field_name("condition")
                && (parent.child_by_field_name("consequence") == Some(node)
                    || parent.child_by_field_name("alternative") == Some(node))
            {
                self.active.push((
                    depth,
                    Branch::Conditional {
                        guard: guard.byte_range(),
                        positive: parent.child_by_field_name("consequence") == Some(node),
                    },
                ));
            } else if let Some(parent) = node.parent().filter(|p| {
                p.kind() == "for_statement" && p.child_by_field_name("body") == Some(node)
            }) {
                self.active.push((
                    depth,
                    Branch::Loop {
                        statement: parent.byte_range(),
                    },
                ));
            }
            let mut descend = true;
            match node.kind() {
                "if_statement" | "for_clause" => {
                    if let Some(condition) = node.child_by_field_name("condition") {
                        self.predicate(condition, source)?;
                    }
                }
                "for_statement" => {
                    if let Some(condition) = children(node)
                        .first()
                        .filter(|n| !matches!(n.kind(), "for_clause" | "range_clause" | "block"))
                    {
                        self.predicate(*condition, source)?;
                    }
                }
                "return_statement" => self.returns(node, source, slots, resolve)?,
                "expression_case" | "type_case" | "default_case" => {
                    if let Some((label, branch)) = arm(node) {
                        self.active.push((depth, branch));
                        self.add(
                            label,
                            ProbeFamily::MatchArm,
                            if node.kind() == "type_case" {
                                "type_case"
                            } else {
                                "switch_case"
                            },
                            Observation::DistinguishArm,
                            None,
                        )?;
                    } else {
                        self.limited.push((node.byte_range(), Reason::SwitchArm));
                        descend = false;
                    }
                }
                "func_literal" | "select_statement" => {
                    self.limited.push((
                        node.byte_range(),
                        if node.kind() == "func_literal" {
                            Reason::Closure
                        } else {
                            Reason::UnsupportedControl
                        },
                    ));
                    descend = false;
                }
                "type_declaration" => descend = false,
                _ => {}
            }
            if descend && cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return self.check();
                }
            }
        }
    }

    fn predicate(&mut self, condition: Node<'_>, source: &str) -> Result<(), Error> {
        let mut pending = vec![(condition, Vec::<Branch>::new())];
        while let Some((node, conditions)) = pending.pop() {
            if conditions.len() > 64 {
                return Err(Error::Parser(parser::Limit::Regions));
            }
            self.check()?;
            if node.kind() == "parenthesized_expression" {
                pending.extend(
                    children(node)
                        .into_iter()
                        .map(|child| (child, conditions.clone())),
                );
                continue;
            }
            let op = node.child_by_field_name("operator");
            let logical = op.is_some_and(|op| matches!(&source[op.byte_range()], "&&" | "||"));
            let mut literal = None;
            if node.kind() == "binary_expression" {
                let operands = [
                    node.child_by_field_name("left"),
                    node.child_by_field_name("right"),
                ];
                if logical {
                    if let [Some(left), Some(right)] = operands {
                        let mut right_conditions = conditions.clone();
                        right_conditions.push(Branch::Conditional {
                            guard: left.byte_range(),
                            positive: op.is_some_and(|op| &source[op.byte_range()] == "&&"),
                        });
                        pending.push((right, right_conditions));
                        pending.push((left, conditions.clone()));
                    }
                } else if op.is_some_and(|op| {
                    matches!(
                        &source[op.byte_range()],
                        "==" | "!=" | "<" | ">" | "<=" | ">="
                    )
                }) {
                    let mut values = operands
                        .into_iter()
                        .flatten()
                        .filter(|n| n.kind() == "int_literal");
                    if let (Some(value), None) = (values.next(), values.next()) {
                        literal = Some(value.byte_range());
                    }
                }
            }
            let operator = op.map(|n| n.byte_range());
            let trigger = if logical { operator.clone() } else { None };
            self.add(
                node,
                ProbeFamily::Predicate,
                "condition",
                Observation::DistinguishPredicate { operator, literal },
                trigger,
            )?;
            if let Some(row) = self.rows.last_mut() {
                row.prerequisites.extend(conditions);
            }
        }
        Ok(())
    }

    fn returns(
        &mut self,
        node: Node<'_>,
        source: &str,
        slots: &[(Slot, ResultKind)],
        resolve: &impl Fn(Node<'_>) -> Resolution,
    ) -> Result<(), Error> {
        let mut positions = Vec::new();
        let mut shape = node.byte_range();
        let values = if let Some(list) = children(node).first() {
            positions.extend(0..slots.len());
            children(*list)
        } else if slots.is_empty() {
            return Ok(());
        } else if let Some(assign) = previous(node).filter(|n| n.kind() == "assignment_statement")
            && assign
                .child_by_field_name("operator")
                .is_some_and(|op| &source[op.byte_range()] == "=")
            && let (Some(left), Some(right)) = (
                assign.child_by_field_name("left"),
                assign.child_by_field_name("right"),
            )
        {
            shape.start = assign.start_byte();
            // A direct write to an actual named result immediately before a
            // naked return. A shadow, alias or earlier assignment is insufficient.
            for name in children(left) {
                let Resolution::Result(declaration) = resolve(name) else {
                    break;
                };
                let Some(i) = slots
                    .iter()
                    .position(|(slot, _)| slot.name.as_ref() == Some(&declaration))
                else {
                    break;
                };
                if positions.contains(&i) {
                    break;
                }
                positions.push(i);
            }
            if positions.len() != children(left).len() {
                positions.clear();
            }
            children(right)
        } else {
            Vec::new()
        };
        if values.is_empty() || values.len() != positions.len() {
            // In particular, a single call may supply multiple results.
            self.limited.push((shape, Reason::ResultShape));
            return Ok(());
        }
        for (value, index) in values.into_iter().zip(positions) {
            let (slot, kind) = &slots[index];
            match kind {
                ResultKind::Value => self.add(
                    value,
                    ProbeFamily::ReturnValue,
                    "result",
                    Observation::CompareResult(slot.clone()),
                    None,
                )?,
                ResultKind::Error => self.add(
                    value,
                    ProbeFamily::ErrorPath,
                    "error_result",
                    Observation::CheckError {
                        slot: slot.clone(),
                        nil_spelling: value.kind() == "nil",
                    },
                    None,
                )?,
                ResultKind::Unknown => self.limited.push((value.byte_range(), Reason::ResultType)),
            }
        }
        self.check()
    }
}

fn falls_through(case: Node<'_>) -> bool {
    children(case)
        .into_iter()
        .filter(|n| n.kind() == "statement_list")
        .any(|list| {
            children(list)
                .iter()
                .any(|n| n.kind() == "fallthrough_statement")
        })
}

fn arm(case: Node<'_>) -> Option<(Node<'_>, Branch)> {
    if falls_through(case) || previous(case).is_some_and(falls_through) {
        return None;
    }
    let type_switch = case.kind() == "type_case";
    let labels = if type_switch {
        case.children_by_field_name("type", &mut case.walk())
            .collect::<Vec<_>>()
    } else {
        children(case.child_by_field_name("value")?)
    };
    let [label] = labels.as_slice() else {
        return None;
    };
    if type_switch && !matches!(label.kind(), "type_identifier" | "pointer_type") {
        return None;
    }
    let colon = case.children(&mut case.walk()).find(|n| n.kind() == ":")?;
    Some((
        *label,
        Branch::Case {
            switch: case.parent()?.byte_range(),
            clause: case.start_byte()..colon.end_byte(),
            label: label.byte_range(),
            type_switch,
        },
    ))
}

#[cfg(test)]
#[path = "behavior_tests.rs"]
mod tests;
