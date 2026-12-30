//! Dynamic module imports that reach a test module by text (#21644).

use rustpython_parser::ast::{self, Expr, Stmt};
use std::collections::{BTreeMap, BTreeSet};

use super::super::expr_full_name;
use super::super::source_facts::parse_module_result;
use super::string_constant;
use super::{visit_statement_exprs, visit_statements};

/// Names bound to `importlib.import_module`, `__import__`, or similar.
#[derive(Clone, Debug, Default)]
pub(super) struct ImporterAliases {
    import_module: BTreeSet<String>,
    bare_import: BTreeSet<String>,
    /// Names bound to the `importlib` module (`import importlib as il`).
    importlib_modules: BTreeSet<String>,
    /// Module paths a name was assigned from literal text in the current scope.
    module_literals: BTreeMap<String, String>,
}

impl ImporterAliases {
    pub(super) fn bootstrap(imports: &[super::super::PythonImport]) -> Self {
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

    fn apply_statement(&mut self, statement: &Stmt) {
        match statement {
            Stmt::Import(import) => {
                for alias in &import.names {
                    if alias.name.as_str() == "importlib" {
                        aliases_importlib_name(self, alias.asname.as_ref().unwrap_or(&alias.name));
                    }
                }
            }
            Stmt::ImportFrom(import) if import.module.as_deref() == Some("importlib") => {
                for alias in &import.names {
                    if alias.name.as_str() == "import_module" {
                        self.import_module
                            .insert(alias.asname.as_ref().unwrap_or(&alias.name).to_string());
                    }
                }
            }
            Stmt::Assign(assign) => {
                if let [Expr::Name(target)] = assign.targets.as_slice() {
                    let name = target.id.to_string();
                    record_importer_alias(target.id.as_str(), assign.value.as_ref(), self);
                    if let Some(module) = concat_string_constant(assign.value.as_ref()) {
                        self.module_literals.insert(name, module);
                    } else {
                        self.module_literals.remove(&name);
                    }
                }
            }
            Stmt::AnnAssign(assign) => {
                if let Expr::Name(target) = assign.target.as_ref() {
                    let name = target.id.to_string();
                    if let Some(value) = assign.value.as_deref() {
                        record_importer_alias(target.id.as_str(), value, self);
                        if let Some(module) = concat_string_constant(value) {
                            self.module_literals.insert(name, module);
                        } else {
                            self.module_literals.remove(&name);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn aliases_importlib_name(aliases: &mut ImporterAliases, name: &str) {
    aliases.importlib_modules.insert(name.to_string());
}

fn record_importer_alias(name: &str, value: &Expr, aliases: &mut ImporterAliases) {
    let Some(func) = expr_full_name(value) else {
        return;
    };
    let imports_module = func == "importlib.import_module"
        || func
            .strip_suffix(".import_module")
            .is_some_and(|receiver| aliases.importlib_modules.contains(receiver));
    if imports_module {
        aliases.import_module.insert(name.to_string());
    } else if func == "__import__" {
        aliases.bare_import.insert(name.to_string());
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct DynamicImportReach {
    pub(super) modules: Vec<String>,
    pub(super) literal_prefixes: Vec<String>,
}

/// Module paths from dynamic import calls in source order with lexical scope.
pub(super) fn collect_dynamic_import_reach(
    statements: &[Stmt],
    imports: &[super::super::PythonImport],
) -> DynamicImportReach {
    let mut reach = DynamicImportReach::default();
    let mut aliases = ImporterAliases::bootstrap(imports);
    collect_dynamic_import_reach_scoped(statements, &mut aliases, &mut reach);
    reach.modules.sort();
    reach.modules.dedup();
    reach.literal_prefixes.sort();
    reach.literal_prefixes.dedup();
    reach
}

fn collect_dynamic_import_reach_scoped(
    statements: &[Stmt],
    aliases: &mut ImporterAliases,
    reach: &mut DynamicImportReach,
) {
    for statement in statements {
        aliases.apply_statement(statement);
        collect_calls_in_statement_header(statement, aliases, reach);
        collect_nested_dynamic_import_calls(statement, aliases, reach);
    }
}

fn collect_calls_in_statement_header(
    statement: &Stmt,
    aliases: &ImporterAliases,
    reach: &mut DynamicImportReach,
) {
    visit_statement_exprs(statement, &mut |expr| {
        if let Expr::Call(call) = expr
            && let Some(func) = expr_full_name(call.func.as_ref())
        {
            record_dynamic_import_call(call, &func, aliases, reach);
        }
    });
}

fn record_dynamic_import_call(
    call: &ast::ExprCall,
    func: &str,
    aliases: &ImporterAliases,
    reach: &mut DynamicImportReach,
) {
    reach
        .modules
        .extend(modules_from_dynamic_import_call(call, func, aliases));
    if let Some(prefix) = literal_import_prefix_from_call(call, func, aliases) {
        reach.literal_prefixes.push(prefix);
    }
}

fn collect_nested_dynamic_import_calls(
    statement: &Stmt,
    aliases: &mut ImporterAliases,
    reach: &mut DynamicImportReach,
) {
    match statement {
        Stmt::FunctionDef(function) => {
            let mut local = aliases.clone();
            collect_dynamic_import_reach_scoped(&function.body, &mut local, reach);
        }
        Stmt::AsyncFunctionDef(function) => {
            let mut local = aliases.clone();
            collect_dynamic_import_reach_scoped(&function.body, &mut local, reach);
        }
        Stmt::ClassDef(class) => {
            let mut local = aliases.clone();
            collect_dynamic_import_reach_scoped(&class.body, &mut local, reach);
        }
        Stmt::For(stmt) => {
            let mut local = aliases.clone();
            collect_dynamic_import_reach_scoped(&stmt.body, &mut local, reach);
            collect_dynamic_import_reach_scoped(&stmt.orelse, &mut local, reach);
        }
        Stmt::AsyncFor(stmt) => {
            let mut local = aliases.clone();
            collect_dynamic_import_reach_scoped(&stmt.body, &mut local, reach);
            collect_dynamic_import_reach_scoped(&stmt.orelse, &mut local, reach);
        }
        Stmt::While(stmt) => {
            let mut local = aliases.clone();
            collect_dynamic_import_reach_scoped(&stmt.body, &mut local, reach);
            collect_dynamic_import_reach_scoped(&stmt.orelse, &mut local, reach);
        }
        Stmt::If(stmt) => {
            let mut local = aliases.clone();
            collect_dynamic_import_reach_scoped(&stmt.body, &mut local, reach);
            collect_dynamic_import_reach_scoped(&stmt.orelse, &mut local, reach);
        }
        Stmt::With(stmt) => {
            let mut local = aliases.clone();
            collect_dynamic_import_reach_scoped(&stmt.body, &mut local, reach);
        }
        Stmt::AsyncWith(stmt) => {
            let mut local = aliases.clone();
            collect_dynamic_import_reach_scoped(&stmt.body, &mut local, reach);
        }
        Stmt::Try(stmt) => {
            let mut local = aliases.clone();
            collect_dynamic_import_reach_scoped(&stmt.body, &mut local, reach);
            for ast::ExceptHandler::ExceptHandler(handler) in &stmt.handlers {
                collect_dynamic_import_reach_scoped(&handler.body, &mut local, reach);
            }
            collect_dynamic_import_reach_scoped(&stmt.orelse, &mut local, reach);
            collect_dynamic_import_reach_scoped(&stmt.finalbody, &mut local, reach);
        }
        _ => {}
    }
}

fn literal_import_prefix_from_call(
    call: &ast::ExprCall,
    func: &str,
    aliases: &ImporterAliases,
) -> Option<String> {
    if !aliases.is_import_module_call(func) {
        return None;
    }
    let arg = call.args.first()?;
    if concat_string_constant(arg).is_some() {
        return None;
    }
    if let Expr::Name(name) = arg
        && aliases.module_literals.contains_key(name.id.as_str())
    {
        return None;
    }
    literal_module_prefix(arg)
}

fn literal_text_before_dynamic_slot(template: &str) -> Option<String> {
    let end = template.find(['{', '%'])?;
    let prefix = &template[..end];
    (!prefix.is_empty()).then(|| prefix.to_string())
}

/// Literal start of a module path when the remainder is dynamic (`"tests." + f`).
pub(super) fn literal_module_prefix(expr: &Expr) -> Option<String> {
    if concat_string_constant(expr).is_some() {
        return None;
    }
    match expr {
        Expr::BinOp(bin) if matches!(bin.op, ast::Operator::Add) => {
            let left = string_constant(bin.left.as_ref())?;
            (!left.is_empty()).then_some(left)
        }
        Expr::BinOp(bin) if matches!(bin.op, ast::Operator::Mod) => {
            if string_constant(&bin.right).is_some() {
                return None;
            }
            literal_text_before_dynamic_slot(string_constant(bin.left.as_ref())?.as_str())
        }
        Expr::JoinedStr(joined) => {
            let mut prefix = String::new();
            for value in &joined.values {
                match value {
                    Expr::Constant(constant) if let ast::Constant::Str(text) = &constant.value => {
                        prefix.push_str(text);
                    }
                    Expr::FormattedValue(_) => break,
                    _ => return None,
                }
            }
            (!prefix.is_empty()).then_some(prefix)
        }
        Expr::Call(call) => {
            let Expr::Attribute(attribute) = call.func.as_ref() else {
                return None;
            };
            if attribute.attr.as_str() != "format" {
                return None;
            }
            literal_text_before_dynamic_slot(string_constant(attribute.value.as_ref())?.as_str())
        }
        _ => None,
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
                let resolved = resolve_relative_dynamic_module(&module, call);
                if !resolved.is_empty() {
                    return vec![resolved];
                }
            }
            if let Expr::Name(name) = arg
                && let Some(module) = aliases.module_literals.get(name.id.as_str())
            {
                let resolved = resolve_relative_dynamic_module(module, call);
                if !resolved.is_empty() {
                    return vec![resolved];
                }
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

fn resolve_relative_dynamic_module(name: &str, call: &ast::ExprCall) -> String {
    if !name.starts_with('.') {
        return name.to_string();
    }
    let Some(package) = package_literal_from_call(call) else {
        return name.trim_start_matches('.').to_string();
    };
    let dots = name.chars().take_while(|&ch| ch == '.').count();
    let rest = name.trim_start_matches('.');
    let parts: Vec<&str> = package.split('.').filter(|part| !part.is_empty()).collect();
    let up = dots.saturating_sub(1);
    if up > parts.len() {
        return String::new();
    }
    let keep = parts.len().saturating_sub(up);
    let base = if keep == 0 {
        String::new()
    } else {
        parts[..keep].join(".")
    };
    if rest.is_empty() {
        base
    } else if base.is_empty() {
        rest.to_string()
    } else {
        format!("{base}.{rest}")
    }
}

fn package_literal_from_call(call: &ast::ExprCall) -> Option<String> {
    for keyword in &call.keywords {
        if keyword.arg.as_deref() == Some("package") {
            return concat_string_constant(&keyword.value);
        }
    }
    call.args.get(1).and_then(concat_string_constant)
}

pub(super) fn modules_mentioned_in_exec(text: &str) -> Vec<String> {
    use rustpython_parser::ast::Mod;
    let path = std::path::Path::new("<exec>");
    if let Ok(Mod::Module(module)) = parse_module_result(path, text) {
        let mut modules = modules_from_import_statements(&module.body);
        modules.sort();
        modules.dedup();
        return modules;
    }
    modules_mentioned_in_exec_fallback(text)
}

fn modules_from_import_statements(statements: &[Stmt]) -> Vec<String> {
    let mut modules = Vec::new();
    visit_statements(statements, &mut |stmt| match stmt {
        Stmt::Import(import) => {
            for alias in &import.names {
                modules.push(alias.name.to_string());
            }
        }
        Stmt::ImportFrom(import) => {
            let source = import
                .module
                .as_ref()
                .map(|module| module.to_string())
                .unwrap_or_default();
            for alias in import
                .names
                .iter()
                .filter(|alias| alias.name.as_str() != "*")
            {
                modules.push(alias.name.to_string());
                if !source.is_empty() {
                    modules.push(format!("{source}.{}", alias.name));
                }
            }
            if !source.is_empty() {
                modules.push(source);
            }
        }
        _ => {}
    });
    modules
}

fn modules_mentioned_in_exec_fallback(text: &str) -> Vec<String> {
    let mut modules = Vec::new();
    for line in text.lines() {
        for statement in line
            .split(';')
            .map(str::trim)
            .filter(|part| !part.is_empty())
        {
            if let Some(rest) = statement.strip_prefix("from ") {
                if let Some((module, imported)) = rest.split_once(" import") {
                    let module = module.trim();
                    if !module.is_empty() && module != "." {
                        modules.push(module.to_string());
                    }
                    record_fallback_from_import_names(module, imported.trim(), &mut modules);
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

fn record_fallback_from_import_names(module: &str, imported: &str, modules: &mut Vec<String>) {
    let imported = imported.trim().trim_end_matches(';');
    if imported == "*" || imported.is_empty() {
        return;
    }
    let list = imported
        .trim_matches(|ch| matches!(ch, '(' | ')'))
        .split(',');
    for clause in list {
        let name = clause.trim().split(" as ").next().unwrap_or("").trim();
        if name.is_empty() {
            continue;
        }
        modules.push(name.to_string());
        if !module.is_empty() {
            modules.push(format!("{module}.{name}"));
        }
    }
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
