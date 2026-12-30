//! An inner function of the owner that no running code uses (#22908): one that
//! nothing names, that only calls itself, or that only such functions name.

use std::collections::BTreeSet;

use oxc_ast::ast::{
    ArrowFunctionExpression, BindingIdentifier, BindingPattern, Expression, Function, FunctionType,
    IdentifierReference, Program, VariableDeclaration,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;

/// A function of the file, or the file itself as the first one.
struct Scope {
    span: Span,
    parent: usize,
    /// The names it binds: its parameters, variables and inner functions.
    /// Blocks are not told apart, so one name of two blocks counts for both.
    binds: BTreeSet<String>,
    /// The name its parent knows it by, and the statement that says so.
    known: Option<Known>,
}

#[derive(Clone)]
struct Known {
    name: String,
    declaration: Span,
    /// `function name() {}`, not `const name = () => {}`.
    declared: bool,
}

/// The inner function of the owner at `owner_start` whose declaration holds
/// all of `line`, when no running code uses it, as the finding names it. The
/// outermost one says the most.
pub(super) fn unreached_function(
    program: &Program<'_>,
    owner_start: u32,
    line: Span,
) -> Option<String> {
    let mut reader = Reader {
        scopes: vec![Scope {
            span: program.span,
            parent: 0,
            binds: BTreeSet::new(),
            known: None,
        }],
        at: 0,
        next: Vec::new(),
        references: Vec::new(),
    };
    reader.visit_program(program);
    // Code in a string may name any of them.
    if reader.references.iter().any(|(name, _)| name == "eval") {
        return None;
    }
    let running = reader.running();
    let mut unreached = reader
        .scopes
        .iter()
        .zip(running)
        .filter_map(|(scope, runs)| {
            let known = scope.known.as_ref().filter(|_| !runs)?;
            let around = reader.scopes.get(scope.parent)?;
            let inside = scope.parent != 0 && around.span.start >= owner_start;
            let holds = known.declaration.start <= line.start && line.end <= known.declaration.end;
            (inside && holds).then_some(known)
        });
    let known = unreached.next()?;
    let kind = if known.declared {
        "inner function"
    } else {
        "closure"
    };
    Some(format!("the {kind} `{}`", known.name))
}

struct Reader {
    /// In the order they open, so an outer one comes first.
    scopes: Vec<Scope>,
    /// The scope being read.
    at: usize,
    /// Functions that a declaration around them names.
    next: Vec<(Span, Known)>,
    /// Names used, and the scope of each use.
    references: Vec<(String, usize)>,
}

impl Reader {
    /// Which scopes may run: the file, a function that running code names, and
    /// one without a name in a scope that runs.
    fn running(&self) -> Vec<bool> {
        let uses: Vec<(usize, &str, usize)> = self
            .references
            .iter()
            .map(|(name, at)| (self.binder(name, *at), name.as_str(), *at))
            .collect();
        let mut running: Vec<bool> = self.scopes.iter().map(|_| false).collect();
        loop {
            let runs = |at: usize| running.get(at).copied().unwrap_or(true);
            let next: Vec<bool> = self
                .scopes
                .iter()
                .enumerate()
                .map(|(at, scope)| match &scope.known {
                    _ if at == 0 => true,
                    // Another file may use a function of the top level.
                    Some(known) if scope.parent != 0 => uses.iter().any(|(binder, name, from)| {
                        *binder == scope.parent && *name == known.name && runs(*from)
                    }),
                    _ => runs(scope.parent),
                })
                .collect();
            if next == running {
                return running;
            }
            running = next;
        }
    }

    /// The scope whose `name` a use in the scope `at` means.
    fn binder(&self, name: &str, mut at: usize) -> usize {
        while at != 0 {
            match self.scopes.get(at) {
                Some(scope) if !scope.binds.contains(name) => at = scope.parent,
                _ => break,
            }
        }
        at
    }

    fn bind(&mut self, name: &str) {
        if let Some(scope) = self.scopes.get_mut(self.at) {
            scope.binds.insert(name.to_string());
        }
    }

    fn enter(&mut self, span: Span, read: impl FnOnce(&mut Self)) {
        let known = self.next.iter().find(|(function, _)| *function == span);
        let known = known.map(|(_, known)| known.clone());
        let around = std::mem::replace(&mut self.at, self.scopes.len());
        self.scopes.push(Scope {
            span,
            parent: around,
            binds: BTreeSet::new(),
            known,
        });
        read(self);
        self.at = around;
    }
}

impl<'a> Visit<'a> for Reader {
    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        for declarator in &declaration.declarations {
            let function = declarator
                .init
                .as_ref()
                .map(Expression::without_parentheses);
            let function = match function {
                Some(Expression::ArrowFunctionExpression(arrow)) => arrow.span,
                Some(Expression::FunctionExpression(function)) => function.span,
                _ => continue,
            };
            if let BindingPattern::BindingIdentifier(name) = &declarator.id {
                let alone = declaration.declarations.len() == 1;
                let known = Known {
                    name: name.name.to_string(),
                    declaration: if alone {
                        declaration.span
                    } else {
                        declarator.span()
                    },
                    declared: false,
                };
                self.next.push((function, known));
            }
        }
        walk::walk_variable_declaration(self, declaration);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if function.r#type == FunctionType::FunctionDeclaration
            && let Some(name) = &function.id
        {
            self.bind(name.name.as_str());
            let known = Known {
                name: name.name.to_string(),
                declaration: function.span,
                declared: true,
            };
            self.next.push((function.span, known));
        }
        self.enter(function.span, |reader| {
            walk::walk_function(reader, function, flags);
        });
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.enter(arrow.span, |reader| {
            walk::walk_arrow_function_expression(reader, arrow);
        });
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        self.bind(name.name.as_str());
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.references.push((name.name.to_string(), self.at));
    }
}
