//! Receivers that start a repair card but never prove exposure (#18811).
//!
//! [`test_calls_method_on_bound_receiver`] is the relation-layer identity
//! evidence: it can support an `exposed` classification, so it stays narrow.
//! A weakly exposed finding only needs a place to start a repair, and a test
//! that visibly declares or derives its receiver from the owner's class is
//! good enough for that. The shapes read here are declarations and derived
//! bindings, not proof that the receiver is an instance of the owner class,
//! so they never feed classification:
//!
//! - an annotated local, `t: Target = <expr>`, bound once;
//! - a module global bound once to a construction, `SUBJECT = Target()`;
//! - an instance of a module-level class that has one plain base, the owner's
//!   class, and does not define the method itself;
//! - an instance built by a classmethod of the owner's class whose every
//!   return is `return cls(...)`.
//!
//! A receiver this reader cannot place (an unannotated factory, a loop
//! element, a foreign class) stays unbound.

use super::{
    PythonOwner, PythonTest, assignment_count, binding_target_for_construction,
    binds_other_than_assignment, construct_result_calls_method, contains_attribute_call,
    is_python_identifier_char, line_prefix_looks_like_comment_or_string, owner_class_locals,
    python_callee_start_has_boundary, test_calls_method_on_bound_receiver, text_binds_name,
};

/// Whether a repair may start from `test`: the narrow bound-receiver evidence
/// or one of the declared and derived receiver shapes above.
pub(super) fn test_calls_method_on_repair_bound_receiver(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
    method: &str,
) -> bool {
    test_calls_method_on_bound_receiver(test, owner, class, method)
        || widened_receiver(test, owner, class, method)
}

fn widened_receiver(test: &PythonTest, owner: &PythonOwner, class: &str, method: &str) -> bool {
    // A test file that assigns an attribute named like the method
    // (`Target.total = ...`, `monkeypatch`-style writes included) may run a
    // different function than the owner's.
    if test.constant_rebinding.assigns_attribute(method) {
        return false;
    }
    // A write to a double-underscore attribute (`Sub.__getattribute__ = ...`,
    // `SUBJECT.__class__ = Rival`) can change which function any call runs,
    // and a fixture or hook that substitutes the owner does the same from
    // outside the test body.
    if test.constant_rebinding.assigns_dunder_attribute()
        || test.constant_rebinding.fixture_substitution
    {
        return false;
    }
    // A class name the test module binds again (`Target = Other` after the
    // import) may name another class at run time (#18806 review).
    let class_locals: Vec<String> = owner_class_locals(test, owner, class)
        .into_iter()
        .filter(|local| {
            let root = local.split('.').next().unwrap_or(local);
            !test.constant_rebinding.module_rebinds(root)
                && !test.constant_rebinding.assigns_attribute(root)
        })
        .collect();
    if class_locals.is_empty() {
        return false;
    }
    let subclasses = bound_subclasses(test, &class_locals, method);
    // Spellings whose call builds an instance of the owner's class or of a
    // subclass that inherits the method.
    let mut constructors: Vec<String> = class_locals.clone();
    constructors.extend(subclasses.iter().cloned());
    for local in &class_locals {
        for constructor in owner.class_facts.total_instance_factories.iter() {
            // `Target.make = ...` replaces the classmethod the fact read.
            if test.constant_rebinding.assigns_attribute(constructor) {
                continue;
            }
            constructors.push(format!("{local}.{constructor}"));
        }
    }
    constructors
        .iter()
        .any(|constructor| constructor_feeds_receiver(test, constructor, method))
        || module_global_receiver(test, &constructors, method)
        || annotated_receiver(test, &class_locals, &subclasses, &constructors, method)
}

/// Module-level classes of the test's module with one plain base that is the
/// owner's class and that do not define `method`: an instance runs the
/// owner's method. A class the test body or module rebinds is not read.
fn bound_subclasses(test: &PythonTest, class_locals: &[String], method: &str) -> Vec<String> {
    let rebinding = &test.constant_rebinding;
    if rebinding.opaque {
        return Vec::new();
    }
    rebinding
        .module_subclasses
        .iter()
        .filter(|subclass| {
            class_locals.contains(&subclass.base)
                && module_name_is_stable(test, &subclass.base)
                && !test_binds_root(test, &subclass.base)
                && !subclass.defined.iter().any(|defined| defined == method)
                && !rebinding.rebinds(&subclass.name)
                // Another file writing `test_module.Sub = ...`.
                && !rebinding.assigns_attribute(&subclass.name)
                && !text_binds_name(&test.body_text, &subclass.name)
                && !binder_head_names(&test.body_text, &subclass.name)
                && target_statement_count(&test.body_text, &subclass.name) == 0
        })
        .map(|subclass| subclass.name.clone())
        .collect()
}

/// The first dotted segment of `name` is bound at module scope of the test's
/// file and nothing rebinds it there, so a class spelled in a module-level
/// statement means what the test's imports say.
fn module_name_is_stable(test: &PythonTest, name: &str) -> bool {
    let root = name.split('.').next().unwrap_or(name);
    let rebinding = &test.constant_rebinding;
    // `may_replace_class` also covers a rebinding statement, an
    // unenumerable binding and a write that names the class from outside
    // (`mod.Target = Other`, `globals()["Target"] = ...`, #19072).
    !rebinding.module_opaque
        && rebinding.module_bound.iter().any(|bound| bound == root)
        && !rebinding.may_replace_class(root)
}

/// The test body itself binds the first segment of `name` (`from rules import
/// Target`): the module-scope statement a fact was read from may spell another
/// class than the test's merged imports resolve, and the test's own imports are
/// not kept apart from the module's.
fn test_binds_root(test: &PythonTest, name: &str) -> bool {
    let root = name.split('.').next().unwrap_or(name);
    text_binds_name(&test.body_text, root) || binder_head_names(&test.body_text, root)
}

/// The local the test binds once to `constructor(...)` and calls `method` on,
/// or an inline `constructor(...).method(...)`.
fn constructor_feeds_receiver(test: &PythonTest, constructor: &str, method: &str) -> bool {
    let body = test.body_text.as_str();
    // `Target(` and the direct generic specialization `Target[int](`.
    ["(", "["].iter().any(|opener| {
        let construct = format!("{constructor}{opener}");
        body.match_indices(&construct).any(|(idx, _)| {
            if !python_callee_start_has_boundary(body, idx)
                || line_prefix_looks_like_comment_or_string(body, idx)
            {
                return false;
            }
            let open = idx + construct.len() - 1;
            let Some(open) = (if *opener == "(" {
                Some(open)
            } else {
                generic_call_open(body, open)
            }) else {
                return false;
            };
            construct_result_calls_method(body, open, method)
                || (call_ends_statement(body, open)
                    && binding_target_for_construction(body, idx).is_some_and(|var| {
                        bound_once_by_assignment(test, &var)
                            && contains_attribute_call(body, &var, method)
                    }))
        })
    })
}

/// The `(` that follows the one-line type-argument list opened at
/// `bracket_idx`, when the list holds only type-looking text.
fn generic_call_open(body: &str, bracket_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, ch) in body[bracket_idx..].char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    let next = bracket_idx + offset + 1;
                    return body[next..].starts_with('(').then_some(next);
                }
            }
            ch if is_python_identifier_char(ch) || matches!(ch, '.' | ',' | ' ' | '|') => {}
            _ => return None,
        }
    }
    None
}

/// A nested `def` or `lambda` of `body` takes a parameter spelled `name`, so a
/// `name.method(` call may run on that parameter, not on the outer binding.
/// The test's own header is not nested. A signature that merely spells the
/// name (a default, an annotation) counts too, which only declines.
pub(super) fn nested_parameter_named(body: &str, name: &str) -> bool {
    let first = body.trim_start();
    let mut own_header =
        first.starts_with("def ") || first.starts_with("async def ") || first.starts_with('@');
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let head = line.trim_start();
        if !head
            .strip_prefix("async ")
            .unwrap_or(head)
            .starts_with("def ")
        {
            continue;
        }
        if std::mem::take(&mut own_header) {
            continue;
        }
        let Some(open) = line.find('(') else {
            return true;
        };
        let mut depth = 0usize;
        let signature = body[start + open..]
            .char_indices()
            .find_map(|(at, ch)| {
                match ch {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                (depth == 0).then_some(at)
            })
            .map_or(&body[start + open..], |end| {
                &body[start + open..start + open + end]
            });
        // A quote or `#` may hide a paren from the walk above: decline.
        if contains_identifier(signature, name) || signature.contains(['"', '\'', '#']) {
            return true;
        }
    }
    body.match_indices("lambda").any(|(at, _)| {
        python_callee_start_has_boundary(body, at)
            && contains_identifier(
                body[at + "lambda".len()..].lines().next().unwrap_or(""),
                name,
            )
    })
}

/// `var` is assigned exactly once in the test body, by a plain assignment,
/// and is not a parameter or bound any other way.
fn bound_once_by_assignment(test: &PythonTest, var: &str) -> bool {
    assignment_count(&test.body_text, var) == 1
        && target_statement_count(&test.body_text, var) == 1
        && annotated_declarations(&test.body_text)
            .iter()
            .all(|declaration| declaration.var != var)
        && !binds_other_than_assignment(test, var)
        && !binder_head_names(&test.body_text, var)
        && !is_parameter(test, var)
        && !nested_parameter_named(&test.body_text, var)
}

fn is_parameter(test: &PythonTest, name: &str) -> bool {
    test.fixtures.iter().any(|fixture| fixture == name)
        || test.takes_parametrize_value(name)
        || test.generated_inputs.iter().any(|input| input == name)
}

/// A module global the test's module binds once to a construction, which the
/// test reads and calls `method` on without shadowing it.
fn module_global_receiver(test: &PythonTest, constructors: &[String], method: &str) -> bool {
    let rebinding = &test.constant_rebinding;
    rebinding.module_instances.iter().any(|instance| {
        constructors.contains(&instance.callee)
            && module_name_is_stable(test, &instance.callee)
            && !test_binds_root(test, &instance.callee)
            && !nested_parameter_named(&test.body_text, &instance.name)
            && !rebinding.rebinds(&instance.name)
            // Another file writing `test_module.SUBJECT = ...`.
            && !rebinding.assigns_attribute(&instance.name)
            && !is_parameter(test, &instance.name)
            && !text_binds_name(&test.body_text, &instance.name)
            && !binder_head_names(&test.body_text, &instance.name)
            && target_statement_count(&test.body_text, &instance.name) == 0
            && contains_attribute_call(&test.body_text, &instance.name, method)
    })
}

/// A local declared `t: Target = <expr>` exactly once, with `Target` the
/// owner's class (or a subclass above) and no other binding of `t`.
fn annotated_receiver(
    test: &PythonTest,
    class_locals: &[String],
    subclasses: &[String],
    constructors: &[String],
    method: &str,
) -> bool {
    let body = test.body_text.as_str();
    let declarations = annotated_declarations(body);
    declarations.iter().any(|declaration| {
        declaration.value.as_deref().is_some_and(|value| {
            !constructs_another_class(value, constructors)
                && !value_is_open_or_double(value, constructors)
        }) && (subclasses.contains(&declaration.annotation)
            || (class_locals.contains(&declaration.annotation)
                && module_name_is_stable(test, &declaration.annotation)))
            && declarations
                .iter()
                .filter(|other| other.var == declaration.var)
                .count()
                == 1
            && assignment_count(body, &declaration.var) == 0
            && target_statement_count(body, &declaration.var) == 1
            && !binds_other_than_assignment(test, &declaration.var)
            && !binder_head_names(body, &declaration.var)
            && !is_parameter(test, &declaration.var)
            && !nested_parameter_named(body, &declaration.var)
            && contains_attribute_call(body, &declaration.var, method)
    })
}

/// An annotated value this reader will not take as declared: one whose first
/// line does not show the whole value (unbalanced brackets, a trailing comma
/// or backslash) or whose callee has a word that names a test double
/// (`mocker.create_autospec(Target)`, `make_fake_target()`). A callee that is
/// one of the accepted `constructors` is never a double, whatever the class
/// is called, and words are whole (`dispatch_target` is not `patch`).
fn value_is_open_or_double(value: &str, constructors: &[String]) -> bool {
    let code = value.split('#').next().unwrap_or(value).trim_end();
    let opened = code.chars().filter(|ch| "([{".contains(*ch)).count();
    let closed = code.chars().filter(|ch| ")]}".contains(*ch)).count();
    if code.is_empty() || opened != closed || code.ends_with(['\\', ',']) {
        return true;
    }
    let Some((callee, _)) = code.split_once('(') else {
        return false;
    };
    let callee = callee.trim();
    if constructors.iter().any(|constructor| constructor == callee) {
        return false;
    }
    callee_words(callee).iter().any(|word| {
        [
            "mock",
            "magicmock",
            "spec",
            "autospec",
            "stub",
            "fake",
            "patch",
            "monkeypatch",
            "double",
        ]
        .contains(&word.as_str())
    })
}

/// The lowercase words of a dotted callee: split at `.`, `_` and each
/// lower-to-upper step (`mocker.create_autospec` gives `mocker`, `create`,
/// `autospec`; `MagicMock` gives `magic`, `mock`).
fn callee_words(callee: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for ch in callee.chars() {
        let boundary = ch == '.' || ch == '_' || (ch.is_uppercase() && previous_lower);
        if boundary && !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
        if ch != '.' && ch != '_' {
            current.extend(ch.to_lowercase());
        }
        previous_lower = ch.is_lowercase();
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

/// Whether the call opened at `open_paren_idx` is the whole right-hand side:
/// after its matching `)` the line holds nothing but a comment. `Target.make(1)
/// if flag else Rival()`, `Sub() or Rival()`, `Sub().child` and
/// `Target.make(1).wrap()` bind something other than the constructed
/// instance. A `;` also fails: a second statement on the line is not read.
fn call_ends_statement(text: &str, open_paren_idx: usize) -> bool {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut index = open_paren_idx;
    while index < bytes.len() {
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    let rest = text[index + 1..].lines().next().unwrap_or("").trim();
                    return rest.is_empty() || rest.starts_with('#');
                }
            }
            quote @ (b'"' | b'\'') => {
                // Skip a one-line string argument, whose brackets are not
                // code. A triple-quoted or unterminated one is not lexed.
                if bytes.get(index + 1) == Some(&quote) && bytes.get(index + 2) == Some(&quote) {
                    return false;
                }
                index += 1;
                loop {
                    match bytes.get(index) {
                        Some(b'\\') => index += 2,
                        Some(&byte) if byte == quote => break,
                        Some(b'\n') | None => return false,
                        Some(_) => index += 1,
                    }
                }
            }
            _ => {}
        }
        index += 1;
    }
    false
}

/// Whether a statement head that binds names without `=` spells `name`: a
/// `for` target list (`for _, t in ...`, in a statement or a comprehension),
/// an `as` clause of a `with` or `except` (`with c as (a, t)`), an `import`
/// list (`from m import a, t`), a `case` pattern, or `del`/`global`/
/// `nonlocal`. The single-name forms are already read by the shared binding
/// check; this one reads the whole head so a tuple or list of names counts
/// too. A head that only reads the name (`case t.kind:`) also counts, and a
/// head that continues on a later line counts for every name, which only
/// makes the readers decline.
fn binder_head_names(body: &str, name: &str) -> bool {
    body.lines().any(|line| {
        let code = line.split('#').next().unwrap_or(line);
        // Every `for <targets> in` on the line, a comprehension's included.
        let padded = format!(" {code}");
        if padded.split(" for ").skip(1).any(|rest| {
            let targets = rest.split(" in ").next().unwrap_or(rest);
            contains_identifier(targets, name)
        }) {
            return true;
        }
        let trimmed = code.trim_start();
        let trimmed = trimmed.strip_prefix("async ").unwrap_or(trimmed);
        let keyword_head = |keywords: &[&str]| keywords.iter().any(|kw| trimmed.starts_with(kw));
        let binder = keyword_head(&["for ", "import ", "from ", "with ", "except "]);
        if binder && trimmed.trim_end().ends_with(['(', ',', '\\']) {
            // The names sit on later lines, which this reader does not join.
            return true;
        }
        if keyword_head(&["import ", "from ", "case ", "del ", "global ", "nonlocal "]) {
            return contains_identifier(trimmed, name);
        }
        if keyword_head(&["with ", "except "]) {
            // `with a as x, b as (y, t):` and `except E as t:`: everything
            // after the first `as` holds every later target.
            return trimmed
                .split_once(" as ")
                .is_some_and(|(_, after)| contains_identifier(after, name));
        }
        false
    })
}

/// One `name: Annotation [= value]` line of a test body.
struct AnnotatedDeclaration {
    var: String,
    annotation: String,
    /// The text after `=`, `None` for a bare annotation.
    value: Option<String>,
}

/// Every line that opens with `identifier :` and a dotted-name annotation.
/// Lines with another shape after the colon (`else: x = 1`, a lambda) are not
/// declarations and are skipped.
fn annotated_declarations(body: &str) -> Vec<AnnotatedDeclaration> {
    let mut declarations = Vec::new();
    let mut offset = 0;
    // Indent of an open nested `def`/`class`: deeper lines are not this test's
    // own statements. And whether a triple-quoted string is open.
    let mut nested_indent: Option<usize> = None;
    let mut in_triple = false;
    // The text of a test starts at its own `def` (or decorator): that header
    // is not a nested scope.
    let first = body.trim_start();
    let mut in_header =
        first.starts_with("def ") || first.starts_with("async def ") || first.starts_with('@');
    for line in body.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let inside_string = in_triple;
        let quotes = line.matches("\"\"\"").count() + line.matches("'''").count();
        if quotes % 2 == 1 {
            in_triple = !in_triple;
        }
        if inside_string || trimmed.trim().is_empty() {
            continue;
        }
        if in_header {
            in_header = !(trimmed.starts_with("def ") || trimmed.starts_with("async def "));
            continue;
        }
        if let Some(open) = nested_indent {
            if indent > open {
                continue;
            }
            nested_indent = None;
        }
        if ["def ", "async def ", "class "]
            .iter()
            .any(|keyword| trimmed.starts_with(keyword))
        {
            nested_indent = Some(indent);
            continue;
        }
        let var: String = trimmed
            .chars()
            .take_while(|ch| is_python_identifier_char(*ch))
            .collect();
        if var.is_empty()
            || var.chars().next().is_some_and(|ch| ch.is_ascii_digit())
            || line_prefix_looks_like_comment_or_string(body, line_start + indent)
        {
            continue;
        }
        let Some(rest) = trimmed[var.len()..].trim_start().strip_prefix(':') else {
            continue;
        };
        if rest.starts_with('=') {
            continue;
        }
        let (annotation, value) = match rest.split_once('=') {
            Some((annotation, value)) => (annotation, Some(value.trim().to_string())),
            None => (rest, None),
        };
        let annotation = annotation.trim();
        if annotation.is_empty()
            || !annotation
                .chars()
                .all(|ch| is_python_identifier_char(ch) || ch == '.')
        {
            continue;
        }
        declarations.push(AnnotatedDeclaration {
            var,
            annotation: annotation.to_string(),
            value,
        });
    }
    declarations
}

/// Whether `value` calls a class-looking callee (a dotted name with an
/// uppercase-initial segment) that is not one of the accepted `constructors`.
/// `t: Target = Rival()` declares a `Target` and builds a `Rival`.
fn constructs_another_class(value: &str, constructors: &[String]) -> bool {
    let chars: Vec<char> = value.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if let quote @ ('"' | '\'') = chars[index] {
            // Skip a one-line string, whose text is data. A triple-quoted or
            // unterminated one is not lexed: decline.
            if chars.get(index + 1) == Some(&quote) && chars.get(index + 2) == Some(&quote) {
                return true;
            }
            // An f-string's replacement fields are code: decline.
            let prefix = chars[..index]
                .iter()
                .rev()
                .take_while(|c| c.is_ascii_alphabetic());
            if prefix.into_iter().any(|c| matches!(c, 'f' | 'F')) {
                return true;
            }
            index += 1;
            while chars.get(index) != Some(&quote) {
                match chars.get(index) {
                    Some('\\') => index += 2,
                    Some('\n') | None => return true,
                    Some(_) => index += 1,
                }
            }
            index += 1;
            continue;
        }
        if !(is_python_identifier_char(chars[index]) || chars[index] == '.') {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len()
            && (is_python_identifier_char(chars[index]) || chars[index] == '.')
        {
            index += 1;
        }
        let callee: String = chars[start..index].iter().collect();
        let mut after = index;
        while matches!(chars.get(after), Some(' ' | '\t')) {
            after += 1;
        }
        let called = matches!(chars.get(after), Some('(' | '['));
        let class_like = callee
            .split('.')
            .any(|segment| segment.chars().next().is_some_and(char::is_uppercase));
        if called && class_like && !constructors.contains(&callee) {
            return true;
        }
    }
    false
}

/// How many statements of `body` write `name` as an assignment target by a
/// text read: any statement whose text before a top-level `=` (not `==`,
/// `<=`, `>=`, `!=`) names it as a whole identifier, so tuple and list
/// targets, chained and augmented assignments, walrus targets and one-line
/// `if x: name = ...` bodies all count. Keyword arguments sit inside
/// brackets and are skipped; strings and comments are not read. A name that
/// only appears in a subscript or attribute target (`d[name] = 1`,
/// `name.x = 1`) also counts, which only makes the readers decline.
fn target_statement_count(body: &str, name: &str) -> usize {
    let mut count = 0;
    let mut targets = String::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let chars: Vec<char> = body.chars().collect();
    let mut index = 0;
    let flush = |targets: &mut String, current: &mut String, count: &mut usize| {
        if contains_identifier(targets, name) {
            *count += 1;
        }
        targets.clear();
        current.clear();
    };
    while index < chars.len() {
        let ch = chars[index];
        match ch {
            '#' => {
                while index < chars.len() && chars[index] != '\n' {
                    index += 1;
                }
                continue;
            }
            '"' | '\'' => {
                let triple = chars.get(index + 1) == Some(&ch) && chars.get(index + 2) == Some(&ch);
                let width = if triple { 3 } else { 1 };
                index += width;
                while index < chars.len() {
                    if chars[index] == '\\' {
                        index += 2;
                        continue;
                    }
                    if chars[index] == ch
                        && (!triple
                            || (chars.get(index + 1) == Some(&ch)
                                && chars.get(index + 2) == Some(&ch)))
                    {
                        index += width;
                        break;
                    }
                    if !triple && chars[index] == '\n' {
                        break;
                    }
                    index += 1;
                }
                current.push(' ');
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '\n' | ';' if depth == 0 => {
                flush(&mut targets, &mut current, &mut count);
                index += 1;
                continue;
            }
            '=' if depth == 0 => {
                let before = index.checked_sub(1).map(|at| chars[at]);
                let after = chars.get(index + 1).copied();
                let comparison =
                    after == Some('=') || matches!(before, Some('=' | '<' | '>' | '!'));
                // `<<=` and `>>=` are augmented assignments, `<=` and `>=`
                // comparisons.
                let shift_assign = matches!(before, Some('<' | '>'))
                    && index >= 2
                    && chars[index - 2] == before.unwrap_or(' ');
                if after == Some('=') {
                    index += 2;
                    current.push_str("==");
                    continue;
                }
                if !comparison || shift_assign {
                    targets.push_str(without_annotation(&current));
                    targets.push(' ');
                    current.clear();
                    index += 1;
                    continue;
                }
            }
            _ => {}
        }
        current.push(ch);
        index += 1;
    }
    flush(&mut targets, &mut current, &mut count);
    count
}

fn contains_identifier(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        !before.is_some_and(is_python_identifier_char)
            && !after.is_some_and(is_python_identifier_char)
    })
}

/// A target segment without its annotation: `t: Sub` writes `t`, and `Sub`
/// there only names a class. A compound-statement head (`if x: t`, `else: t`)
/// keeps its whole text, since the target follows the colon.
fn without_annotation(segment: &str) -> &str {
    let trimmed = segment.trim_start();
    let head: String = trimmed
        .chars()
        .take_while(|ch| is_python_identifier_char(*ch))
        .collect();
    if [
        "if", "elif", "else", "while", "for", "with", "try", "except", "finally", "lambda",
        "match", "case", "async",
    ]
    .contains(&head.as_str())
    {
        return segment;
    }
    let mut depth = 0usize;
    for (at, ch) in segment.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ':' if depth == 0 => return &segment[..at],
            _ => {}
        }
    }
    segment
}
