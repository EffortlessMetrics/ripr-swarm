//! The names whose use can run an owner with a changed parameter left out
//! (#20448, #20798 review).
//!
//! Every mention of the owner counts unless it is a call that passes each
//! changed parameter: `map(clip, texts)`, `FNS = {"c": clip}`, a default
//! `f=clip`, a call inside an f-string. What such a mention sits in names it:
//! a function, a class for its `__init__` and other protocol methods, the
//! names a module statement binds or changes. A mention of one of those names
//! passes it on in the same way.

use super::super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::super::no_behavior::{ChangedDefaultParam, call_arglists_with_offsets};
use super::super::related_tests::{import_source_module_matches_owner, submodule_receivers};
use super::super::source_facts::parse_module_result;
use super::super::source_utils::is_test_file;
use super::super::{PythonOwner, PythonTest};
use super::{binds_all, test_texts};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use rustpython_parser::{Mode, Tok, lexer::lex, text_size::TextRange};
use std::collections::BTreeSet;

/// Words that look a name up from its spelling.
const REFLECTIVE_WORDS: [&str; 9] = [
    "getattr",
    "globals",
    "locals",
    "vars",
    "eval",
    "exec",
    "attrgetter",
    "methodcaller",
    "__dict__",
];

/// The words of `text` that name something as code, with their offsets: every
/// name but the one a `def` or `class` line defines, the words of an f-string
/// (which may hold expressions), and a string that spells one name where the
/// text looks names up. None when the text does not lex.
pub(super) fn code_words(text: &str) -> Option<Vec<(String, usize)>> {
    let mut words = Vec::new();
    let mut spelled = Vec::new();
    let mut defines = false;
    for token in lex(text, Mode::Module) {
        let (token, range) = token.ok()?;
        let at = usize::from(range.start());
        match &token {
            Tok::Name { name } if !defines => words.push((name.to_string(), at)),
            Tok::String { value, kind, .. } if kind.is_any_fstring() => words.extend(
                value
                    .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
                    .filter(|word| !word.is_empty())
                    .map(|word| (word.to_string(), at)),
            ),
            Tok::String { value, .. } => spelled.push((value.clone(), at)),
            _ => {}
        }
        defines = matches!(token, Tok::Def | Tok::Class);
    }
    if words
        .iter()
        .any(|(word, _)| REFLECTIVE_WORDS.contains(&word.as_str()))
    {
        words.extend(spelled);
    }
    Some(words)
}

/// One stretch of the owner's file and the names that run it.
struct Unit {
    names: Vec<String>,
    range: TextRange,
}

/// The names of the owner's file whose use can run the owner with a changed
/// parameter left out; the owner itself when it runs itself that way. None
/// when the file cannot be read.
pub(super) fn names_reaching_default(
    changed: &[ChangedDefaultParam],
    owner: &PythonOwner,
    source: &str,
) -> Option<BTreeSet<String>> {
    let Mod::Module(module) = parse_module_result(&owner.file, source).ok()? else {
        return None;
    };
    let words = code_words(source)?;
    let binding: BTreeSet<usize> = call_arglists_with_offsets(source, &owner.name, false)
        .into_iter()
        .filter(|(_, arglist)| binds_all(arglist, changed))
        .map(|(offset, _)| offset)
        .collect();
    let mut units = Vec::new();
    module_units(&module.body, &owner.name, &mut units);
    let units: Vec<(Unit, Vec<&(String, usize)>)> = units
        .into_iter()
        .map(|unit| {
            let inside = words
                .iter()
                .filter(|(_, at)| {
                    (usize::from(unit.range.start())..usize::from(unit.range.end())).contains(at)
                })
                .collect();
            (unit, inside)
        })
        .collect();
    let mut reaching = BTreeSet::new();
    loop {
        let before = reaching.len();
        for (unit, inside) in &units {
            if inside.iter().any(|(word, at)| {
                reaching.contains(word) || (*word == owner.name && !binding.contains(at))
            }) {
                reaching.extend(unit.names.iter().cloned());
            }
        }
        if reaching.len() == before {
            return Some(reaching);
        }
    }
}

fn module_units(statements: &[Stmt], owner: &str, units: &mut Vec<Unit>) {
    for statement in statements {
        match statement {
            Stmt::Import(_) | Stmt::ImportFrom(_) => {}
            Stmt::ClassDef(class) => class_units(class, owner, units),
            _ => match function_parts(statement) {
                Some((name, decorators)) => {
                    function_units(statement, vec![name.to_string()], decorators, units);
                }
                None => units.push(Unit {
                    names: statement_names(statement, owner),
                    range: statement.range(),
                }),
            },
        }
    }
}

fn function_parts(statement: &Stmt) -> Option<(&str, &[Expr])> {
    match statement {
        Stmt::FunctionDef(function) => Some((function.name.as_str(), &function.decorator_list)),
        Stmt::AsyncFunctionDef(function) => {
            Some((function.name.as_str(), &function.decorator_list))
        }
        _ => None,
    }
}

fn function_units(
    statement: &Stmt,
    mut names: Vec<String>,
    decorators: &[Expr],
    units: &mut Vec<Unit>,
) {
    visit_statements(std::slice::from_ref(statement), &mut |inner| {
        if let Stmt::Global(global) = inner {
            names.extend(global.names.iter().map(ToString::to_string));
        }
    });
    for range in decorators
        .iter()
        .map(Ranged::range)
        .chain(std::iter::once(statement.range()))
    {
        units.push(Unit {
            names: names.clone(),
            range,
        });
    }
}

/// A plain method runs by its name. Building, printing or comparing an
/// instance runs a protocol method, and a base class or a decorator may run
/// any method, so those go by the class name too.
fn class_units(class: &ast::StmtClassDef, owner: &str, units: &mut Vec<Unit>) {
    let name = class.name.to_string();
    let plain_class = class.decorator_list.is_empty()
        && class.keywords.is_empty()
        && class
            .bases
            .iter()
            .all(|base| matches!(base, Expr::Name(base) if base.id.as_str() == "object"));
    for range in class
        .decorator_list
        .iter()
        .chain(&class.bases)
        .map(Ranged::range)
        .chain(class.keywords.iter().map(|keyword| keyword.value.range()))
    {
        units.push(Unit {
            names: vec![name.clone()],
            range,
        });
    }
    for statement in &class.body {
        match (statement, function_parts(statement)) {
            (_, Some((method, decorators))) => {
                let mut names = vec![method.to_string()];
                if !plain_class || method.starts_with("__") {
                    names.push(name.clone());
                }
                function_units(statement, names, decorators, units);
            }
            (Stmt::ClassDef(nested), None) => class_units(nested, owner, units),
            _ => {
                let mut names = statement_names(statement, owner);
                names.push(name.clone());
                units.push(Unit {
                    names,
                    range: statement.range(),
                });
            }
        }
    }
}

/// What a module statement defines, binds or may change: the functions and
/// classes it holds, the roots of its targets, and every name of a statement
/// that is one expression but the owner's (`ROWS.append(clip(X))`): calling
/// the owner there does not change what a later call of it does.
fn statement_names(statement: &Stmt, owner: &str) -> Vec<String> {
    let statements = std::slice::from_ref(statement);
    let mut names = Vec::new();
    visit_statements(statements, &mut |inner| match inner {
        Stmt::ClassDef(class) => names.push(class.name.to_string()),
        Stmt::Expr(expression) => {
            visit_exprs_in_statements(&[Stmt::Expr(expression.clone())], &mut |expr| {
                names.extend(name_of(expr).filter(|name| name != owner));
            })
        }
        Stmt::Assign(assign) => {
            for target in &assign.targets {
                target_names(target, &mut names);
            }
        }
        Stmt::AnnAssign(assign) => target_names(&assign.target, &mut names),
        Stmt::AugAssign(assign) => target_names(&assign.target, &mut names),
        Stmt::For(looped) => target_names(&looped.target, &mut names),
        Stmt::With(with) => {
            for vars in with
                .items
                .iter()
                .filter_map(|item| item.optional_vars.as_deref())
            {
                target_names(vars, &mut names);
            }
        }
        other => names.extend(function_parts(other).map(|(name, _)| name.to_string())),
    });
    visit_exprs_in_statements(statements, &mut |expr| {
        if let Expr::NamedExpr(named) = expr {
            target_names(&named.target, &mut names);
        }
    });
    names
}

fn name_of(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        _ => None,
    }
}

/// The names an assignment target binds or changes: `T` and `x` for
/// `T[x], y.z = ..` count whole, since either object may be the one read.
fn target_names(target: &Expr, names: &mut Vec<String>) {
    super::super::module_constants::walk_expr(target, &mut |expr| {
        names.extend(name_of(expr));
        if let Expr::Attribute(attribute) = expr {
            names.push(attribute.attr.to_string());
        }
    });
}

/// Whether the test uses something of another file that can run the owner
/// with a changed parameter left out. `reaching` holds the names of the
/// owner's own file. Of another file only facts about its functions are at
/// hand, so any call or reference there counts, and any function of a file
/// that holds the owner's module does. So does a name the test takes from a
/// file that imports the owner when that name is no function, class or import
/// of the file: a module value may hold a result.
pub(super) fn test_reaches(
    test: &PythonTest,
    reaching: &BTreeSet<String>,
    owner: &PythonOwner,
    owners: &[PythonOwner],
) -> bool {
    let others: Vec<&PythonOwner> = owners
        .iter()
        .filter(|other| other.file != owner.file && !is_test_file(&other.file))
        .collect();
    let mut reaching = reaching.clone();
    reaching.insert(owner.name.clone());
    loop {
        let more: Vec<String> = others
            .iter()
            .filter(|other| !other.is_module_owner())
            // `map(demo.clip, texts)` leaves no fact, so every function of a
            // file that holds the owner's module may pass the owner on.
            .filter(|other| holds_owner_module(other, owner) || refers_to_any(other, &reaching))
            .flat_map(|other| {
                let class = other.class_path.rsplit('.').next().unwrap_or_default();
                let by_class = !class.is_empty() && other.name.starts_with("__");
                std::iter::once(other.name.clone())
                    .filter(|name| !name.starts_with("__"))
                    .chain(by_class.then(|| class.to_string()))
            })
            .filter(|name| !reaching.contains(name))
            .collect();
        if more.is_empty() {
            break;
        }
        reaching.extend(more);
    }
    reaching.remove(&owner.name);
    let Some(words) = test_texts(test)
        .map(code_words)
        .collect::<Option<Vec<_>>>()
        .map(|words| words.concat())
    else {
        return true;
    };
    let used = |name: &str| words.iter().any(|(word, _)| word == name);
    if reaching.iter().any(|name| used(name))
        || test
            .imports
            .iter()
            .any(|import| reaching.contains(&import.imported) && used(&import.alias))
    {
        return true;
    }
    others
        .iter()
        .filter(|module| module.is_module_owner() && imports_owner(module, owner))
        .any(|module| {
            let known = |name: &str| {
                module.imports.iter().any(|import| import.alias == name)
                    || others.iter().any(|other| {
                        other.file == module.file
                            && (other.name == name
                                || other.class_path.split('.').next() == Some(name))
                    })
            };
            test.imports.iter().any(|import| {
                (import_source_module_matches_owner(import, module, &test.file)
                    && used(&import.alias)
                    && !known(&import.imported))
                    || submodule_receivers(import, module, &test.file)
                        .iter()
                        .any(|receiver| {
                            test_texts(test).any(|text| {
                                attributes_read(text, receiver)
                                    .iter()
                                    .any(|name| !known(name))
                            })
                        })
            })
        })
}

/// The names of `function` and of the imports of its file that hold one of
/// `names`.
fn refers_to_any(function: &PythonOwner, names: &BTreeSet<String>) -> bool {
    let aliased = |word: &str| {
        function
            .imports
            .iter()
            .chain(&function.local_import_callees)
            .any(|import| import.alias == word && names.contains(&import.imported))
    };
    function
        .module_callees
        .iter()
        .chain(&function.opaque_callees)
        .chain(&function.value_refs)
        .chain(&function.alias_callees)
        .chain(&function.same_class_callees)
        .chain(&function.module_attribute_callees)
        .chain(
            function
                .local_import_callees
                .iter()
                .map(|import| &import.alias),
        )
        .map(|word| word.rsplit('.').next().unwrap_or(word))
        .any(|word| names.contains(word) || aliased(word))
}

fn imports_owner(module: &PythonOwner, owner: &PythonOwner) -> bool {
    module.imports.iter().any(|import| {
        (import.imported == owner.name || import.imported == "*")
            && import_source_module_matches_owner(import, owner, &module.file)
    }) || holds_owner_module(module, owner)
}

/// Whether the file of `function` binds the owner's module to a name.
fn holds_owner_module(function: &PythonOwner, owner: &PythonOwner) -> bool {
    function
        .imports
        .iter()
        .any(|import| !submodule_receivers(import, owner, &function.file).is_empty())
}

/// The attribute names `text` reads directly on `receiver`.
fn attributes_read(text: &str, receiver: &str) -> Vec<String> {
    code_words(text)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, at)| {
            text[..*at]
                .strip_suffix('.')
                .and_then(|before| before.strip_suffix(receiver))
                .is_some_and(|before| {
                    !before
                        .chars()
                        .next_back()
                        .is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '.')
                })
        })
        .map(|(word, _)| word)
        .collect()
}
