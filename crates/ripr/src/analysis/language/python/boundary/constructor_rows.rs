//! Constructor calls as owner-call rows for `__init__` / `__post_init__`
//! (#17850).
//!
//! A test reaches a constructor dunder by building the class (`Config(retries=-1)`),
//! never by naming `__init__`, so the boundary gate saw no owner call, failed
//! open, and a predicate boundary on `self.retries` kept a strong oracle's
//! `exposed` reading although no test input sat on the boundary. This module
//! reads `Class(...)` calls as calls of a stand-in function whose parameters
//! are the constructor's inputs, then exposes each bound input under the
//! `self.<name>` spelling the guard reads:
//!
//! - `__init__`: the method's own parameters; `self.p` is bound only when the
//!   body's top level writes `self.p = p` before anything reads `self.p`, and
//!   nothing else in the body writes `self.p` or `p`. Another store that the
//!   body never reads (`self.lock = Lock()`) leaves a check of plain names as
//!   it is (#21868).
//! - `__post_init__` of a `@dataclass` whose `__post_init__` takes only
//!   `self`: the class body's annotated fields in order, with literal
//!   defaults. Any field shape the reader does not model (`field(...)`,
//!   `InitVar`, `ClassVar`, `KW_ONLY`, a dataclass option) gives no rows.
//!
//! No rows means the caller keeps its existing reading. Rows are given only
//! when every strong related test is read whole: a body that rebinds an input, or
//! stores and reads another `self` attribute, a call the reader cannot bind, an
//! argument it cannot evaluate (`Config(retries=int("-3"))`), or a test that
//! may build the class another way (a factory, a subclass, the class passed
//! as a value, a `self.` factory method) gives no rows, so the gate never
//! judges a partial view. So does a test that reads a value built
//! outside its body (a fixture parameter, a `self.<attr>` a setup hook
//! builds, a module-level instance), or whose file names the class outside
//! its test functions: that construction may sit on the boundary where the
//! rows cannot see it.

use super::{
    CallRow, PythonModuleConstant, PythonOwner, PythonRelatedCandidate, PythonTest,
    candidate_call_rows, owner_call_names,
};
use crate::analysis::language::python::admission::{INERT_BUILTINS, bound_names, nested_blocks};
use crate::analysis::language::python::call_chain::signature_runs_code;
use crate::analysis::language::python::module_constants::{
    mentions_identifier, visit_exprs_in_statements, visit_statements, walk_expr,
};
use crate::analysis::language::python::module_parse::parse_module_shared;
use crate::analysis::language::python::related_tests::{
    import_source_module_matches_owner, python_text_hides_code,
};
use crate::analysis::language::python::sink_alignment::blank_quoted_strings;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::text_for_range;
use crate::analysis::language::python::{OwnerKind, PythonParameter};
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Ranged, Stmt};
use std::collections::BTreeSet;

mod receiver_fields;
pub(super) use receiver_fields::bind_receiver_fields;

/// Rows read from constructor calls, or None when the owner is not a
/// constructor dunder this module models or any strong related test is not
/// read whole.
pub(super) fn constructor_call_rows(
    owner: &PythonOwner,
    owner_source: &str,
    changed: (&str, Option<&str>),
    constants: &[PythonModuleConstant],
    strong_candidates: &[&PythonRelatedCandidate<'_>],
) -> Option<Vec<CallRow>> {
    if owner.owner_kind != Some(OwnerKind::Method) || owner.class_path.contains('.') {
        return None;
    }
    let class = owner.class_path.as_str();
    if class.is_empty() {
        return None;
    }
    let lines: Vec<&str> = owner_source.lines().collect();
    let (parameters, aliases) = match owner.name.as_str() {
        "__init__" => init_inputs(owner, owner_source, class)
            .or_else(|| plain_check_inputs(owner, owner_source, class, changed))?,
        "__post_init__" => dataclass_inputs(owner, owner_source, &lines, class)?,
        _ => return None,
    };
    let mut stand_in = owner.clone();
    stand_in.name = class.to_string();
    stand_in.qualified_name = class.to_string();
    stand_in.owner_kind = Some(OwnerKind::Function);
    stand_in.class_path = String::new();
    stand_in.parameters = parameters;
    let mut rows = Vec::new();
    for candidate in strong_candidates {
        let (candidate_rows, candidate_gaps, candidate_unread) =
            candidate_call_rows(&stand_in, constants, candidate, false, 0, false, None);
        // A call the rows cannot read, an input name they cannot bind, or a
        // factory, subclass or passed class that may build another instance,
        // leaves the input set open: the gate then keeps its reading without
        // constructor rows (#18123 review), rather than failing a test it
        // cannot read to weak.
        let names = owner_call_names(&stand_in, candidate.test, false);
        if candidate_gaps
            || candidate_unread
            || may_build_otherwise(candidate.test, &names)
            || reads_value_built_elsewhere(candidate.test, &names)
            || file_names_class_outside_tests(candidate.test, class, &names)
            || imports_class_from_elsewhere(candidate.test, &stand_in, class)
        {
            return None;
        }
        // An argument the rows cannot read as a literal (`int("-3")`, a
        // computed expression) or a parameter whose default is not a literal
        // leaves that input unbound, so the rows would report the boundary
        // unmatched for a call that may sit on it (#19091 control).
        if candidate_rows.iter().any(|row| {
            stand_in.parameters.iter().any(|parameter| {
                !row.bindings.contains_key(&parameter.name)
                    && !row.elements.contains_key(&parameter.name)
                    && !row.dict_keys.contains_key(&parameter.name)
            })
        }) {
            return None;
        }
        rows.extend(candidate_rows);
    }
    for row in &mut rows {
        for (parameter, attribute) in &aliases {
            if let Some(binding) = row.bindings.get(parameter).cloned() {
                row.bindings.insert(attribute.clone(), binding);
            }
        }
    }
    Some(rows)
}

/// A constructor's parameters, and the `(parameter, "self.<name>")` aliases
/// for the parameters its body stores unchanged.
type ConstructorInputs = (Vec<PythonParameter>, Vec<(String, String)>);

/// `__init__`'s parameters after `self`, and `self.p` aliases for each
/// parameter the body's top level stores unchanged. None when the body
/// rebinds a parameter or stores any other `self` attribute: the guard may
/// then read a value the call did not pass (#18123 review).
fn init_inputs(owner: &PythonOwner, owner_source: &str, class: &str) -> Option<ConstructorInputs> {
    let parameters: Vec<PythonParameter> = owner.parameters.iter().skip(1).cloned().collect();
    let (body, stored) = method_stores(owner, owner_source, class)?;
    if parameters
        .iter()
        .any(|parameter| stored.contains(&parameter.name))
    {
        return None;
    }
    let mut aliases = Vec::new();
    // Only a store in the body's leading run of `self.p = p` stores (after an
    // optional docstring) runs before every read of `self.p`; a guard that
    // reads `self.p` before its store reads a class default instead
    // (#18123 review).
    let plain_store_of = |statement: &Stmt| -> Option<String> {
        let Stmt::Assign(assign) = statement else {
            return None;
        };
        let [target] = assign.targets.as_slice() else {
            return None;
        };
        let attribute = self_attribute(target)?;
        matches!(assign.value.as_ref(), Expr::Name(value) if value.id.as_str() == attribute)
            .then(|| attribute.to_string())
    };
    let docstring = usize::from(matches!(
        body.first(),
        Some(Stmt::Expr(expression)) if matches!(
            expression.value.as_ref(),
            Expr::Constant(constant) if matches!(constant.value, ast::Constant::Str(_))
        )
    ));
    let leading: Vec<String> = body[docstring..].iter().map_while(plain_store_of).collect();
    for parameter in &parameters {
        let name = parameter.name.as_str();
        let attribute = format!("self.{name}");
        let plain_store = leading.iter().any(|stored| stored == name);
        if plain_store && stored.iter().filter(|target| **target == attribute).count() == 1 {
            aliases.push((name.to_string(), attribute));
        }
    }
    let aliased = |target: &String| aliases.iter().any(|(_, attribute)| attribute == target);
    if stored
        .iter()
        .any(|target| target.starts_with("self.") && !aliased(target))
    {
        return None;
    }
    Some((parameters, aliases))
}

/// The inputs of an `__init__` that `init_inputs` refuses for a store nothing
/// in the body reads (#21868): `self.lock = Lock()` beside a check of a
/// parameter, or the store of the checked parameter itself after the check.
/// None when the body reads any `self` attribute that is not a plain copy of a
/// parameter, when a comparison in it is not by itself the test of a top-level
/// `if` or `while`, when it returns or defines a function, or when either
/// version of the changed line is not a plain check (`plain_check_fields`) or the old
/// one reads a field the new one does not. A name
/// from outside the method (`LIMIT`, `Cache.LIMIT`) is left to the rows, as in
/// a plain function.
fn plain_check_inputs(
    owner: &PythonOwner,
    owner_source: &str,
    class: &str,
    (line_text, old_line): (&str, Option<&str>),
) -> Option<ConstructorInputs> {
    let parameters: Vec<PythonParameter> = owner.parameters.iter().skip(1).cloned().collect();
    let (body, stored) = method_stores(owner, owner_source, class)?;
    if parameters
        .iter()
        .any(|parameter| stored.contains(&parameter.name))
    {
        return None;
    }
    let mut aliases = Vec::new();
    let plain_store_of = |statement: &Stmt| -> Option<String> {
        let (target, value) = match statement {
            Stmt::Assign(assign) => match assign.targets.as_slice() {
                [target] => (target, assign.value.as_ref()),
                _ => return None,
            },
            Stmt::AnnAssign(assign) => (assign.target.as_ref(), assign.value.as_deref()?),
            _ => return None,
        };
        let attribute = self_attribute(target)?;
        matches!(value, Expr::Name(value) if value.id.as_str() == attribute)
            .then(|| attribute.to_string())
    };
    for parameter in &parameters {
        let name = parameter.name.as_str();
        let attribute = format!("self.{name}");
        // Only a store that runs before every read of `self.p` gives the
        // guard the argument; one that reads `self.p` first reads a class
        // default instead (#18123 review).
        let plain_store = body
            .iter()
            .position(|statement| plain_store_of(statement).as_deref() == Some(name))
            .is_some_and(|at| {
                let mut read_before = false;
                visit_exprs_in_statements(&body[..at], &mut |expression| {
                    read_before |= self_attribute(expression) == Some(name);
                });
                !read_before
            });
        if plain_store && stored.iter().filter(|target| **target == attribute).count() == 1 {
            aliases.push((name.to_string(), attribute));
        }
    }
    let aliased = |target: &String| aliases.iter().any(|(_, attribute)| attribute == target);
    // `line_text` is the changed line alone. A stored flag may be read on
    // another line of the same condition, or by an `if` around it, so a read
    // of one anywhere in the body refuses, not only one on that line. The
    // visitor skips a lambda's defaults, so a lambda with one refuses too.
    let mut reads_other_store = false;
    // Only a comparison that is by itself the whole test of a top-level `if`
    // or `while` is credited. Anywhere else (`strict and ttl < 0`, `"a" if
    // ttl < 0 else "b"`, a nested `if`) the call on the boundary may not run
    // it, or the test may not look at what it decides, and the rules that
    // withhold that for a plain function read no constructor calls.
    let mut compared = 0usize;
    let whole_tests = body
        .iter()
        .filter(|statement| {
            matches!(
                statement,
                Stmt::If(ast::StmtIf { test, .. }) | Stmt::While(ast::StmtWhile { test, .. })
                    if matches!(test.as_ref(), Expr::Compare(_))
            )
        })
        .count();
    // The old line is not in `body`, so it is read by itself: `strict and
    // ttl < 0`, `not ttl == 0` or an `elif` may have become the plain check.
    // The new line too: `ttl < 0):` may end a longer test.
    // The scan of `body` vouches for the fields the new line reads, so the old
    // line may read no other (`self.n == 1` after `self.n = abs(ttl)`).
    let fields = plain_check_fields(line_text, &stored)?;
    if let Some(old_line) = old_line
        && !plain_check_fields(old_line, &stored)?.is_subset(&fields)
    {
        return None;
    }
    let mut call_may_miss_check = false;
    visit_statements(&body, &mut |statement| {
        // A `return` may take the call away first, and a nested function may
        // store a field `method_stores` does not see.
        call_may_miss_check |= matches!(
            statement,
            Stmt::Return(_) | Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_)
        );
        // The expression visitor skips what an `except` clause names.
        let handlers = match statement {
            Stmt::Try(statement) => &statement.handlers,
            Stmt::TryStar(statement) => &statement.handlers,
            _ => return,
        };
        for ast::ExceptHandler::ExceptHandler(handler) in handlers {
            if let Some(kind) = handler.type_.as_deref() {
                walk_expr(kind, &mut |expression| {
                    compared += usize::from(matches!(expression, Expr::Compare(_)));
                    reads_other_store |= self_attribute(expression).is_some();
                });
            }
        }
    });
    visit_exprs_in_statements(&body, &mut |expression| {
        compared += usize::from(matches!(expression, Expr::Compare(_)));
        reads_other_store |= matches!(expression, Expr::Lambda(lambda)
            if lambda.args.defaults().next().is_some()
                || lambda.args.kwonlyargs.iter().any(|arg| arg.default.is_some()));
        reads_other_store |= matches!(expression, Expr::Attribute(attribute)
            if attribute.ctx != ExprContext::Store
                && self_attribute(expression)
                    .is_some_and(|name| !aliased(&format!("self.{name}"))));
    });
    if reads_other_store || call_may_miss_check || compared != whole_tests {
        return None;
    }
    Some((parameters, aliases))
}

/// The `self` attributes `line` reads, when it is by itself an `if` or `while`
/// header over one comparison of names, dotted names, literals and arithmetic
/// on them; None for any other line. A call, a
/// subscript, `in` and a local the body computes (one of `stored`) are not
/// plain: a store before the check may have changed the input they read
/// (`self.first = xs.pop()`, then `size = len(xs)`).
fn plain_check_fields(line: &str, stored: &[String]) -> Option<BTreeSet<String>> {
    fn plain(expression: &Expr, stored: &[String]) -> bool {
        match expression {
            Expr::Constant(_) => true,
            Expr::Name(name) => stored.iter().all(|target| target != name.id.as_str()),
            Expr::Attribute(attribute) => plain(&attribute.value, stored),
            Expr::UnaryOp(unary) => {
                !matches!(unary.op, ast::UnaryOp::Not) && plain(&unary.operand, stored)
            }
            Expr::BinOp(arithmetic) => {
                plain(&arithmetic.left, stored) && plain(&arithmetic.right, stored)
            }
            _ => false,
        }
    }
    let header = format!("{}\n    pass\n", line.trim());
    let Ok(Mod::Module(module)) = parse_module_result(std::path::Path::new("check.py"), &header)
    else {
        return None;
    };
    let [Stmt::If(ast::StmtIf { test, .. }) | Stmt::While(ast::StmtWhile { test, .. })] =
        module.body.as_slice()
    else {
        return None;
    };
    let Expr::Compare(compare) = test.as_ref() else {
        return None;
    };
    let is_plain = matches!(
        (compare.ops.as_slice(), compare.comparators.as_slice()),
        ([operator], [right])
            if !matches!(operator, ast::CmpOp::In | ast::CmpOp::NotIn)
                && plain(&compare.left, stored)
                && plain(right, stored)
    );
    let mut fields = BTreeSet::new();
    walk_expr(test, &mut |expression| {
        fields.extend(self_attribute(expression).map(str::to_string));
    });
    is_plain.then_some(fields)
}

/// The annotated fields of a plain `@dataclass` class body, as constructor
/// parameters with their literal defaults, each aliased to `self.<field>`.
fn dataclass_inputs(
    owner: &PythonOwner,
    owner_source: &str,
    lines: &[&str],
    class: &str,
) -> Option<ConstructorInputs> {
    if owner.parameters.len() != 1 {
        return None;
    }
    let header = plain_dataclass_header(lines, class)?;
    // A store to a field before the guard replaces the constructed value.
    let (_, stored) = method_stores(owner, owner_source, class)?;
    if stored.iter().any(|target| target.starts_with("self.")) {
        return None;
    }
    let mut parameters = Vec::new();
    let mut aliases = Vec::new();
    let mut indent = None;
    for line in &lines[header + 1..] {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let width = leading(line);
        if width == 0 {
            break;
        }
        let indent = *indent.get_or_insert(width);
        if width != indent {
            continue;
        }
        if trimmed.starts_with("def ") || trimmed.starts_with('@') {
            break;
        }
        if trimmed.starts_with("\"\"\"") || trimmed.starts_with("'''") {
            // A docstring at the top of the body; multi-line ones end the read.
            if parameters.is_empty() && trimmed.len() > 3 && trimmed[3..].contains(&trimmed[..3]) {
                continue;
            }
            return None;
        }
        let (name, rest) = trimmed.split_once(':')?;
        let name = name.trim();
        if !name
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
            || name.is_empty()
        {
            return None;
        }
        let (annotation, default) = match rest.split_once('=') {
            Some((annotation, default)) => (annotation.trim(), Some(default.trim())),
            None => (rest.trim(), None),
        };
        if ["InitVar", "ClassVar", "KW_ONLY", "field", "Field"]
            .iter()
            .any(|marker| {
                annotation.contains(marker) || default.is_some_and(|d| d.contains(marker))
            })
        {
            return None;
        }
        if default.is_none()
            && parameters
                .iter()
                .any(|p: &PythonParameter| p.default.is_some())
        {
            // Python refuses a non-default field after a default one.
            return None;
        }
        aliases.push((name.to_string(), format!("self.{name}")));
        parameters.push(PythonParameter {
            name: name.to_string(),
            default: default.map(str::to_string),
            keyword_only: false,
            positional_only: false,
        });
    }
    if parameters.is_empty() {
        return None;
    }
    // A field rebound later in the class body (`retries = 0` after a method,
    // or inside a class-level `if`) changes the default the field reader
    // took (#18123 review): each field must be bound exactly once.
    let module = parse_module_result(&owner.file, owner_source).ok()?;
    // `plain_dataclass_header` found exactly one decorator line above it.
    // The line scan stops at a blank or comment line, so a decorator above
    // one is missed: the parsed class must carry that single decorator
    // (#18123 review).
    let decorator = header
        .checked_sub(1)
        .and_then(|above| lines.get(above))
        .map(|line| line.trim())?;
    if !standard_dataclass_decorator(&module, decorator)
        || class_definition(&module, class)?.decorator_list.len() != 1
    {
        return None;
    }
    // A field bound more than once in the class scope keeps the parameter
    // when every binding is a literal (`retries = 0` after the methods): a
    // literal cannot take the field out of `__init__` or reorder it, only
    // change its default. The default is then unknown, so a call that
    // passes the field still binds it and a call that leaves it out stays
    // unread (#19864 option 2). Any other rebinding (`field(...)`,
    // unpacking, an assignment expression) abstains. Each field must be
    // annotated once, or the positional order is not the one read.
    for (at, parameter) in parameters.iter_mut().enumerate() {
        if class_scope_bindings(&module, class, &parameter.name) == 1 {
            continue;
        }
        // A second annotation (`retries: ClassVar[int] = 5`, possibly inside
        // a class-level `if`) can take the field out of `__init__` (#19937
        // review), so the field's own annotation must be its only one.
        if !class_binds_only_literals(&module, class, &parameter.name)
            || class_scope_annotations(&module, class, &parameter.name) != 1
            || aliases
                .iter()
                .take(at)
                .any(|(name, _)| *name == parameter.name)
        {
            return None;
        }
        parameter.default = None;
    }
    // The line reader must see the same fields, in the same order, as the
    // class body's annotated statements: `a: int; pad: int = 9` is two
    // fields on one line (#18123 review). Each annotation must also be
    // spelled with plain type names, so an imported alias of a pseudo-field
    // marker cannot hide behind another name.
    let fields = dataclass_fields(&module, class)?;
    if fields.len() != parameters.len()
        || fields
            .iter()
            .zip(&parameters)
            .any(|((name, _), parameter)| *name != parameter.name)
        || fields
            .iter()
            .any(|(_, annotation)| !plain_annotation(&module, annotation))
    {
        return None;
    }
    // A pseudo-field marker under another name (`from typing import
    // ClassVar as CV`, `CV = ClassVar`) would be read as an initializer
    // parameter and shift positional binding (#18123 review).
    if renames_field_marker(&module, lines) {
        return None;
    }
    Some((parameters, aliases))
}

/// The names and annotations of the annotated assignments at the top level
/// of the sole top-level `class <class>` body, in order.
fn dataclass_fields<'m>(module: &'m Mod, class: &str) -> Option<Vec<(String, &'m Expr)>> {
    let definition = class_definition(module, class)?;
    let mut fields = Vec::new();
    for statement in &definition.body {
        if let Stmt::AnnAssign(assign) = statement {
            let Expr::Name(name) = assign.target.as_ref() else {
                return None;
            };
            fields.push((name.id.to_string(), assign.annotation.as_ref()));
        }
    }
    Some(fields)
}

/// Type names a dataclass field annotation may use: builtins and the
/// `typing` generics that do not change how the field is initialized.
const PLAIN_TYPE_NAMES: [&str; 22] = [
    "int",
    "str",
    "float",
    "bool",
    "bytes",
    "complex",
    "list",
    "dict",
    "tuple",
    "set",
    "frozenset",
    "object",
    "Optional",
    "Union",
    "List",
    "Dict",
    "Tuple",
    "Set",
    "FrozenSet",
    "Sequence",
    "Mapping",
    "Any",
];

/// Whether a field annotation uses only plain type names (subscripts, `|`,
/// tuples and `None` around them), none of which the module rebinds other
/// than by a plain `from typing import <name>`.
fn plain_annotation(module: &Mod, annotation: &Expr) -> bool {
    let mut plain = true;
    walk_expr(annotation, &mut |node| match node {
        Expr::Name(name) => {
            let id = name.id.as_str();
            if !PLAIN_TYPE_NAMES.contains(&id) || module_rebinds(module, id) {
                plain = false;
            }
        }
        Expr::Subscript(_) | Expr::Tuple(_) | Expr::BinOp(_) => {}
        Expr::Constant(constant) if matches!(constant.value, ast::Constant::None) => {}
        _ => plain = false,
    });
    plain
}

/// Whether any module statement outside function and class bodies binds
/// `name` other than by `from typing import <name>` (no `as`).
fn module_rebinds(module: &Mod, name: &str) -> bool {
    module_binds_other_than(module, name, &|statement| {
        matches!(
            statement,
            Stmt::ImportFrom(import) if import.module.as_deref().is_some_and(|module| {
                matches!(module, "typing" | "typing_extensions")
            }) && import.level.is_none_or(|level| level.to_u32() == 0)
                && import.names.iter().all(|alias| alias.asname.is_none())
        )
    })
}

/// Whether any module statement outside function and class bodies binds
/// `name` other than by a statement `allowed` accepts. A `match` statement
/// counts as binding every name: its capture patterns are not read
/// (#18123 review).
fn module_binds_other_than(module: &Mod, name: &str, allowed: &dyn Fn(&Stmt) -> bool) -> bool {
    fn any(block: &[Stmt], name: &str, allowed: &dyn Fn(&Stmt) -> bool) -> bool {
        block.iter().any(|statement| {
            matches!(statement, Stmt::Match(_))
                || (statement_assigns(statement, name) && !allowed(statement))
                || matches!(
                    statement,
                    Stmt::FunctionDef(function) if function.name.as_str() == name
                )
                || matches!(
                    statement,
                    Stmt::AsyncFunctionDef(function) if function.name.as_str() == name
                )
                || matches!(statement, Stmt::ClassDef(class) if class.name.as_str() == name)
                || (!matches!(
                    statement,
                    Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
                ) && nested_blocks(statement)
                    .into_iter()
                    .any(|inner| any(inner, name, allowed)))
        })
    }
    let Mod::Module(module) = module else {
        return true;
    };
    any(&module.body, name, allowed)
}

/// Whether the `@dataclass` / `@dataclasses.dataclass` decorator names the
/// standard-library decorator: `dataclass` bound only by `from dataclasses
/// import dataclass`, or `dataclasses` only by `import dataclasses`. A
/// module-level wrapper of the same name can rewrite defaults (#18123
/// review).
fn standard_dataclass_decorator(module: &Mod, decorator: &str) -> bool {
    let from_dataclasses = |statement: &Stmt| {
        matches!(
            statement,
            // An absolute import only: `from .dataclasses import dataclass`
            // can name a local wrapper (#18123 review).
            Stmt::ImportFrom(import) if import.module.as_deref() == Some("dataclasses")
                && import.level.is_none_or(|level| level.to_u32() == 0)
                && import.names.iter().any(|alias| {
                    alias.name.as_str() == "dataclass" && alias.asname.is_none()
                })
                // #19745: every alias that binds `dataclass` must be that
                // plain import; `field as dataclass` later in the same
                // statement rebinds it.
                && import.names.iter().all(|alias| {
                    alias.asname.as_ref().is_none_or(|name| name.as_str() != "dataclass")
                })
        )
    };
    let import_dataclasses = |statement: &Stmt| {
        matches!(
            statement,
            Stmt::Import(import) if import.names.iter().any(|alias| {
                alias.name.as_str() == "dataclasses" && alias.asname.is_none()
            })
                // #19745: `import dataclasses, local_wrappers as dataclasses`
                // binds the name last to the local module.
                && import.names.iter().all(|alias| {
                    alias.asname.as_ref().is_none_or(|name| name.as_str() != "dataclasses")
                })
        )
    };
    // The decorator's name must come from that import at module level, not
    // merely be left unbound otherwise (#18123 review).
    let Mod::Module(body) = module else {
        return false;
    };
    if decorator.starts_with("@dataclasses.") {
        body.body.iter().any(import_dataclasses)
            && !module_binds_other_than(module, "dataclasses", &import_dataclasses)
    } else {
        body.body.iter().any(from_dataclasses)
            && !module_binds_other_than(module, "dataclass", &from_dataclasses)
    }
}

/// Whether the module imports from `typing`, `typing_extensions` or
/// `dataclasses` under another name, at any statement depth and over any
/// number of lines (`from typing import (\n    ClassVar as CV,\n)`, #18123
/// review), and spells that name again somewhere in the file (#19745).
fn imports_marker_module_as(module: &Mod, lines: &[&str]) -> bool {
    let marker_module = |module: &str| {
        ["typing", "typing_extensions", "dataclasses"]
            .iter()
            .any(|root| {
                module
                    .strip_prefix(root)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            })
    };
    let mut aliases: Vec<String> = Vec::new();
    if let Mod::Module(module) = module {
        visit_statements(&module.body, &mut |statement| match statement {
            Stmt::Import(import) => {
                aliases.extend(
                    import
                        .names
                        .iter()
                        .filter(|alias| marker_module(&alias.name))
                        .filter_map(|alias| alias.asname.as_ref().map(|name| name.to_string())),
                );
            }
            Stmt::ImportFrom(import) if import.module.as_deref().is_some_and(&marker_module) => {
                aliases.extend(
                    import
                        .names
                        .iter()
                        .filter_map(|alias| alias.asname.as_ref().map(|name| name.to_string())),
                );
            }
            _ => {}
        });
    }
    // An alias spelled nowhere but its own import binds nothing the class
    // reads (#19745: `from dataclasses import dataclass, field as f` with no
    // `f(...)`), so only an alias spelled again, anywhere in the file,
    // strings and comments included, makes the rows unsure.
    aliases.iter().any(|alias| {
        let mut spellings = 0;
        lines.iter().any(|line| {
            spellings += identifier_spellings(line, alias);
            spellings > 1
        })
    })
}

/// How many times `line` spells `word` as a whole identifier, inside
/// strings and comments too.
fn identifier_spellings(line: &str, word: &str) -> usize {
    let is_identifier = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    line.match_indices(word)
        .filter(|(at, _)| {
            !line[..*at].chars().next_back().is_some_and(is_identifier)
                && !line[at + word.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_identifier)
        })
        .count()
}

/// Whether the module imports a dataclass pseudo-field marker module under
/// another name, or a top-level line binds a module-level name to an
/// expression that mentions a dataclass pseudo-field marker.
fn renames_field_marker(module: &Mod, lines: &[&str]) -> bool {
    if imports_marker_module_as(module, lines) {
        return true;
    }
    lines.iter().any(|line| {
        if leading(line) != 0 {
            return false;
        }
        let trimmed = line.trim();
        let assigns = trimmed.split_once('=').is_some_and(|(target, value)| {
            !value.starts_with('=')
                && !target.ends_with(['!', '<', '>', '='])
                && target
                    .trim()
                    .chars()
                    .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
                && !target.trim().is_empty()
        });
        assigns
            && ["InitVar", "ClassVar", "KW_ONLY", "field", "Field"]
                .iter()
                .any(|marker| trimmed.contains(marker))
    })
}

/// The parsed body of the owner method and every target it stores. None
/// when the source does not parse, the class or method is not a single
/// top-level definition, or the body may store in a way the reader does not
/// list (an assignment expression, `setattr`, `__dict__`).
fn method_stores(
    owner: &PythonOwner,
    owner_source: &str,
    class: &str,
) -> Option<(Vec<Stmt>, Vec<String>)> {
    let text: Vec<&str> = owner_source
        .lines()
        .skip(owner.start_line.checked_sub(1)?)
        .take(owner.end_line.checked_sub(owner.start_line)? + 1)
        .collect();
    let text = text.join("\n");
    if ["setattr", "__dict__", ":="]
        .iter()
        .any(|marker| text.contains(marker))
    {
        return None;
    }
    let module = parse_module_shared(&owner.file, owner_source).ok()?;
    // A `__new__` may return an object without running `__init__`, and a
    // dataclass's own `__init__` may not pass the fields on to
    // `__post_init__`: the call's arguments are then not the owner's inputs
    // (#18123 review).
    // A class-body assignment (`__init__ = initialize`) binds a method as
    // surely as a `def`, and one to the owner's own name replaces it. The
    // owner must be bound exactly once in the class scope: a second `def`
    // under a class-level `if` can replace it too (#18123 review).
    if defines_method(&module, class, "__new__")
        || (owner.name == "__post_init__" && defines_method(&module, class, "__init__"))
        || assigns_method(&module, class, &owner.name)
        || class_scope_bindings(&module, class, &owner.name) != 1
    {
        return None;
    }
    // A base class, metaclass or class decorator can supply attribute hooks
    // or replace the class; an attribute hook in the class itself can
    // change the value a store writes (`__setattr__` clamping `retries`,
    // #18123 review).
    let definition = class_definition(&module, class)?;
    // An explicit base abstains unless it is inert: `object` or a class of
    // this module holding only plain methods, with no other mention of its
    // name anywhere in the module (a rebinding, a patch or a hook would
    // mention it) (#18123 review, #19864).
    if !definition
        .bases
        .iter()
        .all(|base| inert_base(&module, owner_source, class, base))
        || !definition.keywords.is_empty()
        || (owner.name == "__init__" && !definition.decorator_list.is_empty())
        // A class-level `match` can rebind a field through a capture
        // pattern, which the binding counts do not read (#18123 review).
        || class_body_binds(&module, class, |statement| matches!(statement, Stmt::Match(_)))
        || ATTRIBUTE_HOOKS
            .iter()
            .any(|hook| defines_method(&module, class, hook))
    {
        return None;
    }
    let body = method_body(&module, class, &owner.name)?.to_vec();
    // A method call on the receiver (`self.normalize()`) can rewrite a field
    // after its store, and a class-scope binding of an attribute the body
    // reads or writes may be a property or descriptor that runs code: only
    // attributes the class leaves unbound or binds to literals are read
    // (#18123 review).
    if receiver_runs_class_code(&module, class, &body) {
        return None;
    }
    // `alias = self; alias.retries = 0` or `helper(self)` can write the
    // receiver under another name, which the store list cannot see: only
    // `self.<attr>` uses are read (#18123 review).
    if self_escapes(&body) {
        return None;
    }
    let mut stored = Vec::new();
    collect_stores(&body, &mut stored)?;
    // `import defaults as self`, a nested `def self` or `class self`, or an
    // `except ... as self` rebinds the receiver without an expression
    // `self_escapes` can see: a later `self.<field>` then reads another
    // object, not the value the call passed (#20167 item 3).
    if stored.iter().any(|target| target == "self") {
        return None;
    }
    Some((body, stored))
}

/// Methods that intercept attribute reads or writes on an instance.
const ATTRIBUTE_HOOKS: [&str; 4] = [
    "__setattr__",
    "__getattribute__",
    "__getattr__",
    "__delattr__",
];

/// The sole top-level `class <class>` definition.
fn class_definition<'m>(module: &'m Mod, class: &str) -> Option<&'m ast::StmtClassDef> {
    let Mod::Module(module) = module else {
        return None;
    };
    let mut classes = module.body.iter().filter_map(|statement| match statement {
        Stmt::ClassDef(definition) if definition.name.as_str() == class => Some(definition),
        _ => None,
    });
    match (classes.next(), classes.next()) {
        (Some(definition), None) => Some(definition),
        _ => None,
    }
}

/// Whether a base of `class <class>` adds no behavior: `object`, or a
/// top-level class of this module with no bases, keywords or decorators
/// whose body holds only a docstring, `pass`, `...` and plain methods. A
/// plain method is an undecorated `def` or `async def` whose name is not a
/// dunder (so it is no hook, constructor or `__init_subclass__`), whose
/// signature runs no code when the class body runs (no default, only bare
/// name or string annotations), and whose name is spelled nowhere else in
/// the source, so nothing in this module calls,
/// reads or reassigns it (#19864 review: a base with helper methods kept
/// the on-boundary constructor test from its credit). The source must
/// mention the base's name only in class base lists (and, for a module
/// class, its own header), so nothing rebinds, patches, deletes or imports
/// it, and no `global` in a function can reach it. A string or comment that
/// spells either name only makes the reader abstain (#19864).
fn inert_base(module: &Mod, source: &str, class: &str, base: &Expr) -> bool {
    let Expr::Name(base) = base else {
        return false;
    };
    let name = base.id.as_str();
    if name == class {
        return false;
    }
    let Mod::Module(body) = module else {
        return false;
    };
    let mut base_uses = 0usize;
    visit_statements(&body.body, &mut |statement| {
        if let Stmt::ClassDef(definition) = statement {
            base_uses += definition
                .bases
                .iter()
                .filter(|listed| matches!(listed, Expr::Name(listed) if listed.id.as_str() == name))
                .count();
        }
    });
    let own_header = if name == "object" {
        0
    } else {
        let Some(definition) = class_definition(module, name) else {
            return false;
        };
        // A default or a computed annotation runs while the base's body
        // runs, so it could bind a hook such as `__new__` in the base's
        // namespace (`allocator=(__new__ := ...)`) without spelling it as a
        // method (#19895 review).
        let plain_method = |name: &str,
                            decorators: &[Expr],
                            arguments: &ast::Arguments,
                            returns: Option<&Expr>| {
            decorators.is_empty()
                && !(name.starts_with("__") && name.ends_with("__"))
                && identifier_mentions(source, name) == 1
                && !signature_runs_code(arguments, returns)
        };
        let inert_body = definition.body.iter().all(|statement| match statement {
            Stmt::Pass(_) => true,
            Stmt::Expr(expression) => matches!(
                expression.value.as_ref(),
                Expr::Constant(constant)
                    if matches!(constant.value, ast::Constant::Str(_) | ast::Constant::Ellipsis)
            ),
            Stmt::FunctionDef(function) => plain_method(
                function.name.as_str(),
                &function.decorator_list,
                &function.args,
                function.returns.as_deref(),
            ),
            Stmt::AsyncFunctionDef(function) => plain_method(
                function.name.as_str(),
                &function.decorator_list,
                &function.args,
                function.returns.as_deref(),
            ),
            _ => false,
        });
        if !definition.bases.is_empty()
            || !definition.keywords.is_empty()
            || !definition.decorator_list.is_empty()
            || !inert_body
        {
            return false;
        }
        1
    };
    identifier_mentions(source, name) == base_uses + own_header
}

/// How many times `name` appears in `text` as a whole identifier.
fn identifier_mentions(text: &str, name: &str) -> usize {
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    text.match_indices(name)
        .filter(|(start, _)| {
            let end = start + name.len();
            !text
                .get(..*start)
                .is_some_and(|before| before.chars().next_back().is_some_and(is_word))
                && !text
                    .get(end..)
                    .is_some_and(|after| after.chars().next().is_some_and(is_word))
        })
        .count()
}

/// Whether the method body calls a method on `self`, or uses a `self.<attr>`
/// that the class scope binds other than to a literal (a method, property
/// or descriptor whose code may run on access).
fn receiver_runs_class_code(module: &Mod, class: &str, body: &[Stmt]) -> bool {
    let mut runs = false;
    let mut attributes = BTreeSet::new();
    visit_exprs_in_statements(body, &mut |expression| match expression {
        Expr::Call(call) if self_attribute(&call.func).is_some() => runs = true,
        _ => {
            if let Some(attribute) = self_attribute(expression) {
                attributes.insert(attribute.to_string());
            }
        }
    });
    runs || attributes
        .iter()
        .any(|attribute| !class_binds_only_literals(module, class, attribute))
}

/// Whether every class-scope binding of `name` in `class <class>` is a plain
/// or annotated assignment of a literal constant (or a bare annotation).
fn class_binds_only_literals(module: &Mod, class: &str, name: &str) -> bool {
    !class_body_binds(module, class, |statement| {
        let literal = |value: &Expr| matches!(value, Expr::Constant(_));
        let plain = match statement {
            Stmt::Assign(assign) => {
                matches!(assign.targets.as_slice(), [Expr::Name(target)] if target.id.as_str() == name)
                    && literal(&assign.value)
            }
            Stmt::AnnAssign(assign) => {
                matches!(assign.target.as_ref(), Expr::Name(target) if target.id.as_str() == name)
                    && assign.value.as_deref().is_none_or(literal)
            }
            _ => false,
        };
        let binds = match statement {
            Stmt::FunctionDef(function) => function.name.as_str() == name,
            Stmt::AsyncFunctionDef(function) => function.name.as_str() == name,
            Stmt::ClassDef(definition) => definition.name.as_str() == name,
            _ => statement_assigns(statement, name),
        };
        binds && !plain
    })
}

/// How many class-scope statements of `class <class>` annotate `name`,
/// including those inside class-level compound statements (`if`, `try`).
fn class_scope_annotations(module: &Mod, class: &str, name: &str) -> usize {
    let annotations = std::cell::Cell::new(0usize);
    class_body_binds(module, class, |statement| {
        if matches!(statement, Stmt::AnnAssign(assign)
            if matches!(assign.target.as_ref(), Expr::Name(target) if target.id.as_str() == name))
        {
            annotations.set(annotations.get() + 1);
        }
        false
    });
    annotations.get()
}

/// The body of the sole `def <method>` in the sole top-level `class <class>`.
fn method_body<'m>(module: &'m Mod, class: &str, method: &str) -> Option<&'m [Stmt]> {
    let definition = class_definition(module, class)?;
    let mut methods = definition.body.iter().filter(|statement| {
        matches!(statement, Stmt::FunctionDef(function) if function.name.as_str() == method)
            || matches!(statement, Stmt::AsyncFunctionDef(function) if function.name.as_str() == method)
    });
    match (methods.next(), methods.next()) {
        // A method decorator can rewrite the arguments before the body runs
        // (#18123 review).
        (Some(Stmt::FunctionDef(function)), None) if function.decorator_list.is_empty() => {
            Some(function.body.as_slice())
        }
        _ => None,
    }
}

/// Whether any top-level `class <class>` body defines `method`, by `def`,
/// `async def` or a class-body assignment to that name.
fn defines_method(module: &Mod, class: &str, method: &str) -> bool {
    class_body_binds(module, class, |inner| match inner {
        Stmt::FunctionDef(function) => function.name.as_str() == method,
        Stmt::AsyncFunctionDef(function) => function.name.as_str() == method,
        _ => statement_assigns(inner, method),
    })
}

/// Whether any top-level `class <class>` body assigns `method` by name
/// (`method = ...`, `method: T = ...`, `method += ...`).
fn assigns_method(module: &Mod, class: &str, method: &str) -> bool {
    class_body_binds(module, class, |inner| statement_assigns(inner, method))
}

/// Whether a statement of any top-level `class <class>` body satisfies
/// `binds`, including statements inside class-level compound statements
/// (`if`, `try`, `with`, `for`, `while`, `match`), which run in the class
/// scope (#18123 review). Nested `def`/`class` bodies are their own scopes
/// and are not searched. Fails closed (`true`) on a module that is not a
/// plain module.
fn class_body_binds(module: &Mod, class: &str, binds: impl Fn(&Stmt) -> bool) -> bool {
    let Mod::Module(module) = module else {
        return true;
    };
    module.body.iter().any(|statement| match statement {
        Stmt::ClassDef(definition) if definition.name.as_str() == class => {
            class_scope_any(&definition.body, &binds)
        }
        _ => false,
    })
}

/// Whether any statement of a class-scope block, or of a compound statement
/// in it, satisfies `binds`.
fn class_scope_any(block: &[Stmt], binds: &impl Fn(&Stmt) -> bool) -> bool {
    block.iter().any(|statement| {
        binds(statement)
            || (!matches!(
                statement,
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
            ) && nested_blocks(statement)
                .into_iter()
                .any(|inner| class_scope_any(inner, binds)))
    })
}

/// How many class-scope statements of `class <class>` bind `name` (by
/// assignment, `def` or `class`). Counts every top-level class of that name.
fn class_scope_bindings(module: &Mod, class: &str, name: &str) -> usize {
    fn count(block: &[Stmt], name: &str) -> usize {
        block
            .iter()
            .map(|statement| {
                let own = match statement {
                    Stmt::FunctionDef(function) => usize::from(function.name.as_str() == name),
                    Stmt::AsyncFunctionDef(function) => usize::from(function.name.as_str() == name),
                    Stmt::ClassDef(definition) => usize::from(definition.name.as_str() == name),
                    _ => usize::from(statement_assigns(statement, name)),
                };
                let inner = if matches!(
                    statement,
                    Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
                ) {
                    0
                } else {
                    nested_blocks(statement)
                        .into_iter()
                        .map(|block| count(block, name))
                        .sum()
                };
                own + inner
            })
            .sum()
    }
    let Mod::Module(module) = module else {
        return usize::MAX;
    };
    module
        .body
        .iter()
        .map(|statement| match statement {
            Stmt::ClassDef(definition) if definition.name.as_str() == class => {
                count(&definition.body, name)
            }
            _ => 0,
        })
        .sum()
}

/// Whether `statement` itself binds `name` (not counting nested blocks):
/// an assignment target, including names inside tuple/list unpacking
/// (`retries, other = 0, 1`), a `for` target, a `with ... as` target, an
/// import alias or an `except ... as` name (#18123 review). A wildcard
/// import binds every name, and an assignment expression (`if (retries :=
/// 0):`) anywhere in the statement binds its target in the enclosing scope
/// (#18123 review); one inside a nested body may be counted again, which
/// only makes a reader abstain.
fn statement_assigns(statement: &Stmt, name: &str) -> bool {
    let binds = |target: &Expr| target_binds(target, name);
    let mut walrus = false;
    visit_exprs_in_statements(std::slice::from_ref(statement), &mut |expression| {
        if let Expr::NamedExpr(named) = expression {
            walrus |= target_binds(&named.target, name);
        }
    });
    if walrus {
        return true;
    }
    match statement {
        Stmt::Assign(assign) => assign.targets.iter().any(binds),
        Stmt::AnnAssign(assign) => binds(&assign.target),
        Stmt::AugAssign(assign) => binds(&assign.target),
        Stmt::For(node) => binds(&node.target),
        Stmt::AsyncFor(node) => binds(&node.target),
        Stmt::With(node) => node
            .items
            .iter()
            .any(|item| item.optional_vars.as_deref().is_some_and(binds)),
        Stmt::AsyncWith(node) => node
            .items
            .iter()
            .any(|item| item.optional_vars.as_deref().is_some_and(binds)),
        Stmt::Import(import) => import.names.iter().any(|alias| {
            alias.asname.as_ref().map_or_else(
                || alias.name.split('.').next() == Some(name),
                |bound| bound.as_str() == name,
            )
        }),
        Stmt::ImportFrom(import) => import.names.iter().any(|alias| {
            alias.name.as_str() == "*"
                || alias.asname.as_ref().unwrap_or(&alias.name).as_str() == name
        }),
        Stmt::Try(node) => node.handlers.iter().any(|handler| {
            let ast::ExceptHandler::ExceptHandler(handler) = handler;
            handler
                .name
                .as_ref()
                .is_some_and(|bound| bound.as_str() == name)
        }),
        _ => false,
    }
}

/// Whether an assignment target binds `name`, looking through tuple, list
/// and starred targets.
fn target_binds(target: &Expr, name: &str) -> bool {
    match target {
        Expr::Name(bound) => bound.id.as_str() == name,
        Expr::Tuple(tuple) => tuple.elts.iter().any(|element| target_binds(element, name)),
        Expr::List(list) => list.elts.iter().any(|element| target_binds(element, name)),
        Expr::Starred(starred) => target_binds(&starred.value, name),
        _ => false,
    }
}

/// Every name an assignment target binds, through tuple, list and starred
/// targets.
fn target_names_into(target: &Expr, out: &mut BTreeSet<String>) {
    match target {
        Expr::Name(name) => {
            out.insert(name.id.to_string());
        }
        Expr::Tuple(tuple) => tuple.elts.iter().for_each(|e| target_names_into(e, out)),
        Expr::List(list) => list.elts.iter().for_each(|e| target_names_into(e, out)),
        Expr::Starred(starred) => target_names_into(&starred.value, out),
        _ => {}
    }
}

/// Whether `self` appears in `body` other than as the receiver of an
/// attribute (`self.x`): bound to another name, passed to a call, returned.
fn self_escapes(body: &[Stmt]) -> bool {
    let mut names = 0usize;
    let mut receivers = 0usize;
    visit_exprs_in_statements(body, &mut |expression| match expression {
        Expr::Name(name) if name.id.as_str() == "self" => names += 1,
        Expr::Attribute(attribute) if matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "self") =>
        {
            receivers += 1;
        }
        _ => {}
    });
    names != receivers
}

/// `attr` for a `self.attr` expression.
fn self_attribute(expression: &Expr) -> Option<&str> {
    let Expr::Attribute(attribute) = expression else {
        return None;
    };
    matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "self")
        .then_some(attribute.attr.as_str())
}

/// Every name or `self.<attr>` the statements store to, at any depth. None
/// for a statement the reader does not list (`global`, `nonlocal`, `match`).
/// A nested function or class lists only its own name.
fn collect_stores(body: &[Stmt], stored: &mut Vec<String>) -> Option<()> {
    for statement in body {
        match statement {
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    target_stores(target, stored)?;
                }
            }
            Stmt::AugAssign(assign) => target_stores(&assign.target, stored)?,
            Stmt::AnnAssign(assign) => target_stores(&assign.target, stored)?,
            Stmt::Delete(delete) => {
                for target in &delete.targets {
                    target_stores(target, stored)?;
                }
            }
            Stmt::For(node) => {
                target_stores(&node.target, stored)?;
                collect_stores(&node.body, stored)?;
                collect_stores(&node.orelse, stored)?;
            }
            Stmt::AsyncFor(node) => {
                target_stores(&node.target, stored)?;
                collect_stores(&node.body, stored)?;
                collect_stores(&node.orelse, stored)?;
            }
            Stmt::While(node) => {
                collect_stores(&node.body, stored)?;
                collect_stores(&node.orelse, stored)?;
            }
            Stmt::If(node) => {
                collect_stores(&node.body, stored)?;
                collect_stores(&node.orelse, stored)?;
            }
            Stmt::With(node) => {
                for item in &node.items {
                    if let Some(target) = &item.optional_vars {
                        target_stores(target, stored)?;
                    }
                }
                collect_stores(&node.body, stored)?;
            }
            Stmt::AsyncWith(node) => {
                for item in &node.items {
                    if let Some(target) = &item.optional_vars {
                        target_stores(target, stored)?;
                    }
                }
                collect_stores(&node.body, stored)?;
            }
            Stmt::Try(node) => {
                collect_stores(&node.body, stored)?;
                for handler in &node.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    if let Some(name) = &handler.name {
                        stored.push(name.to_string());
                    }
                    collect_stores(&handler.body, stored)?;
                }
                collect_stores(&node.orelse, stored)?;
                collect_stores(&node.finalbody, stored)?;
            }
            Stmt::FunctionDef(function) => stored.push(function.name.to_string()),
            Stmt::AsyncFunctionDef(function) => stored.push(function.name.to_string()),
            Stmt::ClassDef(definition) => stored.push(definition.name.to_string()),
            Stmt::Import(import) => {
                for alias in &import.names {
                    let bound = alias.asname.as_ref().unwrap_or(&alias.name);
                    let root = bound.split('.').next().unwrap_or_default();
                    stored.push(root.to_string());
                }
            }
            Stmt::ImportFrom(import) => {
                for alias in &import.names {
                    stored.push(alias.asname.as_ref().unwrap_or(&alias.name).to_string());
                }
            }
            Stmt::Expr(_)
            | Stmt::Return(_)
            | Stmt::Raise(_)
            | Stmt::Assert(_)
            | Stmt::Pass(_)
            | Stmt::Break(_)
            | Stmt::Continue(_) => {}
            _ => return None,
        }
    }
    Some(())
}

/// The name or `self.<attr>` a store target binds. An element or attribute
/// store below `self.<attr>` (`self.items[0] = x`) counts as storing it.
fn target_stores(target: &Expr, stored: &mut Vec<String>) -> Option<()> {
    match target {
        Expr::Name(name) => stored.push(name.id.to_string()),
        Expr::Tuple(tuple) => {
            for element in &tuple.elts {
                target_stores(element, stored)?;
            }
        }
        Expr::List(list) => {
            for element in &list.elts {
                target_stores(element, stored)?;
            }
        }
        Expr::Starred(starred) => target_stores(&starred.value, stored)?,
        Expr::Attribute(_) | Expr::Subscript(_) => {
            let mut root = target;
            loop {
                if let Some(attribute) = self_attribute(root) {
                    stored.push(format!("self.{attribute}"));
                    break;
                }
                root = match root {
                    Expr::Attribute(attribute) => attribute.value.as_ref(),
                    Expr::Subscript(subscript) => subscript.value.as_ref(),
                    Expr::Name(name) => {
                        stored.push(name.id.to_string());
                        break;
                    }
                    _ => return None,
                };
            }
        }
        _ => return None,
    }
    Some(())
}

/// Builtins whose arguments include a function they call.
const CALLBACK_BUILTINS: [&str; 3] = ["map", "filter", "iter"];

/// Builtins that call a `key=` function when given one. Any call to them
/// counts, since a call's text is not parsed here.
const KEY_BUILTINS: [&str; 3] = ["sorted", "min", "max"];

/// Names a test may call without building the class another way.
const PLAIN_CALLS: [&str; 12] = [
    "and", "or", "not", "in", "is", "if", "elif", "while", "assert", "return", "await", "print",
];

/// Whether the test body may build the class other than by a direct call the
/// rows read: the class named without a call (a subclass base, a value
/// passed on), a bare call of anything but the class or an inert builtin (a
/// factory or subclass), a call on `self`/`cls` other than a unittest
/// assertion (a factory method), or a call through an imported module.
fn may_build_otherwise(test: &PythonTest, names: &[String]) -> bool {
    let body = test.body_text.as_str();
    let bytes = body.as_bytes();
    // Python names may be non-ASCII (`fabriqué(0)`): every byte of a
    // non-ASCII character counts as part of a name, so a call through such
    // a name is scanned whole (#18123 review).
    let is_ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii();
    let shadowed = shadowed_names(test);
    let Some(opaque) = opaque_locals(test, names) else {
        return true;
    };
    // A call whose callee is not a name (`builders[0](0)`, `get()(0)`) can
    // run a factory the name scan never sees (#18123 review). Inside
    // brackets the callee and its `(` may sit on different lines, with a
    // comment between, so look back past whitespace, newlines and comments
    // to the last code character.
    for (position, ch) in body.char_indices() {
        if ch == '(' && !python_text_hides_code(body, position) {
            let callee_end = body[..position]
                .char_indices()
                .rev()
                // A `#` outside a string opens a comment; the lexer hides
                // only the text after it.
                .find(|(at, ch)| {
                    !ch.is_whitespace() && *ch != '#' && !python_text_hides_code(body, *at)
                })
                .map(|(_, ch)| ch);
            if matches!(callee_end, Some(']' | ')')) {
                return true;
            }
        }
    }
    let next_is_call = |end: usize| body[end..].trim_start().starts_with('(');
    // The class named without a call.
    for name in names {
        for (start, _) in body.match_indices(name.as_str()) {
            let end = start + name.len();
            let bounded = (start == 0 || !is_ident(bytes[start - 1]) && bytes[start - 1] != b'.')
                && bytes.get(end).is_none_or(|byte| !is_ident(*byte));
            if bounded && !python_text_hides_code(body, start) && !next_is_call(end) {
                return true;
            }
        }
    }
    let module_aliases: Vec<&str> = test
        .imports
        .iter()
        .filter(|import| {
            !matches!(import.imported.as_str(), "pytest" | "unittest" | "mock")
                && !matches!(import.source_module.as_str(), "unittest" | "pytest")
        })
        .map(|import| import.alias.as_str())
        .collect();
    let mut index = 0;
    while index < bytes.len() {
        if !is_ident(bytes[index]) || (index > 0 && is_ident(bytes[index - 1])) {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && is_ident(bytes[index]) {
            index += 1;
        }
        if bytes[start].is_ascii_digit() || python_text_hides_code(body, start) {
            continue;
        }
        let ident = &body[start..index];
        if !next_is_call(index) {
            continue;
        }
        let before = body[..start].trim_end();
        // A definition's own name (`def test_x(`, `class Local(`) is not a call.
        if before.ends_with("def") || before.ends_with("class") {
            continue;
        }
        if let Some(receiver_text) = before.strip_suffix('.') {
            // Python names may be non-ASCII (`données.append(`): step past
            // the whole delimiter character, never into it.
            let receiver_start = receiver_text
                .char_indices()
                .rev()
                .find(|(_, ch)| !(crate::analysis::is_name_letter(ch) || *ch == '_'))
                .map_or(0, |(position, ch)| position + ch.len_utf8());
            let receiver = &receiver_text[receiver_start..];
            let qualified = format!("{receiver}.{ident}");
            if names.contains(&qualified) {
                continue;
            }
            let assertion = ident.starts_with("assert")
                || matches!(ident, "fail" | "subTest" | "skipTest" | "addCleanup");
            // A method on a local of unknown origin (`builder =
            // imported_builder`) may build the class (#18123 review).
            if (matches!(receiver, "self" | "cls") && !assertion)
                || (opaque.contains(receiver) && !assertion)
                || module_aliases.contains(&receiver)
            {
                return true;
            }
            continue;
        }
        if !names.iter().any(|name| name == ident)
            && !INERT_BUILTINS.contains(&ident)
            && !PLAIN_CALLS.contains(&ident)
        {
            return true;
        }
        // A builtin's name bound to something else (`from helpers import
        // build as abs`) calls that instead (#18123 review).
        if !names.iter().any(|name| name == ident)
            && shadowed.as_ref().is_none_or(|bound| bound.contains(ident))
        {
            return true;
        }
        // A builtin that calls a function it is given (`map(build, xs)`,
        // `sorted(xs, key=build)`) can run a factory that is never in callee
        // position (#18123 review).
        // Any `sorted`/`min`/`max` call counts: reading the call text for
        // `key=` is fooled by a quoted parenthesis (#18123 review).
        if CALLBACK_BUILTINS.contains(&ident) || KEY_BUILTINS.contains(&ident) {
            return true;
        }
    }
    false
}

/// Whether building the owner's class runs the owner (#17856): `__init__` of
/// a plain top-level class with no bases and no `__new__`, or a `self`-only
/// plain synchronous, non-generator `__post_init__` of a plain standard-library
/// `@dataclass` that defines neither `__init__` nor `__new__` (#19746). A base, decorator or metaclass could replace construction, so
/// anything else is read as not run.
pub(in crate::analysis::language::python) fn construction_runs_owner(
    owner: &PythonOwner,
    owner_source: &str,
) -> bool {
    let class = owner.class_path.as_str();
    if owner.owner_kind != Some(OwnerKind::Method)
        || class.is_empty()
        || class.contains('.')
        || owner
            .class_facts
            .methods
            .iter()
            .any(|name| name == "__new__")
    {
        return false;
    }
    match owner.name.as_str() {
        "__init__" => owner.class_facts.plain && owner.class_facts.no_bases,
        "__post_init__" => {
            let lines: Vec<&str> = owner_source.lines().collect();
            if owner.parameters.len() != 1
                || owner
                    .class_facts
                    .methods
                    .iter()
                    .any(|name| name == "__init__")
            {
                return false;
            }
            let Some(header) = plain_dataclass_header(&lines, class) else {
                return false;
            };
            let Ok(module) = parse_module_result(&owner.file, owner_source) else {
                return false;
            };
            let Some(definition) = class_definition(&module, class) else {
                return false;
            };
            // The header scan stops at a blank or comment line; the parsed
            // class must carry that single decorator (#18123 review), and
            // the decorator must be the standard library's: a module-level
            // `def dataclass(cls)` may pass `init=False`, and then nothing
            // calls `__post_init__` (#19746).
            definition.decorator_list.len() == 1
                && header
                    .checked_sub(1)
                    .and_then(|above| lines.get(above))
                    .is_some_and(|decorator| {
                        standard_dataclass_decorator(&module, decorator.trim())
                    })
                && post_init_body_runs(definition, owner_source)
        }
        _ => false,
    }
}

/// Whether the generated `__init__`'s call of `__post_init__` runs its
/// body (#19746): the class defines it once, as a plain `def` with no
/// `yield` or `yield from` anywhere in it. An `async def` or a generator
/// returns a coroutine or generator unrun, so its raise never happens on
/// construction. A `yield` in a nested scope withholds too (fail-closed).
///
/// The class body must not name `__post_init__` anywhere else, and the
/// `def` carries no decorator (#20167 item 2). A later
/// `__post_init__ = lambda self: None`, a `del __post_init__`, a second
/// `def` under an `if`, or a decorator rebinds the name the generated
/// `__init__` looks up, so the body read here may never run. Any other
/// mention outside quoted text and other methods' bodies withholds
/// (fail-closed), including one a rebinding check would let pass.
fn post_init_body_runs(definition: &ast::StmtClassDef, owner_source: &str) -> bool {
    let mut definitions = definition.body.iter().filter(|statement| match statement {
        Stmt::FunctionDef(function) => function.name.as_str() == "__post_init__",
        Stmt::AsyncFunctionDef(function) => function.name.as_str() == "__post_init__",
        _ => false,
    });
    let (Some(Stmt::FunctionDef(function)), None) = (definitions.next(), definitions.next()) else {
        return false;
    };
    if !function.decorator_list.is_empty() {
        return false;
    }
    // A sibling method's body runs only when called, and cannot rebind the
    // class attribute, so `self.__post_init__()` there (re-validation) keeps
    // the credit: only its decorators and signature run in the class body.
    let named_elsewhere = definition.body.iter().any(|statement| {
        let range = match statement {
            Stmt::FunctionDef(other) if std::ptr::eq(other, function) => return false,
            Stmt::FunctionDef(other) => method_header_range(
                &other.decorator_list,
                statement,
                &other.args,
                other.returns.as_deref(),
            ),
            Stmt::AsyncFunctionDef(other) => method_header_range(
                &other.decorator_list,
                statement,
                &other.args,
                other.returns.as_deref(),
            ),
            _ => statement.range(),
        };
        mentions_identifier(
            &blank_quoted_strings(&text_for_range(owner_source, range)),
            "__post_init__",
        )
    });
    if named_elsewhere {
        return false;
    }
    let mut yields = false;
    visit_exprs_in_statements(&function.body, &mut |expression| {
        yields |= matches!(expression, Expr::Yield(_) | Expr::YieldFrom(_));
    });
    !yields
}

/// The source of a method's decorators and signature (parameters, their
/// defaults and annotations, and the return annotation): the part that runs
/// when the class body runs. A comment in the body is not part of it.
fn method_header_range(
    decorators: &[Expr],
    statement: &Stmt,
    args: &ast::Arguments,
    returns: Option<&Expr>,
) -> rustpython_parser::text_size::TextRange {
    let start = decorators
        .iter()
        .map(|decorator| decorator.range().start())
        .fold(statement.range().start(), std::cmp::min);
    let parameters = args
        .posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs);
    let signature_exprs = parameters
        .flat_map(|parameter| {
            [
                parameter.default.as_deref(),
                parameter.def.annotation.as_deref(),
            ]
        })
        .chain(
            [args.vararg.as_deref(), args.kwarg.as_deref()]
                .into_iter()
                .flatten()
                .map(|parameter| parameter.annotation.as_deref()),
        )
        .chain([returns])
        .flatten();
    let end = signature_exprs
        .chain(decorators)
        .map(|expression| expression.range().end())
        .fold(start, std::cmp::max);
    rustpython_parser::text_size::TextRange::new(start, end)
}

/// The line of the sole top-level `class <class>` header with no bases,
/// directly under exactly one plain `@dataclass` decorator.
fn plain_dataclass_header(lines: &[&str], class: &str) -> Option<usize> {
    let is_header = |line: &&str| {
        let trimmed = line.trim_start();
        leading(line) == 0
            && (trimmed.starts_with(&format!("class {class}:"))
                || trimmed.starts_with(&format!("class {class}(")))
    };
    let header = lines.iter().position(is_header)?;
    if lines.iter().filter(|line| is_header(line)).count() != 1 {
        return None;
    }
    let mut decorators = Vec::new();
    for line in lines[..header].iter().rev() {
        let trimmed = line.trim();
        if !trimmed.starts_with('@') {
            break;
        }
        decorators.push(trimmed);
    }
    (matches!(
        decorators.as_slice(),
        ["@dataclass" | "@dataclass()" | "@dataclasses.dataclass" | "@dataclasses.dataclass()"]
    ) && lines[header].trim_end().ends_with(':')
        && !lines[header].contains('('))
    .then_some(header)
}

/// Whether `callee` is one of the class's call names, bare (`Cap`) or through
/// its imported module (`m.Cap`, `acme.m.Cap`).
fn calls_one_of(callee: &Expr, names: &[String]) -> bool {
    fn spelled(callee: &Expr, name: &str) -> bool {
        match (callee, name.rsplit_once('.')) {
            (Expr::Name(root), None) => root.id.as_str() == name,
            (Expr::Attribute(attribute), Some((module, last))) => {
                attribute.attr.as_str() == last && spelled(&attribute.value, module)
            }
            _ => false,
        }
    }
    names.iter().any(|name| spelled(callee, name))
}

/// The test body's local names bound other than by a plain assignment of a
/// literal, a list/tuple/set/dict display or comprehension, or a direct
/// call of the class (`names`): a method called on one of these may build
/// the class out of sight. None when the body does not parse as one
/// function.
fn opaque_locals(test: &PythonTest, names: &[String]) -> Option<BTreeSet<String>> {
    let Ok(Mod::Module(module)) = parse_module_result(&test.file, &test.body_text) else {
        return None;
    };
    let statements = match module.body.as_slice() {
        [Stmt::FunctionDef(function)] => &function.body,
        [Stmt::AsyncFunctionDef(function)] => &function.body,
        _ => return None,
    };
    let transparent = |value: &Expr| match value {
        Expr::Constant(_)
        | Expr::List(_)
        | Expr::Tuple(_)
        | Expr::Set(_)
        | Expr::Dict(_)
        | Expr::ListComp(_)
        | Expr::SetComp(_)
        | Expr::DictComp(_) => true,
        Expr::Call(call) => calls_one_of(&call.func, names),
        _ => false,
    };
    let mut opaque = BTreeSet::new();
    visit_statements(statements, &mut |statement| match statement {
        Stmt::Assign(assign)
            if transparent(&assign.value)
                && assign
                    .targets
                    .iter()
                    .all(|target| matches!(target, Expr::Name(_))) => {}
        Stmt::AnnAssign(assign)
            if matches!(assign.target.as_ref(), Expr::Name(_))
                && assign.value.as_deref().is_none_or(transparent) => {}
        _ => bound_names(std::slice::from_ref(statement), &mut opaque),
    });
    visit_exprs_in_statements(statements, &mut |expression| match expression {
        Expr::NamedExpr(named) => target_names_into(&named.target, &mut opaque),
        Expr::ListComp(node) => {
            for generator in &node.generators {
                target_names_into(&generator.target, &mut opaque);
            }
        }
        Expr::SetComp(node) => {
            for generator in &node.generators {
                target_names_into(&generator.target, &mut opaque);
            }
        }
        Expr::DictComp(node) => {
            for generator in &node.generators {
                target_names_into(&generator.target, &mut opaque);
            }
        }
        Expr::GeneratorExp(node) => {
            for generator in &node.generators {
                target_names_into(&generator.target, &mut opaque);
            }
        }
        _ => {}
    });
    Some(opaque)
}

/// Names the test's file or body binds: import aliases, the test's
/// parameters and body bindings, and every name the file spells outside its
/// test functions (a module-level `abs = build` or `def abs(...)`). None
/// when the body does not parse as one function or the file was not read.
fn shadowed_names(test: &PythonTest) -> Option<BTreeSet<String>> {
    let Ok(Mod::Module(module)) = parse_module_result(&test.file, &test.body_text) else {
        return None;
    };
    let (arguments, statements) = match module.body.as_slice() {
        [Stmt::FunctionDef(function)] => (function.args.as_ref(), &function.body),
        [Stmt::AsyncFunctionDef(function)] => (function.args.as_ref(), &function.body),
        _ => return None,
    };
    let mut bound: BTreeSet<String> = test
        .imports
        .iter()
        .map(|import| import.alias.clone())
        .collect();
    for argument in arguments
        .posonlyargs
        .iter()
        .chain(&arguments.args)
        .chain(&arguments.kwonlyargs)
    {
        bound.insert(argument.def.arg.to_string());
    }
    // A `match` capture pattern binds names the scans below do not read
    // (#18123 review).
    let mut has_match = false;
    visit_statements(statements, &mut |statement| {
        has_match |= matches!(statement, Stmt::Match(_));
    });
    if has_match {
        return None;
    }
    bound_names(statements, &mut bound);
    // Expression-level bindings: `(abs := build)`, a comprehension target
    // and a lambda parameter can each rebind a builtin's name (#18123
    // review).
    visit_exprs_in_statements(statements, &mut |expression| {
        let mut targets: Vec<&Expr> = Vec::new();
        match expression {
            Expr::NamedExpr(named) => targets.push(&named.target),
            Expr::ListComp(node) => targets.extend(node.generators.iter().map(|g| &g.target)),
            Expr::SetComp(node) => targets.extend(node.generators.iter().map(|g| &g.target)),
            Expr::DictComp(node) => targets.extend(node.generators.iter().map(|g| &g.target)),
            Expr::GeneratorExp(node) => {
                targets.extend(node.generators.iter().map(|g| &g.target));
            }
            Expr::Lambda(lambda) => {
                let arguments = lambda.args.as_ref();
                for argument in arguments
                    .posonlyargs
                    .iter()
                    .chain(&arguments.args)
                    .chain(&arguments.kwonlyargs)
                {
                    bound.insert(argument.def.arg.to_string());
                }
                for argument in arguments.vararg.iter().chain(arguments.kwarg.iter()) {
                    bound.insert(argument.arg.to_string());
                }
            }
            _ => {}
        }
        for target in targets {
            target_names_into(target, &mut bound);
        }
    });
    bound.extend(
        test.constant_rebinding
            .outside_test_names
            .as_deref()?
            .iter()
            .cloned(),
    );
    Some(bound)
}

/// Whether the test's file may build the class outside its test functions:
/// module scope, a class body, `setUp`, a fixture or a helper names it
/// (#18123 review). An instance built there can sit on the boundary and be
/// asserted by a test that never calls the class, so the rows from the tests
/// that do call it are not the input set. Unknown (not read) counts as named.
fn file_names_class_outside_tests(test: &PythonTest, class: &str, names: &[String]) -> bool {
    // Every spelling the call reader accepts counts, so a module-level
    // `CACHED = C(0)` under `from src.shop import Config as C` does too
    // (#18123 review).
    test.constant_rebinding
        .outside_test_names
        .as_deref()
        .is_none_or(|outside| {
            outside
                .iter()
                .any(|name| name == class || names.contains(name))
        })
}

/// Whether the test file imports a name `class` under another alias from a
/// module that does not identify the owner (`from other import Config as
/// OtherConfig`): the call reader would read that alias's calls as calls of
/// the owner's class (#18123 review).
fn imports_class_from_elsewhere(test: &PythonTest, stand_in: &PythonOwner, class: &str) -> bool {
    test.imports.iter().any(|import| {
        import.imported == class
            && import.alias != class
            && !import_source_module_matches_owner(import, stand_in, &test.file)
    })
}

/// Whether the test reads a value it did not build in its own body (#18123
/// review): a parameter other than `self`/`cls` or a parametrize argname (a
/// fixture), a `self.`/`cls.` attribute it does not call (built in
/// `setUp`/`setup_method`), or an attribute of a name the body never binds
/// and does not import (a module-level instance). A body that does not parse
/// as one function counts as such a read.
fn reads_value_built_elsewhere(test: &PythonTest, names: &[String]) -> bool {
    let body = test.body_text.as_str();
    let Ok(Mod::Module(module)) = parse_module_result(&test.file, body) else {
        return true;
    };
    let (arguments, statements) = match module.body.as_slice() {
        [Stmt::FunctionDef(function)] => (function.args.as_ref(), &function.body),
        [Stmt::AsyncFunctionDef(function)] => (function.args.as_ref(), &function.body),
        _ => return true,
    };
    if arguments.vararg.is_some() || arguments.kwarg.is_some() {
        return true;
    }
    let mut bound = BTreeSet::new();
    for argument in arguments
        .posonlyargs
        .iter()
        .chain(&arguments.args)
        .chain(&arguments.kwonlyargs)
    {
        let name = argument.def.arg.as_str();
        if !matches!(name, "self" | "cls")
            && !test
                .parametrize_argnames
                .iter()
                .any(|argname| argname == name)
        {
            return true;
        }
        bound.insert(name.to_string());
    }
    bound_names(statements, &mut bound);
    let bytes = body.as_bytes();
    let is_ident = |byte: u8| (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_';
    let mut index = 0;
    while index < bytes.len() {
        if !is_ident(bytes[index]) || (index > 0 && !bytes[index - 1].is_ascii()) {
            index += 1;
            continue;
        }
        if index > 0 && is_ident(bytes[index - 1]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && (is_ident(bytes[index]) || !bytes[index].is_ascii()) {
            index += 1;
        }
        if bytes[start].is_ascii_digit() || python_text_hides_code(body, start) {
            continue;
        }
        // Only the root of an attribute chain: `x.attr`, never `.attr` itself.
        // Python reads `x .attr` as `x.attr` (#18123 review).
        let dot = body.len() - body[index..].trim_start().len();
        if body[..start].trim_end().ends_with('.') || bytes.get(dot) != Some(&b'.') {
            continue;
        }
        let ident = &body[start..index];
        if matches!(ident, "self" | "cls") {
            let rest = &body[dot + 1..];
            let attribute_end = rest
                .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
                .unwrap_or(rest.len());
            if !rest[attribute_end..].trim_start().starts_with('(') {
                return true;
            }
            continue;
        }
        let known = bound.contains(ident)
            // `import acme.m` binds `acme`, the start of the call `acme.m.Cap(5)`.
            || names
                .iter()
                .any(|name| name.split('.').next() == Some(ident))
            || test.imports.iter().any(|import| import.alias == ident)
            || INERT_BUILTINS.contains(&ident);
        if !known {
            return true;
        }
    }
    false
}

fn leading(line: &str) -> usize {
    line.len() - line.trim_start().len()
}
