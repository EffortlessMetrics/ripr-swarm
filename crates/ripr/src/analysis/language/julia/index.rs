//! Package source facts: methods, types, exports and the name-level call graph.

use super::syntax::{Def, Ex, Kind, Param, Span, dotted, line_of};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Base functions Julia calls without the name appearing in source.
const IMPLICIT: &[&str] = &[
    "iterate",
    "getindex",
    "setindex!",
    "length",
    "size",
    "axes",
    "firstindex",
    "lastindex",
    "getproperty",
    "setproperty!",
    "propertynames",
    "convert",
    "promote_rule",
    "promote_type",
    "show",
    "print",
    "string",
    "==",
    "isequal",
    "isless",
    "<",
    "hash",
    "eltype",
    "similar",
    "IteratorSize",
    "IteratorEltype",
    "IndexStyle",
    "copyto!",
    "broadcasted",
    "materialize",
    "BroadcastStyle",
    "unsafe_convert",
    "cconvert",
    "copy",
    "isapprox",
    "zero",
    "one",
];

pub(super) struct Method {
    pub(super) file: usize,
    pub(super) line: usize,
    pub(super) span: Span,
    pub(super) name: String,
    pub(super) module: String,
    /// Function identity. A method added to another module's function carries a
    /// `~` so it is never confused with a package-owned function of that name.
    pub(super) key: String,
    pub(super) def: Arc<Def>,
    /// Why the final method is not visible in source, when it is not.
    pub(super) generated: Option<&'static str>,
    /// The signature itself cannot be read, so dispatch cannot be decided.
    pub(super) opaque_signature: bool,
    pub(super) implicit_constructor: bool,
}

impl Method {
    pub(super) fn extends_other_module(&self) -> bool {
        self.key.starts_with('~')
    }

    pub(super) fn called_implicitly(&self) -> bool {
        self.extends_other_module() && IMPLICIT.contains(&self.name.as_str())
    }

    /// `Module.f(::Int, ::T) where T<:Real`, from the source text.
    pub(super) fn signature(&self, text: &str) -> String {
        let one = |param: &Param| {
            let ty = param.ty.as_ref().map_or("Any", |ty| slice(text, &ty.span));
            format!("::{ty}{}", if param.vararg { "..." } else { "" })
        };
        let params: Vec<String> = self.def.params.iter().map(one).collect();
        let mut out = format!("{}.{}({})", self.module, self.name, params.join(", "));
        let wheres: Vec<String> = self
            .def
            .wheres
            .iter()
            .map(|(var, bound)| match bound {
                Some(bound) => format!("{var}<:{}", slice(text, &bound.span)),
                None => var.clone(),
            })
            .collect();
        if !wheres.is_empty() {
            out.push_str(&format!(" where {{{}}}", wheres.join(", ")));
        }
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

pub(super) fn slice<'t>(text: &'t str, span: &Span) -> &'t str {
    text.get(span.clone()).unwrap_or("")
}

pub(super) struct SourceFile {
    pub(super) path: String,
    pub(super) text: String,
    pub(super) root: Ex,
    pub(super) damaged: bool,
}

#[derive(Default)]
pub(super) struct SourceIndex {
    pub(super) files: Vec<SourceFile>,
    pub(super) methods: Vec<Method>,
    by_key: BTreeMap<String, Vec<usize>>,
    /// Type name to its declared supertype.
    pub(super) types: BTreeMap<String, Option<Ex>>,
    pub(super) structs: BTreeSet<String>,
    /// Types declared by test code.
    pub(super) test_types: BTreeSet<String>,
    pub(super) aliases: BTreeMap<String, Ex>,
    pub(super) constants: BTreeMap<String, (usize, Ex)>,
    pub(super) exports: BTreeSet<String>,
    pub(super) package: String,
    /// A source file could not be parsed, so methods may be missing.
    pub(super) unread_sources: bool,
    /// Names imported from another module for extension.
    imported: BTreeSet<String>,
    /// Methods whose name is built by code; they could belong to any function.
    unnamed: Vec<usize>,
    /// Function name to the names of functions whose bodies mention it.
    callers: BTreeMap<String, BTreeSet<String>>,
}

/// The function an operator calls: `a ∪ b` is `union(a, b)`.
pub(super) fn operator_function(op: &str) -> &str {
    match op {
        "∪" => "union",
        "∩" => "intersect",
        "∈" => "in",
        "⊆" => "issubset",
        "÷" => "div",
        "≤" => "<=",
        "≥" => ">=",
        "≠" => "!=",
        "≈" => "isapprox",
        other => other,
    }
}

/// Every function name `ex` itself mentions, operators included.
pub(super) fn mentions(ex: &Ex, visit: &mut dyn FnMut(&str)) {
    match &*ex.kind {
        Kind::Name(name) | Kind::Field(_, name) | Kind::Symbol(name) => {
            visit(operator_function(name));
        }
        Kind::Binary(op, ..) | Kind::Unary(op, _) => {
            visit(operator_function(op.strip_prefix('.').unwrap_or(op)));
        }
        Kind::Chain(_, operators) => {
            for op in operators {
                visit(operator_function(op.strip_prefix('.').unwrap_or(op)));
            }
        }
        _ => {}
    }
}

struct Scope<'a> {
    file: usize,
    module: String,
    generated: Option<&'static str>,
    /// Values of loop variables that name generated functions.
    symbols: BTreeMap<String, Vec<String>>,
    text: &'a str,
}

impl SourceIndex {
    pub(super) fn build(package: &str, files: Vec<SourceFile>) -> Self {
        let mut index = Self {
            package: package.to_string(),
            ..Self::default()
        };
        for file in &files {
            file.root.walk(&mut |ex| {
                if let Kind::Import(false, module, names, _) = &*ex.kind
                    && !module.starts_with('.')
                {
                    index
                        .imported
                        .extend(names.iter().map(|(_, alias)| alias.clone()));
                }
            });
        }
        for (id, file) in files.iter().enumerate() {
            let scope = Scope {
                file: id,
                module: package.to_string(),
                generated: None,
                symbols: BTreeMap::new(),
                text: &file.text,
            };
            index.scan(&file.root, &scope);
        }
        index.files = files;
        for (id, method) in index.methods.iter().enumerate() {
            index.by_key.entry(method.key.clone()).or_default().push(id);
            if let Some(body) = &method.def.body {
                let caller = method.name.clone();
                let callers = &mut index.callers;
                body.walk(&mut |ex| {
                    mentions(ex, &mut |name| {
                        if name != caller {
                            let entry = callers.entry(name.to_string()).or_default();
                            entry.insert(caller.clone());
                        }
                    });
                });
            }
        }
        index
    }

    /// Learns the supertypes of types that test files declare.
    pub(super) fn add_test_types(&mut self, tests: &[SourceFile]) {
        for file in tests {
            file.root.walk(&mut |ex| {
                if let Kind::Struct(name, parent, ..) | Kind::Abstract(name, parent) = &*ex.kind
                    && !self.types.contains_key(name)
                {
                    self.types.insert(name.clone(), parent.clone());
                    self.test_types.insert(name.clone());
                }
            });
        }
    }

    /// Methods that a call to `key` could select.
    pub(super) fn methods_named(&self, key: &str) -> Vec<usize> {
        let mut out = self.by_key.get(key).cloned().unwrap_or_default();
        out.extend(&self.unnamed);
        out
    }

    pub(super) fn has_function(&self, key: &str) -> bool {
        self.by_key.contains_key(key)
    }

    /// The package function an unqualified `name` means inside the package.
    pub(super) fn key_in_source(&self, name: &str) -> Option<String> {
        let name = operator_function(name);
        let extension = format!("~{name}");
        if self.has_function(name) {
            Some(name.to_string())
        } else if self.has_function(&extension) {
            Some(extension)
        } else {
            None
        }
    }

    /// Every function name through which `name` might be reached, itself
    /// included. Name-level, so it over-approximates.
    pub(super) fn reaching_names(&self, name: &str) -> BTreeSet<String> {
        let mut seen = BTreeSet::from([name.to_string()]);
        let mut queue = vec![name.to_string()];
        while let Some(current) = queue.pop() {
            for caller in self.callers.get(&current).into_iter().flatten() {
                if self.key_in_source(caller).is_some() && seen.insert(caller.clone()) {
                    queue.push(caller.clone());
                }
            }
        }
        seen
    }

    /// The innermost method whose definition contains `offset`.
    pub(super) fn owner_at(&self, file: usize, span: &Span) -> Option<usize> {
        self.methods
            .iter()
            .enumerate()
            .filter(|(_, m)| m.file == file && !m.implicit_constructor)
            .filter(|(_, m)| m.span.start <= span.start && span.end <= m.span.end)
            .min_by_key(|(_, m)| m.span.end - m.span.start)
            .map(|(id, _)| id)
    }

    fn scan(&mut self, ex: &Ex, scope: &Scope<'_>) {
        match &*ex.kind {
            Kind::Module(name, body) => {
                let module = if *name == self.package {
                    name.clone()
                } else {
                    format!("{}.{name}", scope.module)
                };
                self.scan(body, &scope.with(module, scope.generated));
            }
            Kind::Block(list) | Kind::Other(list) => {
                list.iter().for_each(|item| self.scan(item, scope));
            }
            Kind::Const(inner) => {
                self.constant(inner, scope);
                self.scan(inner, scope);
            }
            Kind::If(_, then, other) => {
                self.scan(then, scope);
                other.iter().for_each(|other| self.scan(other, scope));
            }
            Kind::Quote(list) => {
                let inner = scope.with(scope.module.clone(), Some("quoted code"));
                list.iter().for_each(|item| self.scan(item, &inner));
            }
            Kind::For(bindings, body) => {
                let mut inner =
                    scope.with(scope.module.clone(), Some("a loop that generates code"));
                for (var, values) in bindings {
                    let mut found = Vec::new();
                    values.walk(&mut |item| {
                        if let Kind::Symbol(symbol) = &*item.kind {
                            found.push(symbol.clone());
                        }
                    });
                    var.walk(&mut |item| {
                        if let Some(name) = item.name() {
                            inner.symbols.insert(name.to_string(), found.clone());
                        }
                    });
                }
                self.scan(body, &inner);
            }
            Kind::Macro(name, args) => {
                // These macros annotate a definition and leave it in place.
                let transparent = matches!(
                    name.as_str(),
                    "inline"
                        | "noinline"
                        | "propagate_inbounds"
                        | "static"
                        | "inbounds"
                        | "constprop"
                        | "assume_effects"
                        | "nospecialize"
                        | "doc"
                        | "public"
                        | "deprecate"
                        | "simd"
                        | "fastmath"
                        | "pure"
                        | "compat"
                        | "kwdef"
                );
                let generated = match name.as_str() {
                    _ if transparent => scope.generated,
                    "eval" => Some("`@eval`"),
                    "generated" => Some("`@generated`"),
                    _ => Some("a macro"),
                };
                let inner = scope.with(scope.module.clone(), generated);
                args.iter().for_each(|arg| self.scan(arg, &inner));
            }
            Kind::Export(names) => self.exports.extend(names.iter().cloned()),
            Kind::Abstract(name, parent) => {
                self.types.insert(name.clone(), parent.clone());
            }
            Kind::Struct(name, parent, fields, body) => {
                self.types.insert(name.clone(), parent.clone());
                self.structs.insert(name.clone());
                let mut has_inner = false;
                if let Kind::Block(list) = &*body.kind {
                    has_inner = list.iter().any(|item| matches!(&*item.kind, Kind::Def(_)));
                    list.iter()
                        .filter(|item| matches!(&*item.kind, Kind::Def(_)))
                        .for_each(|item| self.scan(item, scope));
                }
                if !has_inner {
                    let def = Def {
                        name: Some(name.clone()),
                        qualifier: None,
                        params: fields
                            .iter()
                            .map(|f| Param {
                                default: None,
                                ..f.clone()
                            })
                            .collect(),
                        keywords: Vec::new(),
                        wheres: Vec::new(),
                        signature: ex.span.clone(),
                        body: None,
                    };
                    self.push(name.clone(), def, ex, scope, true);
                }
            }
            Kind::Assign(_, target, value) => {
                if let Kind::Curly(base, _) = &*target.kind
                    && let Some(name) = base.name()
                {
                    self.aliases.insert(name.to_string(), value.clone());
                }
            }
            Kind::Def(def) => match (&def.name, &def.qualifier) {
                (Some(name), _) => self.push(name.clone(), (**def).clone(), ex, scope, false),
                (None, _) => self.generated_def(def, ex, scope),
            },
            _ => {}
        }
    }

    /// `@eval $f(x) = ..`: one method per symbol the loop names, or a method
    /// that could belong to any function.
    fn generated_def(&mut self, def: &Def, ex: &Ex, scope: &Scope<'_>) {
        let head = slice(scope.text, &def.signature);
        if !head.contains('$') {
            // A callable object: reached through a value, not a name.
            let name = head.split(')').next().unwrap_or("").to_string() + ")";
            self.push(name, def.clone(), ex, scope, false);
            return;
        }
        let names: Vec<String> = scope
            .symbols
            .iter()
            .filter(|(var, _)| names_function(head, var))
            .flat_map(|(_, names)| names.iter().cloned())
            .chain(built_names(head, &scope.symbols))
            .collect();
        let inner = scope.with(
            scope.module.clone(),
            Some(scope.generated.unwrap_or("an interpolated name")),
        );
        if names.is_empty() {
            self.unnamed.push(self.methods.len());
            self.push("$".to_string(), def.clone(), ex, &inner, false);
        }
        for name in names {
            self.push(name, def.clone(), ex, &inner, false);
        }
    }

    fn push(&mut self, name: String, def: Def, ex: &Ex, scope: &Scope<'_>, implicit: bool) {
        let name = operator_function(&name).to_string();
        let qualifier = def.qualifier.as_deref();
        let own = qualifier.is_none_or(|q| q == self.package || q == scope.module);
        let extends = !own || (qualifier.is_none() && self.imported.contains(&name));
        let name_unknown = name == "$";
        let parameters = match (def.params.first(), def.params.last()) {
            (Some(first), Some(last)) => {
                let start = first
                    .ty
                    .as_ref()
                    .map_or(def.signature.end, |t| t.span.start);
                let end = last.ty.as_ref().map_or(def.signature.end, |t| t.span.end);
                start.min(end)..end
            }
            _ => 0..0,
        };
        self.methods.push(Method {
            file: scope.file,
            line: line_of(scope.text, ex.span.start),
            span: ex.span.clone(),
            module: scope.module.clone(),
            key: if extends {
                format!("~{name}")
            } else {
                name.clone()
            },
            name,
            def: Arc::new(def),
            generated: scope.generated,
            opaque_signature: match scope.generated {
                None | Some("`@generated`") => false,
                // `for f in (:a, :b); @eval $f(x::T) = ..`: names and types
                // are both literal.
                Some("`@eval`") => name_unknown || slice(scope.text, &parameters).contains('$'),
                Some(_) => true,
            },
            implicit_constructor: implicit,
        });
    }

    fn constant(&mut self, inner: &Ex, scope: &Scope<'_>) {
        let Kind::Assign(_, target, value) = &*inner.kind else {
            return;
        };
        let Some(name) = target.name() else { return };
        let is_type = matches!(&*value.kind, Kind::Curly(..))
            || dotted(value).is_some_and(|v| {
                v.rsplit('.')
                    .next()
                    .and_then(|last| last.chars().next())
                    .is_some_and(char::is_uppercase)
            });
        if is_type {
            self.aliases.insert(name.to_string(), value.clone());
        }
        self.constants
            .insert(name.to_string(), (scope.file, value.clone()));
    }
}

/// `$f(..)` or `($f)(..)` with exactly this variable.
fn names_function(head: &str, var: &str) -> bool {
    head.match_indices(&format!("${var}")).any(|(at, found)| {
        let rest = head.get(at + found.len()..).unwrap_or("");
        rest.starts_with('(') || rest.starts_with(")(")
    })
}

/// Names from `$(Symbol(:prefix_, f))`, when every part is a literal or a loop
/// variable over literal symbols.
fn built_names(head: &str, symbols: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let Some((parts, _)) = head
        .split_once("$(Symbol(")
        .and_then(|(_, rest)| rest.split_once(')'))
    else {
        return Vec::new();
    };
    let mut names = vec![String::new()];
    for part in parts.split(',').map(str::trim) {
        let literal = part
            .strip_prefix(':')
            .or_else(|| part.strip_prefix('"').and_then(|p| p.strip_suffix('"')));
        let options = match (literal, symbols.get(part)) {
            (Some(text), _) => vec![text.to_string()],
            (None, Some(values)) if !values.is_empty() => values.clone(),
            _ => return Vec::new(),
        };
        names = names
            .iter()
            .flat_map(|name| options.iter().map(move |option| format!("{name}{option}")))
            .collect();
    }
    names
}

impl<'a> Scope<'a> {
    fn with(&self, module: String, generated: Option<&'static str>) -> Scope<'a> {
        Scope {
            file: self.file,
            module,
            generated,
            symbols: self.symbols.clone(),
            text: self.text,
        }
    }
}
