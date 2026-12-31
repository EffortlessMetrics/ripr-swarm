//! Which keywords of an owner's `**kwargs` no code of the workspace passes.
//!
//! A test may pass `k` without a call of the owner that spells it: a helper
//! (`return f(x, k=1)`), a `partial(f, k=1)`, an alias (`h = f; h(3, k=1)`), a
//! decorator, a fixture, a forwarder of `**more`. Each of these spells the
//! keyword, or a `**` of a value this reader cannot see, in a piece of code
//! that names the owner or something the owner is handed on through. The walk
//! starts at the owner's name and follows names, not objects, so it finds too
//! many such pieces rather than too few. Only a file that imports another
//! module's function of the owner's name is left out.

use super::super::PythonOwner;
use super::super::admission::mentions_word;
use super::super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::super::module_parse::parse_module_shared;
use super::super::other_uses::Modules;
use super::super::owners_tests::import_source_module;
use super::super::sink_alignment::argument_names;
use super::{function_at, text};
use rustpython_parser::ast::{self, Constant, Expr, ExprContext, Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// How many names the owner may be handed on through before the walk gives up.
const MOST_NAMES: usize = 40;

/// Records on each changed function or method the keywords that its body asks
/// of its `**kwargs` and that no other code passes.
pub(in crate::analysis::language::python) fn mark_unpassed_keywords<'c>(
    owners: &mut [PythonOwner],
    changed: impl Iterator<Item = &'c Path>,
    sources: &HashMap<PathBuf, String>,
) {
    let changed: BTreeSet<&Path> = changed.collect();
    let mut files = Files {
        sources,
        modules: None,
        read: BTreeMap::new(),
    };
    for owner in owners.iter_mut().filter(|owner| {
        changed.contains(owner.file.as_path())
            && owner.owner_kind.is_some()
            && !owner.name.starts_with("__")
    }) {
        let Some(asked) = sources
            .get(&owner.file)
            .filter(|source| source.contains("**"))
            .and_then(|source| asked_keywords(owner, source))
        else {
            continue;
        };
        owner.term_facts.set_unpassed_keywords(
            asked
                .into_iter()
                .filter(|keyword| !files.may_pass(owner, keyword))
                .collect(),
        );
    }
}

/// The string literals the owner's body asks its `**kwargs` for.
fn asked_keywords(owner: &PythonOwner, source: &str) -> Option<BTreeSet<String>> {
    let module = parse_module_shared(&owner.file, source).ok()?;
    let Mod::Module(module) = module.as_ref() else {
        return None;
    };
    let (arguments, body) = function_at(&module.body, owner, source)?;
    let name = arguments.kwarg.as_ref()?.arg.as_str();
    let is_it = |expr: &Expr| matches!(expr, Expr::Name(found) if found.id.as_str() == name);
    let mut asked = BTreeSet::new();
    visit_exprs_in_statements(body, &mut |expr| match expr {
        Expr::Compare(compare) if compare.comparators.iter().any(is_it) => {
            asked.extend(text(&compare.left).map(str::to_string));
        }
        Expr::Call(call) => {
            if let Expr::Attribute(method) = call.func.as_ref()
                && is_it(&method.value)
            {
                asked.extend(call.args.first().and_then(text).map(str::to_string));
            }
        }
        _ => {}
    });
    Some(asked)
}

struct Files<'s> {
    sources: &'s HashMap<PathBuf, String>,
    modules: Option<Modules<'s>>,
    /// The pieces of each file read so far, or `None` for one that does not
    /// parse.
    read: BTreeMap<&'s Path, Option<Vec<Piece>>>,
}

impl<'s> Files<'s> {
    /// Whether some code may call `owner` with `keyword`.
    fn may_pass(&mut self, owner: &PythonOwner, keyword: &str) -> bool {
        let mut names = BTreeSet::from([owner.name.clone()]);
        let mut open = vec![owner.name.clone()];
        while let Some(name) = open.pop() {
            for (file, source) in self.sources {
                if !mentions_word(source, &name)
                    || (name == owner.name && self.names_another(file, source, owner))
                {
                    continue;
                }
                let pieces = self
                    .read
                    .entry(file.as_path())
                    .or_insert_with(|| pieces(file, source));
                let Some(pieces) = pieces else {
                    return true;
                };
                for piece in pieces {
                    if (file == &owner.file && piece.is_owner(owner)) || !piece.mentions(&name) {
                        continue;
                    }
                    if piece.spells.contains(keyword) || piece.passes_unread_keywords {
                        return true;
                    }
                    if piece.hands_on(&name) {
                        for defined in &piece.defines {
                            if names.insert(defined.clone()) {
                                open.push(defined.clone());
                            }
                        }
                        if names.len() > MOST_NAMES {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Whether the owner's name in `file` is only the function another module
    /// defines: `from .http import parse_cookie`, used as a plain name.
    fn names_another(&mut self, file: &Path, source: &str, owner: &PythonOwner) -> bool {
        if file == owner.file {
            return false;
        }
        let Ok(parsed) = parse_module_shared(file, source) else {
            return false;
        };
        let Mod::Module(module) = parsed.as_ref() else {
            return false;
        };
        let name = owner.name.as_str();
        let mut only_plain = true;
        visit_exprs_in_statements(&module.body, &mut |expr| match expr {
            Expr::Attribute(attribute) => only_plain &= attribute.attr.as_str() != name,
            Expr::Constant(ast::ExprConstant {
                value: Constant::Str(text),
                ..
            }) => only_plain &= !mentions_word(text, name),
            _ => {}
        });
        let mut from = Vec::new();
        visit_statements(&module.body, &mut |statement| match statement {
            Stmt::ImportFrom(import) => {
                for alias in &import.names {
                    if alias.name.as_str() == name {
                        from.push(import_source_module(file, import));
                    }
                    only_plain &= alias.name.as_str() != "*";
                }
            }
            Stmt::Import(import) => {
                only_plain &= import
                    .names
                    .iter()
                    .all(|alias| !mentions_word(&alias.name, name));
            }
            _ => {}
        });
        if !only_plain || from.is_empty() {
            return false;
        }
        let modules = self
            .modules
            .get_or_insert_with(|| Modules::of(self.sources));
        !from
            .iter()
            .any(|module| modules.may_give(module, file, owner, &mut BTreeSet::new()))
    }
}

/// A function, a method, or one statement of a module or class body.
#[derive(Default)]
struct Piece {
    /// The names it binds.
    defines: Vec<String>,
    /// The first line of a function.
    line: Option<usize>,
    /// How often it names something, and how often as what it calls.
    named: BTreeMap<String, usize>,
    called: BTreeMap<String, usize>,
    /// Keywords of its calls, and its string literals.
    spells: BTreeSet<String>,
    /// A call takes `**more` that is not the function's own `**` parameter.
    passes_unread_keywords: bool,
    /// A call takes the function's own `**` parameter.
    passes_own_keywords: bool,
}

impl Piece {
    fn is_owner(&self, owner: &PythonOwner) -> bool {
        self.line == Some(owner.start_line) && self.defines.first() == Some(&owner.name)
    }

    fn mentions(&self, name: &str) -> bool {
        self.named.contains_key(name)
    }

    /// Whether code that names this piece may reach `name` with a keyword of
    /// its own: the piece forwards `**more`, or uses `name` as a value.
    fn hands_on(&self, name: &str) -> bool {
        self.passes_own_keywords || self.named.get(name) != self.called.get(name)
    }

    fn name(&mut self, name: &str) {
        *self.named.entry(name.to_string()).or_default() += 1;
    }

    /// Reads the expressions and nested definitions of `statements`.
    fn read(&mut self, statements: &[Stmt], own: Option<&str>) {
        let mut own_uses = 0_usize;
        let mut own_passed = 0_usize;
        visit_exprs_in_statements(statements, &mut |expr| {
            own_uses +=
                usize::from(matches!(expr, Expr::Name(name) if Some(name.id.as_str()) == own));
            own_passed += self.read_expr(expr, own);
        });
        visit_statements(statements, &mut |statement| match statement {
            Stmt::FunctionDef(function) => self.name_parameters(&function.args),
            Stmt::AsyncFunctionDef(function) => self.name_parameters(&function.args),
            Stmt::ClassDef(class) => {
                for keyword in &class.keywords {
                    walk_expr(&keyword.value, &mut |expr| {
                        self.read_expr(expr, own);
                    });
                    match &keyword.arg {
                        Some(name) => {
                            self.spells.insert(name.to_string());
                        }
                        None => self.passes_unread_keywords = true,
                    }
                }
            }
            Stmt::Import(found) => self.name_imports(&found.names),
            Stmt::ImportFrom(found) => self.name_imports(&found.names),
            _ => {}
        });
        // `more.update(other)` puts keywords in it that no call spells.
        self.passes_own_keywords |= own_passed > 0;
        self.passes_unread_keywords |= own_passed > 0 && own_uses != own_passed;
    }

    fn name_parameters(&mut self, arguments: &ast::Arguments) {
        for parameter in argument_names(arguments) {
            self.name(&parameter);
        }
    }

    fn name_imports(&mut self, names: &[ast::Alias]) {
        for alias in names {
            self.name(alias.name.rsplit('.').next().unwrap_or(&alias.name));
        }
    }

    /// Reads one expression without its operands. Returns how often it passes
    /// the function's own `**` parameter on.
    fn read_expr(&mut self, expr: &Expr, own: Option<&str>) -> usize {
        match expr {
            Expr::Name(name) => self.name(name.id.as_str()),
            Expr::Attribute(attribute) => self.name(attribute.attr.as_str()),
            Expr::Constant(ast::ExprConstant {
                value: Constant::Str(text),
                ..
            }) => {
                self.spells.insert(text.clone());
                // `getattr(lib, "f")`, `patch("lib.f")`.
                let last = text.rsplit('.').next().unwrap_or(text).to_string();
                self.name(&last);
            }
            Expr::Dict(dict) if dict.keys.iter().any(Option::is_none) => {
                self.passes_unread_keywords = true;
            }
            Expr::Call(call) => return self.read_call(call, own),
            _ => {}
        }
        0
    }

    fn read_call(&mut self, call: &ast::ExprCall, own: Option<&str>) -> usize {
        let callee = match call.func.as_ref() {
            Expr::Name(name) => name.id.as_str(),
            Expr::Attribute(attribute) => attribute.attr.as_str(),
            _ => "",
        };
        if !callee.is_empty() {
            *self.called.entry(callee.to_string()).or_default() += 1;
        }
        // `sorted(rows, key=len)` hands `key` to nothing of the project.
        let sorts = matches!(callee, "sorted" | "min" | "max" | "sort");
        let mut passed = 0;
        for keyword in &call.keywords {
            match (&keyword.arg, &keyword.value) {
                (Some(_), _) if sorts => {}
                (Some(name), _) => {
                    self.spells.insert(name.to_string());
                }
                (None, Expr::Name(value)) if Some(value.id.as_str()) == own => passed += 1,
                (None, _) => self.passes_unread_keywords = true,
            }
        }
        passed
    }
}

/// The pieces of a file, or `None` when it does not parse.
fn pieces(file: &Path, source: &str) -> Option<Vec<Piece>> {
    let parsed = parse_module_shared(file, source).ok()?;
    let Mod::Module(module) = parsed.as_ref() else {
        return None;
    };
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(index, _)| index + 1))
        .collect();
    let line_of = |offset: usize| line_starts.partition_point(|start| *start <= offset);
    let mut found = Vec::new();
    collect(&module.body, &line_of, &mut found);
    Some(found)
}

fn collect(statements: &[Stmt], line_of: &impl Fn(usize) -> usize, found: &mut Vec<Piece>) {
    for statement in statements {
        let (name, arguments, line) = match statement {
            Stmt::FunctionDef(function) => (
                function.name.as_str(),
                &function.args,
                line_of(function.range.start().into()),
            ),
            Stmt::AsyncFunctionDef(function) => (
                function.name.as_str(),
                &function.args,
                line_of(function.range.start().into()),
            ),
            Stmt::ClassDef(class) => {
                collect(&class.body, line_of, found);
                let mut piece = Piece {
                    defines: vec![class.name.to_string()],
                    ..Piece::default()
                };
                // The bases, keywords and decorators; the body stands alone.
                let header = Stmt::ClassDef(ast::StmtClassDef {
                    body: Vec::new(),
                    ..class.clone()
                });
                piece.read(std::slice::from_ref(&header), None);
                found.push(piece);
                continue;
            }
            _ => {
                let mut piece = Piece {
                    defines: bound_names(statement),
                    ..Piece::default()
                };
                piece.read(std::slice::from_ref(statement), None);
                found.push(piece);
                continue;
            }
        };
        let mut piece = Piece {
            defines: vec![name.to_string()],
            line: Some(line),
            ..Piece::default()
        };
        let own = arguments.kwarg.as_ref().map(|own| own.arg.as_str());
        piece.read(std::slice::from_ref(statement), own);
        found.push(piece);
    }
}

/// The names a statement that is no definition binds, in nested blocks too.
fn bound_names(statement: &Stmt) -> Vec<String> {
    let mut names = Vec::new();
    visit_statements(std::slice::from_ref(statement), &mut |inner| match inner {
        Stmt::FunctionDef(function) => names.push(function.name.to_string()),
        Stmt::AsyncFunctionDef(function) => names.push(function.name.to_string()),
        Stmt::ClassDef(class) => names.push(class.name.to_string()),
        Stmt::Import(ast::StmtImport { names: aliases, .. })
        | Stmt::ImportFrom(ast::StmtImportFrom { names: aliases, .. }) => {
            names.extend(aliases.iter().map(|alias| {
                let bound = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
                bound.split('.').next().unwrap_or(bound).to_string()
            }));
        }
        _ => {}
    });
    visit_exprs_in_statements(std::slice::from_ref(statement), &mut |expr| match expr {
        Expr::Name(name) if !matches!(name.ctx, ExprContext::Load) => {
            names.push(name.id.to_string());
        }
        // `lib.g = f`.
        Expr::Attribute(attribute) if !matches!(attribute.ctx, ExprContext::Load) => {
            names.push(attribute.attr.to_string());
        }
        _ => {}
    });
    names
}
