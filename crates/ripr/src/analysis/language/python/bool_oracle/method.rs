//! Bare boolean assertions on a method of a provably constructed receiver
//! (#18687).
//!
//! `assert P("").is_dir()` and `p = P(""); assert not p.is_dir()` credit like a
//! bare function call, but only when the receiver is provably an instance of
//! the class that owns the method. That is the over-credit guard: a pytest
//! fixture, a parameter, an attribute or a factory result (`assert
//! tmp_path.is_dir()`) may be any type, so it never reaches a workspace
//! `Path.is_dir`. The receiver is one of
//!
//! - an inline constructor call `Cls(..)` of a bare class name, or
//! - a plain local whose only binding in the test function is one top-level
//!   `name = Cls(..)` before the assertion (no rebinding, loop, `with`, walrus,
//!   `del`, augmented assignment, nested scope, parameter, `__class__` write or
//!   attribute write on the local), and whose name appears nowhere else in the
//!   function but as the receiver of bare-bool assertions on the same method:
//!   an alias, container, argument, attribute read or a call (asserted or not)
//!   of another method on it refuses.
//!
//! Every constructor argument must be a literal (`str`, number, bool, `None`; no
//! `*args`/`**kwargs`): a fake or fixture argument could make the receiver's
//! attributes anything.
//!
//! `Cls` must be imported from the owner's module and resolve to one workspace
//! class that has exactly one such method owner, with no decorator, keyword
//! (metaclass), base other than none or `object`, `__new__` or
//! `__getattribute__`. A class `__init__` must only store a parameter or a
//! literal in `self.<name>` (no call, control flow or `super()`), because a call
//! there can swap the instance's class or state. The method is read by the
//! function rules (`-> bool`, or one `return` of a comparison, `not`, bool
//! literal, `and`/`or` of those, or a known-bool builtin); a string predicate
//! (`startswith`, `isdigit`, ..) is read only on a `str` or `bytes` literal,
//! because a parameter holds whatever the assertion passes and `__init__` or a
//! later write may set an attribute to any type.
//!
//! Rewrites from outside the class body refuse, in the owner module, in the
//! whole test file and in every `__init__.py` in a directory above the owner
//! file (a namespace subpackage without one does not end the walk): an
//! attribute write whose name is the method or any dunder (`P.is_dir = ..`,
//! `P.__new__ = ..`, `P.__init__ = ..`, `del P.is_dir`), a write that rebinds
//! the class on its module (`impl.P = Replacement`), an attribute write
//! spelled through the class name or an alias of it (`P.at = ..`, `Q2.at = ..`
//! after `from rules import P as Q2`, `pkg.P.at = ..`), and the text
//! `__class__`, `setattr(`, `__setattr__` or `__dict__`. A dotted constructor
//! (`mod.Cls(..)`) is not resolved and stays smoke.
//!
//! Residual, not established: a custom `__eq__` returning a non-bool in a
//! compared operand, a `-> bool` annotation that lies, and rewrites made
//! from a module other than the owner module, the test file and the owner's
//! package `__init__.py` files, or through an expression that only evaluates
//! to the class (`[P][0].at = ..`, `type(p).at = ..`).

use super::super::module_constants::visit_statements;
use super::super::oracles::is_literal_constructor_call;
use super::super::{
    PythonAssertion, PythonBareBoolCall, PythonBoolReceiver, PythonOwner, PythonTest,
};
use super::{
    builtins_kept, count_bindings, function_returns_bool, import_source_module_matches_owner,
    may_rebind_dynamically, may_walrus_bind, parse_module_result, related_test_relation,
};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use rustpython_parser::text_size::{TextRange, TextSize};
use std::{collections::BTreeMap, path::Path, path::PathBuf};

/// Text in a test function that can change an object's class or its attributes
/// behind the construction the credit trusts.
const CLASS_REWRITE_MARKERS: [&str; 4] = ["__class__", "setattr(", "__dict__", "__setattr__"];

/// Whether `source` (parsed as `body`) can rewrite a class or its method from
/// outside the class body: a rewrite marker anywhere in the file, or an
/// attribute write whose name is the method, any dunder (`P.__new__ = ..`,
/// `P.__init__ = ..`) or the class itself (`impl.P = ..`, which rebinds the
/// module's export), or whose target path starts at or passes through the
/// class or an alias of it (`P.at = ..`, `P.x.y = ..`, `pkg.P.at = ..`: a
/// class attribute can be a data descriptor that shadows the instance
/// attribute). A class's own `def __init__` is not an attribute write.
fn rewrites_class(source: &str, body: &[Stmt], method: &str, classes: &[&str]) -> bool {
    if CLASS_REWRITE_MARKERS
        .iter()
        .any(|marker| source.contains(marker))
    {
        return true;
    }
    let names = class_names_with_aliases(body, classes);
    writes_attribute(body, &|attribute| {
        let name = attribute.attr.as_str();
        name == method
            || is_dunder(name)
            // `impl.P = Replacement`, `del impl.P`: the module's export is
            // rebound, so an import of it no longer reaches the class.
            || names.iter().any(|class| class == name)
            || path_names_class(&attribute.value, &names)
    })
}

/// `classes` plus every name the module binds to one of them with a plain
/// `Alias = Cls`, `Alias: T = Cls` or `from m import Cls as Alias` (repeated
/// until no new alias appears).
fn class_names_with_aliases(body: &[Stmt], classes: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = classes.iter().map(|name| (*name).to_string()).collect();
    loop {
        let before = names.len();
        visit_statements(body, &mut |stmt| {
            let pairs: Vec<(&str, &Expr)> = match stmt {
                Stmt::Assign(assign) => assign
                    .targets
                    .iter()
                    .filter_map(|target| match assign.value.as_ref() {
                        Expr::Name(value) => Some((value.id.as_str(), target)),
                        _ => None,
                    })
                    .collect(),
                Stmt::AnnAssign(assign) => match assign.value.as_deref() {
                    Some(Expr::Name(value)) => vec![(value.id.as_str(), assign.target.as_ref())],
                    _ => Vec::new(),
                },
                // Every import of a class name under another alias
                // (`from rules import P as Q2`), from any module: over-refusing
                // a same-named class elsewhere is the fail-closed side.
                Stmt::ImportFrom(import) => {
                    for alias in &import.names {
                        if let Some(asname) = &alias.asname
                            && names.iter().any(|name| name == alias.name.as_str())
                            && !names.iter().any(|name| name == asname.as_str())
                        {
                            names.push(asname.to_string());
                        }
                    }
                    Vec::new()
                }
                _ => Vec::new(),
            };
            for (value, target) in pairs {
                if !names.iter().any(|name| name == value) {
                    continue;
                }
                if let Expr::Name(target) = target
                    && !names.iter().any(|name| name == target.id.as_str())
                {
                    names.push(target.id.to_string());
                }
            }
        });
        if names.len() == before {
            return names;
        }
    }
}

/// Whether an attribute/subscript path starts at a class name or passes
/// through an attribute named like one (`pkg.P.at`).
fn path_names_class(expr: &Expr, names: &[String]) -> bool {
    match expr {
        Expr::Name(name) => names.iter().any(|class| class == name.id.as_str()),
        Expr::Attribute(attribute) => {
            names.iter().any(|class| class == attribute.attr.as_str())
                || path_names_class(attribute.value.as_ref(), names)
        }
        Expr::Subscript(subscript) => path_names_class(subscript.value.as_ref(), names),
        _ => false,
    }
}

fn is_dunder(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

/// Whether every `__init__.py` in a directory above the owner file is readable
/// as Python and free of class rewrites. Such a file may patch the class after
/// importing it. A directory without one does not end the walk: a namespace
/// subpackage has no initializer, and the regular package above it still runs
/// its own on import.
fn package_inits_keep_class<'a>(
    owner_file: &Path,
    method: &str,
    class_name: &str,
    read_source: &impl Fn(&Path) -> Option<&'a str>,
) -> bool {
    owner_file.ancestors().skip(1).all(|dir| {
        let init = dir.join("__init__.py");
        if init == owner_file {
            return true;
        }
        let Some(source) = read_source(&init) else {
            return true;
        };
        let Ok(Mod::Module(module)) = parse_module_result(&init, source) else {
            return false;
        };
        !rewrites_class(source, &module.body, method, &[class_name])
    })
}

/// Most files followed in one owner's import closure.
const MAX_RUNTIME_CLOSURE_FILES: usize = 256;

/// One parsed file of an owner's import closure.
struct RuntimeClosureFile<'a> {
    file: PathBuf,
    source: &'a str,
    body: Vec<Stmt>,
}

/// Candidate workspace files for a dotted module under `bases`.
fn module_candidates<'a>(
    bases: &[PathBuf],
    dotted: &str,
    extra: Option<&str>,
    read_source: &impl Fn(&Path) -> Option<&'a str>,
) -> Vec<PathBuf> {
    let mut parts: Vec<&str> = dotted.split('.').filter(|part| !part.is_empty()).collect();
    if let Some(extra) = extra.filter(|extra| !extra.is_empty()) {
        parts.push(extra);
    }
    if parts.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for base in bases {
        let mut dir = base.clone();
        for part in &parts[..parts.len() - 1] {
            dir.push(part);
        }
        for candidate in [
            dir.join(format!("{}.py", parts[parts.len() - 1])),
            dir.join(parts[parts.len() - 1]).join("__init__.py"),
        ] {
            if read_source(&candidate).is_some() && !out.contains(&candidate) {
                out.push(candidate);
            }
        }
    }
    out
}

/// Bases an import in `current` resolves against: the enclosing package
/// for a relative import, or every ancestor directory for an absolute one.
fn import_bases(current: &Path, level: usize) -> Vec<PathBuf> {
    let parent = current.parent().unwrap_or_else(|| Path::new(""));
    if level > 0 {
        let mut base = parent.to_path_buf();
        for _ in 1..level {
            base = base.parent().unwrap_or_else(|| Path::new("")).to_path_buf();
        }
        return vec![base];
    }
    parent.ancestors().map(Path::to_path_buf).collect()
}

/// Literal entries of a top-level `__all__` assignment.
fn all_entries(body: &[Stmt]) -> Vec<String> {
    let mut entries = Vec::new();
    for stmt in body {
        let Stmt::Assign(assign) = stmt else { continue };
        if !assign
            .targets
            .iter()
            .any(|target| matches!(target, Expr::Name(name) if name.id.as_str() == "__all__"))
        {
            continue;
        }
        let items = match assign.value.as_ref() {
            Expr::List(list) => &list.elts,
            Expr::Tuple(tuple) => &tuple.elts,
            _ => continue,
        };
        entries.extend(items.iter().filter_map(|item| match item {
            Expr::Constant(constant) => match &constant.value {
                ast::Constant::Str(value) => Some(value.clone()),
                _ => None,
            },
            _ => None,
        }));
    }
    entries
}

/// Whether `body` binds a name for the class through an import or a plain
/// alias assignment, given the class spellings `aliases`.
fn imports_class_alias(body: &[Stmt], aliases: &[String]) -> bool {
    let mut found = false;
    visit_statements(body, &mut |stmt| match stmt {
        Stmt::ImportFrom(import) => {
            found |= import
                .names
                .iter()
                .any(|alias| aliases.iter().any(|name| name == alias.name.as_str()));
        }
        Stmt::Import(import) => {
            found |= import.names.iter().any(|alias| {
                aliases
                    .iter()
                    .any(|name| alias.name.rsplit('.').next() == Some(name.as_str()))
            });
        }
        Stmt::Assign(assign) => {
            if let Expr::Name(value) = assign.value.as_ref() {
                found |= aliases.iter().any(|name| name == value.id.as_str());
            }
        }
        _ => {}
    });
    found
}

/// The import closure of `owner_file`: the file itself, the package
/// `__init__.py` files above it, and every workspace file those files'
/// imports name, to any depth. A star import of a package follows the
/// entries of its `__all__` as submodules.
fn runtime_closure<'a>(
    owner_file: &Path,
    class_name: &str,
    read_source: &impl Fn(&Path) -> Option<&'a str>,
) -> (Vec<RuntimeClosureFile<'a>>, Vec<String>) {
    let mut queue: Vec<PathBuf> = vec![owner_file.to_path_buf()];
    for dir in owner_file.ancestors().skip(1) {
        let init = dir.join("__init__.py");
        if init != owner_file && read_source(&init).is_some() && !queue.contains(&init) {
            queue.push(init);
        }
    }
    let mut aliases: Vec<String> = vec![class_name.to_string()];
    let mut files: Vec<RuntimeClosureFile<'a>> = Vec::new();
    let mut index = 0;
    while index < queue.len() && queue.len() <= MAX_RUNTIME_CLOSURE_FILES {
        let file = queue[index].clone();
        index += 1;
        let Some(source) = read_source(&file) else {
            continue;
        };
        let Ok(Mod::Module(module)) = parse_module_result(&file, source) else {
            continue;
        };
        let body = module.body;
        let alias_refs: Vec<&str> = aliases.iter().map(String::as_str).collect();
        for name in class_names_with_aliases(&body, &alias_refs) {
            if !aliases.contains(&name) {
                aliases.push(name);
            }
        }
        let mut expansions: Vec<PathBuf> = Vec::new();
        visit_statements(&body, &mut |stmt| match stmt {
            Stmt::Import(import) => {
                for alias in &import.names {
                    expansions.extend(module_candidates(
                        &import_bases(&file, 0),
                        alias.name.as_str(),
                        None,
                        read_source,
                    ));
                }
            }
            Stmt::ImportFrom(import) => {
                let level = import
                    .level
                    .as_ref()
                    .map(rustpython_parser::ast::Int::to_usize)
                    .unwrap_or(0);
                let bases = import_bases(&file, level);
                let module = import.module.as_deref().unwrap_or("");
                for alias in &import.names {
                    if alias.name.as_str() == "*" {
                        for target in module_candidates(&bases, module, None, read_source) {
                            if let Some(target_source) = read_source(&target)
                                && let Ok(Mod::Module(target_module)) =
                                    parse_module_result(&target, target_source)
                            {
                                let target_base = target
                                    .parent()
                                    .map(Path::to_path_buf)
                                    .into_iter()
                                    .collect::<Vec<_>>();
                                for entry in all_entries(&target_module.body) {
                                    expansions.extend(module_candidates(
                                        &target_base,
                                        &entry,
                                        None,
                                        read_source,
                                    ));
                                }
                            }
                            expansions.push(target);
                        }
                    } else {
                        expansions.extend(module_candidates(&bases, module, None, read_source));
                        expansions.extend(module_candidates(
                            &bases,
                            module,
                            Some(alias.name.as_str()),
                            read_source,
                        ));
                    }
                }
            }
            _ => {}
        });
        for candidate in expansions {
            if !queue.contains(&candidate) {
                queue.push(candidate);
            }
        }
        files.push(RuntimeClosureFile { file, source, body });
    }
    (files, aliases)
}

/// Fill `repair_blocked_by_runtime_rewrite` for every method owner whose
/// class can be replaced from another module of its import closure under
/// a name that module does not spell as the method (#19982): a
/// `setattr(alias, chr(..), ..)` or table-driven write through a re-export
/// alias, or a direct method write in a submodule loaded only through
/// `__all__`. A writer word alone refuses nothing: the file must bind the
/// class or an alias of it, so a base model that only writes its own
/// instance attributes keeps the card. Only the repair-placement filter
/// reads this fact; classification is unchanged.
pub(in super::super) fn mark_repair_blocked_by_runtime_rewrite<'a>(
    owners: &mut [PythonOwner],
    read_source: &impl Fn(&Path) -> Option<&'a str>,
) {
    let mut closures: BTreeMap<(PathBuf, String), (Vec<RuntimeClosureFile<'a>>, Vec<String>)> =
        BTreeMap::new();
    for owner in owners.iter_mut() {
        if owner.class_path.is_empty()
            || !matches!(
                owner.owner_kind,
                Some(OwnerKind::Method | OwnerKind::ClassMethod)
            )
        {
            continue;
        }
        let class_name = owner
            .class_path
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_string();
        if class_name.is_empty() {
            continue;
        }
        let key = (owner.file.clone(), class_name.clone());
        if !closures.contains_key(&key) {
            let closure = runtime_closure(&owner.file, &class_name, read_source);
            closures.insert(key.clone(), closure);
        }
        let Some((files, aliases)) = closures.get(&key) else {
            continue;
        };
        let alias_refs: Vec<&str> = aliases.iter().map(String::as_str).collect();
        let blocked = files
            .iter()
            .filter(|closure_file| closure_file.file != owner.file)
            .any(|closure_file| {
                let local_names = class_names_with_aliases(&closure_file.body, &alias_refs);
                writes_attribute(&closure_file.body, &|attribute| {
                    let name = attribute.attr.as_str();
                    (name == owner.name || is_dunder(name))
                        && path_names_class(&attribute.value, &local_names)
                }) || (closure_file.source.contains("setattr")
                    && imports_class_alias(&closure_file.body, aliases))
            });
        if blocked {
            owner.class_facts.repair_blocked_by_runtime_rewrite = true;
        }
    }
}

/// Fill the constructor class of each `assert local.m(..)` whose local is bound
/// exactly once, at the test function's top level before the assertion, and is
/// used nowhere else but as the receiver of such assertions (#18687). Any other
/// shape leaves the receiver unsettled, and the assertion's bare-bool call is
/// dropped: it is smoke and needs no owner lookup.
pub(in super::super) fn settle_method_receivers(
    assertions: &mut [PythonAssertion],
    body: &[Stmt],
    args: &ast::Arguments,
    function_range: TextRange,
    function_text: &str,
) {
    let receiver_locals: Vec<Option<(String, String)>> = assertions
        .iter()
        .map(|assertion| {
            let call = assertion.bare_bool_call.as_ref()?;
            let local = call.receiver.as_ref()?.local.clone()?;
            Some((local, call.callee.clone()))
        })
        .collect();
    for assertion in assertions {
        let Some(call) = assertion.bare_bool_call.as_mut() else {
            continue;
        };
        let Some(receiver) = call.receiver.as_mut() else {
            continue;
        };
        let Some(local) = receiver.local.clone() else {
            continue;
        };
        let callee = call.callee.clone();
        let class = assertion.source_range.and_then(|range| {
            let same_local = || {
                receiver_locals
                    .iter()
                    .flatten()
                    .filter(|(other, _)| *other == local)
            };
            // An assert on another method of the same local runs that
            // method's code on the receiver first, which can change its state.
            if same_local().any(|(_, other)| *other != callee) {
                return None;
            }
            let receiver_uses = same_local().count();
            constructed_once(
                &local,
                receiver_uses,
                range.start(),
                body,
                args,
                function_range,
                function_text,
            )
        });
        match class {
            Some(class) => {
                receiver.class = class;
                receiver.settled = true;
            }
            None => assertion.bare_bool_call = None,
        }
    }
}

/// How many whole-word occurrences of `name` the text holds (comments, strings
/// and attribute names included: a false match only refuses).
fn word_occurrences(text: &str, name: &str) -> usize {
    text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|word| *word == name)
        .count()
}

/// The bare class name `local` is constructed from, when `local` has exactly
/// one binding in the function (a top-level `local = Cls(..)` that ends before
/// `assert_start`) and every other occurrence of the name in the function is
/// the receiver of one of the `receiver_uses` bare-bool assertions: an alias
/// (`q = p`, `[p]`, `helper(p)`), an attribute read or any other call on the
/// local could change its class or state. Assertion ranges are relative to the
/// function's own text, so the statement range is rebased onto `function_range`.
fn constructed_once(
    local: &str,
    receiver_uses: usize,
    assert_start: TextSize,
    body: &[Stmt],
    args: &ast::Arguments,
    function_range: TextRange,
    function_text: &str,
) -> Option<String> {
    if may_walrus_bind(function_text, local)
        || word_occurrences(function_text, local) != 1 + receiver_uses
        || CLASS_REWRITE_MARKERS
            .iter()
            .any(|marker| function_text.contains(marker))
        || is_parameter(args, local)
        || count_bindings(body, local) != 1
        || writes_attribute(body, &|attribute| {
            attribute_root(&attribute.value) == Some(local)
        })
    {
        return None;
    }
    body.iter().find_map(|stmt| {
        let Stmt::Assign(assign) = stmt else {
            return None;
        };
        let [Expr::Name(target)] = assign.targets.as_slice() else {
            return None;
        };
        let Expr::Call(call) = assign.value.as_ref() else {
            return None;
        };
        let Expr::Name(class) = call.func.as_ref() else {
            return None;
        };
        if !is_literal_constructor_call(call) {
            return None;
        }
        (target.id.as_str() == local
            && assign.range().end() - function_range.start() <= assert_start)
            .then(|| class.id.to_string())
    })
}

fn is_parameter(args: &ast::Arguments, name: &str) -> bool {
    args.posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .map(|arg| arg.def.arg.as_str())
        .chain(args.vararg.iter().map(|arg| arg.arg.as_str()))
        .chain(args.kwarg.iter().map(|arg| arg.arg.as_str()))
        .any(|parameter| parameter == name)
}

/// Per-call memo of file-level class checks shared by every method assertion
/// of one `credit_bare_bool_asserts` run, keyed by file, method and class.
#[derive(Default)]
pub(super) struct MethodChecks {
    /// Whether the test file keeps the class bound to its import, by test
    /// file, receiver class name and `Class.method`.
    test_keeps: BTreeMap<(PathBuf, String, String), bool>,
    /// Whether the owner module is free of class rewrites.
    owner_rewrites: BTreeMap<(PathBuf, String, String), bool>,
    /// Whether every `__init__.py` in a directory above the owner file is.
    package_inits: BTreeMap<(PathBuf, String, String), bool>,
}

/// Whether the settled method assertion resolves to one class method that
/// provably returns a `bool` and the test file keeps the class and method.
pub(super) fn credits_method_call<'a, 'o>(
    test: &PythonTest,
    owners: impl Iterator<Item = &'o PythonOwner>,
    call: &PythonBareBoolCall,
    receiver: &PythonBoolReceiver,
    read_source: &impl Fn(&Path) -> Option<&'a str>,
    parsed: &mut BTreeMap<PathBuf, Option<(Mod, &'a str)>>,
    checks: &mut MethodChecks,
) -> bool {
    let Some((owner, class_name)) = unique_method_owner(test, owners, call, receiver) else {
        return false;
    };
    let key = (
        test.file.clone(),
        receiver.class.clone(),
        format!("{class_name}.{}", owner.name),
    );
    let keeps = match checks.test_keeps.get(&key) {
        Some(keeps) => *keeps,
        None => {
            let keeps =
                parsed_module(parsed, &test.file, read_source).is_some_and(|(module, source)| {
                    test_keeps_class(source, module, &receiver.class, &class_name, &owner.name)
                });
            checks.test_keeps.insert(key, keeps);
            keeps
        }
    };
    if !keeps {
        return false;
    }
    let owner_key = (owner.file.clone(), owner.name.clone(), class_name.clone());
    let Some((module, source)) = parsed_module(parsed, &owner.file, read_source) else {
        return false;
    };
    let rewritten = *checks
        .owner_rewrites
        .entry(owner_key.clone())
        .or_insert_with(|| rewrites_class(source, module, &owner.name, &[&class_name]));
    !rewritten
        && method_returns_bool(module, source, owner, &class_name, &call.bool_arguments)
        && *checks.package_inits.entry(owner_key).or_insert_with(|| {
            package_inits_keep_class(&owner.file, &owner.name, &class_name, read_source)
        })
}

/// The parsed statements and source of `path`, parsed once per call.
fn parsed_module<'p, 'a>(
    parsed: &'p mut BTreeMap<PathBuf, Option<(Mod, &'a str)>>,
    path: &Path,
    read_source: &impl Fn(&Path) -> Option<&'a str>,
) -> Option<(&'p [Stmt], &'a str)> {
    let entry = parsed.entry(path.to_path_buf()).or_insert_with(|| {
        let source = read_source(path)?;
        let module = parse_module_result(path, source).ok()?;
        Some((module, source))
    });
    match entry {
        Some((Mod::Module(module), source)) => Some((module.body.as_slice(), *source)),
        _ => None,
    }
}

/// The one method owner `Cls.m` the test's receiver class and call name reach,
/// with the class's own name (an import alias is resolved).
fn unique_method_owner<'o>(
    test: &PythonTest,
    owners: impl Iterator<Item = &'o PythonOwner>,
    call: &PythonBareBoolCall,
    receiver: &PythonBoolReceiver,
) -> Option<(&'o PythonOwner, String)> {
    let import = test
        .imports
        .iter()
        .find(|import| import.alias == receiver.class);
    let class_name = import.map_or(receiver.class.as_str(), |import| import.imported.as_str());
    let mut matching = owners
        .filter(|owner| {
            owner.owner_kind == Some(OwnerKind::Method)
                && owner.name == call.callee
                && owner.class_path == class_name
        })
        .filter(|owner| related_test_relation(test, owner).is_some())
        // The class comes from the owner's own module: an import must name it.
        // A class defined in the test's own file is never an owner there.
        .filter(|owner| {
            import
                .is_some_and(|import| import_source_module_matches_owner(import, owner, &test.file))
        });
    let owner = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    Some((owner, class_name.to_string()))
}

/// Whether the test file keeps the receiver's class bound to the one import
/// that brought it in and neither patches, rebinds nor writes attributes on
/// the class or the method. A file that does not parse is not trusted.
fn test_keeps_class(
    source: &str,
    module: &[Stmt],
    alias: &str,
    class_name: &str,
    method: &str,
) -> bool {
    !may_rebind_dynamically(source, &[alias, class_name, method], module)
        && !rewrites_class(source, module, method, &[alias, class_name])
        && count_bindings(module, alias) == 1
        // `Cls.m = fake` or any other binding of the method name in the file.
        && count_bindings(module, method) == 0
}

/// Whether the owner's class method provably returns a `bool`: one top-level
/// class of that name, no decorator or construction hook, one undecorated
/// definition of the method that nothing else in the class body rebinds.
fn method_returns_bool(
    module: &[Stmt],
    source: &str,
    owner: &PythonOwner,
    class_name: &str,
    bool_arguments: &[Option<bool>],
) -> bool {
    if !owner.decorators.is_empty()
        || may_rebind_dynamically(source, &[owner.name.as_str(), class_name], module)
        || count_bindings(module, class_name) != 1
    {
        return false;
    }
    let mut classes = module.iter().filter_map(|stmt| match stmt {
        Stmt::ClassDef(class) if class.name.as_str() == class_name => Some(class),
        _ => None,
    });
    let (Some(class), None) = (classes.next(), classes.next()) else {
        return false;
    };
    if !class.decorator_list.is_empty()
        || !class.keywords.is_empty()
        // A base's `__new__` or metaclass can swap the instance: only no base
        // or `object` is read.
        || !class.bases.iter().all(|base| {
            matches!(base, Expr::Name(name) if name.id.as_str() == "object")
        })
        || class.bases.len() > 1
        || ["__new__", "__getattribute__", "__class__"]
            .iter()
            .any(|hook| count_bindings(&class.body, hook) != 0)
        || count_bindings(&class.body, &owner.name) != 1
        || !init_only_stores_plain_values(class)
    {
        return false;
    }
    let mut definitions = class.body.iter().filter_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == owner.name => Some(function),
        _ => None,
    });
    let (Some(function), None) = (definitions.next(), definitions.next()) else {
        return false;
    };
    function_returns_bool(
        function,
        source,
        bool_arguments,
        builtins_kept(module, source),
        true,
    )
}

/// The name an attribute or subscript path starts from (`p` in `p.a.b[0]`).
fn attribute_root(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Name(name) => Some(name.id.as_str()),
        Expr::Attribute(attribute) => attribute_root(attribute.value.as_ref()),
        Expr::Subscript(subscript) => attribute_root(subscript.value.as_ref()),
        _ => None,
    }
}

/// Whether any statement at any depth (`if`, `try`, `with`, loops, `match`,
/// function and class bodies) assigns, augments, annotates, deletes or loops
/// into an attribute target that `hit` accepts. Tuple, list, starred and
/// subscript targets are followed to their attributes.
fn writes_attribute(body: &[Stmt], hit: &dyn Fn(&ast::ExprAttribute) -> bool) -> bool {
    body.iter().any(|stmt| stmt_writes_attribute(stmt, hit))
}

fn stmt_writes_attribute(stmt: &Stmt, hit: &dyn Fn(&ast::ExprAttribute) -> bool) -> bool {
    let target = |target: &Expr| target_writes_attribute(target, hit);
    let nested = |body: &[Stmt]| writes_attribute(body, hit);
    match stmt {
        Stmt::Assign(assign) => assign.targets.iter().any(target),
        Stmt::AugAssign(assign) => target(&assign.target),
        Stmt::AnnAssign(assign) => target(&assign.target),
        Stmt::Delete(delete) => delete.targets.iter().any(target),
        Stmt::FunctionDef(function) => nested(&function.body),
        Stmt::AsyncFunctionDef(function) => nested(&function.body),
        Stmt::ClassDef(class) => nested(&class.body),
        Stmt::For(stmt) => target(&stmt.target) || nested(&stmt.body) || nested(&stmt.orelse),
        Stmt::AsyncFor(stmt) => target(&stmt.target) || nested(&stmt.body) || nested(&stmt.orelse),
        Stmt::While(stmt) => nested(&stmt.body) || nested(&stmt.orelse),
        Stmt::If(stmt) => nested(&stmt.body) || nested(&stmt.orelse),
        Stmt::With(stmt) => {
            stmt.items
                .iter()
                .any(|item| item.optional_vars.as_deref().is_some_and(target))
                || nested(&stmt.body)
        }
        Stmt::AsyncWith(stmt) => {
            stmt.items
                .iter()
                .any(|item| item.optional_vars.as_deref().is_some_and(target))
                || nested(&stmt.body)
        }
        Stmt::Try(stmt) => try_writes_attribute(
            &stmt.body,
            &stmt.handlers,
            &stmt.orelse,
            &stmt.finalbody,
            hit,
        ),
        Stmt::TryStar(stmt) => try_writes_attribute(
            &stmt.body,
            &stmt.handlers,
            &stmt.orelse,
            &stmt.finalbody,
            hit,
        ),
        Stmt::Match(stmt) => stmt.cases.iter().any(|case| nested(&case.body)),
        _ => false,
    }
}

fn try_writes_attribute(
    body: &[Stmt],
    handlers: &[ast::ExceptHandler],
    orelse: &[Stmt],
    finalbody: &[Stmt],
    hit: &dyn Fn(&ast::ExprAttribute) -> bool,
) -> bool {
    writes_attribute(body, hit)
        || writes_attribute(orelse, hit)
        || writes_attribute(finalbody, hit)
        || handlers.iter().any(|handler| {
            let ast::ExceptHandler::ExceptHandler(handler) = handler;
            writes_attribute(&handler.body, hit)
        })
}

fn target_writes_attribute(target: &Expr, hit: &dyn Fn(&ast::ExprAttribute) -> bool) -> bool {
    match target {
        Expr::Attribute(attribute) => hit(attribute),
        Expr::Subscript(subscript) => target_writes_attribute(subscript.value.as_ref(), hit),
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .any(|elt| target_writes_attribute(elt, hit)),
        Expr::List(list) => list
            .elts
            .iter()
            .any(|elt| target_writes_attribute(elt, hit)),
        Expr::Starred(starred) => target_writes_attribute(starred.value.as_ref(), hit),
        _ => false,
    }
}

/// Whether the class has no `__init__`, or one whose body (after an optional
/// docstring) is only `self.<name> = <parameter | literal>` assignments. A call
/// or any control flow in `__init__` could swap the instance's class or state.
fn init_only_stores_plain_values(class: &ast::StmtClassDef) -> bool {
    let bindings = count_bindings(&class.body, "__init__");
    if bindings == 0 {
        return true;
    }
    let mut inits = class.body.iter().filter_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == "__init__" => Some(function),
        _ => None,
    });
    let (Some(init), None) = (inits.next(), inits.next()) else {
        return false;
    };
    if bindings != 1 || !init.decorator_list.is_empty() {
        return false;
    }
    let args = &init.args;
    let mut parameters = args
        .posonlyargs
        .iter()
        .chain(args.args.iter())
        .chain(args.kwonlyargs.iter())
        .map(|arg| arg.def.arg.as_str());
    let Some(receiver) = parameters.next() else {
        return false;
    };
    let parameters: Vec<&str> = parameters
        .chain(args.vararg.iter().map(|arg| arg.arg.as_str()))
        .chain(args.kwarg.iter().map(|arg| arg.arg.as_str()))
        .collect();
    let body = match init.body.as_slice() {
        [Stmt::Expr(docstring), rest @ ..]
            if matches!(docstring.value.as_ref(), Expr::Constant(_)) =>
        {
            rest
        }
        all => all,
    };
    body.iter().all(|stmt| {
        let (target, value) = match stmt {
            Stmt::Assign(assign) => match assign.targets.as_slice() {
                [target] => (target, Some(assign.value.as_ref())),
                _ => return false,
            },
            Stmt::AnnAssign(assign) => (assign.target.as_ref(), assign.value.as_deref()),
            _ => return false,
        };
        let Expr::Attribute(attribute) = target else {
            return false;
        };
        matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == receiver)
            && !is_dunder(attribute.attr.as_str())
            && value.is_some_and(|value| plain_value(value, &parameters))
    })
}

fn plain_value(value: &Expr, parameters: &[&str]) -> bool {
    match value {
        Expr::Constant(_) => true,
        Expr::Name(name) => parameters.contains(&name.id.as_str()),
        Expr::UnaryOp(unary) => {
            matches!(unary.op, ast::UnaryOp::USub | ast::UnaryOp::UAdd)
                && matches!(unary.operand.as_ref(), Expr::Constant(_))
        }
        _ => false,
    }
}
