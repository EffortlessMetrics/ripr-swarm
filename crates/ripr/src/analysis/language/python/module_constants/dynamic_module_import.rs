//! Dynamic module imports that reach a test module by text (#21644).

use rustpython_parser::ast::{self, Expr, Stmt};
use std::collections::{BTreeMap, BTreeSet};

use super::super::expr_full_name;
use super::string_constant;

/// Names bound to `importlib.import_module`, `__import__`, or similar.
#[derive(Clone, Debug, Default)]
pub(super) struct ImporterAliases {
    import_module: BTreeSet<String>,
    bare_import: BTreeSet<String>,
    /// Names bound to the `importlib` module (`import importlib as il`).
    importlib_modules: BTreeSet<String>,
    /// Module paths a name was assigned from literal text at module scope.
    module_literals: BTreeMap<String, String>,
}

impl ImporterAliases {
    pub(super) fn from_statements(
        statements: &[Stmt],
        imports: &[super::super::PythonImport],
    ) -> Self {
        let mut aliases = Self::default();
        aliases.importlib_modules.insert("importlib".to_string());
        for import in imports {
            if import.imported == "importlib" && import.source_module.is_empty() {
                aliases.importlib_modules.insert(import.alias.clone());
            }
            if import.source_module == "importlib" && import.imported == "import_module" {
                aliases.import_module.insert(import.alias.clone());
            }
            if import.imported == "__import__" {
                aliases.bare_import.insert(import.alias.clone());
            }
        }
        for statement in statements {
            match statement {
                Stmt::Import(import) => {
                    for alias in &import.names {
                        if alias.name.as_str() == "importlib" {
                            aliases
                                .importlib_modules
                                .insert(alias.asname.as_ref().unwrap_or(&alias.name).to_string());
                        }
                    }
                }
                Stmt::ImportFrom(import) if import.module.as_deref() == Some("importlib") => {
                    for alias in &import.names {
                        if alias.name.as_str() == "import_module" {
                            aliases
                                .import_module
                                .insert(alias.asname.as_ref().unwrap_or(&alias.name).to_string());
                        }
                    }
                }
                Stmt::Assign(assign) => {
                    if let [Expr::Name(target)] = assign.targets.as_slice() {
                        record_importer_alias(
                            target.id.as_str(),
                            assign.value.as_ref(),
                            &mut aliases,
                        );
                        if let Some(module) = concat_string_constant(assign.value.as_ref()) {
                            aliases
                                .module_literals
                                .insert(target.id.to_string(), module);
                        }
                    }
                }
                Stmt::AnnAssign(assign) => {
                    if let Expr::Name(target) = assign.target.as_ref()
                        && let Some(value) = assign.value.as_deref()
                    {
                        record_importer_alias(target.id.as_str(), value, &mut aliases);
                        if let Some(module) = concat_string_constant(value) {
                            aliases
                                .module_literals
                                .insert(target.id.to_string(), module);
                        }
                    }
                }
                _ => {}
            }
        }
        aliases
    }

    pub(super) fn is_import_module_call(&self, func: &str) -> bool {
        func == "__import__"
            || self.bare_import.contains(func)
            || func == "importlib.import_module"
            || self.import_module.contains(func)
            || (func.ends_with(".import_module")
                && func
                    .strip_suffix(".import_module")
                    .is_some_and(|receiver| self.importlib_modules.contains(receiver)))
    }
}

fn record_importer_alias(name: &str, value: &Expr, aliases: &mut ImporterAliases) {
    let Some(func) = expr_full_name(value) else {
        return;
    };
    if func == "importlib.import_module" {
        aliases.import_module.insert(name.to_string());
    } else if func == "__import__" {
        aliases.bare_import.insert(name.to_string());
    }
}

/// Module paths a dynamic import call may load.
pub(super) fn modules_from_dynamic_import_call(
    call: &ast::ExprCall,
    func: &str,
    aliases: &ImporterAliases,
) -> Vec<String> {
    if aliases.is_import_module_call(func) {
        if let Some(arg) = call.args.first() {
            if let Some(module) = concat_string_constant(arg) {
                return vec![module];
            }
            if let Expr::Name(name) = arg
                && let Some(module) = aliases.module_literals.get(name.id.as_str())
            {
                return vec![module.clone()];
            }
        }
        return Vec::new();
    }
    if func == "pkgutil.resolve_name" || func.ends_with(".resolve_name") {
        return call
            .args
            .first()
            .and_then(concat_string_constant)
            .and_then(|path| {
                let module = path.split(':').next()?;
                (!module.is_empty()).then(|| module.to_string())
            })
            .into_iter()
            .collect();
    }
    if func == "pytest.importorskip" || func.ends_with(".importorskip") {
        return call
            .args
            .first()
            .and_then(concat_string_constant)
            .into_iter()
            .collect();
    }
    if func == "exec" {
        return call
            .args
            .first()
            .and_then(concat_string_constant)
            .map(|text| modules_mentioned_in_exec(&text))
            .unwrap_or_default();
    }
    Vec::new()
}

pub(super) fn modules_mentioned_in_exec(text: &str) -> Vec<String> {
    let mut modules = Vec::new();
    for line in text.lines() {
        for statement in line
            .split(';')
            .map(str::trim)
            .filter(|part| !part.is_empty())
        {
            if let Some(rest) = statement.strip_prefix("from ") {
                if let Some((module, _)) = rest.split_once(" import") {
                    let module = module.trim();
                    if !module.is_empty() && module != "." {
                        modules.push(module.to_string());
                    }
                }
            } else if let Some(rest) = statement.strip_prefix("import ") {
                for clause in rest.split(',') {
                    if let Some(module) = import_clause_module(clause) {
                        modules.push(module);
                    }
                }
            }
        }
    }
    modules.sort();
    modules.dedup();
    modules
}

fn import_clause_module(clause: &str) -> Option<String> {
    let head = clause.trim().split(" as ").next()?.trim();
    let module = head.trim_end_matches(';').trim();
    (!module.is_empty()).then(|| module.to_string())
}

pub(super) fn sys_modules_literal_keys(expr: &Expr) -> Vec<String> {
    let Expr::Subscript(subscript) = expr else {
        return Vec::new();
    };
    if expr_full_name(subscript.value.as_ref()) != Some("sys.modules".to_string()) {
        return Vec::new();
    }
    concat_string_constant(subscript.slice.as_ref())
        .into_iter()
        .collect()
}

pub(super) fn concat_string_constant(expr: &Expr) -> Option<String> {
    match expr {
        Expr::BinOp(bin) if matches!(bin.op, ast::Operator::Add) => {
            let left = concat_string_constant(bin.left.as_ref())?;
            let right = concat_string_constant(bin.right.as_ref())?;
            Some(format!("{left}{right}"))
        }
        _ => string_constant(expr),
    }
}
