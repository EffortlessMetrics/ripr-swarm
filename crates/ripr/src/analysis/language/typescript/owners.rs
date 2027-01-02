//! Owner extraction for the TypeScript preview adapter.

mod assigned_names;
mod default_object;
mod gate_exempt;
mod inner_names;
mod sentence_ranges;
mod whole_export_value;

use super::*;
use oxc_ast::ast::{
    Argument, AssignmentOperator, AssignmentTarget, PropertyKind, StaticMemberExpression,
};

mod own_name_export;
mod whole_export_const;

mod named_default_class;
pub(crate) use named_default_class::class_exported_as_default_too;

#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "unit-test extraction surface; production parses through owners_from_program since #10071"
    )
)]
pub(crate) fn extract_owners(file: &Path, source: &str) -> Vec<TypeScriptOwner> {
    // Parse (and walk) on the dedicated large-stack worker behind the
    // nesting budget (#4101): a refused source or a failed worker yields no
    // owners, exactly like the previous parse-error path, while the oxc
    // recursion no longer runs on the caller's small stack.
    let Ok(owners) = parse_on_worker(file, source, |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() {
            return Vec::new();
        }
        owners_from_program(&ret.program, file, source).0
    }) else {
        return Vec::new();
    };
    owners
}

/// Owners from an already-parsed program (#10071): the post-parse half of
/// [`extract_owners`], so the combined per-file facts cache can derive
/// owners, export facts, and phase-2 facts from ONE parse. Builds its own
/// line index from `source`; behavior is identical to the dedicated
/// extraction. The second value is the module's outbound imported-binding
/// calls (#13592), derived from the same module graph as the entries.
/// The export slot of a bare `module.exports = <function>` owner; no
/// property name can spell it.
const WHOLE_MODULE_SLOT: &str = "\0module.exports";

pub(crate) fn owners_from_program(
    program: &oxc_ast::ast::Program<'_>,
    file: &Path,
    source: &str,
) -> (Vec<TypeScriptOwner>, Vec<OutboundImportCall>) {
    let imports = extract_imports_from_statements(&program.body);
    let file_imports: Shared<TypeScriptImport> = imports.into();
    // One line index per source; every owner line below is a binary
    // search against it rather than a rescan from byte 0.
    let source = &SourceText::new(source);
    // `(owner, CommonJS export slot it is assigned to, assignment)`, in
    // source order. An assignment is `(statement index, value position)`:
    // every member of one inline `exports.Cart = class ...` is the one value
    // `(index, 0)`, while each entry of `module.exports = { f, f }` is its own
    // value, so a duplicated object key still reads as two assignments.
    let mut owners = Vec::new();
    let replaced = super::overwritten_methods::top_level_replaced_members(&program.body);
    let prototype_writes = source_prototype_member_writes(program);
    let es_module = super::arrow_fields::is_es_module(&program.body);
    for (index, stmt) in program.body.iter().enumerate() {
        let named_class = commonjs_named_class_export(stmt).map(|(property, _)| property);
        let commonjs = matches!(stmt, Statement::ExpressionStatement(_));
        let declared_class = super::overwritten_methods::declared_class_name(stmt);
        owners.extend(
            owners_from_statement(stmt, file, source, &file_imports)
                .into_iter()
                .chain(
                    es_module
                        .then(|| super::arrow_fields::owners(stmt, file, source, &file_imports))
                        .into_iter()
                        .flatten(),
                )
                .map(|mut owner| {
                    mark_replaced_by_assignment(&mut owner, declared_class, &replaced);
                    mark_prototype_written(&mut owner, &prototype_writes);
                    owner
                })
                .enumerate()
                // Members of an inline `module.exports = class ...` are not
                // export names: two accessors or overloads sharing a name
                // must not read as a reassigned export. Members of an inline
                // `exports.Cart = class ...` share the one slot `Cart`.
                .map(|(position, owner)| {
                    let slot = match named_class {
                        Some(property) => Some(property.to_string()),
                        // A bare `module.exports = function NAME` is the
                        // whole-module slot, never the property `NAME`: a
                        // property written on it (`module.exports.NAME = ...`)
                        // leaves it live. `\0` keeps it apart from any
                        // property name; `bare_default_count` handles a
                        // repeated whole-module assignment.
                        None if commonjs && owner.exported_as_default => {
                            Some(WHOLE_MODULE_SLOT.to_string())
                        }
                        None if commonjs && !owner.class_default_export => Some(owner.name.clone()),
                        None => None,
                    };
                    let value = if named_class.is_some() { 0 } else { position };
                    (owner, slot, (index, value))
                }),
        );
    }
    mark_rebound_declarations(&program.body, source.text(), &mut owners);
    let mut owners = without_reassigned_commonjs_exports(&program.body, owners);
    // `Ctor.prototype.name = function ...` instance methods (#17565).
    owners.extend(super::prototype_methods::prototype_method_owners(
        program,
        file,
        source,
        &file_imports,
    ));
    mark_default_exported_bindings(&program.body, &mut owners);
    mark_commonjs_default_binding(program, &mut owners);
    mark_exported_object_members(&program.body, &mut owners);
    // #7507: a `let`/function owner rebound before its `export default`
    // carries dead code at the declaration site — drop it so no finding
    // can credit a test with observing it.
    // #7812: keep the original owner when `export default ident`
    // snapshots the binding before that reassignment.
    owners = without_reassigned_esm_bindings(&program.body, owners);
    let entry_imports = extract_imports_for_test_file(&program.body);
    let (entries, mut outbound, value_names) =
        module_entries_and_outbound(&program.body, source, &entry_imports);
    // Namespace members are qualified by their runtime export. Run the
    // existing module graph on the namespace block to resolve its imported
    // helper calls with the usual shadow, replacement and closure checks.
    for namespace in namespace_functions::exported_namespaces(&program.body).into_values() {
        if !entry_imports.is_empty() {
            let (_, calls, _) =
                module_entries_and_outbound(&namespace.block.body, source, &entry_imports);
            for mut call in calls {
                call.receiver = Some(TypeScriptImportReceiver::Namespace);
                for entry in &mut call.entries {
                    entry.name = format!("{}.{}", namespace.name, entry.name);
                }
                outbound.push(call);
            }
        }
        for function in namespace.functions {
            if let Some(id) = &function.id {
                let name = format!("{}.{}", namespace.name, id.name);
                owners.push(owner_from_function(
                    file,
                    source,
                    &name,
                    function,
                    OwnerKind::Function,
                    false,
                    &file_imports,
                ));
            }
        }
    }
    // A CommonJS whole-export entry (#16369) stands for the function the
    // owner side proved is the whole export; any other is dropped.
    let whole_exports: std::collections::BTreeSet<String> = owners
        .iter()
        .filter(|owner| {
            owner.commonjs_default_export
                && owner.class_name.is_none()
                && matches!(
                    owner.owner_kind,
                    OwnerKind::Function | OwnerKind::ArrowFunction
                )
        })
        .map(|owner| owner.name.clone())
        .collect();
    // The same holds for the entries of its calls into other modules (#20609).
    for call in &mut outbound {
        call.entries
            .retain(|entry| !entry.commonjs_whole || whole_exports.contains(&entry.name));
    }
    outbound.retain(|call| !call.entries.is_empty());
    let entries: std::collections::BTreeMap<String, Vec<TypeScriptModuleEntry>> = entries
        .into_iter()
        .map(|(name, owner_entries)| {
            let kept = owner_entries
                .into_iter()
                .filter(|entry| !entry.commonjs_whole || whole_exports.contains(&entry.name))
                .collect::<Vec<_>>();
            (name, kept)
        })
        .filter(|(_, owner_entries)| !owner_entries.is_empty())
        .collect();
    for owner in &mut owners {
        // A `ModuleFunction` owner is a non-callable `const` initializer. A
        // followable read-only value node (#13592 B2) keeps its reader
        // entries as they are; any other (a call-built constant) reads every
        // entry as a closure entry.
        if owner.class_name.is_none()
            && let Some(owner_entries) = entries.get(&owner.name)
        {
            owner.module_entries = if owner.owner_kind == OwnerKind::ModuleFunction
                && !value_names.contains(&owner.name)
            {
                // A call-built constant runs its callbacks when the value is
                // invoked, which the graph does not model (#13592): even a
                // bare call of it (`Rule(s)`) reaches its initializer's code
                // only as a closure does, so every entry reads as one.
                owner_entries
                    .iter()
                    .map(|entry| TypeScriptModuleEntry {
                        closure: true,
                        ..entry.clone()
                    })
                    .collect()
            } else {
                owner_entries.clone()
            };
        }
    }
    let instance_fields = class_instance_field_names(program);
    let repeated_names = repeated_class_names(program);
    outbound.extend(static_method_imports::outbound(
        program,
        source,
        &owners,
        &entry_imports,
        &repeated_names,
    ));
    let arrow_fields = super::arrow_fields::field_names(&program.body);
    assign_class_entries(
        &mut owners,
        &instance_fields,
        &repeated_names,
        &arrow_fields,
    );
    // A method of a module-private class an exported entry constructs
    // (`Class.method` graph node, #15928) also carries those entries.
    for owner in &mut owners {
        if owner.owner_kind == OwnerKind::Method
            && owner.method_kind == TypeScriptMethodKind::Ordinary
            && let Some(class_name) = owner.class_name.as_ref()
            && !repeated_names.contains(class_name)
            && let Some(owner_entries) = entries.get(&format!("{class_name}.{}", owner.name))
        {
            owner.module_entries.extend(owner_entries.iter().cloned());
            owner.module_entries.sort();
        }
    }
    assign_instance_factories(
        program,
        source,
        &mut owners,
        &instance_fields,
        &repeated_names,
    );
    assign_decorated_entries(program, source, &mut owners);
    reshare_owner_imports(&mut owners);
    (owners, outbound)
}

pub(crate) fn owners_from_statement(
    stmt: &Statement<'_>,
    file: &Path,
    source: &SourceText<'_>,
    imports: &Shared<TypeScriptImport>,
) -> Vec<TypeScriptOwner> {
    if let Statement::FunctionDeclaration(func) = stmt
        && let Some(id) = &func.id
    {
        return vec![owner_from_function(
            file,
            source,
            id.name.as_str(),
            func,
            function_owner_kind(
                file,
                source,
                id.name.as_str(),
                func.span.start,
                func.span.end,
            ),
            false,
            imports,
        )];
    }
    if let Statement::ExportNamedDeclaration(export) = stmt
        && let Some(decl) = export.declaration.as_ref()
    {
        return owners_from_declaration(decl, file, source, imports);
    }
    if let Statement::ExportDefaultDeclaration(export) = stmt {
        return owners_from_default_export(&export.declaration, file, source, imports);
    }
    if let Statement::ExpressionStatement(expression) = stmt {
        return owners_from_commonjs_export(&expression.expression, file, source, imports);
    }
    owners_from_statement_declaration(stmt, file, source, imports)
}

/// Owners carved from a top-level CommonJS assignment export (#4545):
///
/// - `exports.NAME = function ... / arrow` and
///   `module.exports.NAME = function ... / arrow` yield an owner named by the
///   static property `NAME`;
/// - `module.exports = function NAME(...) ... / arrow` yields the module's
///   default-export owner (named by the function id, else `default`), the
///   CommonJS mirror of `export default function`;
/// - `module.exports = { NAME() {}, NAME: function () {}, NAME: () => ... }`
///   yields one owner per static-identifier key whose value is a function.
///
/// Anything else — a non-function value, a computed or string-literal
/// property, a compound operator, a chained assignment, a getter/setter or
/// spread entry — yields no owner (fail-closed: no invented owner).
fn owners_from_commonjs_export(
    expression: &Expression<'_>,
    file: &Path,
    source: &SourceText<'_>,
    imports: &Shared<TypeScriptImport>,
) -> Vec<TypeScriptOwner> {
    let Expression::AssignmentExpression(assign) = expression else {
        return Vec::new();
    };
    if assign.operator != AssignmentOperator::Assign {
        return Vec::new();
    }
    let AssignmentTarget::StaticMemberExpression(target) = &assign.left else {
        return Vec::new();
    };
    let property = target.property.name.as_str();
    let named_export_object = match &target.object {
        // `exports.NAME = ...`
        Expression::Identifier(object) => object.name == "exports",
        // `module.exports.NAME = ...`
        Expression::StaticMemberExpression(object) => is_module_exports(object),
        _ => false,
    };
    if named_export_object {
        // `exports.Cart = class { ... }` / `module.exports.Cart = class ...`:
        // the class is reachable only as the export property `Cart`, the
        // inline twin of `class Cart {}` followed by `exports.Cart = Cart;`.
        // A class expression's own name binds only inside its body, so the
        // members carry the property name (RIPR-SPEC-0243 rule 27).
        if let Expression::ClassExpression(class) = assign.right.get_inner_expression() {
            let mut owners = owners_from_class(class, file, source, imports);
            for owner in &mut owners {
                owner.class_name = Some(property.to_string());
            }
            return owners;
        }
        return commonjs_function_owner(
            &assign.right,
            property,
            assign.span.start,
            file,
            source,
            imports,
        )
        .into_iter()
        .collect();
    }
    if !is_module_exports(target) {
        return Vec::new();
    }
    // `module.exports = ...`
    match &assign.right {
        Expression::FunctionExpression(func) => {
            let name = func
                .id
                .as_ref()
                .map(|id| id.name.as_str())
                .unwrap_or("default");
            commonjs_function_owner(
                &assign.right,
                name,
                assign.span.start,
                file,
                source,
                imports,
            )
            .map(|mut owner| {
                owner.exported_as_default = true;
                owner.commonjs_default_export = true;
                owner.commonjs_whole_function = true;
                vec![owner]
            })
            .unwrap_or_default()
        }
        Expression::ArrowFunctionExpression(_) => commonjs_function_owner(
            &assign.right,
            "default",
            assign.span.start,
            file,
            source,
            imports,
        )
        .map(|mut owner| {
            owner.exported_as_default = true;
            owner.commonjs_default_export = true;
            owner.commonjs_whole_function = true;
            vec![owner]
        })
        .unwrap_or_default(),
        // `module.exports = class Cart { ... }`: the class itself is the
        // whole export, the inline twin of `class Cart {}` followed by
        // `module.exports = Cart;` (#15092). Its members carry both markers;
        // the file-level gate in `mark_commonjs_default_binding` clears them
        // when the export is not provably this class.
        Expression::ClassExpression(class) => {
            let mut owners = owners_from_class(class, file, source, imports);
            name_anonymous_default_class(class, &mut owners);
            for owner in &mut owners {
                owner.class_default_export = true;
                owner.commonjs_default_export = true;
            }
            owners
        }
        Expression::ObjectExpression(object) => object
            .properties
            .iter()
            .filter_map(|property| {
                let ObjectPropertyKind::ObjectProperty(property) = property else {
                    return None;
                };
                if property.computed || property.kind != PropertyKind::Init {
                    return None;
                }
                let name = property_key_name(&property.key)?;
                commonjs_function_owner(
                    &property.value,
                    &name,
                    property.span.start,
                    file,
                    source,
                    imports,
                )
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// A top-level `function N` / `const N = ...` declaration whose export name
/// `N` the module binds to another value (#17992): a named import or
/// namespace member `N` reads that value, never the declaration, so the
/// owner is marked unreachable by its own name (the same marker the #16366
/// sibling rule uses). Only plain declarations qualify: an inline CommonJS
/// export owner is the slot's value itself, and an `export function N`
/// cannot share its name with another export.
fn mark_rebound_declarations(
    body: &[Statement<'_>],
    source: &str,
    owners: &mut [(TypeScriptOwner, Option<String>, (usize, usize))],
) {
    if !owners
        .iter()
        .any(|(owner, slot, _)| slot.is_none() && owner.class_name.is_none())
    {
        return;
    }
    let rebound = super::rebound_export_names::module_rebound_exports(body);
    if rebound.slots.is_empty() {
        return;
    }
    let mut masked = None;
    for (owner, own_slot, (statement, _)) in owners.iter_mut() {
        // `exports.total = function ..` is the value of the slot `total`,
        // unless the file can write the slot again.
        let own = own_slot
            .as_deref()
            .filter(|slot| rebound.slots.contains(*slot))
            .filter(|slot| {
                let code = masked.get_or_insert_with(|| ts_mask_literals_and_comments(source));
                super::rebound_export_names::slot_is_written_once(
                    body, *statement, source, code, slot,
                )
            });
        let others = rebound
            .slots
            .iter()
            .filter(|slot| own != Some(slot.as_str()));
        owner.rebound_export_slots = others.cloned().collect();
        let declaration = matches!(
            body.get(*statement),
            Some(Statement::FunctionDeclaration(_) | Statement::VariableDeclaration(_))
        );
        if declaration && owner.class_name.is_none() && rebound.aliased_locals.contains(&owner.name)
        {
            continue;
        }
        if declaration && owner.class_name.is_none() && rebound.slots.contains(&owner.name) {
            owner.commonjs_whole_function = true;
        }
    }
}

/// Drop every CommonJS export owner whose name another CommonJS export in
/// the same file also defines (#4638 review). `module.exports = { f: fn }`
/// followed by `module.exports.f = ...` leaves only the last value live, but
/// which one runs depends on statement order and control flow the syntax
/// walk does not model; crediting the dead one would report an exposure for
/// code no test reaches. Fail-closed: no owner for a reassigned export.
fn without_reassigned_commonjs_exports(
    body: &[Statement<'_>],
    owners: Vec<(TypeScriptOwner, Option<String>, (usize, usize))>,
) -> Vec<TypeScriptOwner> {
    // #7507: every bare `module.exports = <fn>` assigns the SAME default
    // slot, whatever the function id names it. Two such assignments mean the
    // first value is dead — the name-grouping below would keep both because
    // their ids differ. A bare assignment is exactly a CommonJS owner with
    // `exported_as_default`; more than one of them fails closed together.
    let bare_default_count = owners
        .iter()
        .filter(|(owner, slot, _)| slot.is_some() && owner.exported_as_default)
        .count();
    // Two owner assignments of one slot fail closed together (#4638): which
    // one a test reaches is left unmodeled. The members of one inline
    // `exports.Cart = class` share one assignment, so they count once; each
    // entry of `module.exports = { f, f }` is its own. Every other top-level
    // `exports.NAME = ...` / `module.exports.NAME = ...` statement (another
    // value, a class with no method) replaces an owner only when it comes
    // AFTER the owner's statement: an earlier one, such as the
    // `exports.total = void 0;` that compiled TypeScript and Babel hoist above
    // the real definition, is overwritten by it. Only slots an owner uses are
    // tracked; borrowing them keeps a large CommonJS module from cloning one
    // string per export (#10017, #10087).
    let mut slot_assignments: std::collections::HashMap<
        &str,
        std::collections::BTreeSet<(usize, usize)>,
    > = std::collections::HashMap::new();
    for (_, slot, assignment) in &owners {
        if let Some(slot) = slot.as_deref() {
            slot_assignments
                .entry(slot)
                .or_default()
                .insert(*assignment);
        }
    }
    let duplicated: std::collections::HashSet<String> = slot_assignments
        .iter()
        .filter(|(_, assignments)| assignments.len() > 1)
        .map(|(slot, _)| (*slot).to_string())
        .collect();
    // The last top-level statement writing each named slot an owner uses. A
    // bare `module.exports = function total` is the default slot, not the
    // property `total`: a later `exports.total = 1` writes a property and
    // leaves that function live, so only named-export owners consult this.
    let mut last_named_write: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    if owners
        .iter()
        .any(|(owner, slot, _)| slot.is_some() && !owner.exported_as_default)
    {
        for (index, stmt) in body.iter().enumerate() {
            if let Some(property) = commonjs_named_export_property(stmt)
                && slot_assignments.contains_key(property)
            {
                last_named_write.insert(property.to_string(), index);
            }
        }
    }
    owners
        .into_iter()
        .filter(|(owner, slot, (statement, _))| {
            let Some(slot) = slot else {
                return true;
            };
            if owner.exported_as_default {
                return bare_default_count <= 1;
            }
            !duplicated.contains(slot)
                && last_named_write
                    .get(slot)
                    .is_none_or(|last| *last <= *statement)
        })
        .map(|(owner, _, _)| owner)
        .collect()
}

/// The property `NAME` and the assignment of a top-level `exports.NAME = ...`
/// or `module.exports.NAME = ...` plain assignment statement, whatever its
/// value.
fn commonjs_named_export_assignment<'a>(
    stmt: &'a Statement<'a>,
) -> Option<(&'a str, &'a oxc_ast::ast::AssignmentExpression<'a>)> {
    let Statement::ExpressionStatement(expression) = stmt else {
        return None;
    };
    let Expression::AssignmentExpression(assign) = &expression.expression else {
        return None;
    };
    if assign.operator != AssignmentOperator::Assign {
        return None;
    }
    let AssignmentTarget::StaticMemberExpression(target) = &assign.left else {
        return None;
    };
    let named_export_object = match &target.object {
        Expression::Identifier(object) => object.name == "exports",
        Expression::StaticMemberExpression(object) => is_module_exports(object),
        _ => false,
    };
    named_export_object.then(|| (target.property.name.as_str(), &**assign))
}

/// The property `NAME` of a top-level `exports.NAME = ...` or
/// `module.exports.NAME = ...` plain assignment statement, whatever its value.
fn commonjs_named_export_property<'a>(stmt: &'a Statement<'a>) -> Option<&'a str> {
    commonjs_named_export_assignment(stmt).map(|(property, _)| property)
}

/// The property and class of a top-level `exports.NAME = class ...` or
/// `module.exports.NAME = class ...` statement.
pub(crate) fn commonjs_named_class_export<'a>(
    stmt: &'a Statement<'a>,
) -> Option<(&'a str, &'a Class<'a>)> {
    let (property, assign) = commonjs_named_export_assignment(stmt)?;
    match assign.right.get_inner_expression() {
        Expression::ClassExpression(class) => Some((property, class)),
        _ => None,
    }
}

/// The class of a top-level `module.exports = class ...` statement.
pub(crate) fn commonjs_whole_class_export<'a>(stmt: &'a Statement<'a>) -> Option<&'a Class<'a>> {
    let Statement::ExpressionStatement(expression) = stmt else {
        return None;
    };
    let Expression::AssignmentExpression(assign) = &expression.expression else {
        return None;
    };
    if assign.operator != AssignmentOperator::Assign {
        return None;
    }
    let AssignmentTarget::StaticMemberExpression(target) = &assign.left else {
        return None;
    };
    if !is_module_exports(target) {
        return None;
    }
    match &assign.right {
        Expression::ClassExpression(class) => Some(class),
        _ => None,
    }
}

/// Drop every ESM owner whose binding is reassigned after its declaration
/// and not captured by an earlier snapshot `export default ident` (#7507,
/// #7812). `let price = (a) => ...; price = (a) => 140; export default
/// price;` leaves the declared (changed) body dead: the export carries the
/// second value, so a test observing `price(...)` never runs the changed
/// code. Crediting it would read `exposed` for dead code — fail-closed, no
/// owner. The reverse order snapshots the first arrow, so that owner stays.
/// Only plain top-level identifier writes count (`price = ...`,
/// `price += ...`, `++price`); member writes (`price.x = ...`) mutate the
/// same value and keep the owner.
fn without_reassigned_esm_bindings(
    body: &[Statement<'_>],
    owners: Vec<TypeScriptOwner>,
) -> Vec<TypeScriptOwner> {
    if owners.is_empty() {
        return owners;
    }
    let reassigned: std::collections::HashSet<&str> =
        dead_reassigned_esm_bindings(body).into_iter().collect();
    if reassigned.is_empty() {
        return owners;
    }
    owners
        .into_iter()
        .filter(|owner| {
            // A class method shares only the binding name with a reassigned
            // top-level binding; its receiver keeps it live, so the
            // name-only drop must not take it.
            // A member of an inline `module.exports = class ...` whose class
            // name was cleared (#16252) is still a class method.
            owner.class_name.is_some()
                || matches!(owner.owner_kind, OwnerKind::Method | OwnerKind::ClassMethod)
                || !reassigned.contains(owner.name.as_str())
        })
        .collect()
}

/// Names bound by a top-level `let|var|function` owner declaration that a
/// later top-level statement plainly reassigns, unless a snapshot
/// `export default ident` captured that binding first (#7812). `const`
/// cannot reassign; only `let`/`var`/function bindings are candidates, but
/// the walk records any plain identifier write and lets the caller
/// intersect with its owners. Live `export { ident as default }` is not a
/// snapshot, so a later write still drops (fail-closed).
fn dead_reassigned_esm_bindings<'a>(body: &'a [Statement<'a>]) -> Vec<&'a str> {
    // Membership sets borrow the AST arena instead of owning one String per
    // top-level binding: a large generated module (tens of thousands of
    // bindings) otherwise allocates that many strings twice (#10087). The
    // #10017 quadratic-scan fix is unchanged. Insertion order is preserved
    // where a consumer observes it (`reassigned` iterates in statement
    // order below); every other use is membership only.
    let mut declared: std::collections::HashSet<&'a str> = std::collections::HashSet::new();
    for stmt in body {
        match stmt {
            Statement::VariableDeclaration(decl)
                if decl.kind != oxc_ast::ast::VariableDeclarationKind::Const =>
            {
                for declarator in &decl.declarations {
                    for identifier in declarator.id.get_binding_identifiers() {
                        declared.insert(identifier.name.as_str());
                    }
                }
            }
            Statement::FunctionDeclaration(func) => {
                if let Some(id) = &func.id {
                    declared.insert(id.name.as_str());
                }
            }
            // `export let price = ...` / `export function price() ...` bind
            // exactly like their undecorated forms; without unwrapping, a
            // later reassignment misses them and the dead owner stays
            // credited.
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(oxc_ast::ast::Declaration::VariableDeclaration(decl))
                    if decl.kind != oxc_ast::ast::VariableDeclarationKind::Const =>
                {
                    for declarator in &decl.declarations {
                        for identifier in declarator.id.get_binding_identifiers() {
                            declared.insert(identifier.name.as_str());
                        }
                    }
                }
                Some(oxc_ast::ast::Declaration::FunctionDeclaration(func)) => {
                    if let Some(id) = &func.id {
                        declared.insert(id.name.as_str());
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    if declared.is_empty() {
        return Vec::new();
    }
    let mut snapshot_exports: Vec<(&'a str, u32)> = Vec::new();
    let mut reassigned: Vec<(&'a str, u32)> = Vec::new();
    let mut reassigned_names: std::collections::HashSet<&'a str> = std::collections::HashSet::new();
    for stmt in body {
        if let Some(name) = snapshot_default_export_local(stmt)
            && declared.contains(name)
            && !snapshot_exports.iter().any(|(seen, _)| *seen == name)
        {
            snapshot_exports.push((name, stmt.span().start));
        }
        // The declaration initializers themselves are not reassignments.
        if matches!(
            stmt,
            Statement::VariableDeclaration(_) | Statement::FunctionDeclaration(_)
        ) {
            continue;
        }
        let offset = stmt.span().start;
        for name in assigned_identifiers_in_statement(stmt) {
            if declared.contains(name) && reassigned_names.insert(name) {
                reassigned.push((name, offset));
            }
        }
    }
    // `UpdateExpression` (`price++`, `++price`) is covered by the walk above.
    // `export default price` snapshots the value for default importers only.
    // A binding that is also a named export (`export let price`, `export {
    // price }`, `export { price as alias }`) is live for named importers, who
    // observe the later write, so the snapshot cannot excuse it (fail-closed).
    let named_exports: std::collections::HashSet<&str> =
        named_exported_locals(body).into_iter().collect();
    reassigned
        .into_iter()
        .filter(|(name, reassigned_at)| {
            named_exports.contains(name)
                || !snapshot_exports.iter().any(|(exported, exported_at)| {
                    exported == name && *exported_at < *reassigned_at
                })
        })
        .map(|(name, _)| name)
        .collect()
}

/// Local names a top-level source-less named export exposes as live
/// bindings: `export let|var|function name`, `export { name }` and
/// `export { name as alias }` (but not `as default`, which the caller treats
/// separately).
fn named_exported_locals<'a>(body: &'a [Statement<'a>]) -> Vec<&'a str> {
    let mut out: Vec<&'a str> = Vec::new();
    for stmt in body {
        let Statement::ExportNamedDeclaration(export) = stmt else {
            continue;
        };
        match &export.declaration {
            Some(oxc_ast::ast::Declaration::VariableDeclaration(decl)) => {
                for declarator in &decl.declarations {
                    for identifier in declarator.id.get_binding_identifiers() {
                        out.push(identifier.name.as_str());
                    }
                }
            }
            Some(oxc_ast::ast::Declaration::FunctionDeclaration(func)) => {
                if let Some(id) = &func.id {
                    out.push(id.name.as_str());
                }
            }
            _ => {}
        }
        if export.source.is_none() {
            for specifier in &export.specifiers {
                if let Some(name) = specifier.local.identifier_name() {
                    out.push(name.as_str());
                }
            }
        }
    }
    out
}

/// Local name snapshotted by `export default ident` / `export default
/// (ident)`. Live `export { ident as default }` is not a snapshot.
fn snapshot_default_export_local<'a>(stmt: &'a Statement<'a>) -> Option<&'a str> {
    let Statement::ExportDefaultDeclaration(export) = stmt else {
        return None;
    };
    let mut expression = export.declaration.as_expression()?;
    while let Expression::ParenthesizedExpression(paren) = expression {
        expression = &paren.expression;
    }
    match expression {
        Expression::Identifier(ident) => Some(ident.name.as_str()),
        _ => None,
    }
}

/// Plain identifier writes inside one top-level statement: `name = ...`
/// (any operator), `++name` / `name++`. Member, destructuring-pattern and
/// computed writes are not plain bindings and are ignored.
fn assigned_identifiers_in_statement<'a>(stmt: &'a Statement<'a>) -> Vec<&'a str> {
    use oxc_ast::ast::Expression;
    let mut out: Vec<&'a str> = Vec::new();
    fn push_ident<'a>(target: &'a oxc_ast::ast::IdentifierReference<'a>, out: &mut Vec<&'a str>) {
        if !out.iter().any(|seen| *seen == target.name.as_str()) {
            out.push(target.name.as_str());
        }
    }
    fn walk_expression<'a>(expression: &'a Expression<'a>, out: &mut Vec<&'a str>) {
        match expression {
            Expression::AssignmentExpression(assign) => {
                if let AssignmentTarget::AssignmentTargetIdentifier(target) = &assign.left {
                    push_ident(target, out);
                }
                walk_expression(&assign.right, out);
            }
            Expression::UpdateExpression(update) => {
                if let oxc_ast::ast::SimpleAssignmentTarget::AssignmentTargetIdentifier(target) =
                    &update.argument
                {
                    push_ident(target, out);
                }
            }
            Expression::SequenceExpression(seq) => {
                for expression in &seq.expressions {
                    walk_expression(expression, out);
                }
            }
            Expression::ParenthesizedExpression(paren) => {
                walk_expression(&paren.expression, out);
            }
            Expression::LogicalExpression(logical) => {
                walk_expression(&logical.left, out);
                walk_expression(&logical.right, out);
            }
            Expression::ConditionalExpression(conditional) => {
                walk_expression(&conditional.test, out);
                walk_expression(&conditional.consequent, out);
                walk_expression(&conditional.alternate, out);
            }
            Expression::CallExpression(call) => {
                walk_expression(&call.callee, out);
                for argument in &call.arguments {
                    if let Some(expression) = argument.as_expression() {
                        walk_expression(expression, out);
                    }
                }
            }
            // Wrapper expressions: a write nested in `await`, a unary
            // operator (`void (price = ...)`), or a binary expression
            // still reassigns the binding (PR #7651 review).
            Expression::AwaitExpression(awaited) => {
                walk_expression(&awaited.argument, out);
            }
            Expression::UnaryExpression(unary) => {
                walk_expression(&unary.argument, out);
            }
            Expression::BinaryExpression(binary) => {
                walk_expression(&binary.left, out);
                walk_expression(&binary.right, out);
            }
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => {}
            _ => {}
        }
    }
    if let Statement::ExpressionStatement(expression) = stmt {
        walk_expression(&expression.expression, &mut out);
    }
    out
}

/// Mark a top-level function owner as the module's default export when a
/// separate statement exports its binding as `default`: `export default
/// price;` or a source-less `export { price as default }` (RIPR-SPEC-0243
/// rule 5). Without this, a default import of such an owner would lose its
/// declaration anchor. Only class-free owners qualify: a method is never the
/// module's default export itself.
fn mark_default_exported_bindings<'a>(body: &'a [Statement<'a>], owners: &mut [TypeScriptOwner]) {
    let mut default_locals: std::collections::HashSet<String> = std::collections::HashSet::new();
    for stmt in body {
        match stmt {
            Statement::ExportDefaultDeclaration(export) => {
                if let ExportDefaultDeclarationKind::Identifier(ident) = &export.declaration {
                    default_locals.insert(ident.name.to_string());
                }
            }
            Statement::ExportNamedDeclaration(export)
                if export.declaration.is_none()
                    && export.source.is_none()
                    && export.export_kind != ImportOrExportKind::Type =>
            {
                for specifier in &export.specifiers {
                    if specifier.export_kind == ImportOrExportKind::Type {
                        continue;
                    }
                    if module_export_name_text(&specifier.exported).as_deref() == Some("default")
                        && let Some(local) = module_export_name_text(&specifier.local)
                    {
                        default_locals.insert(local);
                    }
                }
            }
            _ => {}
        }
    }
    if default_locals.is_empty() {
        return;
    }
    for owner in owners.iter_mut() {
        // A value is the default export only while no later write replaces it,
        // so a `let` keeps its named reading (#22713).
        if owner.class_name.is_none()
            && default_locals.contains(owner.name.as_str())
            && (owner.owner_kind != OwnerKind::ModuleFunction
                || whole_export_value::is_module_const(body, &owner.name))
        {
            owner.exported_as_default = true;
        }
    }
    // A class declared first and exported as `default` by a separate
    // statement (`class Cart {}` ... `export default Cart;`) is the module's
    // default export like `export default class Cart {}`, so its methods
    // carry the same `class_default_export` marker.
    let default_classes = default_exported_class_declarations(body, &default_locals);
    if default_classes.is_empty() {
        return;
    }
    for owner in owners.iter_mut() {
        if owner
            .class_name
            .as_deref()
            .is_some_and(|class_name| default_classes.contains(class_name))
        {
            owner.class_default_export = true;
        }
    }
}

/// The names in `default_locals` that are one top-level `class Name {}`
/// declaration reachable only as the module's default export.
///
/// Fail-closed identity gates: exactly one file-level declaration binds the
/// name and it is a class declaration; the file never writes the name (a
/// class binding is mutable, and `export { Name as default }` is live); and
/// no named export carries the class too (`export { Name }`, `export { Name
/// as Other }`), because the marker makes a named import of the class stop
/// relating. A class with both exports keeps its named-import reading.
fn default_exported_class_declarations<'a>(
    body: &'a [Statement<'a>],
    default_locals: &std::collections::HashSet<String>,
) -> std::collections::HashSet<&'a str> {
    let mut classes: std::collections::HashSet<&'a str> = body
        .iter()
        .filter_map(|stmt| match stmt {
            Statement::ClassDeclaration(class) if !class.declare => {
                class.id.as_ref().map(|id| id.name.as_str())
            }
            _ => None,
        })
        .filter(|name| default_locals.contains(*name))
        .collect();
    if classes.is_empty() {
        return classes;
    }
    let mut declared = Vec::new();
    super::tests_extract::collect_registration_scope_names(body, &mut declared, false);
    classes.retain(|name| {
        declared
            .iter()
            .filter(|other| other.as_str() == *name)
            .count()
            == 1
    });
    for stmt in body {
        let Statement::ExportNamedDeclaration(export) = stmt else {
            continue;
        };
        if export.source.is_some() || export.export_kind == ImportOrExportKind::Type {
            continue;
        }
        for specifier in &export.specifiers {
            if specifier.export_kind != ImportOrExportKind::Type
                && module_export_name_text(&specifier.exported).as_deref() != Some("default")
                && let Some(local) = module_export_name_text(&specifier.local)
            {
                classes.remove(local.as_str());
            }
        }
    }
    if classes.is_empty() {
        return classes;
    }
    let written = identifier_writes(body);
    classes.retain(|name| !written.contains(*name));
    classes
}

/// Mark a top-level function declaration as the module's CommonJS default
/// export when a separate statement assigns its binding to `module.exports`
/// (`module.exports = stringify;`), the CommonJS twin of `export default
/// stringify;` (RIPR-SPEC-0243 rule 19). Only a plain reference qualifies, and
/// only while the binding is unambiguous: exactly one assignment to
/// `module.exports` appears in the whole file, the name is declared by exactly
/// one top-level function declaration and the file never writes it, so the
/// value `require()` hands back is that declaration. An opaque file
/// (`eval`, `with`) marks nothing.
fn mark_commonjs_default_binding(
    program: &oxc_ast::ast::Program<'_>,
    owners: &mut [TypeScriptOwner],
) {
    let mut target: Option<&str> = None;
    for stmt in &program.body {
        let Statement::ExpressionStatement(expression) = stmt else {
            continue;
        };
        let Expression::AssignmentExpression(assign) = &expression.expression else {
            continue;
        };
        if assign.operator != AssignmentOperator::Assign {
            continue;
        }
        let AssignmentTarget::StaticMemberExpression(member) = &assign.left else {
            continue;
        };
        if !is_module_exports(member) {
            continue;
        }
        if let Expression::Identifier(ident) = &assign.right {
            target = Some(ident.name.as_str());
        }
    }
    // TypeScript `export = Name;` is `module.exports = Name;` once compiled
    // (#16365). The gate below then expects no `module.exports =` write, so
    // a file with both forms fails it.
    let export_equals = super::export_equals::export_equals_target(program);
    let module_writes = usize::from(export_equals.is_none());
    if export_equals.is_some() {
        target = export_equals;
    }
    // No `module.exports = <ident>` twin to find and no inline default-export
    // owner whose gate could clear it: the whole pass is a no-op, including
    // its three full-source mask builds — the expensive part on a large ESM
    // module that never touches `module.exports` (#10087).
    if target.is_none() && !owners.iter().any(|owner| owner.commonjs_default_export) {
        return;
    }
    let declarations = target.map_or(0, |name| {
        program
            .body
            .iter()
            .filter(|stmt| {
                matches!(stmt, Statement::FunctionDeclaration(function)
                    if function.id.as_ref().is_some_and(|id| id.name == name))
            })
            .count()
    });
    // `const name = (x) => ...` or `const name = function ...` is the same
    // function under a binding nothing can rewrite (#20609).
    let const_bound =
        target.is_some_and(|name| whole_export_const::binds_one_function(program, name));
    // `module.exports = name;` of one declared function makes the whole export
    // that function whether or not the gate below holds; a named import or
    // member of it is then a property of the function, never the owner.
    let declared = target.filter(|_| declarations + usize::from(const_bound) == 1);
    let is_declared_owner = |owner: &TypeScriptOwner, name: &str| {
        owner.class_name.is_none()
            && owner.name == name
            && (owner.owner_kind == OwnerKind::Function
                || (const_bound && owner.owner_kind == OwnerKind::ArrowFunction))
    };
    // A `const`-bound function takes the marker only with the gate below
    // (#20649): where the gate refuses, its named bindings read as before.
    for owner in owners.iter_mut() {
        if !const_bound && declared.is_some_and(|name| is_declared_owner(owner, name)) {
            owner.commonjs_whole_function = true;
        }
    }
    // One file-level gate for the inline (`module.exports = function ...`)
    // and the declared (`module.exports = name;`) forms. It must hold on the
    // regex-aware mask, the division-only mask, and the comment-only text, so
    // a `/` misread (`t! / 2`) or a backtick inside a regex cannot hide code.
    let source = program.source_text;
    let comments: Vec<std::ops::Range<usize>> = program
        .comments
        .iter()
        .map(|comment| comment.span.start as usize..comment.span.end as usize)
        .collect();
    let visible = super::tests_extract::blank_ranges(source, &comments);
    // A function's own `arguments` object is not the CommonJS wrapper's, and
    // a call handed `module.exports` cannot rebind it, so the gate reads each
    // text with those references blanked (#20506). The masks returned for
    // the later passes keep them.
    let exempt = gate_exempt::gate_exempt_ranges(program);
    let sentences = sentence_ranges::sentence_ranges(program);
    let gated = |text: &str| {
        let text = super::tests_extract::blank_ranges(text, &exempt);
        super::tests_extract::blank_ranges(&text, &sentences)
    };
    let both = super::tests_extract::byte_preserving_code_mask(source)
        .filter(|code| commonjs_default_gate(&gated(code), module_writes))
        .zip(
            super::tests_extract::byte_preserving_division_mask(source)
                .filter(|code| commonjs_default_gate(&gated(code), module_writes)),
        )
        .filter(|_| commonjs_visible_text_gate(&gated(&visible), module_writes))
        .filter(|_| !names_the_module_object_in_text(source));
    let Some((code, division_code)) = both else {
        // Only the inline owners this pass flagged lose their default
        // export; every other file (ESM, no `module.exports`) fails the gate.
        for owner in owners.iter_mut().filter(|o| o.commonjs_default_export) {
            super::commonjs_default_class::unmark_inline_class_member(owner);
            owner.commonjs_default_export = false;
            owner.exported_as_default = false;
        }
        return;
    };
    super::commonjs_default_class::keep_inline_class_whole_export(&code, &division_code, owners);
    if let Some(name) = target {
        super::commonjs_default_class::mark_unexported_siblings(
            program,
            name,
            &code,
            &division_code,
            owners,
        );
    }
    if let Some(class_name) = target
        && super::commonjs_default_class::mark_whole_export_class(
            program,
            class_name,
            &code,
            &division_code,
            owners,
        )
    {
        return;
    }
    if let Some(name) = target {
        whole_export_value::mark_commonjs_value(&program.body, name, owners);
    }
    let Some(name) = declared else {
        return;
    };
    // In a body that declares the name itself, the name is another variable:
    // no write there reaches the export (#22675).
    let inner = inner_names::inner_name_ranges(program, name);
    let code = super::tests_extract::blank_ranges(&code, &inner);
    let division_code = super::tests_extract::blank_ranges(&division_code, &inner);
    // Annex B: a block-level `function name` re-binds the top-level function.
    let spellings = |text: &str| {
        super::tests_extract::function_declaration_names(text)
            .iter()
            .filter(|(declared, _)| declared == name)
            .count()
    };
    // `module.exports.name = name;` makes the function a property of itself:
    // `require().name` is then the function too.
    let own_name = own_name_export::own_name_writes(program, name, &code);
    // A `const` binding has no `function name` declaration to count, a
    // block-level one cannot rebind it, and nothing can assign it again. It
    // is read only where the file never hands the function on as a value and
    // gives the function no property of its own name.
    let beside_own_name = |text: &str| {
        super::tests_extract::blank_ranges(text, own_name.as_deref().unwrap_or_default())
    };
    if const_bound
        && (whole_export_const::has_property_of_its_own_name(&beside_own_name(&visible), name)
            || !whole_export_const::named_only_as_callee_or_object(&beside_own_name(&code), name)
            || !whole_export_const::named_only_as_callee_or_object(
                &beside_own_name(&division_code),
                name,
            ))
    {
        return;
    }
    if !const_bound
        && (spellings(&code) != 1
            || spellings(&division_code) != 1
            || super::tests_extract::identifier_written_strictly(&code, name)
            || super::tests_extract::identifier_written_strictly(&division_code, name))
    {
        return;
    }
    for owner in owners.iter_mut() {
        if is_declared_owner(owner, name) {
            owner.exported_as_default = true;
            owner.commonjs_default_export = true;
            owner.commonjs_whole_function = own_name.is_none();
        } else if owner.owner_kind == OwnerKind::Method && owner.class_name.as_deref() == Some(name)
        {
            // A prototype method of the whole-export constructor (#17565):
            // `require()` hands back the constructor, exactly like a
            // whole-export class.
            owner.class_default_export = true;
            owner.commonjs_default_export = true;
        }
    }
}

/// The value a CommonJS module hands out whole, for the factory relation
/// (#20493): the right side of the one top-level `module.exports = <value>`,
/// or the name in `export = <name>`. It passes the same file-level gates as
/// [`mark_commonjs_default_binding`]. A file that also has an ES export
/// statement, or names `__esModule` (a default import then reads `.default`),
/// yields nothing.
pub(super) fn sole_whole_export_value<'a>(
    program: &'a oxc_ast::ast::Program<'a>,
) -> Option<WholeExport<'a>> {
    let mut value: Option<WholeExport<'a>> = None;
    let mut module_writes = 0usize;
    for stmt in &program.body {
        match stmt {
            Statement::ExportNamedDeclaration(_)
            | Statement::ExportDefaultDeclaration(_)
            | Statement::ExportAllDeclaration(_) => return None,
            Statement::ExpressionStatement(expression) => {
                if let Expression::AssignmentExpression(assign) = &expression.expression
                    && assign.operator == AssignmentOperator::Assign
                    && let AssignmentTarget::StaticMemberExpression(member) = &assign.left
                    && is_module_exports(member)
                {
                    module_writes += 1;
                    value = Some(WholeExport::Value(&assign.right));
                }
            }
            _ => {}
        }
    }
    if let Some(name) = super::export_equals::export_equals_target(program) {
        if module_writes != 0 {
            return None;
        }
        value = Some(WholeExport::Name(name));
    } else if module_writes != 1 {
        return None;
    }
    let source = program.source_text;
    let comments: Vec<std::ops::Range<usize>> = program
        .comments
        .iter()
        .map(|comment| comment.span.start as usize..comment.span.end as usize)
        .collect();
    let visible = super::tests_extract::blank_ranges(source, &comments);
    let gates =
        |mask: Option<String>| mask.is_some_and(|code| commonjs_default_gate(&code, module_writes));
    (gates(super::tests_extract::byte_preserving_code_mask(source))
        && gates(super::tests_extract::byte_preserving_division_mask(source))
        && commonjs_visible_text_gate(&visible, module_writes)
        && !names_the_module_object_in_text(source)
        && !visible.contains("__esModule"))
    .then_some(value)
    .flatten()
}

/// What [`sole_whole_export_value`] found.
pub(super) enum WholeExport<'a> {
    /// `export = name;`
    Name(&'a str),
    /// `module.exports = <value>;`
    Value(&'a Expression<'a>),
}

/// The module-object checks of [`commonjs_default_gate`] on text where only
/// comments are blanked: strings, templates and regex literals stay visible,
/// so a mis-lexed delimiter cannot hide a write. `eval` and `with` count
/// anywhere; `\u` escapes are not read here (they are legal in strings).
fn commonjs_visible_text_gate(visible: &str, module_writes: usize) -> bool {
    let opaque = super::tests_extract::identifier_occurrences(visible, "eval")
        .next()
        .is_some()
        || super::tests_extract::identifier_occurrences(visible, "with")
            .any(|at| visible[at + "with".len()..].trim_start().starts_with('('));
    !opaque && commonjs_module_reach_gate(visible, module_writes)
}

/// `true` when `needle` occurs as a bare word (not a member name, not part of
/// a longer word) whose following text `allowed` rejects.
fn bare_word_use(compact: &str, needle: &str, allowed: impl Fn(&str) -> bool) -> bool {
    let word = |ch: Option<char>| {
        ch.is_some_and(|ch| ch == '_' || ch == '$' || ch.is_alphanumeric() || !ch.is_ascii())
    };
    compact.match_indices(needle).any(|(at, _)| {
        let before = compact[..at].chars().next_back();
        let rest = &compact[at + needle.len()..];
        !(word(before) || word(rest.chars().next()) || before == Some('.') || allowed(rest))
    })
}

/// The module object named in a string, which the masks blank:
/// `require('module')._cache`, `'node:module'`.
fn names_the_module_object_in_text(source: &str) -> bool {
    ["'module'", "\"module\"", "`module`", "node:module"]
        .iter()
        .any(|spelling| source.contains(spelling))
}

/// The file-level refusal corpus for `module.exports` (RIPR-SPEC-0243 rule
/// 19): a bounded list of module-object routes it can name, not a proof. On masked, whitespace-free text the bare
/// identifier `module` must occur only as `module.exports=` (exactly once, not
/// `==`/`=>`) or as the base of a property access `module.exports.name`; any
/// other use (an alias, `module?.exports`, `module[...]`, compound or update
/// writes, `Object.assign(module, ...)`, `typeof module` guards) makes the
/// value unknowable. `eval`, `with` and `\u` escapes refuse the file.
/// `module_writes` is how many `module.exports=` writes the file may hold:
/// one, or none when the whole export is a TypeScript `export = Name;`
/// (#16365).
fn commonjs_default_gate(code: &str, module_writes: usize) -> bool {
    !super::tests_extract::file_is_opaque(code) && commonjs_module_reach_gate(code, module_writes)
}

/// Every use of the module object in `code` is `module.exports = ...`
/// (`module_writes` times) or a property access of it.
fn commonjs_module_reach_gate(code: &str, module_writes: usize) -> bool {
    let word = |ch: Option<char>| {
        ch.is_some_and(|ch| ch == '_' || ch == '$' || ch.is_alphanumeric() || !ch.is_ascii())
    };
    // Drop every JS whitespace run (Unicode spaces, line terminators, BOM)
    // except one space kept between two word characters, so `delete module`
    // does not fuse into the word `deletemodule`.
    let is_space = |ch: char| ch.is_whitespace() || ch == '\u{feff}';
    let chars: Vec<char> = code.chars().collect();
    let mut compact = String::with_capacity(code.len());
    let mut at = 0;
    while at < chars.len() {
        if !is_space(chars[at]) {
            compact.push(chars[at]);
            at += 1;
            continue;
        }
        let start = at;
        while at < chars.len() && is_space(chars[at]) {
            at += 1;
        }
        let before = if start == 0 {
            None
        } else {
            Some(chars[start - 1])
        };
        if word(before) && word(chars.get(at).copied()) {
            compact.push(' ');
        }
    }
    // `require.main.exports = x`, `require.cache[...]` and
    // `process.mainModule` reach the module object without naming `module`.
    if ["require.main", "require.cache", "mainModule"]
        .iter()
        .any(|reach| compact.contains(reach))
    {
        return false;
    }
    // Other routes to the module object that never name `module`:
    // `arguments[2]`, `require['main']`, an alias of `require`, and bracket
    // access on `process`.
    if bare_word_use(&compact, "arguments", |_| false)
        || bare_word_use(&compact, "require", |rest| rest.starts_with('('))
        || compact.contains("process[")
    {
        return false;
    }
    let mut assignments = 0usize;
    for (at, _) in compact.match_indices("module") {
        let before = compact[..at].chars().next_back();
        let rest = &compact[at + "module".len()..];
        if word(before) || word(rest.chars().next()) || before == Some('.') {
            continue;
        }
        if let Some(after) = rest.strip_prefix(".exports") {
            if after.starts_with('.') {
                continue;
            }
            if after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>") {
                assignments += 1;
                continue;
            }
        }
        return false;
    }
    assignments == module_writes
}

/// Bind the public keys of the exported objects to their actual top-level
/// functions: of the default object, and of `export const api = { run }`
/// (#22827).
fn mark_exported_object_members<'a>(body: &'a [Statement<'a>], owners: &mut [TypeScriptOwner]) {
    if let Some(object) = default_object::exported_literal(body)
        && let Some((entries, _)) = object_entries(object, false)
    {
        mark_object_members(body, owners, DEFAULT_OBJECT, &entries, &[]);
    }
    for (name, object) in default_object::named_literals(body) {
        if let Some((entries, own_functions)) = object_entries(object, true) {
            mark_object_members(body, owners, name, &entries, &own_functions);
        }
    }
}

/// The keys of an object that hold a binding of the module and, when `mixed`,
/// those that hold a function written there. `None` when the object holds
/// anything else, or a key twice: a constant is no obstacle in a `mixed` one.
fn object_entries<'a>(
    object: &'a oxc_ast::ast::ObjectExpression<'a>,
    mixed: bool,
) -> Option<(std::collections::BTreeMap<&'a str, &'a str>, Vec<&'a str>)> {
    use oxc_ast::ast::{ObjectPropertyKind, PropertyKey, PropertyKind};
    let mut entries = std::collections::BTreeMap::new();
    let mut own_functions = Vec::new();
    let mut constants = std::collections::BTreeSet::new();
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        if property.kind != PropertyKind::Init || property.computed {
            return None;
        }
        let PropertyKey::StaticIdentifier(key) = &property.key else {
            return None;
        };
        let key = key.name.as_str();
        if key == "__proto__" && !property.shorthand {
            return None;
        }
        let repeated = match &property.value {
            Expression::Identifier(value) if !property.method => {
                entries.insert(key, value.name.as_str()).is_some()
            }
            Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_) if mixed => {
                own_functions.push(key);
                own_functions.iter().filter(|own| **own == key).count() > 1
            }
            Expression::StringLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
                if mixed =>
            {
                !constants.insert(key)
            }
            _ => return None,
        };
        let kinds = [
            entries.contains_key(key),
            own_functions.contains(&key),
            constants.contains(key),
        ];
        if repeated || kinds.into_iter().filter(|held| *held).count() > 1 {
            return None;
        }
    }
    Some((entries, own_functions))
}

fn mark_object_members(
    body: &[Statement<'_>],
    owners: &mut [TypeScriptOwner],
    object: &str,
    entries: &std::collections::BTreeMap<&str, &str>,
    own_functions: &[&str],
) {
    // An arrow owner qualifies only when its top-level binding is `const`:
    // a `let`/`var` arrow can be rebound inside a nested function or block,
    // which the top-level reassignment pass does not see.
    let const_names: std::collections::HashSet<&str> = body
        .iter()
        .filter_map(|stmt| match stmt {
            Statement::VariableDeclaration(decl) => Some(&**decl),
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(oxc_ast::ast::Declaration::VariableDeclaration(decl)) => Some(&**decl),
                _ => None,
            },
            _ => None,
        })
        .filter(|decl| decl.kind == oxc_ast::ast::VariableDeclarationKind::Const)
        .flat_map(|decl| decl.declarations.iter())
        .flat_map(|declarator| declarator.id.get_binding_identifiers())
        .map(|identifier| identifier.name.as_str())
        .collect();
    // A member called as `local.sibling()` can replace another member before
    // the test calls it (`this.merge = stub`, or through `require`, `exports`
    // or a self-import), which no test-file fact can see. Each marked owner
    // carries the siblings that might do so; a test that calls any of them
    // gets no rule-5 credit for the owner (#13694 review).
    let members = entries.values().copied().collect();
    let Some(unsafe_names) = unsafe_top_level_names(body, &members) else {
        return;
    };
    for owner in owners.iter_mut() {
        let callable = match owner.owner_kind {
            OwnerKind::Function => true,
            OwnerKind::ArrowFunction => const_names.contains(owner.name.as_str()),
            _ => false,
        };
        if owner.class_name.is_none() && callable && members.contains(owner.name.as_str()) {
            let named = |key: &str| exported_key(object, key);
            for (&key, &binding) in entries {
                if binding == owner.name {
                    // A call through another name than the owner's is followed for
                    // the default object alone (`{ publicKey: name }`, #17493).
                    if key == binding || object == DEFAULT_OBJECT {
                        owner.default_object_keys.push(named(key));
                    }
                } else if unsafe_names.contains(binding) {
                    owner.default_object_unsafe_siblings.push(named(key));
                }
            }
            // A function written in the object may write `this`.
            owner
                .default_object_unsafe_siblings
                .extend(own_functions.iter().map(|key| named(key)));
        }
    }
}

/// Top-level names (functions, classes, variables) whose declaration could
/// reach and replace a member of the module's anonymous default object.
/// A declaration is unsafe when it contains `this`, `import(...)`,
/// `import.meta`, a reference to `require`, `module`, `exports`,
/// `globalThis`, `global`, `window`, `self`, `eval`, `Function`,
/// `arguments`, `define`, `process`, `__filename` or `__dirname`, a reference to
/// a binding imported from a
/// module (possibly the module itself; any source), or a reference to another
/// unsafe top-level name (fixpoint). References are matched by name, so a
/// shadowing local only over-approximates. A member that is not a top-level
/// declaration of this module (an import, whose body this pass cannot see)
/// and a name that is assigned anywhere in the module (`extend = function ()
/// { this.merge = stub }`) are unsafe too. `None` when a top-level name is
/// declared more than once, since the object could then hold either.
fn unsafe_top_level_names(
    body: &[Statement<'_>],
    members: &std::collections::HashSet<&str>,
) -> Option<std::collections::HashSet<String>> {
    use oxc_ast::ast::{
        Declaration, IdentifierReference, ImportDeclarationSpecifier, ImportExpression,
        MetaProperty, ThisExpression,
    };
    use oxc_ast_visit::Visit;
    use std::collections::{HashMap, HashSet};
    const ESCAPES: &[&str] = &[
        "require",
        "module",
        "exports",
        "globalThis",
        "global",
        "window",
        "self",
        "eval",
        "Function",
        "arguments",
        "define",
        "process",
        "__filename",
        "__dirname",
    ];
    #[derive(Default)]
    struct Scan {
        escapes: bool,
        references: HashSet<String>,
    }
    impl<'a> Visit<'a> for Scan {
        fn visit_ts_type(&mut self, _ty: &oxc_ast::ast::TSType<'a>) {
            // A type query such as `typeof globalThis` does not evaluate the value.
        }

        fn visit_this_expression(&mut self, _expression: &ThisExpression) {
            self.escapes = true;
        }
        fn visit_import_expression(&mut self, _expression: &ImportExpression<'a>) {
            self.escapes = true;
        }
        fn visit_meta_property(&mut self, _property: &MetaProperty<'a>) {
            self.escapes = true;
        }
        fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
            if ESCAPES.contains(&identifier.name.as_str()) {
                self.escapes = true;
            }
            self.references.insert(identifier.name.as_str().to_string());
        }
    }
    #[derive(Default)]
    struct HoistedVar {
        found: bool,
    }
    impl<'a> Visit<'a> for HoistedVar {
        fn visit_variable_declaration(
            &mut self,
            declaration: &oxc_ast::ast::VariableDeclaration<'a>,
        ) {
            if declaration.kind == oxc_ast::ast::VariableDeclarationKind::Var {
                self.found = true;
            }
            oxc_ast_visit::walk::walk_variable_declaration(self, declaration);
        }
    }
    let assigned = assigned_names::module_assigned_names(body);
    let mut imported: HashSet<String> = HashSet::new();
    let mut declared: HashMap<String, Scan> = HashMap::new();
    let mut seen: HashSet<String> = HashSet::new();
    for stmt in body {
        let declaration = match stmt {
            Statement::ImportDeclaration(import) => {
                // Any import is opaque here, package or relative: a member
                // bound to one (`const extend = extendImpl`) could write
                // through `this` (#13694 review).
                {
                    for specifier in import.specifiers.iter().flatten() {
                        let local = match specifier {
                            ImportDeclarationSpecifier::ImportSpecifier(s) => &s.local,
                            ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => &s.local,
                            ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => &s.local,
                        };
                        imported.insert(local.name.as_str().to_string());
                    }
                }
                continue;
            }
            // `import x = require(...)` and namespaces bind names this scan
            // does not model, so fail closed (#13694 review).
            Statement::TSImportEqualsDeclaration(_) | Statement::TSModuleDeclaration(_) => {
                return None;
            }
            Statement::FunctionDeclaration(_)
            | Statement::ClassDeclaration(_)
            | Statement::VariableDeclaration(_) => stmt.as_declaration(),
            Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
            _ => {
                // Any other top-level statement runs at load time: one that
                // escapes, or hoists a `var` out of a block, could hand a
                // sibling a route to the object the scan cannot follow.
                let mut scan = Scan::default();
                scan.visit_statement(stmt);
                let mut hoisted = HoistedVar::default();
                hoisted.visit_statement(stmt);
                if scan.escapes || hoisted.found {
                    return None;
                }
                continue;
            }
        };
        let Some(declaration) = declaration else {
            continue;
        };
        match declaration {
            Declaration::TSImportEqualsDeclaration(_) | Declaration::TSModuleDeclaration(_) => {
                return None;
            }
            // A bodiless overload or ambient signature is not a binding of
            // its own; the implementation declaration carries the name.
            Declaration::FunctionDeclaration(func) if func.body.is_none() => continue,
            _ => {}
        }
        let names: Vec<String> = match declaration {
            Declaration::FunctionDeclaration(func) => func
                .id
                .iter()
                .map(|id| id.name.as_str().to_string())
                .collect(),
            Declaration::ClassDeclaration(class) => class
                .id
                .iter()
                .map(|id| id.name.as_str().to_string())
                .collect(),
            Declaration::VariableDeclaration(decl) => decl
                .declarations
                .iter()
                .flat_map(|declarator| declarator.id.get_binding_identifiers())
                .map(|id| id.name.as_str().to_string())
                .collect(),
            _ => Vec::new(),
        };
        let mut scan = Scan::default();
        scan.visit_declaration(declaration);
        for name in names {
            if !seen.insert(name.clone()) {
                return None;
            }
            declared.insert(
                name,
                Scan {
                    escapes: scan.escapes,
                    references: scan.references.clone(),
                },
            );
        }
    }
    let mut unsafe_names: HashSet<String> = declared
        .iter()
        .filter(|(_, scan)| {
            scan.escapes
                || scan
                    .references
                    .iter()
                    .any(|reference| imported.contains(reference))
        })
        .map(|(name, _)| name.clone())
        .collect();
    unsafe_names.extend(assigned);
    unsafe_names.extend(
        members
            .iter()
            .filter(|member| !declared.contains_key(**member))
            .map(|member| (*member).to_string()),
    );
    loop {
        let before = unsafe_names.len();
        for (name, scan) in &declared {
            if !unsafe_names.contains(name)
                && scan
                    .references
                    .iter()
                    .any(|reference| reference != name && unsafe_names.contains(reference))
            {
                unsafe_names.insert(name.clone());
            }
        }
        if unsafe_names.len() == before {
            break;
        }
    }
    Some(unsafe_names)
}

/// `module.exports` as a static member expression on the bare `module`
/// identifier.
fn is_module_exports(member: &StaticMemberExpression<'_>) -> bool {
    member.property.name == "exports"
        && matches!(&member.object, Expression::Identifier(object) if object.name == "module")
}

/// A function owner for a CommonJS export value: `function ...` or an arrow;
/// any other value yields `None`.
fn commonjs_function_owner(
    value: &Expression<'_>,
    name: &str,
    owner_start: u32,
    file: &Path,
    source: &SourceText<'_>,
    imports: &Shared<TypeScriptImport>,
) -> Option<TypeScriptOwner> {
    match value {
        Expression::FunctionExpression(func) => Some(owner_from_function(
            file,
            source,
            name,
            func,
            function_owner_kind(file, source, name, func.span.start, func.span.end),
            false,
            imports,
        )),
        Expression::ArrowFunctionExpression(arrow) => Some(owner_from_arrow(
            file,
            source,
            name,
            arrow,
            owner_start,
            false,
            imports,
        )),
        _ => None,
    }
}

pub(crate) fn owners_from_statement_declaration(
    stmt: &Statement<'_>,
    file: &Path,
    source: &SourceText<'_>,
    imports: &Shared<TypeScriptImport>,
) -> Vec<TypeScriptOwner> {
    match stmt {
        Statement::VariableDeclaration(decl) => {
            owners_from_variable_declaration(decl, file, source, imports)
        }
        Statement::ClassDeclaration(class) => owners_from_class(class, file, source, imports),
        _ => Vec::new(),
    }
}

pub(crate) fn owners_from_declaration(
    decl: &Declaration<'_>,
    file: &Path,
    source: &SourceText<'_>,
    imports: &Shared<TypeScriptImport>,
) -> Vec<TypeScriptOwner> {
    match decl {
        Declaration::FunctionDeclaration(func) => func
            .id
            .as_ref()
            .map(|id| {
                vec![owner_from_function(
                    file,
                    source,
                    id.name.as_str(),
                    func,
                    function_owner_kind(
                        file,
                        source,
                        id.name.as_str(),
                        func.span.start,
                        func.span.end,
                    ),
                    false,
                    imports,
                )]
            })
            .unwrap_or_default(),
        Declaration::VariableDeclaration(decl) => {
            owners_from_variable_declaration(decl, file, source, imports)
        }
        Declaration::ClassDeclaration(class) => owners_from_class(class, file, source, imports),
        _ => Vec::new(),
    }
}

pub(crate) fn owners_from_default_export(
    decl: &ExportDefaultDeclarationKind<'_>,
    file: &Path,
    source: &SourceText<'_>,
    imports: &Shared<TypeScriptImport>,
) -> Vec<TypeScriptOwner> {
    let mut owners = match decl {
        ExportDefaultDeclarationKind::FunctionDeclaration(func) => {
            let name = func
                .id
                .as_ref()
                .map(|id| id.name.as_str())
                .unwrap_or("default");
            vec![owner_from_function(
                file,
                source,
                name,
                func,
                function_owner_kind(file, source, name, func.span.start, func.span.end),
                false,
                imports,
            )]
        }
        ExportDefaultDeclarationKind::ClassDeclaration(class) => {
            let mut owners = owners_from_class(class, file, source, imports);
            name_anonymous_default_class(class, &mut owners);
            owners
        }
        ExportDefaultDeclarationKind::ArrowFunctionExpression(arrow) => vec![owner_from_arrow(
            file,
            source,
            "default",
            arrow,
            arrow.span.start,
            false,
            imports,
        )],
        _ => Vec::new(),
    };
    // The relation gate may only credit a default import
    // (`import local from './owner'`) against an owner that IS the module's
    // default export (#4103 under-credit). Function and arrow owners carved
    // from `export default <declaration>` are that export. A default
    // EXPORTED CLASS has no class-level owner entry — `owners_from_class`
    // yields only its methods — so those methods carry the separate
    // `class_default_export` marker (constructor matching, #4104-B) while
    // `exported_as_default` stays false: a method is not itself the
    // module's default export (review #4138).
    match decl {
        ExportDefaultDeclarationKind::ClassDeclaration(_) => {
            for owner in &mut owners {
                owner.class_default_export = true;
            }
        }
        _ => {
            for owner in &mut owners {
                owner.exported_as_default = true;
            }
        }
    }
    owners
}

pub(crate) fn owners_from_variable_declaration(
    decl: &VariableDeclaration<'_>,
    file: &Path,
    source: &SourceText<'_>,
    imports: &Shared<TypeScriptImport>,
) -> Vec<TypeScriptOwner> {
    decl.declarations
        .iter()
        .filter_map(|declarator| owner_from_variable_declarator(declarator, file, source, imports))
        .collect()
}

pub(crate) fn owner_from_variable_declarator(
    declarator: &VariableDeclarator<'_>,
    file: &Path,
    source: &SourceText<'_>,
    imports: &Shared<TypeScriptImport>,
) -> Option<TypeScriptOwner> {
    let name = binding_identifier_name(&declarator.id)?;
    let init = declarator.init.as_ref()?;
    match init {
        Expression::ArrowFunctionExpression(arrow) => Some(owner_from_arrow(
            file,
            source,
            name,
            arrow,
            declarator.span.start,
            false,
            imports,
        )),
        Expression::FunctionExpression(func) => Some(owner_from_function(
            file,
            source,
            name,
            func,
            function_owner_kind(file, source, name, func.span.start, func.span.end),
            false,
            imports,
        )),
        _ => Some(TypeScriptOwner {
            name: name.to_string(),
            file: file.to_path_buf(),
            start_line: source.line_for_offset(declarator.span.start as usize),
            end_line: source.line_for_offset(declarator.span.end as usize),
            owner_kind: OwnerKind::ModuleFunction,
            class_name: None,
            decorated: false,
            exported_as_default: false,
            imports: imports.clone(),
            method_kind: TypeScriptMethodKind::Ordinary,
            class_default_export: false,
            default_object_keys: Vec::new(),
            default_object_unsafe_siblings: Vec::new(),
            commonjs_default_export: false,
            commonjs_whole_function: false,
            rebound_export_slots: Vec::new(),
            constructor_callback: initializer_is_call_with_function_argument(init),
            module_entries: Vec::new(),
            // Non-function initializers carry no resolvable signature facts:
            // no fixed positional signature the boundary witness could
            // arity-check against.
            params: Vec::new(),
            arity: None,
            source_text: None,
        }),
    }
}

/// Member names whose function argument is invoked eagerly (or scheduled
/// promptly) while the module loads, so a change inside it is not per-use.
const EAGER_CALLBACK_METHODS: &[&str] = &[
    "map",
    "filter",
    "reduce",
    "reduceRight",
    "forEach",
    "some",
    "every",
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
    "flatMap",
    "sort",
    "toSorted",
    "then",
    "catch",
    "finally",
    "from",
    "fromEntries",
    "groupBy",
    "resolve",
    "all",
    "race",
    "allSettled",
    "any",
    "each",
    "times",
    "replace",
    "replaceAll",
    "parse",
];

/// Whether a declarator initializer is directly a call that receives a
/// function-valued argument (`factory("Name", (inst, def) => { ... })`). Closed
/// syntactic shape (#13588): wrapped, parenthesized or non-call initializers
/// stay the plain module-initializer reading.
fn initializer_is_call_with_function_argument(init: &Expression<'_>) -> bool {
    let Expression::CallExpression(call) = init else {
        return false;
    };
    // Demotion: a callee whose callback runs eagerly at module load (or whose
    // timing is not a plain identifier or named member) keeps the old reading.
    match &call.callee {
        Expression::Identifier(_) => {}
        Expression::StaticMemberExpression(member)
            if !EAGER_CALLBACK_METHODS.contains(&member.property.name.as_str()) => {}
        _ => return false,
    }
    call.arguments.iter().any(|arg| {
        matches!(
            arg,
            Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_)
        )
    })
}

/// Parameter facts for the owner signature (issue #4102): `(Some(n), names)`
/// when every parameter is a plain binding identifier and there is no rest
/// parameter; `(None, [])` otherwise (destructuring, rest, or empty list is
/// still resolvable — a zero-parameter function is `Some(0)`).
fn parameter_facts(params: &FormalParameters<'_>) -> (Option<usize>, Vec<String>) {
    if params.rest.is_some() {
        return (None, Vec::new());
    }
    let mut names = Vec::with_capacity(params.items.len());
    for item in &params.items {
        match binding_identifier_name(&item.pattern) {
            Some(name) => names.push(name.to_string()),
            // Destructured / pattern parameters cannot be mapped to an
            // argument position — fail closed to unknown arity.
            None => return (None, Vec::new()),
        }
    }
    (Some(names.len()), names)
}

pub(crate) fn owner_from_function(
    file: &Path,
    source: &SourceText<'_>,
    name: &str,
    func: &Function<'_>,
    owner_kind: OwnerKind,
    decorated: bool,
    imports: &Shared<TypeScriptImport>,
) -> TypeScriptOwner {
    let (arity, params) = parameter_facts(&func.params);
    TypeScriptOwner {
        name: name.to_string(),
        file: file.to_path_buf(),
        start_line: source.line_for_offset(func.span.start as usize),
        end_line: source.line_for_offset(func.span.end as usize),
        owner_kind,
        class_name: None,
        decorated,
        exported_as_default: false,
        imports: imports.clone(),
        method_kind: TypeScriptMethodKind::Ordinary,
        class_default_export: false,
        default_object_keys: Vec::new(),
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        rebound_export_slots: Vec::new(),
        constructor_callback: false,
        module_entries: Vec::new(),
        params,
        arity,
        source_text: Some(source[func.span.start as usize..func.span.end as usize].to_string()),
    }
}

pub(crate) fn owner_from_arrow(
    file: &Path,
    source: &SourceText<'_>,
    name: &str,
    arrow: &ArrowFunctionExpression<'_>,
    owner_start: u32,
    decorated: bool,
    imports: &Shared<TypeScriptImport>,
) -> TypeScriptOwner {
    let (arity, params) = parameter_facts(&arrow.params);
    TypeScriptOwner {
        name: name.to_string(),
        file: file.to_path_buf(),
        start_line: source.line_for_offset(owner_start as usize),
        end_line: source.line_for_offset(arrow.span.end as usize),
        owner_kind: arrow_owner_kind(file, source, name, arrow.span.start, arrow.span.end),
        class_name: None,
        decorated,
        exported_as_default: false,
        imports: imports.clone(),
        method_kind: TypeScriptMethodKind::Ordinary,
        class_default_export: false,
        default_object_keys: Vec::new(),
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        rebound_export_slots: Vec::new(),
        constructor_callback: false,
        module_entries: Vec::new(),
        params,
        arity,
        source_text: Some(source[arrow.span.start as usize..arrow.span.end as usize].to_string()),
    }
}

/// Marks an ordinary method [`TypeScriptMethodKind::ReplacedByAssignment`]
/// when a top-level `Class.prototype.NAME = ...` (instance) or
/// `Class.NAME = ...` (static) statement of the file replaces it (#16314,
/// RIPR-SPEC-0243 rule 29). `declared_class` is the class name the owner's
/// own statement declares in module scope: an owner of an inline
/// `exports.Cart = class {}` has none, so a same-named declaration or local
/// never marks it.
fn mark_replaced_by_assignment(
    owner: &mut TypeScriptOwner,
    declared_class: Option<&str>,
    replaced: &std::collections::BTreeSet<(String, String, bool)>,
) {
    let is_static = match owner.owner_kind {
        OwnerKind::Method => false,
        OwnerKind::ClassMethod => true,
        _ => return,
    };
    if owner.method_kind == TypeScriptMethodKind::Ordinary
        && let Some(class_name) = declared_class
        && owner.class_name.as_deref() == Some(class_name)
        && replaced.contains(&(class_name.to_string(), owner.name.clone(), is_static))
    {
        owner.method_kind = TypeScriptMethodKind::ReplacedByAssignment;
    }
}

/// The prototype member writes of the file outside its comments (#19460);
/// see `prototype_write_guard::source_prototype_member_writes`. Strings stay
/// readable because a member key can be one (`p['total'] = ...`).
fn source_prototype_member_writes(
    program: &oxc_ast::ast::Program<'_>,
) -> super::prototype_write_guard::PrototypeWrites {
    let source = program.source_text;
    if !source.contains("rototype") && !source.contains("__proto__") {
        return super::prototype_write_guard::PrototypeWrites::default();
    }
    let comments: Vec<std::ops::Range<usize>> = program
        .comments
        .iter()
        .map(|comment| comment.span.start as usize..comment.span.end as usize)
        .collect();
    let visible = super::tests_extract::blank_ranges(source, &comments);
    super::prototype_write_guard::source_prototype_member_writes(&visible)
}

/// Marks an instance method, getter or setter of a class
/// [`TypeScriptMethodKind::PrototypeWritten`] when its file writes to a
/// prototype without a statement rule 29 reads (#19460): every such member
/// for a write that names none, the named one otherwise. The scan does not
/// tell which class a prototype belongs to, so a write to another
/// constructor's prototype in the same file also withholds. A method another
/// rule already made unreachable keeps that cause.
fn mark_prototype_written(
    owner: &mut TypeScriptOwner,
    writes: &super::prototype_write_guard::PrototypeWrites,
) {
    if owner.owner_kind == OwnerKind::Method
        && owner.class_name.is_some()
        && matches!(
            owner.method_kind,
            TypeScriptMethodKind::Ordinary
                | TypeScriptMethodKind::Getter
                | TypeScriptMethodKind::Setter
        )
        && (writes.dynamic || writes.named.contains(&owner.name))
    {
        owner.method_kind = TypeScriptMethodKind::PrototypeWritten;
    }
}

/// The class name an anonymous default-exported class carries: an ES
/// `export default class {}` is named `default` at runtime, and an inline
/// `module.exports = class {}` is the module's whole export under any local
/// name. Its members get that name so the class-method relation, which needs
/// one, can credit a default import or a whole-module `require` (#16349).
/// `default` is a reserved word, so no same-file `new default()` or
/// `default.member()` can match it; a named class keeps its own name.
fn name_anonymous_default_class(class: &Class<'_>, owners: &mut [TypeScriptOwner]) {
    if class.id.is_some() {
        return;
    }
    for owner in owners {
        if owner.class_name.is_none() {
            owner.class_name = Some("default".to_string());
        }
    }
}

pub(crate) fn owners_from_class(
    class: &Class<'_>,
    file: &Path,
    source: &SourceText<'_>,
    imports: &Shared<TypeScriptImport>,
) -> Vec<TypeScriptOwner> {
    let mut owners = Vec::new();
    let class_decorated = !class.decorators.is_empty();
    let class_name = class
        .id
        .as_ref()
        .map(|identifier| identifier.name.as_str().to_string());
    let overwritten = super::overwritten_methods::overwritten_method_starts(class);
    let shadowed = super::overwritten_methods::field_shadowed_method_starts(class);
    let replaced = super::overwritten_methods::constructor_replaced_method_starts(class);
    for element in &class.body.body {
        // A bodiless overload signature, `abstract` method or `declare class`
        // member defines nothing at runtime: it is no owner, and as one it
        // made the real implementation a duplicate name that
        // instance-factory receivers refuse (#18442).
        if let ClassElement::MethodDefinition(method) = element
            && method.value.body.is_some()
            && let Some(mut owner) = owner_from_method(
                method,
                file,
                source,
                class_decorated,
                class_name.as_deref(),
                imports,
            )
        {
            if overwritten.contains(&method.span.start) {
                owner.method_kind = TypeScriptMethodKind::Overwritten;
            } else if shadowed.contains(&method.span.start) {
                owner.method_kind = TypeScriptMethodKind::FieldShadowed;
            } else if replaced.contains(&method.span.start) {
                owner.method_kind = TypeScriptMethodKind::ReplacedInConstructor;
            }
            owners.push(owner);
        }
    }
    owners
}

pub(crate) fn owner_from_method(
    method: &MethodDefinition<'_>,
    file: &Path,
    source: &SourceText<'_>,
    class_decorated: bool,
    class_name: Option<&str>,
    imports: &Shared<TypeScriptImport>,
) -> Option<TypeScriptOwner> {
    let name = method_key_name(method)?;
    let (arity, params) = parameter_facts(&method.value.params);
    Some(TypeScriptOwner {
        name,
        file: file.to_path_buf(),
        start_line: source.line_for_offset(method.span.start as usize),
        end_line: source.line_for_offset(method.span.end as usize),
        owner_kind: if method.r#static {
            OwnerKind::ClassMethod
        } else {
            OwnerKind::Method
        },
        class_name: class_name.map(str::to_string),
        decorated: class_decorated || !method.decorators.is_empty(),
        exported_as_default: false,
        imports: imports.clone(),
        method_kind: match method.kind {
            oxc_ast::ast::MethodDefinitionKind::Constructor => TypeScriptMethodKind::Constructor,
            oxc_ast::ast::MethodDefinitionKind::Get => TypeScriptMethodKind::Getter,
            oxc_ast::ast::MethodDefinitionKind::Set => TypeScriptMethodKind::Setter,
            oxc_ast::ast::MethodDefinitionKind::Method => TypeScriptMethodKind::Ordinary,
        },
        class_default_export: false,
        default_object_keys: Vec::new(),
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        rebound_export_slots: Vec::new(),
        constructor_callback: false,
        module_entries: Vec::new(),
        params,
        arity,
        source_text: Some(source[method.span.start as usize..method.span.end as usize].to_string()),
    })
}

pub(crate) fn binding_identifier_name<'a>(pattern: &'a BindingPattern<'a>) -> Option<&'a str> {
    match pattern {
        BindingPattern::BindingIdentifier(identifier) => Some(identifier.name.as_str()),
        _ => None,
    }
}

/// A class method's owner name: a plain identifier, or a `#private` name kept
/// with its `#` so it can never collide with a public member of the same name
/// and cannot match a test's `receiver.name(` needle (#10440).
pub(super) fn method_key_name(method: &MethodDefinition<'_>) -> Option<String> {
    if method.computed {
        return None;
    }
    match &method.key {
        PropertyKey::PrivateIdentifier(identifier)
            if method.kind == oxc_ast::ast::MethodDefinitionKind::Method =>
        {
            Some(format!("#{}", identifier.name))
        }
        PropertyKey::PrivateIdentifier(_) => None,
        key => property_key_name(key),
    }
}

/// `true` for an owner extracted from a `#private` class member. Tests cannot
/// name it, so reach is established only through a public caller (#10440).
pub(crate) fn is_private_member_owner(owner: &TypeScriptOwner) -> bool {
    owner.name.starts_with('#')
}

/// A class field's owner name, spelled like [`method_key_name`] spells it.
pub(super) fn method_field_key(key: &PropertyKey<'_>) -> Option<String> {
    match key {
        PropertyKey::PrivateIdentifier(identifier) => Some(format!("#{}", identifier.name)),
        key => property_key_name(key),
    }
}

pub(crate) fn property_key_name(key: &PropertyKey<'_>) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(identifier) => Some(identifier.name.to_string()),
        _ => None,
    }
}

pub(crate) fn function_owner_kind(
    file: &Path,
    source: &str,
    name: &str,
    start: u32,
    end: u32,
) -> OwnerKind {
    if looks_like_component_owner(file, source, name, start, end) {
        OwnerKind::Component
    } else {
        OwnerKind::Function
    }
}

pub(crate) fn arrow_owner_kind(
    file: &Path,
    source: &str,
    name: &str,
    start: u32,
    end: u32,
) -> OwnerKind {
    if looks_like_component_owner(file, source, name, start, end) {
        OwnerKind::Component
    } else {
        OwnerKind::ArrowFunction
    }
}

pub(crate) fn looks_like_component_owner(
    file: &Path,
    source: &str,
    name: &str,
    start: u32,
    end: u32,
) -> bool {
    if !matches!(
        file.extension().and_then(|extension| extension.to_str()),
        Some("tsx" | "jsx")
    ) || !starts_with_uppercase(name)
    {
        return false;
    }
    let start = start as usize;
    let end = end as usize;
    let Some(slice) = source.get(start..end) else {
        return false;
    };
    contains_jsx_like_return(slice)
}

pub(crate) fn starts_with_uppercase(name: &str) -> bool {
    name.chars().next().is_some_and(|ch| ch.is_uppercase())
}

pub(crate) fn contains_jsx_like_return(slice: &str) -> bool {
    slice.contains("return <")
        || slice.contains("=> <")
        || slice
            .split("return (")
            .skip(1)
            .any(|tail| tail.trim_start().starts_with('<'))
        || slice
            .split("=> (")
            .skip(1)
            .any(|tail| tail.trim_start().starts_with('<'))
}

pub(crate) fn extract_imports_from_statements(
    statements: &[Statement<'_>],
) -> Vec<TypeScriptImport> {
    extract_imports_from_statements_inner(statements, true, RequireScope::WholeFile).0
}

/// Imports for a TEST file (#7507): `export { x } from './y'` re-exports are
/// NOT imports — recording them as `imported/local` bindings lets a test
/// file's own re-export anchor a bare `owner(...)` call to the owner module,
/// and a file-level `const owner = ...` shadow is then missed (file-level
/// bindings never shadow imports). Owner-module indexing keeps the
/// re-export hop via `extract_imports_from_statements`.
pub(crate) fn extract_imports_for_test_file(
    statements: &oxc_allocator::Vec<'_, Statement<'_>>,
) -> Vec<TypeScriptImport> {
    imports_and_plain_require_local(statements).0
}

pub(super) fn imports_and_plain_require_local(
    statements: &[Statement<'_>],
) -> (Vec<TypeScriptImport>, Option<String>) {
    extract_imports_from_statements_inner(statements, false, RequireScope::WholeFile)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RequireScope {
    WholeFile,
    DirectDeclaration,
}

/// The registration caller has already checked the file's loader. Direct
/// bindings can come from this declaration alone. Namespace picks always
/// come from the whole-file read, even in a multi-declarator declaration.
pub(super) fn direct_declaration_imports(statement: &Statement<'_>) -> Vec<TypeScriptImport> {
    extract_imports_from_statements_inner(
        std::slice::from_ref(statement),
        false,
        RequireScope::DirectDeclaration,
    )
    .0
}

fn extract_imports_from_statements_inner(
    statements: &[Statement<'_>],
    include_reexports: bool,
    require_scope: RequireScope,
) -> (Vec<TypeScriptImport>, Option<String>) {
    let mut plain_require_local = None;
    let mut out: Vec<TypeScriptImport> = Vec::new();
    // A file that binds its own `require` (`const require = ...`,
    // `function require()`) is not calling Node's loader, so a `require()`
    // call there says nothing about which module a local comes from (#10401).
    // The ambient-`require` contract of `createRequire(import.meta.url)` keeps
    // its reading.
    let mut top_level_names = Vec::new();
    // A block-level `function require()` hoists in sloppy CommonJS, so count it
    // as a file-level binding (the conservative reading).
    super::tests_extract::collect_registration_scope_names(statements, &mut top_level_names, false);
    // ES imports hoist, so the loader predicate sees all of them whatever their
    // position relative to `const require = createRequire(...)`.
    // In a direct declaration the caller has checked the ambient loader,
    // or is collecting ESM imports to perform the check itself (#10724).
    let whole_file = require_scope == RequireScope::WholeFile;
    let require_is_ambient =
        !whole_file || !top_level_names.iter().any(|name| name == "require") || {
            let es_imports: Vec<TypeScriptImport> = statements
                .iter()
                .filter(|statement| matches!(statement, Statement::ImportDeclaration(_)))
                .flat_map(direct_declaration_imports)
                .collect();
            super::admission::program_require_is_known(statements, &es_imports, false)
        };
    // Names the file assigns to anywhere (computed on the first mutable
    // `require()` binding).
    let mut written_names: Option<std::collections::HashSet<String>> = None;
    // Names a non-`require()` file-level declaration re-declares (computed on
    // the first mutable `require()` binding).
    let mut redeclared_names: Option<std::collections::HashSet<String>> = None;
    // `const lib = require('./y')` namespace bindings, so a member picked off
    // `lib` later reads as that module's member (#10447).
    let mut namespaces: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    // Names whose members the file may replace (computed on the first
    // namespace binding).
    let mut mutated_names: Option<std::collections::HashSet<String>> = None;
    // `import * as lib from './y'` namespace bindings whose members the file
    // never replaces, so `const f = lib.f` picks the module's own export `f`
    // (#18016). An ES namespace object is read-only, but a rebinding spelling
    // such as `lib.f = stub` still goes through `member_mutations`.
    let mut es_namespaces: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut es_mutated_names: Option<std::collections::HashSet<String>> = None;
    for (position, stmt) in statements.iter().enumerate() {
        // ES module import declarations: `import { x } from './y'`
        if let Statement::ImportDeclaration(import) = stmt {
            if import.import_kind == ImportOrExportKind::Type {
                continue;
            }
            let source = import.source.value.to_string();
            let Some(specifiers) = &import.specifiers else {
                continue;
            };
            for specifier in specifiers {
                match specifier {
                    ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
                        if specifier.import_kind == ImportOrExportKind::Type {
                            continue;
                        }
                        let Some(imported) = module_export_name_text(&specifier.imported) else {
                            continue;
                        };
                        push_unique_import(
                            &mut out,
                            TypeScriptImport {
                                source: source.clone(),
                                imported: Some(imported),
                                local: specifier.local.name.as_str().to_string(),
                                namespace: false,
                            },
                        );
                    }
                    ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier) => {
                        push_unique_import(
                            &mut out,
                            TypeScriptImport {
                                source: source.clone(),
                                imported: Some("default".to_string()),
                                local: specifier.local.name.as_str().to_string(),
                                namespace: false,
                            },
                        );
                    }
                    ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier) => {
                        if whole_file
                            && !es_mutated_names
                                .get_or_insert_with(|| member_mutations_with(statements, false))
                                .contains(specifier.local.name.as_str())
                        {
                            es_namespaces
                                .insert(specifier.local.name.as_str().to_string(), source.clone());
                        }
                        push_unique_import(
                            &mut out,
                            TypeScriptImport {
                                source: source.clone(),
                                imported: None,
                                local: specifier.local.name.as_str().to_string(),
                                namespace: true,
                            },
                        );
                    }
                }
            }
            continue;
        }

        // Simple re-exports: `export { x } from './y'`
        // These appear as ExportNamedDeclaration with a source string and no
        // inline declaration.  We record each re-exported specifier as an
        // import so that `import_source_matches_owner` can resolve the
        // re-export chain one hop back. Test files never use this hop
        // (#7507): their re-exports are not imports.
        if let Statement::ExportNamedDeclaration(export) = stmt {
            if !include_reexports {
                continue;
            }
            if export.declaration.is_none()
                && let Some(re_source) = &export.source
            {
                let src = re_source.value.to_string();
                for specifier in &export.specifiers {
                    if specifier.export_kind == ImportOrExportKind::Type {
                        continue;
                    }
                    let Some(local_name) = module_export_name_text(&specifier.local) else {
                        continue;
                    };
                    let exported_name = module_export_name_text(&specifier.exported)
                        .unwrap_or_else(|| local_name.clone());
                    push_unique_import(
                        &mut out,
                        TypeScriptImport {
                            source: src.clone(),
                            imported: Some(local_name),
                            local: exported_name,
                            namespace: false,
                        },
                    );
                }
            }
            continue;
        }

        // TypeScript `import x = require('./y')` compiles to `const x =
        // require('./y')` and records the same namespace binding (#16365).
        if let Some((name, source_str)) = super::export_equals::import_equals_require(stmt) {
            if !require_is_ambient {
                continue;
            }
            if whole_file
                && !mutated_names
                    .get_or_insert_with(|| member_mutations(statements))
                    .contains(name)
            {
                namespaces.insert(name.to_string(), source_str.clone());
            }
            push_unique_import(
                &mut out,
                TypeScriptImport {
                    source: source_str,
                    imported: Some("default".to_string()),
                    local: name.to_string(),
                    namespace: true,
                },
            );
            continue;
        }

        // CommonJS require(): `const { x } = require('./y')` or
        // `const x = require('./y')`.
        // Only handles the simple synchronous require() form with a string
        // literal path.  Dynamic require / factory-returning requires are
        // fail-closed (not extracted → no import match → caller emits
        // `typescript_target_unresolved` when ownership cannot resolve).
        if let Statement::VariableDeclaration(var_decl) = stmt {
            for declarator in &var_decl.declarations {
                let Some(init) = &declarator.init else {
                    // #17781: a test file's `let P;` that every write sets to
                    // one literal `require()`, as a `beforeEach` that resets
                    // modules does, holds that module like a `const`.
                    if let Some(name) = binding_identifier_name(&declarator.id)
                        && require_is_ambient
                        && !include_reexports
                        && whole_file
                        && top_level_names
                            .iter()
                            .filter(|other| *other == name)
                            .count()
                            == 1
                        && let Some(source) =
                            super::hook_require::hook_assigned_require_source(statements, name)
                    {
                        push_unique_import(
                            &mut out,
                            TypeScriptImport {
                                source,
                                imported: Some("default".to_string()),
                                local: name.to_string(),
                                namespace: true,
                            },
                        );
                    }
                    continue;
                };
                // One member of an ES namespace import: a top-level `const f =
                // lib.f` (or `lib.default`) binds the module's export, the twin
                // of `import { f }` (#18016). Only a `const` binding is read:
                // it cannot be reassigned, so every later `f(...)` reaches it.
                if var_decl.kind == oxc_ast::ast::VariableDeclarationKind::Const
                    && !var_decl.declare
                    && let Some(local) = binding_identifier_name(&declarator.id)
                    && let Some((member_source, member)) = es_namespace_member(init, &es_namespaces)
                {
                    push_unique_import(
                        &mut out,
                        TypeScriptImport {
                            source: member_source,
                            imported: Some(member),
                            local: local.to_string(),
                            namespace: false,
                        },
                    );
                    continue;
                }
                if !require_is_ambient {
                    continue;
                }
                // A `let`/`var` binding the file assigns to again may no longer
                // hold the module's export, so it is not an import (#10401). A
                // `const` cannot be reassigned.
                let mutable = var_decl.kind != oxc_ast::ast::VariableDeclarationKind::Const;
                // A `var` binding that a file-level declaration other than a
                // `require()` re-declares (`var { Cart } = require('./cart');
                // var Cart = class {}`, or a hoisted `function Cart() {}`)
                // holds whichever value was written last, which this scan does
                // not order, so it is not an import (#14088). Two `require()`
                // bindings of one name stay recorded, both of them: the
                // admission scan reads the package one, and a relation that
                // needs one module tells them apart by the record.
                let mut written = |name: &str| {
                    mutable
                        && (redeclared_names
                            .get_or_insert_with(|| {
                                names_redeclared_beside_require(statements, &top_level_names)
                            })
                            .contains(name)
                            || written_names
                                .get_or_insert_with(|| identifier_writes(statements))
                                .contains(name))
                };
                // One member of a literal require: `const f = require('./y').f`
                // picks the named export `f` out of the module (#9188). It is
                // the twin of `const { f } = require('./y')`, so it records the
                // same named import. A call on the member or a computed key
                // other than a string literal is not read.
                if let Some((member_source, member)) = require_member_source(init, &namespaces)
                    && let Some(name) = binding_identifier_name(&declarator.id)
                {
                    if written(name) {
                        continue;
                    }
                    push_unique_import(
                        &mut out,
                        TypeScriptImport {
                            source: member_source,
                            imported: Some(member),
                            local: name.to_string(),
                            namespace: false,
                        },
                    );
                    continue;
                }
                let direct_source = require_string_literal_source(init);
                // `const { f } = lib` destructures a `const lib = require(...)`
                // namespace like `require(...)` itself (#10447).
                let Some(source_str) = direct_source
                    .clone()
                    .or_else(|| namespace_source(init, &namespaces))
                else {
                    continue;
                };
                // Simple binding: `const x = require('./y')`
                if let Some(name) = binding_identifier_name(&declarator.id) {
                    if direct_source.is_none() || written(name) {
                        continue;
                    }
                    // A namespace whose members the file replaces
                    // (`lib.f = stub`) no longer holds the module's export
                    // there, so members read off it are not imports.
                    if whole_file
                        && !mutable
                        && !mutated_names
                            .get_or_insert_with(|| member_mutations(statements))
                            .contains(name)
                    {
                        namespaces.insert(name.to_string(), source_str.clone());
                    }
                    push_unique_import(
                        &mut out,
                        TypeScriptImport {
                            source: source_str.clone(),
                            imported: Some("default".to_string()),
                            local: name.to_string(),
                            namespace: true, // namespace-like: callers access via x.method
                        },
                    );
                    continue;
                }
                // Destructured binding: `const { x, y: z } = require('./y')`
                if let BindingPattern::ObjectPattern(obj) = &declarator.id {
                    for prop in &obj.properties {
                        let Some(key_name) = object_binding_key_name(prop) else {
                            continue;
                        };
                        // The local is the plain binding, with or without a
                        // default (`{ f: g }`, `{ f: g = 1 }`). A nested pattern
                        // (`{ a: { b } }`) binds other names, so it records
                        // nothing rather than a wrong local.
                        let local_name = match &prop.value {
                            BindingPattern::BindingIdentifier(id) => id.name.to_string(),
                            BindingPattern::AssignmentPattern(with_default) => {
                                match binding_identifier_name(&with_default.left) {
                                    Some(name) => name.to_string(),
                                    None => continue,
                                }
                            }
                            _ => continue,
                        };
                        if written(&local_name) {
                            continue;
                        }
                        // A prior declaration, sibling default or hoisted dependency
                        // can change the module before the property is read.
                        if position == 0
                            && var_decl.kind == oxc_ast::ast::VariableDeclarationKind::Const
                            && var_decl.declarations.len() == 1
                            && obj.properties.len() == 1
                            && obj.rest.is_none()
                            && direct_source.is_some()
                            && matches!(init, Expression::CallExpression(call) if call.arguments.len() == 1)
                            && matches!(prop.value, BindingPattern::BindingIdentifier(_))
                            && !statements.iter().any(|statement| {
                                matches!(
                                    statement,
                                    Statement::ImportDeclaration(_)
                                        | Statement::ExportAllDeclaration(_)
                                        | Statement::ExportNamedDeclaration(_)
                                )
                            })
                        {
                            plain_require_local = Some(local_name.clone());
                        }
                        push_unique_import(
                            &mut out,
                            TypeScriptImport {
                                source: source_str.clone(),
                                imported: Some(key_name.to_string()),
                                local: local_name,
                                namespace: false,
                            },
                        );
                    }
                }
            }
        }
    }
    (out, plain_require_local)
}

/// The names declared at file level more often than program-level
/// `require("<literal>")` declarators bind them: some other declaration (a
/// second `var`, a function, a function a sloppy block hoists, a `require()`
/// pattern the extractor does not read) binds the name too. `top_level_names`
/// lists every file-level declaration, once each.
fn names_redeclared_beside_require(
    statements: &[Statement<'_>],
    top_level_names: &[String],
) -> std::collections::HashSet<String> {
    let mut declared: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for name in top_level_names {
        *declared.entry(name.as_str()).or_insert(0) += 1;
    }
    if declared.values().all(|count| *count < 2) {
        return std::collections::HashSet::new();
    }
    let mut required: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let no_namespaces = std::collections::HashMap::new();
    for stmt in statements {
        let Statement::VariableDeclaration(declaration) = stmt else {
            continue;
        };
        for declarator in &declaration.declarations {
            let Some(init) = &declarator.init else {
                continue;
            };
            // Count exactly the locals the extractor records for this
            // declarator. A local it does not record (a nested pattern, a
            // rest element, an array pattern) is another declaration of the
            // name, so it must not balance one out (#14154 review).
            let mut count = |name: &str| *required.entry(name.to_string()).or_insert(0) += 1;
            if require_member_source(init, &no_namespaces).is_some() {
                if let Some(name) = binding_identifier_name(&declarator.id) {
                    count(name);
                }
                continue;
            }
            if require_string_literal_source(init).is_none() {
                continue;
            }
            if let Some(name) = binding_identifier_name(&declarator.id) {
                count(name);
                continue;
            }
            let BindingPattern::ObjectPattern(object) = &declarator.id else {
                continue;
            };
            for property in &object.properties {
                if object_binding_key_name(property).is_none() {
                    continue;
                }
                match &property.value {
                    BindingPattern::BindingIdentifier(id) => count(id.name.as_str()),
                    BindingPattern::AssignmentPattern(with_default) => {
                        if let Some(name) = binding_identifier_name(&with_default.left) {
                            count(name);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    declared
        .into_iter()
        .filter(|(name, count)| *count > 1 && *count > required.get(*name).copied().unwrap_or(0))
        .map(|(name, _)| name.to_string())
        .collect()
}

/// Extract the string literal source from a `require('...')` call expression.
///
/// Returns `Some(source)` only for the simple form `require("./literal")`.
/// Dynamic arguments (variables, template literals, concatenations) return
/// `None` so the caller can fail closed.
pub(crate) fn require_string_literal_source(expr: &Expression<'_>) -> Option<String> {
    let Expression::CallExpression(call) = expr else {
        return None;
    };
    let Expression::Identifier(callee) = &call.callee else {
        return None;
    };
    if callee.name.as_str() != "require" {
        return None;
    }
    let first_arg = call.arguments.first()?;
    let oxc_ast::ast::Argument::StringLiteral(literal) = first_arg else {
        return None;
    };
    Some(literal.value.to_string())
}

/// The source and member of `require("<literal>").member` (or the string
/// literal spelling `require("<literal>")["member"]`), for `const f =
/// require("./y").f` (#9188). `None` for any other initializer, so a call on
/// the member, a computed key and a dynamic `require` argument stay unread.
pub(super) fn require_member_source(
    expr: &Expression<'_>,
    namespaces: &std::collections::HashMap<String, String>,
) -> Option<(String, String)> {
    let read = require_member_parts(expr, namespaces)?;
    // `.default` is an ES default only for a transpiled module; a native
    // CommonJS module has no such property, so it is not read as the import.
    (read.1 != "default").then_some(read)
}

fn require_member_parts(
    expr: &Expression<'_>,
    namespaces: &std::collections::HashMap<String, String>,
) -> Option<(String, String)> {
    let module_of = |object: &Expression<'_>| {
        require_string_literal_source(object).or_else(|| namespace_source(object, namespaces))
    };
    match expr {
        Expression::StaticMemberExpression(member) if !member.optional => {
            let source = module_of(&member.object)?;
            Some((source, member.property.name.as_str().to_string()))
        }
        Expression::ComputedMemberExpression(member) if !member.optional => {
            let source = module_of(&member.object)?;
            let Expression::StringLiteral(key) = &member.expression else {
                return None;
            };
            Some((source, key.value.to_string()))
        }
        _ => None,
    }
}

/// `lib.name` or `lib["name"]` read off an ES namespace import: the module
/// and the export name. Optional chains and computed keys other than a string
/// literal are not read.
fn es_namespace_member(
    expr: &Expression<'_>,
    namespaces: &std::collections::HashMap<String, String>,
) -> Option<(String, String)> {
    let (object, name) = match expr {
        Expression::StaticMemberExpression(member) if !member.optional => {
            (&member.object, member.property.name.as_str().to_string())
        }
        Expression::ComputedMemberExpression(member) if !member.optional => {
            let Expression::StringLiteral(key) = &member.expression else {
                return None;
            };
            (&member.object, key.value.to_string())
        }
        _ => return None,
    };
    Some((namespace_source(object, namespaces)?, name))
}

/// The module of a plain identifier naming a `const x = require("<literal>")`
/// namespace binding.
fn namespace_source(
    expr: &Expression<'_>,
    namespaces: &std::collections::HashMap<String, String>,
) -> Option<String> {
    let Expression::Identifier(id) = expr else {
        return None;
    };
    namespaces.get(id.name.as_str()).cloned()
}

/// Extract the key name from an object-pattern binding property.
///
/// Handles `{ x }` (shorthand) and `{ x: y }` (renamed) but not computed
/// keys (`{ [expr]: y }`).
pub(crate) fn object_binding_key_name<'a>(
    prop: &'a oxc_ast::ast::BindingProperty<'a>,
) -> Option<&'a str> {
    if prop.computed {
        return None;
    }
    match &prop.key {
        PropertyKey::StaticIdentifier(ident) => Some(ident.name.as_str()),
        PropertyKey::StringLiteral(lit) => Some(lit.value.as_str()),
        _ => None,
    }
}

pub(crate) fn push_unique_import(out: &mut Vec<TypeScriptImport>, import: TypeScriptImport) {
    if !out.iter().any(|existing| existing == &import) {
        out.push(import);
    }
}

pub(crate) fn push_unique_string(out: &mut Vec<String>, value: String) {
    if !out.iter().any(|existing| existing == &value) {
        out.push(value);
    }
}

pub(crate) fn module_export_name_text(name: &ModuleExportName<'_>) -> Option<String> {
    match name {
        ModuleExportName::IdentifierName(ident) => Some(ident.name.as_str().to_string()),
        ModuleExportName::IdentifierReference(ident) => Some(ident.name.as_str().to_string()),
        ModuleExportName::StringLiteral(literal) => Some(literal.value.to_string()),
    }
}

// ── Owner-extraction gap detection (#4104-A) ─────────────────────────────────

/// Detect the first changed owner-shaped construct the syntax-first owner
/// extractor does not index (#4104-A).
///
/// Real producer for the `typescript_owner_extraction_partial` named
/// limitation (classification-neutral additive disclosure, mirroring
/// `typescript_test_extraction_partial`): the owner universe still contains
/// exactly what `extract_owners` extracts; this function only reports that
/// it is PARTIAL for the changed lines, so a silent zero-finding result
/// (`analysis_complete: true`, no findings, no other limitations) is known
/// to mean "the changed line sits in an unsupported owner shape", not "the
/// changed behavior has no owning seam".
///
/// Detected shapes (bounded preview slice — extracting these shapes is a
/// separate backlog item; this lane only discloses them):
///
/// - `class C { f = (a) => {...} }` — arrow-function class fields.
/// - `class C { limit = a > 1 ? 10 : 20 }` — class field initializers
///   (#20705).
/// - `class C { #adjust(a) {...} }` (also string/numeric/computed keys) —
///   class methods whose key the extractor cannot name.
/// - `class C { static {...} }` — class static blocks.
/// - `class C { accessor level = 1 }` — TC39 auto-accessors.
/// - `enum PlanRate { Basic = 9 }` — TS enum member value changes.
/// - `namespace Pricing { export function tax ... }` — TS module/namespace
///   declarations.
///
/// Returns `None` when the file fails to parse (parse-error disclosure owns
/// that case), when no changed line is supplied, or when every changed line
/// falls inside supported owner shapes (the negative-control contract).
pub(crate) fn detect_owner_extraction_gap(
    file: &Path,
    source: &str,
    changed_lines: &[usize],
    workspace_root: &Path,
    alias_map: Option<&super::tsconfig::TsAliasMap>,
) -> Option<TypeScriptOwnerExtractionGap> {
    if changed_lines.is_empty() {
        return None;
    }
    let changed: std::collections::HashSet<usize> = changed_lines.iter().copied().collect();
    // Parse-error content yields default (empty) facts, which correctly
    // produces no gap — parse-error disclosure owns that case.
    let facts =
        super::extraction_cache::phase_two_facts_cached(file, source, workspace_root, alias_map)?;
    for shape in &facts.gap_shapes {
        if let Some(sample_line) =
            (shape.lines.0..=shape.lines.1).find(|line| changed.contains(line))
        {
            return Some(TypeScriptOwnerExtractionGap {
                file: file.to_path_buf(),
                sample_line,
                shape: shape.shape,
                snippet: snippet_for_span(source, shape.span.0, shape.span.1),
            });
        }
    }
    None
}

/// Changed lines that sit inside a runtime enum member (`High = 3,`). The
/// owner extractor indexes no enum, so such a line has no owner and the
/// classifier returns nothing for it; without this the edit is silent apart
/// from the file-level `typescript_owner_extraction_partial` disclosure
/// (#9436). Ambient `declare enum` is type-only and never listed. A file that
/// does not parse yields nothing, as its parse-error disclosure owns it.
pub(crate) fn changed_enum_member_lines(
    file: &Path,
    source: &str,
    changed_lines: &[usize],
    workspace_root: &Path,
    alias_map: Option<&super::tsconfig::TsAliasMap>,
) -> std::collections::BTreeMap<usize, String> {
    // A file without the keyword has no enum; skip the facts lookup.
    if changed_lines.is_empty() || !source.contains("enum") {
        return std::collections::BTreeMap::new();
    }
    let changed: std::collections::HashSet<usize> = changed_lines.iter().copied().collect();
    // Parse-error content yields default (empty) facts, matching the
    // parse-error disclosure owning that case.
    let Some(facts) =
        super::extraction_cache::phase_two_facts_cached(file, source, workspace_root, alias_map)
    else {
        return std::collections::BTreeMap::new();
    };
    let mut lines = std::collections::BTreeMap::new();
    for member in &facts.enum_members {
        for line in (member.lines.0..=member.lines.1).filter(|line| changed.contains(line)) {
            lines.entry(line).or_insert_with(|| member.identity.clone());
        }
    }
    lines
}

/// 1-based inclusive line ranges of top-level ambient declarations
/// (`declare function`, `export declare const`, `declare module 'x' { ... }`,
/// `declare global { ... }`), read from the syntax tree. They are type-only
/// and erased at compile time, so a changed line inside one has no runtime
/// behavior to probe. A file that does not parse yields no ranges, so its
/// lines stay probed.
pub(crate) fn ambient_declaration_lines(
    file: &Path,
    source: &str,
    workspace_root: &Path,
    alias_map: Option<&super::tsconfig::TsAliasMap>,
) -> Vec<(usize, usize)> {
    // Parse-error content yields default (empty) facts, so its lines stay
    // probed — exactly the previous contract.
    super::extraction_cache::phase_two_facts_cached(file, source, workspace_root, alias_map)
        .map(|facts| facts.ambient_ranges)
        .unwrap_or_default()
}

/// Parse-derived facts phase 2 reads per changed file (#10051). One parse
/// per `(path, content)` serves all three phase-2 consumers, which used to
/// re-parse the changed file three separate times (~2.0 s on a 5 MB file
/// per save). Every fact is a pure function of the source bytes; the
/// per-diff `changed_lines` filtering happens at call time, so one cached
/// extraction serves every diff of the same content.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct PhaseTwoFacts {
    /// Every unsupported owner shape span in source order. Filtering to the
    /// first entry whose line range intersects a changed line reproduces the
    /// previous first-hit short-circuit exactly.
    pub(crate) gap_shapes: Vec<GapShape>,
    /// Sorted, disjoint unsupported private-member spans. A changed line in
    /// one must not inherit an enclosing public owner's test relations.
    pub(crate) private_member_boundaries: Vec<(usize, usize)>,
    /// Non-declare enum members with `EnumName::member_name` identities (the
    /// names, not the lines, identify a member so finding ids survive line
    /// shifts).
    pub(crate) enum_members: Vec<EnumMember>,
    /// 1-based inclusive line ranges of top-level ambient declarations.
    pub(crate) ambient_ranges: Vec<(usize, usize)>,
    /// Per-line probe shapes derived from the AST (#11250), resolved so
    /// each covered line carries exactly one shape. Lines with no fact
    /// keep the classifier's line-text fallback.
    pub(crate) probe_shapes: Vec<ProbeShapeFact>,
    /// Bindings with a numeric initializer or nullish fallback on a later line.
    pub(crate) default_bindings: std::collections::BTreeMap<usize, String>,
}

impl PhaseTwoFacts {
    pub(crate) fn probe_shape_for_line(&self, line: usize) -> Option<&TypeScriptProbeShape> {
        self.probe_shapes
            .iter()
            .find(|fact| fact.line == line)
            .map(|fact| &fact.shape)
    }
}

/// One line's AST-derived probe shape (#11250). Modeled on [`GapShape`]:
/// computed from the single parse and persisted with the file facts.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ProbeShapeFact {
    pub(crate) line: usize,
    pub(crate) shape: TypeScriptProbeShape,
}

/// One unsupported owner shape: its disclosure label, byte span (for the
/// snippet), and precomputed 1-based line range (for the changed-line gate).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GapShape {
    /// The disclosure label. The serialized spelling is on-disk cache
    /// identity (#10725): deserialization accepts only the closed label
    /// table and fails closed on anything else.
    pub(crate) shape: &'static str,
    pub(crate) span: (usize, usize),
    pub(crate) lines: (usize, usize),
}

/// Closed label table mirrored from the extractor sites in this file.
/// Unknown labels are a cache-integrity failure, not a new shape:
/// deserializing them must error so the entry is discarded.
const GAP_SHAPE_LABELS: [&str; 10] = [
    "enum declaration",
    "module/namespace declaration",
    "member-assigned function",
    "function inside a top-level call",
    "arrow-function class field",
    "class field initializer",
    "class static block",
    "accessor auto-accessor",
    "class method with unsupported key",
    "module-scope loop or branch",
];

impl serde::Serialize for GapShape {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("GapShape", 3)?;
        state.serialize_field("shape", self.shape)?;
        state.serialize_field("span", &self.span)?;
        state.serialize_field("lines", &self.lines)?;
        state.end()
    }
}

impl<'de> serde::Deserialize<'de> for GapShape {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Hand-written (not derived): the serde derive adds an implicit
        // `'de: 'static` bound for a borrowed `&'static str` field, which no
        // deserializer can satisfy. Deserializing through an owned body and
        // resolving against the static table keeps the closed-label contract.
        #[derive(serde::Deserialize)]
        struct GapShapeBody {
            shape: String,
            span: (usize, usize),
            lines: (usize, usize),
        }
        let body = <GapShapeBody as serde::Deserialize>::deserialize(deserializer)?;
        let shape = GAP_SHAPE_LABELS
            .iter()
            .find(|label| **label == body.shape)
            .copied()
            .ok_or_else(|| serde::de::Error::custom("unknown gap shape label"))?;
        Ok(GapShape {
            shape,
            span: body.span,
            lines: body.lines,
        })
    }
}

/// One runtime enum member: its 1-based line range and stable identity.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct EnumMember {
    pub(crate) lines: (usize, usize),
    pub(crate) identity: String,
}

/// Extract every phase-2 fact from one already-parsed program (#10071):
/// the parse-free half of the former `extract_phase_two_facts`, so the
/// combined per-file facts cache can derive owners, export facts, and
/// phase-2 facts from ONE parse. Parse errors never reach this fn (the
/// caller substitutes the default facts); every fact is a pure function of
/// the source bytes, and the per-diff `changed_lines` filtering happens at
/// call time, so one extraction serves every diff of the same content.
pub(crate) fn phase_two_facts_from_program(
    program: &oxc_ast::ast::Program<'_>,
    source: &str,
) -> PhaseTwoFacts {
    let text = SourceText::new(source);
    let mut facts = PhaseTwoFacts::default();
    collect_gap_shapes(&program.body, &text, &mut facts.gap_shapes);
    // A prototype method the extractor owns (#17565) is no gap.
    let owned: Vec<(usize, usize)> = super::prototype_methods::prototype_methods(program)
        .iter()
        .map(|method| {
            (
                method.function.span.start as usize,
                method.function.span.end as usize,
            )
        })
        .collect();
    if !owned.is_empty() {
        facts.gap_shapes.retain(|shape| {
            shape.shape != "member-assigned function" || !owned.contains(&shape.span)
        });
    }
    // Neither is an arrow-function field that is one.
    let fields = super::arrow_fields::field_spans(&program.body);
    if !fields.is_empty() {
        facts.gap_shapes.retain(|shape| {
            shape.shape != "arrow-function class field" || !fields.contains(&shape.span)
        });
    }
    if source.contains('#') {
        collect_private_member_boundaries(program, &text, &mut facts);
    }
    collect_enum_members(&program.body, source, &text, &mut facts.enum_members);
    collect_ambient_ranges(&program.body, &text, &mut facts.ambient_ranges);
    facts.probe_shapes = collect_probe_shapes(program, &text, &mut facts.default_bindings);
    facts
}

/// The ordinary owner extractor is shallow. Walk private members separately
/// to disclose unsupported nested members without inventing nested ownership
/// or changing the extraction-order priority of existing public owners.
fn collect_private_member_boundaries(
    program: &oxc_ast::ast::Program<'_>,
    source: &SourceText<'_>,
    facts: &mut PhaseTwoFacts,
) {
    let mut admitted: std::collections::BTreeSet<(u32, u32)> =
        super::arrow_fields::field_spans(&program.body)
            .into_iter()
            .map(|(start, end)| (start as u32, end as u32))
            .collect();
    for statement in &program.body {
        let class = match statement {
            Statement::ClassDeclaration(class) => Some(class.as_ref()),
            Statement::ExportNamedDeclaration(export) => match export.declaration.as_ref() {
                Some(Declaration::ClassDeclaration(class)) => Some(class.as_ref()),
                _ => None,
            },
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                ExportDefaultDeclarationKind::ClassDeclaration(class) => Some(class.as_ref()),
                _ => None,
            },
            // The CommonJS class expressions whose members are owners:
            // `exports.Cart = class ...` / `module.exports.Cart = class ...`
            // (#16275) and `module.exports = class ...` (#16252).
            Statement::ExpressionStatement(_) => commonjs_named_class_export(statement)
                .map(|(_, class)| class)
                .or_else(|| commonjs_whole_class_export(statement)),
            _ => None,
        };
        if let Some(class) = class {
            for element in &class.body.body {
                if let ClassElement::MethodDefinition(method) = element
                    && matches!(method.key, PropertyKey::PrivateIdentifier(_))
                    && method_key_name(method).is_some()
                {
                    admitted.insert((method.span.start, method.span.end));
                }
            }
        }
    }
    struct Boundaries {
        admitted: std::collections::BTreeSet<(u32, u32)>,
        spans: Vec<oxc_span::Span>,
    }
    impl<'a> oxc_ast_visit::Visit<'a> for Boundaries {
        fn visit_method_definition(&mut self, method: &MethodDefinition<'a>) {
            if matches!(method.key, PropertyKey::PrivateIdentifier(_))
                && !self
                    .admitted
                    .contains(&(method.span.start, method.span.end))
            {
                self.spans.push(method.span);
            }
            oxc_ast_visit::walk::walk_method_definition(self, method);
        }

        fn visit_property_definition(&mut self, property: &oxc_ast::ast::PropertyDefinition<'a>) {
            if matches!(property.key, PropertyKey::PrivateIdentifier(_))
                && property.value.as_ref().is_some_and(is_function_value)
                && !self
                    .admitted
                    .contains(&(property.span.start, property.span.end))
            {
                self.spans.push(property.span);
            }
            oxc_ast_visit::walk::walk_property_definition(self, property);
        }

        fn visit_accessor_property(&mut self, property: &oxc_ast::ast::AccessorProperty<'a>) {
            if matches!(property.key, PropertyKey::PrivateIdentifier(_)) {
                self.spans.push(property.span);
            }
            oxc_ast_visit::walk::walk_accessor_property(self, property);
        }
    }
    let mut boundaries = Boundaries {
        admitted,
        spans: Vec::new(),
    };
    oxc_ast_visit::walk::walk_program(&mut boundaries, program);
    let mut disclosed: std::collections::BTreeSet<_> =
        facts.gap_shapes.iter().map(|shape| shape.span).collect();
    for span in boundaries.spans {
        let lines = (
            source.line_for_offset(span.start as usize),
            source.line_for_offset(span.end as usize),
        );
        facts.private_member_boundaries.push(lines);
        if disclosed.insert((span.start as usize, span.end as usize)) {
            facts.gap_shapes.push(GapShape {
                shape: "unextracted private class member",
                span: (span.start as usize, span.end as usize),
                lines,
            });
        }
    }
    facts.private_member_boundaries.sort_unstable();
    let mut disjoint: Vec<(usize, usize)> = Vec::new();
    for &(start, end) in &facts.private_member_boundaries {
        if let Some(last) = disjoint.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
        } else {
            disjoint.push((start, end));
        }
    }
    facts.private_member_boundaries = disjoint;
}

pub(crate) fn unsupported_private_member_ranges(
    file: &Path,
    source: &str,
    workspace_root: &Path,
    alias_map: Option<&super::tsconfig::TsAliasMap>,
) -> Vec<(usize, usize)> {
    if !source.contains('#') {
        return Vec::new();
    }
    super::extraction_cache::phase_two_facts_cached(file, source, workspace_root, alias_map)
        .map(|facts| facts.private_member_boundaries)
        .unwrap_or_default()
}

pub(crate) fn inside_private_member_boundary(ranges: &[(usize, usize)], line: usize) -> bool {
    ranges
        .partition_point(|(start, _)| *start <= line)
        .checked_sub(1)
        .and_then(|index| ranges.get(index))
        .is_some_and(|(_, end)| line <= *end)
}

/// Collect AST probe-shape candidates and resolve them to one shape per
/// line (#11250). Candidates apply in source-start order, so a node that
/// starts later (a statement inside a switch arm, a conditional test
/// inside a return) overwrites an enclosing node's shape for its lines,
/// while lines only the enclosing node covers keep that node's shape (a
/// multiline return-ternary continuation keeps the return's shape).
fn collect_probe_shapes(
    program: &oxc_ast::ast::Program<'_>,
    source: &SourceText<'_>,
    default_bindings: &mut std::collections::BTreeMap<usize, String>,
) -> Vec<ProbeShapeFact> {
    struct Collector<'s, 'facts> {
        default_bindings: &'facts mut std::collections::BTreeMap<usize, String>,
        source: &'s SourceText<'s>,
        candidates: Vec<(u8, usize, usize, usize, TypeScriptProbeShape)>,
        concise_arrow_depth: usize,
        keep_concise_arrow_body: bool,
        top_start: usize,
    }
    impl Collector<'_, '_> {
        fn record_default(&mut self, binding: &BindingPattern<'_>, init: &Expression<'_>) {
            let Some(name) = binding_identifier_name(binding) else {
                return;
            };
            if let Expression::NumericLiteral(literal) = init {
                let line = self.source.line_for_offset(literal.span.start as usize);
                if line > self.source.line_for_offset(binding.span().start as usize) {
                    self.default_bindings.insert(line, name.to_owned());
                }
            }
        }

        fn push(&mut self, span: oxc_span::Span, shape: TypeScriptProbeShape) {
            self.candidates.push((
                1,
                span.start as usize,
                span.end as usize,
                self.top_start,
                shape,
            ));
        }
        /// `(n) => n * 2` as the whole value of a name: what stands after
        /// the arrow is returned.
        fn concise_arrow_value(&mut self, value: &Expression<'_>) {
            if let Expression::ArrowFunctionExpression(arrow) = value.get_inner_expression()
                && arrow.expression
                && let [Statement::ExpressionStatement(body)] = arrow.body.statements.as_slice()
                && !matches!(
                    body.expression.get_inner_expression(),
                    Expression::ArrowFunctionExpression(_)
                )
            {
                if let Expression::ConditionalExpression(conditional) =
                    body.expression.get_inner_expression()
                {
                    self.guard_predicate(conditional.test.span());
                }
                let shape = value_shape(&body.expression);
                self.push(body.expression.span(), shape);
            }
        }
        /// A guard test (`if`/`while`/conditional) outranks a statement
        /// sharing its line (`if (s >= 404) { return 1; }` is the guard's
        /// change, not the return's); other tests rank with statements so
        /// a switch arm's own statement, starting later, wins its line.
        fn predicate(&mut self, span: oxc_span::Span) {
            self.candidates.push((
                1,
                span.start as usize,
                span.end as usize,
                self.top_start,
                TypeScriptProbeShape::new(ProbeFamily::Predicate, DeltaKind::Control),
            ));
        }
        fn guard_predicate(&mut self, span: oxc_span::Span) {
            self.candidates.push((
                2,
                span.start as usize,
                span.end as usize,
                self.top_start,
                TypeScriptProbeShape::new(ProbeFamily::Predicate, DeltaKind::Control),
            ));
        }
    }
    fn is_promise_reject(expression: &Expression<'_>) -> bool {
        let Expression::CallExpression(call) = expression.get_inner_expression() else {
            return false;
        };
        let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression() else {
            return false;
        };
        member.property.name.as_str() == "reject"
            && matches!(member.object.get_inner_expression(), Expression::Identifier(id) if id.name.as_str() == "Promise")
    }
    fn value_shape(expression: &Expression<'_>) -> TypeScriptProbeShape {
        match expression.get_inner_expression() {
            Expression::AwaitExpression(awaited) if is_promise_reject(&awaited.argument) => {
                TypeScriptProbeShape::new(ProbeFamily::ErrorPath, DeltaKind::Control)
            }
            expr if is_promise_reject(expr) => {
                TypeScriptProbeShape::new(ProbeFamily::ErrorPath, DeltaKind::Control)
            }
            Expression::ObjectExpression(_) => {
                TypeScriptProbeShape::new(ProbeFamily::FieldConstruction, DeltaKind::Value)
            }
            Expression::BinaryExpression(binary)
                if matches!(
                    binary.operator,
                    oxc_ast::ast::BinaryOperator::LessThan
                        | oxc_ast::ast::BinaryOperator::LessEqualThan
                        | oxc_ast::ast::BinaryOperator::GreaterThan
                        | oxc_ast::ast::BinaryOperator::GreaterEqualThan
                ) =>
            {
                TypeScriptProbeShape::new(ProbeFamily::Predicate, DeltaKind::Control)
            }
            _ => TypeScriptProbeShape::new(ProbeFamily::ReturnValue, DeltaKind::Value),
        }
    }
    impl<'a> oxc_ast_visit::Visit<'a> for Collector<'_, '_> {
        fn visit_program(&mut self, it: &oxc_ast::ast::Program<'a>) {
            for statement in &it.body {
                self.top_start = oxc_span::GetSpan::span(statement).start as usize;
                oxc_ast_visit::walk::walk_statement(self, statement);
            }
        }
        fn visit_return_statement(&mut self, it: &oxc_ast::ast::ReturnStatement<'a>) {
            let shape = it.argument.as_ref().map_or_else(
                || TypeScriptProbeShape::new(ProbeFamily::ReturnValue, DeltaKind::Value),
                value_shape,
            );
            self.push(it.span, shape);
            if let Some(argument) = &it.argument
                && let Expression::ConditionalExpression(conditional) =
                    argument.get_inner_expression()
            {
                self.guard_predicate(conditional.test.span());
            }
            oxc_ast_visit::walk::walk_return_statement(self, it);
        }
        fn visit_arrow_function_expression(
            &mut self,
            it: &oxc_ast::ast::ArrowFunctionExpression<'a>,
        ) {
            // A concise body is represented as an expression statement;
            // it is a returned value, not a bare call statement. A block
            // body starts a fresh statement context: reset the depth while
            // walking it and restore it afterwards, so statements inside a
            // nested block-bodied arrow or function are not mistaken for
            // the concise body's returned value.
            let saved = self.concise_arrow_depth;
            self.concise_arrow_depth = if it.expression { saved + 1 } else { 0 };
            self.keep_concise_arrow_body = it.expression;
            oxc_ast_visit::walk::walk_arrow_function_expression(self, it);
            self.keep_concise_arrow_body = false;
            self.concise_arrow_depth = saved;
        }
        fn visit_function_body(&mut self, it: &oxc_ast::ast::FunctionBody<'a>) {
            // A function body is a fresh statement context, like a block
            // arrow body: statements inside it are not a concise arrow's
            // returned value. The one exception is a concise arrow's own
            // body, which the arrow visitor marks so its single expression
            // statement keeps the returned-value treatment.
            if self.keep_concise_arrow_body {
                self.keep_concise_arrow_body = false;
                oxc_ast_visit::walk::walk_function_body(self, it);
                return;
            }
            let saved = std::mem::take(&mut self.concise_arrow_depth);
            oxc_ast_visit::walk::walk_function_body(self, it);
            self.concise_arrow_depth = saved;
        }
        fn visit_throw_statement(&mut self, it: &oxc_ast::ast::ThrowStatement<'a>) {
            self.push(
                it.span,
                TypeScriptProbeShape::new(ProbeFamily::ErrorPath, DeltaKind::Control),
            );
            oxc_ast_visit::walk::walk_throw_statement(self, it);
        }
        fn visit_if_statement(&mut self, it: &oxc_ast::ast::IfStatement<'a>) {
            self.guard_predicate(it.test.span());
            oxc_ast_visit::walk::walk_if_statement(self, it);
        }
        fn visit_while_statement(&mut self, it: &oxc_ast::ast::WhileStatement<'a>) {
            self.guard_predicate(it.test.span());
            oxc_ast_visit::walk::walk_while_statement(self, it);
        }
        fn visit_do_while_statement(&mut self, it: &oxc_ast::ast::DoWhileStatement<'a>) {
            self.guard_predicate(it.test.span());
            oxc_ast_visit::walk::walk_do_while_statement(self, it);
        }
        fn visit_for_statement(&mut self, it: &oxc_ast::ast::ForStatement<'a>) {
            if let Some(test) = &it.test {
                self.predicate(test.span());
            }
            oxc_ast_visit::walk::walk_for_statement(self, it);
        }
        fn visit_switch_statement(&mut self, it: &oxc_ast::ast::SwitchStatement<'a>) {
            self.predicate(it.discriminant.span());
            oxc_ast_visit::walk::walk_switch_statement(self, it);
        }
        fn visit_switch_case(&mut self, it: &oxc_ast::ast::SwitchCase<'a>) {
            if let Some(test) = &it.test {
                self.predicate(test.span());
            }
            oxc_ast_visit::walk::walk_switch_case(self, it);
        }
        fn visit_catch_clause(&mut self, it: &oxc_ast::ast::CatchClause<'a>) {
            // Only the catch header (`catch (e)`) is the error-path shape;
            // statements in the body carry their own candidates and must
            // not be stamped ErrorPath by the enclosing clause.
            self.push(
                oxc_span::Span::new(it.span.start, it.body.span.start),
                TypeScriptProbeShape::new(ProbeFamily::ErrorPath, DeltaKind::Control),
            );
            oxc_ast_visit::walk::walk_catch_clause(self, it);
        }
        fn visit_expression_statement(&mut self, it: &oxc_ast::ast::ExpressionStatement<'a>) {
            let inner = it.expression.get_inner_expression();
            let awaited = match inner {
                Expression::AwaitExpression(awaited) => Some(&awaited.argument),
                _ => None,
            };
            let call_target = awaited.unwrap_or(inner);
            if let Expression::ConditionalExpression(conditional) = inner {
                self.guard_predicate(conditional.test.span());
            } else if is_promise_reject(call_target) {
                self.push(
                    it.span,
                    TypeScriptProbeShape::new(ProbeFamily::ErrorPath, DeltaKind::Control),
                );
            } else if self.concise_arrow_depth == 0
                && let Expression::CallExpression(_call) = call_target.get_inner_expression()
            {
                // Computed callees keep a specific shape: the existing
                // sink/discriminator guards already refuse a computed
                // sink from the line text, and a non-specific shape
                // would arm unrelated `!specific` post-overrides.
                self.push(
                    it.span,
                    TypeScriptProbeShape::new(ProbeFamily::SideEffect, DeltaKind::Effect),
                );
            }
            oxc_ast_visit::walk::walk_expression_statement(self, it);
        }
        fn visit_assignment_expression(&mut self, it: &oxc_ast::ast::AssignmentExpression<'a>) {
            // Only member and plain binding `=` assignments construct a
            // field value; compound assignments (`t += x`) and other
            // targets (destructuring) keep the fallback, whose
            // returned-state override owns compound writes.
            if it.operator != oxc_ast::ast::AssignmentOperator::Assign
                || !matches!(
                    &it.left,
                    oxc_ast::ast::AssignmentTarget::ComputedMemberExpression(_)
                        | oxc_ast::ast::AssignmentTarget::StaticMemberExpression(_)
                        | oxc_ast::ast::AssignmentTarget::AssignmentTargetIdentifier(_)
                )
            {
                oxc_ast_visit::walk::walk_assignment_expression(self, it);
                return;
            }
            // `module.exports = function pad(s, w, ch = ' ') {` and
            // `exports.f = (a) => {` define a function; the header writes no
            // field a test observes, so its lines read as the function's own
            // declaration lines would (#17788). The field shape still covers
            // the lines after the body opens, as before.
            // Each plain `=` in `module.exports = exports = function ...`
            // stores the same value. Stop at a compound assignment, whose
            // result need not be its right operand (#18139).
            let mut value = it.right.get_inner_expression();
            while let Expression::AssignmentExpression(next) = value
                && next.operator == AssignmentOperator::Assign
            {
                value = next.right.get_inner_expression();
            }
            let body_start = match value {
                Expression::FunctionExpression(function) => {
                    function.body.as_ref().map(|body| body.span.start)
                }
                Expression::ArrowFunctionExpression(arrow) if !arrow.expression => {
                    Some(arrow.body.span.start)
                }
                _ => None,
            };
            if let Some(body_start) = body_start {
                let next_line = self
                    .source
                    .text()
                    .get(body_start as usize..)
                    .and_then(|rest| rest.find('\n'))
                    .and_then(|newline| u32::try_from(body_start as usize + newline + 1).ok());
                if let Some(next_line) = next_line.filter(|start| *start < it.span.end) {
                    self.push(
                        oxc_span::Span::new(next_line, it.span.end),
                        TypeScriptProbeShape::new(ProbeFamily::FieldConstruction, DeltaKind::Value),
                    );
                }
                oxc_ast_visit::walk::walk_assignment_expression(self, it);
                return;
            }
            // Computed targets keep a specific shape for the same reason
            // as computed callees above: the sink guards refuse the sink,
            // and a non-specific shape arms `!specific` post-overrides
            // (the default-export-object corpus pins that credit).
            self.push(
                it.span,
                TypeScriptProbeShape::new(ProbeFamily::FieldConstruction, DeltaKind::Value),
            );
            oxc_ast_visit::walk::walk_assignment_expression(self, it);
        }
        fn visit_formal_parameter(&mut self, it: &oxc_ast::ast::FormalParameter<'a>) {
            if let Some(init) = &it.initializer {
                self.record_default(&it.pattern, init);
            }
            oxc_ast_visit::walk::walk_formal_parameter(self, it);
        }

        fn visit_variable_declarator(&mut self, it: &oxc_ast::ast::VariableDeclarator<'a>) {
            if let Some(Expression::LogicalExpression(init)) = &it.init
                && init.operator.as_str() == "??"
            {
                self.record_default(&it.id, &init.right);
            }
            // An object property needs no own candidate: a returned object
            // already carries FieldConstruction from its return node, and
            // a standalone property line keeps the line-text field shape.
            // A property candidate would also claim a lookup-table
            // declarator line that must stay non-specific (#11250).
            if let Some(init) = &it.init {
                self.concise_arrow_value(init);
            }
            oxc_ast_visit::walk::walk_variable_declarator(self, it);
        }

        fn visit_property_definition(&mut self, it: &oxc_ast::ast::PropertyDefinition<'a>) {
            // `add = (n) => n * 2;` in a class is the method written as a
            // field, not a value the class stores.
            if let Some(value) = &it.value {
                self.concise_arrow_value(value);
            }
            oxc_ast_visit::walk::walk_property_definition(self, it);
        }
    }
    let mut collector = Collector {
        source,
        default_bindings,
        candidates: Vec::new(),
        concise_arrow_depth: 0,
        keep_concise_arrow_body: false,
        top_start: 0,
    };
    oxc_ast_visit::Visit::visit_program(&mut collector, program);
    collector
        .candidates
        .sort_by_key(|(tier, start, end, _, _)| (*tier, *start, std::cmp::Reverse(*end)));
    let mut by_line: std::collections::BTreeMap<
        usize,
        (usize, usize, usize, TypeScriptProbeShape),
    > = std::collections::BTreeMap::new();
    // A line covered by disjoint candidate spans from different top-level
    // statements belongs to more than one owner (a minified one-line file):
    // no single AST shape describes the change, so the line keeps the
    // classifier's line-text fallback rather than crediting a sibling
    // owner's shape. Disjoint spans inside one statement (a switch case
    // test and its consequent) still resolve by source order.
    let mut ambiguous: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    for (_, start, end, top, shape) in &collector.candidates {
        let first = collector.source.line_for_offset(*start);
        let last = collector.source.line_for_offset(*end);
        for line in first..=last {
            if let Some((prev_start, prev_end, prev_top, _)) = by_line.get(&line)
                && *top != *prev_top
                && (*end <= *prev_start || *start >= *prev_end)
            {
                ambiguous.insert(line);
            }
            by_line.insert(line, (*start, *end, *top, shape.clone()));
        }
    }
    by_line
        .into_iter()
        .filter(|(line, _)| !ambiguous.contains(line))
        .map(|(line, (_, _, _, shape))| ProbeShapeFact { line, shape })
        .collect()
}

/// Test seam for [`collect_gap_shapes`] over a raw source.
#[cfg(test)]
pub(crate) fn collect_gap_shapes_for_test(
    statements: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &str,
    out: &mut Vec<GapShape>,
) {
    collect_gap_shapes(statements, &SourceText::new(source), out);
}

/// Walk top-level statements for unsupported owner shapes, collecting every
/// shape span in source order.
fn collect_gap_shapes(
    statements: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &SourceText<'_>,
    out: &mut Vec<GapShape>,
) {
    let mut push = |shape: &'static str, span: oxc_span::Span| {
        out.push(GapShape {
            shape,
            span: (span.start as usize, span.end as usize),
            lines: (
                source.line_for_offset(span.start as usize),
                source.line_for_offset(span.end as usize),
            ),
        });
    };
    let namespaces = namespace_functions::exported_namespaces(statements);
    for stmt in statements {
        match stmt {
            Statement::TSEnumDeclaration(decl) => {
                push("enum declaration", decl.span);
            }
            Statement::TSModuleDeclaration(decl) => {
                push("module/namespace declaration", decl.span);
            }
            Statement::ClassDeclaration(class) => {
                collect_class_element_shapes(class, &mut push);
            }
            Statement::ExportNamedDeclaration(export) => match export.declaration.as_ref() {
                Some(Declaration::TSEnumDeclaration(decl)) => {
                    push("enum declaration", decl.span);
                }
                Some(Declaration::TSModuleDeclaration(decl)) => {
                    if let Some(namespace) = namespaces.get(&decl.span.start) {
                        // Keep disclosure on the namespace header and closing
                        // brace as well as any member without its own owner.
                        push(
                            "module/namespace declaration",
                            oxc_span::Span::new(decl.span.start, namespace.block.span.start),
                        );
                        push(
                            "module/namespace declaration",
                            oxc_span::Span::new(decl.span.end.saturating_sub(1), decl.span.end),
                        );
                        for member in &namespace.block.body {
                            if !namespace
                                .functions
                                .iter()
                                .any(|function| member.span().contains_inclusive(function.span))
                            {
                                push("module/namespace declaration", member.span());
                            }
                        }
                    } else {
                        push("module/namespace declaration", decl.span);
                    }
                }
                Some(Declaration::ClassDeclaration(class)) => {
                    collect_class_element_shapes(class, &mut push);
                }
                _ => {}
            },
            Statement::ExportDefaultDeclaration(export) => {
                if let ExportDefaultDeclarationKind::ClassDeclaration(class) = &export.declaration {
                    collect_class_element_shapes(class, &mut push);
                }
            }
            Statement::ExpressionStatement(statement) => {
                collect_expression_statement_function_shapes(&statement.expression, &mut push);
            }
            // #17563: a loop or branch that runs once at module load (`for
            // (let i = 0x80; i <= 0xff; i++) ALLOWED[i] = 1`) belongs to no
            // owner, so its changed lines produce no finding even when the
            // table it builds decides a tested function's result.
            Statement::ForStatement(_)
            | Statement::ForInStatement(_)
            | Statement::ForOfStatement(_)
            | Statement::WhileStatement(_)
            | Statement::DoWhileStatement(_)
            | Statement::IfStatement(_)
            | Statement::SwitchStatement(_)
            | Statement::TryStatement(_)
            | Statement::LabeledStatement(_)
            | Statement::BlockStatement(_) => {
                // A function or class inside the statement may be an owner
                // the extractor does index; leave the lines it spans to that
                // owner and disclose the rest (#17723 review: a changed
                // `TABLE[0] = 2` beside `callbacks.push(() => 0)` is owned
                // by nothing).
                let span = oxc_span::GetSpan::span(stmt);
                let held = function_or_class_spans(stmt);
                if held.is_empty() {
                    push("module-scope loop or branch", span);
                } else {
                    for piece in lines_outside(source, span, &held) {
                        push("module-scope loop or branch", piece);
                    }
                }
            }
            _ => {}
        }
    }
}

/// The spans of the outermost functions, arrow functions and classes inside
/// `stmt`.
fn function_or_class_spans(stmt: &Statement<'_>) -> Vec<oxc_span::Span> {
    use oxc_ast_visit::Visit;
    #[derive(Default)]
    struct Finder(Vec<oxc_span::Span>);
    impl<'a> Visit<'a> for Finder {
        fn visit_function(
            &mut self,
            function: &oxc_ast::ast::Function<'a>,
            _: oxc_syntax::scope::ScopeFlags,
        ) {
            self.0.push(function.span);
        }
        fn visit_arrow_function_expression(
            &mut self,
            arrow: &oxc_ast::ast::ArrowFunctionExpression<'a>,
        ) {
            self.0.push(arrow.span);
        }
        fn visit_class(&mut self, class: &oxc_ast::ast::Class<'a>) {
            self.0.push(class.span);
        }
    }
    let mut finder = Finder::default();
    finder.visit_statement(stmt);
    finder.0
}

/// The parts of `span` made of whole lines that no span in `held` touches,
/// one span per run of such lines, clamped to `span`.
fn lines_outside(
    source: &SourceText<'_>,
    span: oxc_span::Span,
    held: &[oxc_span::Span],
) -> Vec<oxc_span::Span> {
    let text = source.text();
    let first = source.line_for_offset(span.start as usize);
    let last = source.line_for_offset(span.end as usize);
    // Start offsets of lines `first..=last + 1`, found in one pass over the
    // statement's own text (gemini review on #18704: scanning the file from
    // its start for every line was quadratic).
    let mut starts = vec![span.start as usize];
    let statement_start = span.start as usize;
    if let Some(statement) = text.get(statement_start..) {
        starts.extend(
            statement
                .match_indices('\n')
                .map(|(offset, _)| statement_start + offset + 1)
                .take(last - first + 1),
        );
    }
    let line_start = |line: usize| starts.get(line - first).copied().unwrap_or(text.len());
    let line_end = |line: usize| {
        starts
            .get(line + 1 - first)
            .map_or(text.len(), |next| next.saturating_sub(1))
    };
    let held_lines: Vec<(usize, usize)> = held
        .iter()
        .map(|held| {
            (
                source.line_for_offset(held.start as usize),
                source.line_for_offset(held.end as usize),
            )
        })
        .collect();
    let covered = |line: usize| {
        held_lines
            .iter()
            .any(|&(start, end)| start <= line && line <= end)
    };
    let mut pieces = Vec::new();
    let mut run: Option<usize> = None;
    for line in first..=last + 1 {
        let open = line <= last && !covered(line);
        match (open, run) {
            (true, None) => run = Some(line),
            (false, Some(start)) => {
                let begin = line_start(start).max(span.start as usize);
                let end = line_end(line - 1).min(span.end as usize);
                if let (Ok(begin), Ok(end)) = (u32::try_from(begin), u32::try_from(end))
                    && begin < end
                {
                    pieces.push(oxc_span::Span::new(begin, end));
                }
                run = None;
            }
            _ => {}
        }
    }
    pieces
}

/// A function value carried by a top-level expression statement that the
/// extractor never turns into an owner (#4754):
///
/// - `res.send = function send() {...}` / `Foo.prototype.bar = () => ...`
///   (a member-assigned function on an object other than the CommonJS
///   `exports` / `module.exports` targets, which are export shapes);
/// - a function inside a top-level call: an IIFE (`(function () {...})()`,
///   `(function () {...}.call(this))`, `!function () {...}()`) or a wrapper
///   argument (`define([...], function () {...})`).
///
/// Shapes are collected in the order the previous first-hit scan checked
/// them (callee, then arguments) so changed-line filtering picks the same
/// sample.
fn collect_expression_statement_function_shapes(
    expression: &Expression<'_>,
    push: &mut impl FnMut(&'static str, oxc_span::Span),
) {
    match expression.without_parentheses() {
        Expression::AssignmentExpression(assign) => {
            // `res.set = res.header = function header() {...}` (express,
            // #17148): the owner extractors read only the statement's own
            // right side, so a function at the end of a chain is owned by
            // no link, CommonJS export targets included. Disclose it when
            // any link writes a member.
            if matches!(
                assign.right.without_parentheses(),
                Expression::AssignmentExpression(_)
            ) {
                let (value, writes_member) = assignment_chain_value(assign);
                if writes_member && is_function_value(value) {
                    push("member-assigned function", value.span());
                }
                return;
            }
            let oxc_ast::ast::AssignmentTarget::StaticMemberExpression(target) = &assign.left
            else {
                return;
            };
            if is_commonjs_export_target(target) {
                return;
            }
            let value = assign.right.without_parentheses();
            if is_function_value(value) {
                push("member-assigned function", value.span());
            }
        }
        Expression::UnaryExpression(unary) => {
            collect_expression_statement_function_shapes(&unary.argument, push);
        }
        Expression::CallExpression(call) => {
            let callee = match call.callee.without_parentheses() {
                // `(function () {...}).call(this)` / `.apply(...)`
                Expression::StaticMemberExpression(member)
                    if matches!(member.property.name.as_str(), "call" | "apply") =>
                {
                    member.object.without_parentheses()
                }
                callee => callee,
            };
            if is_function_value(callee) {
                push("function inside a top-level call", callee.span());
            }
            for argument in call
                .arguments
                .iter()
                .filter_map(|argument| argument.as_expression())
            {
                let argument = argument.without_parentheses();
                if is_function_value(argument) {
                    push("function inside a top-level call", argument.span());
                }
            }
        }
        _ => {}
    }
}

/// The value at the end of an assignment chain (`a.x = b.y = value`), and
/// whether any link of the chain writes a static member.
fn assignment_chain_value<'a>(
    assign: &'a oxc_ast::ast::AssignmentExpression<'a>,
) -> (&'a Expression<'a>, bool) {
    let mut writes_member = false;
    let mut link = assign;
    loop {
        writes_member |= matches!(
            link.left,
            oxc_ast::ast::AssignmentTarget::StaticMemberExpression(_)
        );
        match link.right.without_parentheses() {
            Expression::AssignmentExpression(next) => link = next,
            value => return (value, writes_member),
        }
    }
}

fn is_function_value(expression: &Expression<'_>) -> bool {
    matches!(
        expression,
        Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_)
    )
}

/// `exports.NAME`, `module.exports`, or `module.exports.NAME`: CommonJS
/// export targets, owned as export shapes rather than disclosed here.
fn is_commonjs_export_target(target: &oxc_ast::ast::StaticMemberExpression<'_>) -> bool {
    match target.object.without_parentheses() {
        Expression::Identifier(object) => {
            object.name == "exports"
                || (object.name == "module" && target.property.name == "exports")
        }
        Expression::StaticMemberExpression(object) => {
            object.property.name == "exports"
                && matches!(&object.object, Expression::Identifier(module) if module.name == "module")
        }
        _ => false,
    }
}

/// Collect the unsupported member shapes the extractor skips, in element
/// order.
fn collect_class_element_shapes(
    class: &Class<'_>,
    push: &mut impl FnMut(&'static str, oxc_span::Span),
) {
    for element in &class.body.body {
        let (shape, span) = match element {
            ClassElement::PropertyDefinition(prop) => {
                // A field without a value is a type-only declaration.
                let Some(value) = prop.value.as_ref() else {
                    continue;
                };
                if matches!(
                    value,
                    Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
                ) {
                    ("arrow-function class field", prop.span)
                } else {
                    // `limit = this.log.length > 1 ? 10 : 20` runs at
                    // construction, and no owner covers it (#20705).
                    (
                        super::class_field_values::FIELD_INITIALIZER_SHAPE,
                        value.span(),
                    )
                }
            }
            ClassElement::StaticBlock(block) => ("class static block", block.span),
            ClassElement::AccessorProperty(accessor) => ("accessor auto-accessor", accessor.span),
            ClassElement::MethodDefinition(method) => {
                // String-literal, numeric, and computed keys are skipped by
                // `method_key_name`; changed lines inside them are silent
                // today (#4104-A F2b). `#private` names are owners (#10440).
                if method_key_name(method).is_some() {
                    continue;
                }
                ("class method with unsupported key", method.span)
            }
            _ => continue,
        };
        push(shape, span);
    }
}

/// Runtime enum members of top-level (or exported-top-level) declarations,
/// in source order. Ambient `declare enum` is type-only and never listed.
fn collect_enum_members(
    statements: &oxc_allocator::Vec<'_, Statement<'_>>,
    raw: &str,
    source: &SourceText<'_>,
    out: &mut Vec<EnumMember>,
) {
    let mut collect = |decl: &oxc_ast::ast::TSEnumDeclaration<'_>| {
        if decl.declare {
            return;
        }
        for member in &decl.body.members {
            // Enum and member names, not the line, identify the member so
            // the finding id survives unrelated line shifts.
            let name = raw
                .get(member.id.span().start as usize..member.id.span().end as usize)
                .unwrap_or("");
            out.push(EnumMember {
                lines: (
                    source.line_for_offset(member.span.start as usize),
                    source.line_for_offset(member.span.end as usize),
                ),
                identity: format!("{}::{name}", decl.id.name),
            });
        }
    };
    for stmt in statements {
        match stmt {
            Statement::TSEnumDeclaration(decl) => collect(decl),
            Statement::ExportNamedDeclaration(export) => {
                if let Some(Declaration::TSEnumDeclaration(decl)) = export.declaration.as_ref() {
                    collect(decl);
                }
            }
            _ => {}
        }
    }
}

/// 1-based inclusive line ranges of top-level ambient declarations
/// (`declare function`, `export declare const`, `declare module 'x' { ... }`,
/// `declare global { ... }`), read from the syntax tree. They are type-only
/// and erased at compile time, so a changed line inside one has no runtime
/// behavior to probe.
fn collect_ambient_ranges(
    statements: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &SourceText<'_>,
    out: &mut Vec<(usize, usize)>,
) {
    for stmt in statements {
        let ambient = match stmt {
            Statement::ExportNamedDeclaration(export) => export
                .declaration
                .as_ref()
                .is_some_and(|declaration| declaration.declare()),
            _ => stmt
                .as_declaration()
                .is_some_and(|declaration| declaration.declare()),
        };
        if ambient {
            let span = stmt.span();
            out.push((
                source.line_for_offset(span.start as usize),
                source.line_for_offset(span.end as usize),
            ));
        }
    }
}

/// The binding that owns a member chain, including optional and TS-wrapped accesses.
pub(super) fn member_root_name<'a>(mut expr: &'a Expression<'_>) -> Option<&'a str> {
    loop {
        match expr.get_inner_expression() {
            Expression::Identifier(id) => return Some(id.name.as_str()),
            Expression::StaticMemberExpression(member) => expr = &member.object,
            Expression::ComputedMemberExpression(member) => expr = &member.object,
            Expression::ChainExpression(chain) => match &chain.expression {
                oxc_ast::ast::ChainElement::StaticMemberExpression(member) => expr = &member.object,
                oxc_ast::ast::ChainElement::ComputedMemberExpression(member) => {
                    expr = &member.object
                }
                _ => return None,
            },
            _ => return None,
        }
    }
}

/// Every identifier whose members the statements may replace: the root of a
/// member assignment target (`lib.f = v`, `lib.a.b = v`, `lib[k] = v`), of a
/// `delete lib.f`, or any use of the bare namespace beyond a member read
/// (`Object.assign(lib, ...)`, `Object.defineProperty(lib, ...)`).
fn member_mutations(statements: &[Statement<'_>]) -> std::collections::HashSet<String> {
    member_mutations_with(statements, true)
}

/// [`member_mutations`], where `calls_mutate` says whether a call through a
/// namespace member counts as a write. A CommonJS `lib.f()` runs with `this =
/// lib`, which can replace exports; an ES namespace object cannot be written
/// through `this`, so its member calls are passive reads.
fn member_mutations_with(
    statements: &[Statement<'_>],
    calls_mutate: bool,
) -> std::collections::HashSet<String> {
    use oxc_ast::ast::Expression;
    // A namespace used any way but as the object of a member read or a
    // destructuring initializer (`const again = lib`, `f(lib)`, `{ lib }`)
    // escapes, and what it reaches can replace members.
    #[derive(Default)]
    struct Mutations {
        calls_mutate: bool,
        mutated: std::collections::HashSet<String>,
        refs: std::collections::HashMap<String, usize>,
        safe: std::collections::HashMap<String, usize>,
    }
    impl<'a> oxc_ast_visit::Visit<'a> for Mutations {
        fn visit_simple_assignment_target(
            &mut self,
            target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
        ) {
            match target {
                oxc_ast::ast::SimpleAssignmentTarget::StaticMemberExpression(member) => {
                    self.mutated
                        .extend(member_root_name(&member.object).map(str::to_owned));
                }
                oxc_ast::ast::SimpleAssignmentTarget::ComputedMemberExpression(member) => {
                    self.mutated
                        .extend(member_root_name(&member.object).map(str::to_owned));
                }
                // `(lib.f as any) = stub`: the member read underneath is a write.
                oxc_ast::ast::SimpleAssignmentTarget::TSAsExpression(wrapped) => {
                    self.mutated
                        .extend(member_root_name(&wrapped.expression).map(str::to_owned));
                }
                oxc_ast::ast::SimpleAssignmentTarget::TSSatisfiesExpression(wrapped) => {
                    self.mutated
                        .extend(member_root_name(&wrapped.expression).map(str::to_owned));
                }
                oxc_ast::ast::SimpleAssignmentTarget::TSNonNullExpression(wrapped) => {
                    self.mutated
                        .extend(member_root_name(&wrapped.expression).map(str::to_owned));
                }
                oxc_ast::ast::SimpleAssignmentTarget::TSTypeAssertion(wrapped) => {
                    self.mutated
                        .extend(member_root_name(&wrapped.expression).map(str::to_owned));
                }
                _ => {}
            }
            oxc_ast_visit::walk::walk_simple_assignment_target(self, target);
        }

        fn visit_unary_expression(&mut self, unary: &oxc_ast::ast::UnaryExpression<'a>) {
            if unary.operator == oxc_ast::ast::UnaryOperator::Delete {
                self.mutated
                    .extend(member_root_name(&unary.argument).map(str::to_owned));
            }
            oxc_ast_visit::walk::walk_unary_expression(self, unary);
        }

        // `lib.install()` / `lib.__defineGetter__(...)` run with `this = lib`
        // and can replace the exports, so a call through a namespace member
        // is not a passive read (#10464 review).
        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            if self.calls_mutate
                && matches!(
                    call.callee.get_inner_expression(),
                    Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_)
                )
            {
                self.mutated
                    .extend(member_root_name(&call.callee).map(str::to_owned));
            }
            oxc_ast_visit::walk::walk_call_expression(self, call);
        }

        // A member used as a template tag is invoked with the namespace as
        // `this`, exactly like a call (#10464 review).
        fn visit_tagged_template_expression(
            &mut self,
            tagged: &oxc_ast::ast::TaggedTemplateExpression<'a>,
        ) {
            if self.calls_mutate
                && matches!(
                    tagged.tag.get_inner_expression(),
                    Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_)
                )
            {
                self.mutated
                    .extend(member_root_name(&tagged.tag).map(str::to_owned));
            }
            oxc_ast_visit::walk::walk_tagged_template_expression(self, tagged);
        }

        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            *self.refs.entry(id.name.to_string()).or_default() += 1;
        }

        // `lib.f` / `lib[k]` read a member: the namespace does not escape.
        fn visit_static_member_expression(
            &mut self,
            member: &oxc_ast::ast::StaticMemberExpression<'a>,
        ) {
            self.read_of(&member.object);
            oxc_ast_visit::walk::walk_static_member_expression(self, member);
        }

        fn visit_computed_member_expression(
            &mut self,
            member: &oxc_ast::ast::ComputedMemberExpression<'a>,
        ) {
            self.read_of(&member.object);
            oxc_ast_visit::walk::walk_computed_member_expression(self, member);
        }

        // `const { f } = lib` reads members too.
        fn visit_variable_declarator(&mut self, declarator: &oxc_ast::ast::VariableDeclarator<'a>) {
            if matches!(declarator.id, BindingPattern::ObjectPattern(_))
                && let Some(init) = &declarator.init
            {
                self.read_of(init);
            }
            oxc_ast_visit::walk::walk_variable_declarator(self, declarator);
        }
    }
    impl Mutations {
        fn read_of(&mut self, object: &Expression<'_>) {
            if let Expression::Identifier(id) = object.get_inner_expression() {
                *self.safe.entry(id.name.to_string()).or_default() += 1;
            }
        }
    }
    let mut mutations = Mutations {
        calls_mutate,
        ..Mutations::default()
    };
    for statement in statements {
        oxc_ast_visit::walk::walk_statement(&mut mutations, statement);
    }
    for (name, count) in &mutations.refs {
        if mutations.safe.get(name).copied().unwrap_or(0) < *count {
            mutations.mutated.insert(name.clone());
        }
    }
    mutations.mutated
}

/// Every identifier the statements assign to: plain and destructuring
/// assignment targets, `++`/`--`, `for (x of ...)` heads, and an identifier
/// under a TypeScript wrapper (`(x as T) = v`). Member writes (`x.p = v`) do
/// not rebind `x` and are not counted.
pub(super) fn identifier_writes(statements: &[Statement<'_>]) -> std::collections::HashSet<String> {
    #[derive(Default)]
    struct Writes {
        names: std::collections::HashSet<String>,
        wrapped: bool,
    }
    impl<'a> oxc_ast_visit::Visit<'a> for Writes {
        fn visit_simple_assignment_target(
            &mut self,
            target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
        ) {
            use oxc_ast::ast::SimpleAssignmentTarget as Target;
            match target {
                Target::AssignmentTargetIdentifier(id) => {
                    self.names.insert(id.name.to_string());
                }
                Target::TSAsExpression(_)
                | Target::TSSatisfiesExpression(_)
                | Target::TSNonNullExpression(_)
                | Target::TSTypeAssertion(_) => {
                    let outer = std::mem::replace(&mut self.wrapped, true);
                    oxc_ast_visit::walk::walk_simple_assignment_target(self, target);
                    self.wrapped = outer;
                    return;
                }
                _ => {}
            }
            oxc_ast_visit::walk::walk_simple_assignment_target(self, target);
        }

        fn visit_assignment_target_property_identifier(
            &mut self,
            property: &oxc_ast::ast::AssignmentTargetPropertyIdentifier<'a>,
        ) {
            self.names.insert(property.binding.name.to_string());
            oxc_ast_visit::walk::walk_assignment_target_property_identifier(self, property);
        }

        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            if self.wrapped {
                self.names.insert(id.name.to_string());
            }
        }
    }
    let mut writes = Writes::default();
    for statement in statements {
        oxc_ast_visit::walk::walk_statement(&mut writes, statement);
    }
    writes.names
}
