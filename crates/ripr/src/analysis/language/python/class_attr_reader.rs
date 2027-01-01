//! Non-string class-attribute value edits for the Python preview adapter
//! (#16009).
//!
//! A changed class-body `_PER_YEAR = 12` -> `13` is a value the class carries
//! to the methods that read it. A test that constructs the class and asserts
//! on a method that never reads the name reaches the owner without observing
//! the value, so its strong oracle is not discrimination of the edit. This is
//! the value counterpart of the string-text gate in `class_attr_pin.rs`
//! (#15294).
//!
//! The edit keeps its verdict when a related test with an oracle reads the
//! name itself or calls a method of the class that reads it, directly or
//! through a same-class call. Otherwise it reads `weakly_exposed`. The gate
//! engages only where the readers can be listed from the class alone, and
//! fails open (keeps the existing verdict) when:
//!
//! - the class has a decorator or a keyword, or a base that is neither
//!   `object` nor a plain class defined once at the top of the same file
//!   with listable bases and no reflective read; a nested class admits only
//!   `object` (dataclass-like fields, inherited or metaclass readers; a
//!   same-file base's methods are scanned with the rest of the file, #17970);
//! - the name is a dunder (`__nonzero__ = __bool__` dispatches through the
//!   interpreter, not through a method call a test spells);
//! - the old or new value is not a plain value (a call, a subscript, a
//!   comprehension: its evaluation can have effects a test reads);
//! - another class-body statement (an alias such as `annual = years`), a
//!   nested class or a dunder method (`__init__`, `__str__`, ...) reads the
//!   name or a reader;
//! - no method of the class reads the name (it is read elsewhere, if at all);
//! - code of the same file outside the class mentions the name or a reader;
//! - any test mentions the name, related to the class or not.
//!
//! Known limit: a test that reaches a reader only through a helper in
//! another source file is not seen, so that test reads as not observing the
//! value.
//!
//! A changed dunder binding (`__bool__ = nonempty` -> `empty`,
//! `__truediv__ = __div__`) is read by [`python_dunder_alias_dispatch_limit`]
//! instead: Python invokes it through syntax on an instance, which the
//! preview adapter cannot bind to the class, so a related test that never
//! spells the dunder or its protocol is a `dynamic_dispatch` static limit,
//! not an observation of the edit.

use super::admission::mentions_word;
use super::class_attr_pin::ClassAttrPinGap;
use super::related_tests::PythonHiddenCode;
use super::related_tests::PythonRelatedCandidate;
use super::related_tests::body_exercises_dunder_protocol;
use super::source_facts::parse_module_result;
use super::static_limits::PythonStaticLimit;
use super::{PythonOwner, PythonTest};
use crate::domain::StaticLimitKind;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::collections::BTreeSet;
use std::path::Path;

pub(super) fn python_class_attr_reader_gap(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    all_tests: &[PythonTest],
) -> Option<ClassAttrPinGap> {
    let (name, new_value) = assigned_value(line_text)?;
    let (old_name, old_value) = assigned_value(old_line_text?)?;
    if name != old_name || old_value == new_value || is_dunder(&name) {
        return None;
    }
    let source = owner_source?;
    // Cheap check before the module parse: the owner must be a class.
    let header = source.lines().nth(owner.start_line.checked_sub(1)?)?;
    if !header.trim_start().starts_with("class ") {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<class-attr-reader>"), source)
    else {
        return None;
    };
    let class = enclosing_class(&module.body, source, line)?;
    if owner.start_line != line_of(source, usize::from(class.range.start())) {
        return None;
    }
    let readers = readers_of(class, &module.body, source, line, &name)?;
    // The same file outside the class can call a reader on an instance the
    // test never names, so the readers are not the whole list.
    let class_text =
        source.get(usize::from(class.range.start())..usize::from(class.range.end()))?;
    let outside = source.replacen(class_text, "", 1);
    if std::iter::once(&name)
        .chain(readers.iter())
        .any(|word| mentions_word(&outside, word))
    {
        return None;
    }
    let observed = related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .any(|candidate| {
            let body = &candidate.test.body_text;
            // #18854: a reader counts only on an instance of this class; a
            // same-named method of another class (`Cart().total()`) does not
            // read the changed value.
            mentions_word(body, &name)
                || readers.iter().any(|reader| {
                    bound_receiver::test_reads_reader_on_owner_instance(
                        candidate.test,
                        owner,
                        reader,
                    )
                })
        });
    // A test that reads the name without building the class
    // (`assert Clock._PER_YEAR == 12`) is not a related candidate, but it may
    // still pin the value.
    if observed
        || all_tests
            .iter()
            .any(|test| mentions_word(&test.body_text, &name))
    {
        return None;
    }
    let listed = readers
        .iter()
        .map(|reader| format!("`{reader}`"))
        .collect::<Vec<_>>()
        .join(", ");
    Some(ClassAttrPinGap {
        discriminator: format!("class attribute `{name}` value `{new_value}`"),
        reason: format!(
            "no related test with an assertion reads `{name}` or calls a method that reads it ({listed}), so the tests reach `{}` without observing the changed value `{old_value}` -> `{new_value}`",
            owner.name
        ),
        next_step: format!(
            "Add an assertion on a method that reads `{name}` ({listed}) whose result differs between `{old_value}` and `{new_value}`."
        ),
    })
}

/// The `dynamic_dispatch` limit for a changed class-body dunder binding
/// (#16009). `__bool__ = nonempty` -> `__bool__ = empty` changes what
/// `bool(obj)`, `if obj:` or `not obj` do, which a test reaches only through
/// syntax on an instance. A related oracle test that neither names the
/// dunder nor uses a protocol the adapter reads for it (`len(..)` for
/// `__len__`, `x[k]` for `__getitem__`, `bool(..)` for `__bool__`) does not
/// establish that it observes the binding, so the edit reads as a static
/// limit instead of `exposed`. An added or renamed binding reads the same
/// way. Fails open (returns `None`) when the line is not a plain dunder
/// binding directly in the owner's class body (a class whose owner does not
/// start at its `class` header, such as a decorated one, is not read), when
/// the binding did not
/// change, when no related test has an oracle, or when one names the dunder
/// in code or exercises a protocol specific enough to show dispatch.
pub(super) fn python_dunder_alias_dispatch_limit(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonStaticLimit> {
    let (name, new_value) = assigned_value(line_text)?;
    if !is_dunder(&name) {
        return None;
    }
    // An added binding (`__nonzero__ = __bool__` with no old line) or a
    // renamed one (`__bool__ = x` -> `__nonzero__ = double`) changes dispatch
    // as much as a rebinding does; only an unchanged binding is not an edit.
    let old_binding = old_line_text.and_then(assigned_value);
    if old_binding
        .as_ref()
        .is_some_and(|(old_name, old_value)| *old_name == name && *old_value == new_value)
    {
        return None;
    }
    let change = match &old_binding {
        Some((old_name, old_value)) if *old_name == name => {
            format!("`{old_value}` -> `{new_value}`")
        }
        Some((old_name, old_value)) => {
            format!("`{old_name} = {old_value}` -> `{name} = {new_value}`")
        }
        None => format!("added `{name} = {new_value}`"),
    };
    let source = owner_source?;
    let header = source.lines().nth(owner.start_line.checked_sub(1)?)?;
    if !header.trim_start().starts_with("class ") {
        return None;
    }
    // The assignment must be a direct statement of the owner's class body,
    // not a module-level dunder (`__version_info__ = ..`) in a file whose
    // owner happens to start at a class header.
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<class-dunder-binding>"), source)
    else {
        return None;
    };
    let class = enclosing_class(&module.body, source, line)?;
    // A decorator (`@total_ordering`, `@dataclass`) can synthesize or wrap
    // dunders, so a decorated class keeps its earlier verdict, as the value
    // gate in `readers_of` does.
    if !class.decorator_list.is_empty() {
        return None;
    }
    if owner.start_line != line_of(source, usize::from(class.range.start())) {
        return None;
    }
    let mut oracle_tests = related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .peekable();
    oracle_tests.peek()?;
    let protocol = std::slice::from_ref(&name);
    let truthiness = matches!(name.as_str(), "__bool__" | "__nonzero__");
    // `==`, `!=`, `hash(..)`, `str(..)`, `in` and `with` (`pytest.raises`)
    // appear in nearly every test on any value, so their syntax does not show
    // dispatch through this class; those dunders keep the reading only when a
    // test spells the name.
    let protocol_reads_class = !matches!(
        name.as_str(),
        "__eq__" | "__ne__" | "__hash__" | "__str__" | "__contains__" | "__enter__" | "__exit__"
    );
    if oracle_tests.any(|candidate| {
        // Comments, strings and docstrings are not dispatch.
        let body = visible_code(&candidate.test.body_text);
        mentions_word(&body, &name)
            || protocol_reads_class && body_exercises_dunder_protocol(&body, protocol)
            || truthiness && calls_bool(&body)
    }) {
        return None;
    }
    Some(PythonStaticLimit {
        kind: StaticLimitKind::DynamicDispatch,
        evidence: format!(
            "static_limit dynamic_dispatch: class dunder binding `{name}` changed ({change}) and no related test spells `{name}` or its protocol"
        ),
        missing: format!(
            "Static limit `dynamic_dispatch`: `{name}` on `{}` is a dunder Python invokes through syntax on an instance; the related tests reach the class but neither name `{name}` nor use a protocol the preview adapter reads for it, so it does not claim they observe the change {change}.",
            owner.name
        ),
    })
}

/// `body` with every byte inside a comment, string or docstring replaced by
/// a space (newlines kept), so word and call scans read code only.
fn visible_code(body: &str) -> String {
    let mut hidden = PythonHiddenCode::new(body);
    body.char_indices()
        .map(|(at, ch)| {
            if ch != '\n' && hidden.hides(at) {
                ' '
            } else {
                ch
            }
        })
        .collect()
}

/// Whether `body` calls the `bool` builtin: `bool(` not preceded by an
/// identifier character or `.` (so `isbool(` and `np.bool(` do not count).
fn calls_bool(body: &str) -> bool {
    body.match_indices("bool(").any(|(at, _)| {
        !body[..at]
            .chars()
            .next_back()
            .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '.')
    })
}

/// The name and value text of a line that is exactly `name = value` or
/// `name: T = value`, where the value is not a string constant (those are
/// read by `class_attr_pin.rs`).
fn assigned_value(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<class-attr-value>"), trimmed)
    else {
        return None;
    };
    let (target, value) = match module.body.as_slice() {
        [Stmt::Assign(assign)] => match assign.targets.as_slice() {
            [target] => (target, assign.value.as_ref()),
            _ => return None,
        },
        [Stmt::AnnAssign(assign)] => (assign.target.as_ref(), assign.value.as_deref()?),
        _ => return None,
    };
    let Expr::Name(name) = target else {
        return None;
    };
    if let Expr::Constant(constant) = value
        && matches!(constant.value, ast::Constant::Str(_))
    {
        return None;
    }
    // A call or other effectful initializer can change state a test reads
    // without reading the attribute, so only plain values are read here.
    if !is_plain_value(value) {
        return None;
    }
    let text = trimmed.get(usize::from(value.start())..usize::from(value.end()))?;
    Some((name.id.to_string(), text.to_string()))
}

/// A value whose evaluation has no effect besides the value: a non-string
/// constant, a name or dotted name, and unary, binary or container forms of
/// those.
fn is_plain_value(value: &Expr) -> bool {
    match value {
        Expr::Constant(constant) => !matches!(constant.value, ast::Constant::Str(_)),
        Expr::Name(_) => true,
        Expr::Attribute(attribute) => {
            matches!(attribute.value.as_ref(), Expr::Name(_) | Expr::Attribute(_))
                && is_plain_value(&attribute.value)
        }
        Expr::UnaryOp(unary) => is_plain_value(&unary.operand),
        Expr::BinOp(binary) => is_plain_value(&binary.left) && is_plain_value(&binary.right),
        Expr::Tuple(tuple) => tuple.elts.iter().all(is_plain_value),
        Expr::List(list) => list.elts.iter().all(is_plain_value),
        Expr::Set(set) => set.elts.iter().all(is_plain_value),
        _ => false,
    }
}

/// The innermost class whose body holds, as a direct statement, the
/// assignment that starts on `line`.
pub(super) fn enclosing_class<'a>(
    body: &'a [Stmt],
    source: &str,
    line: usize,
) -> Option<&'a ast::StmtClassDef> {
    for statement in body {
        let Stmt::ClassDef(class) = statement else {
            continue;
        };
        let start = line_of(source, usize::from(class.range.start()));
        let end = line_of(source, usize::from(class.range.end()));
        if line < start || line > end {
            continue;
        }
        if let Some(inner) = enclosing_class(&class.body, source, line) {
            return Some(inner);
        }
        let direct = class.body.iter().any(|member| {
            matches!(member, Stmt::Assign(_) | Stmt::AnnAssign(_))
                && line_of(source, usize::from(member.start())) == line
        });
        return direct.then_some(class);
    }
    None
}

/// The methods of `class` that read `name`, closed under same-class calls.
/// `None` when the readers cannot be listed from the class alone.
fn readers_of(
    class: &ast::StmtClassDef,
    module_body: &[Stmt],
    source: &str,
    line: usize,
    name: &str,
) -> Option<BTreeSet<String>> {
    // Base names resolve against module bindings only, so a nested class
    // admits no base but `object`: its enclosing class body can rebind the
    // name to a class whose readers the file does not show.
    let top_level = module_body
        .iter()
        .any(|statement| matches!(statement, Stmt::ClassDef(top) if std::ptr::eq(top, class)));
    let listable = |base: &Expr| {
        if top_level {
            listable_base(base, module_body, source, 0)
        } else {
            matches!(base, Expr::Name(base) if base.id.as_str() == "object")
        }
    };
    if !class.decorator_list.is_empty()
        || !class.keywords.is_empty()
        || !class.bases.iter().all(listable)
    {
        return None;
    }
    let mut methods = Vec::new();
    let mut others = Vec::new();
    for member in &class.body {
        let text = source.get(usize::from(member.start())..usize::from(member.end()))?;
        match member {
            Stmt::FunctionDef(function) => methods.push((function.name.to_string(), text)),
            Stmt::AsyncFunctionDef(function) => methods.push((function.name.to_string(), text)),
            _ if line_of(source, usize::from(member.start())) == line => {}
            // Another class-body statement (a derived constant, a nested
            // class) reads the value outside any method.
            _ if mentions_word(text, name) => return None,
            _ => others.push(text),
        }
    }
    let mut readers = BTreeSet::new();
    for (method, text) in &methods {
        if mentions_word(text, name) {
            if is_dunder(method) {
                return None;
            }
            readers.insert(method.clone());
        }
    }
    if readers.is_empty() {
        return None;
    }
    loop {
        let mut grew = false;
        for (method, text) in &methods {
            if readers.contains(method)
                || !readers.iter().any(|reader| reads_attribute(text, reader))
            {
                continue;
            }
            if is_dunder(method) {
                return None;
            }
            readers.insert(method.clone());
            grew = true;
        }
        if !grew {
            // A class-body alias (`annual = years`) or other statement that
            // names a reader publishes it under a name not listed here.
            if others
                .iter()
                .any(|text| readers.iter().any(|reader| mentions_word(text, reader)))
            {
                return None;
            }
            return Some(readers);
        }
    }
}

/// Words in a base class body that let it read a subclass attribute without
/// spelling its name.
const REFLECTIVE_WORDS: &[&str] = &[
    "__init_subclass__",
    "__getattr__",
    "__getattribute__",
    "__set_name__",
    "__dict__",
    "__class__",
    "getattr",
    "vars",
    "dir",
    "type",
    "inspect",
];

/// Whether `base` adds no reader the same file cannot show (#17970): `object`,
/// or a name bound exactly once in the module, by a top-level `class` with no
/// decorator or keyword, whose own bases are listable and whose body has no
/// reflective read. Such a base's methods are same-file code outside the
/// owner class, which the caller already scans for the name and its readers.
/// An imported, rebound, nested or dotted base is not listable.
fn listable_base(base: &Expr, module_body: &[Stmt], source: &str, depth: usize) -> bool {
    let Expr::Name(base) = base else {
        return false;
    };
    let base = base.id.as_str();
    if base == "object" {
        return true;
    }
    if depth >= 8 {
        return false;
    }
    let mut definition = None;
    for statement in module_body {
        match statement {
            Stmt::ClassDef(class) if class.name.as_str() == base => {
                if definition.replace(class).is_some() {
                    return false;
                }
            }
            Stmt::FunctionDef(function) if function.name.as_str() == base => return false,
            Stmt::AsyncFunctionDef(function) if function.name.as_str() == base => return false,
            Stmt::ClassDef(_) | Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) => {}
            // Any other top-level statement that names the base may rebind
            // it (an assignment, an import, a conditional definition).
            other => {
                let text = source
                    .get(usize::from(other.start())..usize::from(other.end()))
                    .unwrap_or(base);
                if mentions_word(text, base) {
                    return false;
                }
            }
        }
    }
    let Some(class) = definition else {
        return false;
    };
    let Some(text) = source.get(usize::from(class.range.start())..usize::from(class.range.end()))
    else {
        return false;
    };
    class.decorator_list.is_empty()
        && class.keywords.is_empty()
        && !REFLECTIVE_WORDS
            .iter()
            .any(|word| mentions_word(text, word))
        && class
            .bases
            .iter()
            .all(|base| listable_base(base, module_body, source, depth + 1))
}

/// Whether `text` reads `.attribute` as a whole identifier (`obj.years(...)`,
/// `self.years`, a property read).
fn reads_attribute(text: &str, attribute: &str) -> bool {
    let is_word = |c: char| c == '_' || crate::analysis::is_name_letter(c);
    let needle = format!(".{attribute}");
    let mut from = 0usize;
    while let Some(rel) = text.get(from..).and_then(|rest| rest.find(&needle)) {
        let start = from + rel;
        let end = start + needle.len();
        if !text
            .get(end..)
            .and_then(|rest| rest.chars().next())
            .is_some_and(is_word)
        {
            return true;
        }
        from = end;
    }
    false
}

fn is_dunder(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

/// The 1-based line of byte `offset` in `source`.
pub(super) fn line_of(source: &str, offset: usize) -> usize {
    source
        .get(..offset)
        .map_or(0, |head| head.matches('\n').count())
        + 1
}

mod bound_receiver;

#[cfg(test)]
mod tests;
