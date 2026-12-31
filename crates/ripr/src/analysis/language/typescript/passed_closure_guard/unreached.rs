//! An inner function of the owner that no running code uses (#22908): one that
//! nothing names, that only calls itself, or that only such functions name.

use std::collections::BTreeSet;

use oxc_ast::ast::{
    ArrowFunctionExpression, BindingIdentifier, BindingPattern, BlockStatement, CatchClause, Class,
    ClassType, Expression, ForInStatement, ForOfStatement, ForStatement, Function, FunctionType,
    IdentifierReference, Program, StaticBlock, SwitchStatement, TSInterfaceDeclaration,
    TSModuleBlock, TSType, TSTypeAliasDeclaration, TSTypeParameterDeclaration, VariableDeclaration,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;

/// A function of the file, or the file itself as the first one.
struct Scope {
    span: Span,
    parent: usize,
    /// The names that mean one thing all over it: its parameters, and what the
    /// statements of its body bind.
    binds: BTreeSet<String>,
    /// The names a block of it binds. Blocks are not told apart, so a use may
    /// mean the one of the block or one further out.
    in_a_block: BTreeSet<String>,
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
            in_a_block: BTreeSet::new(),
            known: None,
        }],
        at: 0,
        blocks: 0,
        types: 0,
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
    /// How many blocks of that scope are open, and how many types. A name in a
    /// type (`(g: number) => void`) binds nothing that runs.
    blocks: usize,
    types: usize,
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
            .flat_map(|(name, at)| {
                let binders = self.binders(name, *at).into_iter();
                binders.map(move |binder| (binder, name.as_str(), *at))
            })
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

    /// The scopes whose `name` a use in the scope `at` may mean.
    fn binders(&self, name: &str, mut at: usize) -> Vec<usize> {
        let mut found = Vec::new();
        while at != 0 {
            let Some(scope) = self.scopes.get(at) else {
                break;
            };
            let certain = scope.binds.contains(name);
            if certain || scope.in_a_block.contains(name) {
                found.push(at);
            }
            if certain {
                return found;
            }
            at = scope.parent;
        }
        found.push(0);
        found
    }

    fn bind(&mut self, name: &str) {
        if self.types > 0 {
            return;
        }
        if let Some(scope) = self.scopes.get_mut(self.at) {
            let names = if self.blocks > 0 {
                &mut scope.in_a_block
            } else {
                &mut scope.binds
            };
            names.insert(name.to_string());
        }
    }

    fn in_a_block(&mut self, read: impl FnOnce(&mut Self)) {
        self.blocks += 1;
        read(self);
        self.blocks -= 1;
    }

    fn in_a_type(&mut self, read: impl FnOnce(&mut Self)) {
        self.types += 1;
        read(self);
        self.types -= 1;
    }

    fn enter(&mut self, span: Span, read: impl FnOnce(&mut Self)) {
        let known = self.next.iter().find(|(function, _)| *function == span);
        let known = known.map(|(_, known)| known.clone());
        let around = std::mem::replace(&mut self.at, self.scopes.len());
        let blocks = std::mem::take(&mut self.blocks);
        self.scopes.push(Scope {
            span,
            parent: around,
            binds: BTreeSet::new(),
            in_a_block: BTreeSet::new(),
            known,
        });
        read(self);
        self.at = around;
        self.blocks = blocks;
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

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        self.in_a_block(|reader| walk::walk_block_statement(reader, block));
    }

    fn visit_for_statement(&mut self, each: &ForStatement<'a>) {
        self.in_a_block(|reader| walk::walk_for_statement(reader, each));
    }

    fn visit_for_in_statement(&mut self, each: &ForInStatement<'a>) {
        self.in_a_block(|reader| walk::walk_for_in_statement(reader, each));
    }

    fn visit_for_of_statement(&mut self, each: &ForOfStatement<'a>) {
        self.in_a_block(|reader| walk::walk_for_of_statement(reader, each));
    }

    fn visit_switch_statement(&mut self, switch: &SwitchStatement<'a>) {
        self.in_a_block(|reader| walk::walk_switch_statement(reader, switch));
    }

    fn visit_catch_clause(&mut self, catch: &CatchClause<'a>) {
        self.in_a_block(|reader| walk::walk_catch_clause(reader, catch));
    }

    fn visit_static_block(&mut self, block: &StaticBlock<'a>) {
        self.in_a_block(|reader| walk::walk_static_block(reader, block));
    }

    fn visit_ts_module_block(&mut self, block: &TSModuleBlock<'a>) {
        self.in_a_block(|reader| walk::walk_ts_module_block(reader, block));
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        // `const k = class g {}` binds `g` inside the class only.
        if class.r#type == ClassType::ClassExpression {
            self.in_a_block(|reader| walk::walk_class(reader, class));
        } else {
            walk::walk_class(self, class);
        }
    }

    fn visit_ts_type(&mut self, written: &TSType<'a>) {
        self.in_a_type(|reader| walk::walk_ts_type(reader, written));
    }

    fn visit_ts_type_parameter_declaration(&mut self, written: &TSTypeParameterDeclaration<'a>) {
        self.in_a_type(|reader| walk::walk_ts_type_parameter_declaration(reader, written));
    }

    fn visit_ts_interface_declaration(&mut self, written: &TSInterfaceDeclaration<'a>) {
        self.in_a_type(|reader| walk::walk_ts_interface_declaration(reader, written));
    }

    fn visit_ts_type_alias_declaration(&mut self, written: &TSTypeAliasDeclaration<'a>) {
        self.in_a_type(|reader| walk::walk_ts_type_alias_declaration(reader, written));
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        self.bind(name.name.as_str());
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.references.push((name.name.to_string(), self.at));
    }
}
