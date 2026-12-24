use super::*;

pub(super) enum RootScan {
    Refuse,
    DeclarationsOnly,
    Inspect,
}

/// Admit the exported config's construction, rather than assuming the first
/// object literal in a merged call is the complete config (#9940). This is a
/// bounded source reader, not execution of arbitrary JavaScript.
pub(super) fn exported_config(text: &str, file_name: &str) -> RootScan {
    use oxc_ast_visit::{Visit, walk};

    fn export_member(object: &Expression<'_>, key: &str) -> bool {
        matches!(object.get_inner_expression(), Expression::Identifier(id)
            if (id.name == "module" && key == "exports") || (id.name == "exports" && key == "default"))
    }

    fn member_key<'e>(expression: &'e Expression<'_>) -> Option<&'e str> {
        match expression.get_inner_expression() {
            Expression::StringLiteral(key) => Some(key.value.as_str()),
            Expression::TemplateLiteral(template) if template.expressions.is_empty() => template
                .quasis
                .first()?
                .value
                .cooked
                .as_ref()
                .map(|key| key.as_str()),
            _ => None,
        }
    }

    fn commonjs(target: &oxc_ast::ast::AssignmentTarget<'_>) -> bool {
        match target {
            oxc_ast::ast::AssignmentTarget::StaticMemberExpression(member) => {
                export_member(&member.object, member.property.name.as_str())
            }
            oxc_ast::ast::AssignmentTarget::ComputedMemberExpression(member) => {
                member_key(&member.expression).is_some_and(|key| export_member(&member.object, key))
            }
            _ => target.get_expression().is_some_and(|expression| {
                match expression.get_inner_expression() {
                    Expression::StaticMemberExpression(member) => {
                        export_member(&member.object, member.property.name.as_str())
                    }
                    Expression::ComputedMemberExpression(member) => member_key(&member.expression)
                        .is_some_and(|key| export_member(&member.object, key)),
                    _ => false,
                }
            }),
        }
    }

    fn override_key(key: &str) -> bool {
        matches!(
            key,
            "update"
                | "projects"
                | "workspace"
                | "root"
                | "snapshotResolver"
                | "resolveSnapshotPath"
                | "snapshotEnvironment"
                | "updateSnapshot"
                | "snapshotFormat"
        )
    }

    fn literal_preset_is_known(value: &Expression<'_>) -> bool {
        matches!(value.get_inner_expression(), Expression::StringLiteral(literal)
            if is_known_non_relocating_preset(literal.value.as_str()))
    }

    fn known_wrapper(program: &oxc_ast::ast::Program<'_>, name: &str) -> bool {
        program.body.iter().any(|statement| {
            let Statement::ImportDeclaration(import) = statement else { return false; };
            matches!(import.source.value.as_str(), "vitest/config" | "vite")
                && import.import_kind != oxc_ast::ast::ImportOrExportKind::Type
                && import.specifiers.iter().flatten().any(|specifier| {
                    matches!(specifier, oxc_ast::ast::ImportDeclarationSpecifier::ImportSpecifier(specifier)
                        if specifier.local.name == name && specifier.imported.name() == "defineConfig"
                        && specifier.import_kind != oxc_ast::ast::ImportOrExportKind::Type)
                })
        })
    }

    fn plain_config(
        expression: &Expression<'_>,
        program: &oxc_ast::ast::Program<'_>,
        bindings: &mut Vec<String>,
        jest: bool,
    ) -> bool {
        match expression.get_inner_expression() {
            Expression::ObjectExpression(object) => object.properties.iter().all(|property| {
                let oxc_ast::ast::ObjectPropertyKind::ObjectProperty(property) = property else {
                    return false;
                };
                let key = property.key.static_name();
                // Only the runner's `test` subsection is another config.
                // Transform maps and other nested data remain opaque values.
                (!property.computed || key.is_some())
                    && (!jest
                        || key.as_deref() != Some("preset")
                        || literal_preset_is_known(&property.value))
                    && (key.as_deref() != Some("test")
                        || plain_config(&property.value, program, bindings, false))
            }),
            Expression::Identifier(id) => plain_binding(id.name.as_str(), program, bindings, jest),
            Expression::CallExpression(call) => {
                matches!(call.callee.get_inner_expression(), Expression::Identifier(id) if known_wrapper(program, id.name.as_str()))
                    && call.arguments.len() == 1
                    && call.arguments[0]
                        .as_expression()
                        .is_some_and(|argument| plain_config(argument, program, bindings, jest))
            }
            _ => false,
        }
    }

    fn plain_binding(
        name: &str,
        program: &oxc_ast::ast::Program<'_>,
        bindings: &mut Vec<String>,
        jest: bool,
    ) -> bool {
        if bindings.iter().any(|seen| seen == name) || bindings.len() >= 32 {
            return false;
        }
        bindings.push(name.to_owned());
        let mut declarations = program.body.iter().filter_map(|statement| match statement {
            Statement::VariableDeclaration(declaration) => Some(declaration.as_ref()),
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(oxc_ast::ast::Declaration::VariableDeclaration(declaration)) => Some(declaration.as_ref()),
                _ => None,
            },
            _ => None,
        }).flat_map(|declaration| declaration.declarations.iter()).filter(|declarator| {
            matches!(&declarator.id, oxc_ast::ast::BindingPattern::BindingIdentifier(binding) if binding.name == name)
        });
        let Some(declaration) = declarations.next() else {
            return false;
        };
        declarations.next().is_none()
            && declaration
                .init
                .as_ref()
                .is_some_and(|initializer| plain_config(initializer, program, bindings, jest))
    }

    fn config_receiver(expression: &Expression<'_>, bindings: &[String]) -> bool {
        match expression.get_inner_expression() {
            Expression::Identifier(id) => bindings.iter().any(|name| name == id.name.as_str()),
            Expression::StaticMemberExpression(member) => {
                export_member(&member.object, member.property.name.as_str())
                    || (member.property.name == "test" && config_receiver(&member.object, bindings))
            }
            Expression::ComputedMemberExpression(member) => member_key(&member.expression)
                .is_some_and(|key| {
                    export_member(&member.object, key)
                        || (key == "test" && config_receiver(&member.object, bindings))
                }),
            _ => false,
        }
    }

    // A later write must not introduce an alias whose earlier mutations
    // were outside the export's admitted identity set.
    fn plain_write(
        expression: &Expression<'_>,
        program: &oxc_ast::ast::Program<'_>,
        bindings: &[String],
    ) -> bool {
        let mut resolved = bindings.to_vec();
        plain_config(expression, program, &mut resolved, false) && resolved.len() == bindings.len()
    }

    #[derive(Default)]
    struct ExportThis(std::collections::HashSet<u32>);

    // Node binds the CommonJS wrapper's this to exports. Arrow functions
    // inherit it, while ordinary functions and class bodies have their own.
    impl<'a> Visit<'a> for ExportThis {
        fn visit_this_expression(&mut self, receiver: &oxc_ast::ast::ThisExpression) {
            self.0.insert(receiver.span.start);
        }

        fn visit_function(
            &mut self,
            _: &oxc_ast::ast::Function<'a>,
            _: oxc_syntax::scope::ScopeFlags,
        ) {
        }

        fn visit_class_body(&mut self, body: &oxc_ast::ast::ClassBody<'a>) {
            // Keys evaluate in the outer scope, unlike methods and initializers.
            for element in &body.body {
                if element.computed()
                    && let Some(key) = element.property_key()
                {
                    self.visit_property_key(key);
                }
            }
        }
    }

    // An assignment through another name can select the same preset. Track
    // only explicit identity between bindings; reading a nested option does
    // not give its object the identity of the exported configuration.
    fn preset_receiver_name<'e>(
        expression: &'e Expression<'_>,
        export_this: &ExportThis,
    ) -> Option<&'e str> {
        match expression.get_inner_expression() {
            Expression::ThisExpression(receiver)
                if export_this.0.contains(&receiver.span.start) =>
            {
                Some("exports")
            }
            Expression::Identifier(id) => Some(id.name.as_str()),
            Expression::StaticMemberExpression(member)
                if export_member(&member.object, member.property.name.as_str()) =>
            {
                Some("module.exports")
            }
            Expression::ComputedMemberExpression(member)
                if member_key(&member.expression)
                    .is_some_and(|key| export_member(&member.object, key)) =>
            {
                Some("module.exports")
            }
            _ => None,
        }
    }

    fn is_module(expression: &Expression<'_>) -> bool {
        matches!(expression.get_inner_expression(), Expression::Identifier(id) if id.name == "module")
    }

    // `const { exports: cfg } = module` binds the exported object. Return the
    // names bound to `exports`, or `None` when the pattern can carry it
    // somewhere this reader does not follow (a rest copy or a computed key).
    fn module_binding_aliases<'p>(
        pattern: &'p oxc_ast::ast::ObjectPattern<'_>,
    ) -> Option<Vec<&'p str>> {
        use oxc_ast::ast::BindingPattern;
        if pattern.rest.is_some() {
            return None;
        }
        let mut names = Vec::new();
        for property in &pattern.properties {
            let key = property.key.static_name()?;
            if key != "exports" {
                continue;
            }
            let binding = match &property.value {
                BindingPattern::AssignmentPattern(default) => &default.left,
                binding => binding,
            };
            match binding {
                BindingPattern::BindingIdentifier(name) => names.push(name.name.as_str()),
                // Nested destructuring reads options out of the export;
                // reading does not give those objects its identity.
                BindingPattern::ObjectPattern(_) | BindingPattern::ArrayPattern(_) => {}
                BindingPattern::AssignmentPattern(_) => return None,
            }
        }
        Some(names)
    }

    // The assignment form, `({ exports: cfg } = module)`. A member
    // destination stores the export on an object this reader does not track.
    fn module_target_aliases<'p>(
        pattern: &'p oxc_ast::ast::ObjectAssignmentTarget<'_>,
    ) -> Option<Vec<&'p str>> {
        use oxc_ast::ast::{
            AssignmentTarget, AssignmentTargetMaybeDefault, AssignmentTargetProperty,
        };
        if pattern.rest.is_some() {
            return None;
        }
        let mut names = Vec::new();
        for property in &pattern.properties {
            let binding = match property {
                AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(property) => {
                    if property.binding.name == "exports" {
                        names.push(property.binding.name.as_str());
                    }
                    continue;
                }
                AssignmentTargetProperty::AssignmentTargetPropertyProperty(property) => {
                    if property.name.static_name()? != "exports" {
                        continue;
                    }
                    match &property.binding {
                        AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(default) => {
                            &default.binding
                        }
                        binding => binding.to_assignment_target(),
                    }
                }
            };
            match binding {
                AssignmentTarget::AssignmentTargetIdentifier(name) => {
                    names.push(name.name.as_str())
                }
                AssignmentTarget::ObjectAssignmentTarget(_)
                | AssignmentTarget::ArrayAssignmentTarget(_) => {}
                _ => return None,
            }
        }
        Some(names)
    }

    #[derive(Default)]
    struct PresetBindings {
        export_this: ExportThis,
        roots: Vec<String>,
        aliases: std::collections::HashMap<String, Vec<String>>,
    }

    impl PresetBindings {
        fn add_alias(&mut self, name: &str, value: &Expression<'_>) {
            if let Some(source) = preset_receiver_name(value, &self.export_this) {
                self.add_named_alias(name, source);
            }
        }

        fn add_named_alias(&mut self, name: &str, source: &str) {
            self.aliases
                .entry(source.to_owned())
                .or_default()
                .push(name.to_owned());
            self.aliases
                .entry(name.to_owned())
                .or_default()
                .push(source.to_owned());
        }

        fn add_root(&mut self, mut value: &Expression<'_>, program: &oxc_ast::ast::Program<'_>) {
            while let Expression::CallExpression(call) = value.get_inner_expression() {
                let Expression::Identifier(id) = call.callee.get_inner_expression() else {
                    return;
                };
                if !known_wrapper(program, id.name.as_str()) || call.arguments.len() != 1 {
                    return;
                }
                let Some(argument) = call.arguments[0].as_expression() else {
                    return;
                };
                value = argument;
            }
            if let Some(name) = preset_receiver_name(value, &self.export_this) {
                self.roots.push(name.to_owned());
            }
        }

        fn resolve(&mut self) -> std::collections::HashSet<String> {
            self.roots
                .extend(["exports".into(), "module.exports".into()]);
            let mut seen = std::collections::HashSet::new();
            while let Some(name) = self.roots.pop() {
                if seen.insert(name.clone()) {
                    self.roots
                        .extend(self.aliases.remove(&name).unwrap_or_default());
                }
            }
            seen
        }
    }

    struct Writes<'p, 'a> {
        program: &'p oxc_ast::ast::Program<'a>,
        bindings: Vec<String>,
        preset_roots: std::collections::HashSet<String>,
        export_this: ExportThis,
        // Spans of preset-root names in positions this reader follows.
        followed: std::collections::HashSet<oxc_span::Span>,
        unread: bool,
    }
    impl Writes<'_, '_> {
        // A preset root may appear as a member receiver, an alias source, a
        // write destination, an export, a wrapper argument, a `typeof`
        // operand or a spread copy. Anywhere else (a returned value, an
        // element, a property value) it reaches a receiver the preset scan
        // cannot name, so the leaf visitors refuse it (#19468).
        fn follow(&mut self, expression: &Expression<'_>) {
            let expression = expression.get_inner_expression();
            if preset_receiver_name(expression, &self.export_this)
                .is_some_and(|name| self.preset_roots.contains(name))
            {
                self.followed.insert(expression.span());
            }
        }

        fn refuse_unfollowed(&mut self, span: oxc_span::Span) {
            self.unread |= !self.followed.contains(&span);
        }

        fn pattern_target_is_unread(
            &self,
            target: &oxc_ast::ast::AssignmentTargetMaybeDefault<'_>,
        ) -> bool {
            match target {
                oxc_ast::ast::AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(
                    default,
                ) => self.target_is_unread(&default.binding, None),
                _ => self.target_is_unread(target.to_assignment_target(), None),
            }
        }

        fn member_target_is_unread(
            &self,
            member: &oxc_ast::ast::MemberExpression<'_>,
            value: Option<&Expression<'_>>,
        ) -> bool {
            use oxc_ast::ast::MemberExpression;
            let (object, key, harmless_key) = match member {
                MemberExpression::StaticMemberExpression(member) => {
                    (&member.object, Some(member.property.name.as_str()), false)
                }
                MemberExpression::ComputedMemberExpression(member) => (
                    &member.object,
                    member_key(&member.expression),
                    matches!(
                        member.expression.get_inner_expression(),
                        Expression::NumericLiteral(_)
                            | Expression::BooleanLiteral(_)
                            | Expression::NullLiteral(_)
                    ),
                ),
                MemberExpression::PrivateFieldExpression(_) => return false,
            };
            if value.is_none() && key.is_some_and(|key| export_member(object, key)) {
                return true;
            }
            // A call result has no name to resolve against the preset roots.
            if !self.preset_roots.is_empty()
                && key == Some("preset")
                && !value.is_some_and(literal_preset_is_known)
                && matches!(
                    object.get_inner_expression(),
                    Expression::CallExpression(_) | Expression::NewExpression(_)
                )
            {
                return true;
            }
            if preset_receiver_name(object, &self.export_this)
                .is_some_and(|name| self.preset_roots.contains(name))
                && key.map_or(!harmless_key, |key| {
                    key == "preset" && !value.is_some_and(literal_preset_is_known)
                })
            {
                return true;
            }
            config_receiver(object, &self.bindings)
                && key.map_or(!harmless_key, |key| {
                    override_key(key)
                        || (key == "test"
                            && !value.is_some_and(|value| {
                                plain_write(value, self.program, &self.bindings)
                            }))
                })
        }

        fn target_is_unread(
            &self,
            target: &oxc_ast::ast::AssignmentTarget<'_>,
            value: Option<&Expression<'_>>,
        ) -> bool {
            use oxc_ast::ast::{AssignmentTarget, AssignmentTargetProperty};
            match target {
                AssignmentTarget::AssignmentTargetIdentifier(id) => {
                    self.bindings.iter().any(|name| name == id.name.as_str())
                }
                AssignmentTarget::ComputedMemberExpression(_)
                | AssignmentTarget::StaticMemberExpression(_)
                | AssignmentTarget::PrivateFieldExpression(_) => {
                    self.member_target_is_unread(target.to_member_expression(), value)
                }
                // Pattern values cannot be inferred from the whole RHS or a
                // default: extraction may select another value. Inspect every
                // nested destination, including shorthand, defaults and rest.
                AssignmentTarget::ArrayAssignmentTarget(array) => {
                    array
                        .elements
                        .iter()
                        .flatten()
                        .any(|target| self.pattern_target_is_unread(target))
                        || array
                            .rest
                            .as_ref()
                            .is_some_and(|rest| self.target_is_unread(&rest.target, None))
                }
                AssignmentTarget::ObjectAssignmentTarget(object) => {
                    object.properties.iter().any(|property| match property {
                        AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(property) => {
                            self.bindings
                                .iter()
                                .any(|name| name == property.binding.name.as_str())
                        }
                        AssignmentTargetProperty::AssignmentTargetPropertyProperty(property) => {
                            self.pattern_target_is_unread(&property.binding)
                        }
                    }) || object
                        .rest
                        .as_ref()
                        .is_some_and(|rest| self.target_is_unread(&rest.target, None))
                }
                _ => target.get_expression().is_some_and(|expression| {
                    // TypeScript assertions/non-null wrappers preserve the
                    // destination; reads within it remain ordinary expressions.
                    let expression = expression.get_inner_expression();
                    match expression {
                        Expression::Identifier(id) => {
                            self.bindings.iter().any(|name| name == id.name.as_str())
                        }
                        _ => expression
                            .as_member_expression()
                            .is_some_and(|member| self.member_target_is_unread(member, value)),
                    }
                }),
            }
        }
    }
    impl<'a> Visit<'a> for Writes<'_, 'a> {
        fn visit_assignment_expression(
            &mut self,
            assignment: &oxc_ast::ast::AssignmentExpression<'a>,
        ) {
            use oxc_ast::ast::AssignmentTarget;
            let assign = assignment.operator == oxc_syntax::operator::AssignmentOperator::Assign;
            self.unread |=
                self.target_is_unread(&assignment.left, assign.then_some(&assignment.right));
            // An alias, an export or a destructuring read. The interop
            // spelling `module.exports.default = config` re-exports the same
            // object; storing the root on any other member is not followed.
            let interop_default = assignment
                .left
                .as_member_expression()
                .is_some_and(|member| {
                    member.static_property_name() == Some("default")
                        && preset_receiver_name(member.object(), &self.export_this)
                            .is_some_and(|name| self.preset_roots.contains(name))
                });
            if assign
                && (interop_default
                    || commonjs(&assignment.left)
                    || matches!(
                        assignment.left,
                        AssignmentTarget::AssignmentTargetIdentifier(_)
                            | AssignmentTarget::ObjectAssignmentTarget(_)
                            | AssignmentTarget::ArrayAssignmentTarget(_)
                    ))
            {
                self.follow(&assignment.right);
            }
            walk::walk_assignment_expression(self, assignment);
        }
        fn visit_simple_assignment_target(
            &mut self,
            target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
        ) {
            use oxc_ast::ast::SimpleAssignmentTarget;
            match target {
                SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                    self.followed.insert(id.span);
                }
                _ => {
                    // A TypeScript assertion wraps the same destination.
                    let span = target
                        .as_member_expression()
                        .map(|member| member.span())
                        .or_else(|| {
                            target
                                .get_expression()
                                .map(|expression| expression.get_inner_expression().span())
                        });
                    self.followed.extend(span);
                }
            }
            walk::walk_simple_assignment_target(self, target);
        }
        fn visit_assignment_target_property_identifier(
            &mut self,
            property: &oxc_ast::ast::AssignmentTargetPropertyIdentifier<'a>,
        ) {
            self.followed.insert(property.binding.span);
            if let Some(init) = &property.init {
                self.follow(init);
            }
            walk::walk_assignment_target_property_identifier(self, property);
        }
        // A default that lands on a plain name is an alias the export scan records.
        fn visit_assignment_target_with_default(
            &mut self,
            target: &oxc_ast::ast::AssignmentTargetWithDefault<'a>,
        ) {
            if matches!(
                target.binding,
                oxc_ast::ast::AssignmentTarget::AssignmentTargetIdentifier(_)
            ) {
                self.follow(&target.init);
            }
            walk::walk_assignment_target_with_default(self, target);
        }
        fn visit_assignment_pattern(&mut self, pattern: &oxc_ast::ast::AssignmentPattern<'a>) {
            if matches!(
                pattern.left,
                oxc_ast::ast::BindingPattern::BindingIdentifier(_)
            ) {
                self.follow(&pattern.right);
            }
            walk::walk_assignment_pattern(self, pattern);
        }
        fn visit_variable_declarator(&mut self, decl: &oxc_ast::ast::VariableDeclarator<'a>) {
            if let Some(init) = &decl.init {
                self.follow(init);
            }
            walk::walk_variable_declarator(self, decl);
        }
        fn visit_member_expression(&mut self, member: &oxc_ast::ast::MemberExpression<'a>) {
            use oxc_ast::ast::MemberExpression;
            self.follow(member.object());
            let key = match member {
                MemberExpression::StaticMemberExpression(member) => {
                    Some(member.property.name.as_str())
                }
                MemberExpression::ComputedMemberExpression(member) => {
                    member_key(&member.expression)
                }
                MemberExpression::PrivateFieldExpression(_) => None,
            };
            if !self.preset_roots.is_empty()
                && key.is_some_and(|key| export_member(member.object(), key))
            {
                self.refuse_unfollowed(member.span());
            }
            walk::walk_member_expression(self, member);
        }
        fn visit_identifier_reference(
            &mut self,
            reference: &oxc_ast::ast::IdentifierReference<'a>,
        ) {
            if self.preset_roots.contains(reference.name.as_str()) {
                self.refuse_unfollowed(reference.span);
            }
        }
        fn visit_this_expression(&mut self, receiver: &oxc_ast::ast::ThisExpression) {
            if !self.preset_roots.is_empty() && self.export_this.0.contains(&receiver.span.start) {
                self.refuse_unfollowed(receiver.span);
            }
        }
        fn visit_unary_expression(&mut self, unary: &oxc_ast::ast::UnaryExpression<'a>) {
            if unary.operator == oxc_syntax::operator::UnaryOperator::Typeof {
                self.follow(&unary.argument);
            }
            walk::walk_unary_expression(self, unary);
        }
        // Iteration reads keys or elements, not the object itself.
        fn visit_for_in_statement(&mut self, statement: &oxc_ast::ast::ForInStatement<'a>) {
            self.follow(&statement.right);
            walk::walk_for_in_statement(self, statement);
        }
        fn visit_for_of_statement(&mut self, statement: &oxc_ast::ast::ForOfStatement<'a>) {
            self.follow(&statement.right);
            walk::walk_for_of_statement(self, statement);
        }
        fn visit_spread_element(&mut self, spread: &oxc_ast::ast::SpreadElement<'a>) {
            self.follow(&spread.argument);
            walk::walk_spread_element(self, spread);
        }
        fn visit_export_default_declaration(
            &mut self,
            export: &oxc_ast::ast::ExportDefaultDeclaration<'a>,
        ) {
            if let Some(expression) = export.declaration.as_expression() {
                self.follow(expression);
            }
            walk::walk_export_default_declaration(self, export);
        }
        fn visit_ts_export_assignment(&mut self, export: &oxc_ast::ast::TSExportAssignment<'a>) {
            self.follow(&export.expression);
            walk::walk_ts_export_assignment(self, export);
        }
        fn visit_export_specifier(&mut self, specifier: &oxc_ast::ast::ExportSpecifier<'a>) {
            self.followed.insert(specifier.local.span());
            walk::walk_export_specifier(self, specifier);
        }
        fn visit_for_statement_left(&mut self, left: &oxc_ast::ast::ForStatementLeft<'a>) {
            if let Some(target) = left.as_assignment_target() {
                self.unread |= self.target_is_unread(target, None);
            }
            walk::walk_for_statement_left(self, left);
        }
        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            let wrapper = matches!(call.callee.get_inner_expression(), Expression::Identifier(id) if known_wrapper(self.program, id.name.as_str()));
            if !wrapper
                && call
                    .arguments
                    .iter()
                    .filter_map(|argument| argument.as_expression())
                    .any(|argument| {
                        config_receiver(argument, &self.bindings)
                            || preset_receiver_name(argument, &self.export_this)
                                .is_some_and(|name| self.preset_roots.contains(name))
                    })
            {
                self.unread = true;
            }
            if wrapper {
                for argument in call
                    .arguments
                    .iter()
                    .filter_map(|argument| argument.as_expression())
                {
                    self.follow(argument);
                }
            }
            // Direct eval, parenthesized or not, runs its string with the caller's bindings and
            // receiver, so it can write a preset this reader never sees.
            if !self.preset_roots.is_empty()
                && matches!(call.callee.get_inner_expression(), Expression::Identifier(id) if id.name == "eval")
            {
                self.unread = true;
            }
            walk::walk_call_expression(self, call);
        }
    }
    let jest = file_name.split(['.', '-', '_']).any(|part| part == "jest");
    let can_bind_exports = jest && !file_name.ends_with(".mjs") && !file_name.ends_with(".mts");
    // Runner JSON configs have no exported expression to follow.
    if text.trim_start().starts_with('{')
        && let Ok(serde_json::Value::Object(config)) = serde_json::from_str(text)
    {
        return if jest && json_preset_is_unread(config.get("preset")) {
            RootScan::Refuse
        } else {
            RootScan::Inspect
        };
    }
    super::super::parse::parse_on_worker(
        Path::new("runner.config.ts"),
        text,
        move |_, source, allocator| {
            let parsed = Parser::new(allocator, source, SourceType::ts()).parse();
            if !parsed.errors.is_empty() {
                return RootScan::Refuse;
            }
            struct Exports<'p, 'a> {
                program: &'p oxc_ast::ast::Program<'a>,
                bindings: Vec<String>,
                jest: bool,
                presets: PresetBindings,
                // Every read of the CommonJS `module` object must be one this
                // reader follows; any other use can carry `module.exports`
                // to an alias the preset scan never sees.
                module_refs: usize,
                module_accounted: usize,
                unread: bool,
            }
            impl Exports<'_, '_> {
                fn add_module_aliases(&mut self, names: Option<Vec<&str>>) {
                    if let Some(names) = names {
                        self.module_accounted += 1;
                        for name in names {
                            self.presets
                                .add_named_alias(name, "module.exports");
                        }
                    }
                }
            }
            impl<'a> Visit<'a> for Exports<'_, 'a> {
                fn visit_variable_declarator(
                    &mut self,
                    decl: &oxc_ast::ast::VariableDeclarator<'a>,
                ) {
                    if self.jest
                        && let (oxc_ast::ast::BindingPattern::BindingIdentifier(name), Some(value)) =
                            (&decl.id, &decl.init)
                    {
                        self.presets.add_alias(name.name.as_str(), value);
                    }
                    if self.jest
                        && let (oxc_ast::ast::BindingPattern::ObjectPattern(pattern), Some(value)) =
                            (&decl.id, &decl.init)
                        && is_module(value)
                    {
                        self.add_module_aliases(module_binding_aliases(pattern));
                    }
                    walk::walk_variable_declarator(self, decl);
                }
                fn visit_assignment_expression(
                    &mut self,
                    assignment: &oxc_ast::ast::AssignmentExpression<'a>,
                ) {
                    if self.jest && assignment.operator == oxc_ast::ast::AssignmentOperator::Assign
                        && let oxc_ast::ast::AssignmentTarget::AssignmentTargetIdentifier(name) = &assignment.left
                    {
                        self.presets.add_alias(name.name.as_str(), &assignment.right);
                    }
                    if self.jest
                        && assignment.operator == oxc_ast::ast::AssignmentOperator::Assign
                        && let oxc_ast::ast::AssignmentTarget::ObjectAssignmentTarget(pattern) =
                            &assignment.left
                        && is_module(&assignment.right)
                    {
                        self.add_module_aliases(module_target_aliases(pattern));
                    }
                    if commonjs(&assignment.left) {
                        if self.jest {
                            self.presets.add_root(&assignment.right, self.program);
                        }
                        self.unread |= !plain_config(
                            &assignment.right,
                            self.program,
                            &mut self.bindings,
                            self.jest,
                        );
                    }
                    walk::walk_assignment_expression(self, assignment);
                }
                // A destructuring default binds its value to the name when
                // the source lacks the key, so it aliases like an initializer.
                fn visit_assignment_target_property_identifier(
                    &mut self,
                    property: &oxc_ast::ast::AssignmentTargetPropertyIdentifier<'a>,
                ) {
                    if self.jest
                        && let Some(init) = &property.init
                    {
                        self.presets.add_alias(property.binding.name.as_str(), init);
                    }
                    walk::walk_assignment_target_property_identifier(self, property);
                }
                fn visit_assignment_target_with_default(
                    &mut self,
                    target: &oxc_ast::ast::AssignmentTargetWithDefault<'a>,
                ) {
                    if self.jest
                        && let oxc_ast::ast::AssignmentTarget::AssignmentTargetIdentifier(name) =
                            &target.binding
                    {
                        self.presets.add_alias(name.name.as_str(), &target.init);
                    }
                    walk::walk_assignment_target_with_default(self, target);
                }
                fn visit_assignment_pattern(
                    &mut self,
                    pattern: &oxc_ast::ast::AssignmentPattern<'a>,
                ) {
                    if self.jest
                        && let oxc_ast::ast::BindingPattern::BindingIdentifier(name) = &pattern.left
                    {
                        self.presets.add_alias(name.name.as_str(), &pattern.right);
                    }
                    walk::walk_assignment_pattern(self, pattern);
                }
                fn visit_identifier_reference(
                    &mut self,
                    reference: &oxc_ast::ast::IdentifierReference<'a>,
                ) {
                    if self.jest && reference.name == "module" {
                        self.module_refs += 1;
                    }
                }
                fn visit_member_expression(
                    &mut self,
                    member: &oxc_ast::ast::MemberExpression<'a>,
                ) {
                    if self.jest && is_module(member.object()) {
                        self.module_accounted += 1;
                    }
                    walk::walk_member_expression(self, member);
                }
                fn visit_unary_expression(
                    &mut self,
                    unary: &oxc_ast::ast::UnaryExpression<'a>,
                ) {
                    if self.jest
                        && unary.operator == oxc_syntax::operator::UnaryOperator::Typeof
                        && is_module(&unary.argument)
                    {
                        self.module_accounted += 1;
                    }
                    walk::walk_unary_expression(self, unary);
                }
                fn visit_export_default_declaration(
                    &mut self,
                    export: &oxc_ast::ast::ExportDefaultDeclaration<'a>,
                ) {
                    self.unread |= export.declaration.as_expression().is_none_or(|expression| {
                        if self.jest {
                            self.presets.add_root(expression, self.program);
                        }
                        !plain_config(expression, self.program, &mut self.bindings, self.jest)
                    });
                    walk::walk_export_default_declaration(self, export);
                }
                fn visit_ts_export_assignment(
                    &mut self,
                    export: &oxc_ast::ast::TSExportAssignment<'a>,
                ) {
                    if self.jest {
                        self.presets.add_root(&export.expression, self.program);
                    }
                    self.unread |= !plain_config(
                        &export.expression,
                        self.program,
                        &mut self.bindings,
                        self.jest,
                    );
                    walk::walk_ts_export_assignment(self, export);
                }
                fn visit_export_named_declaration(
                    &mut self,
                    export: &oxc_ast::ast::ExportNamedDeclaration<'a>,
                ) {
                    for specifier in &export.specifiers {
                        if specifier.exported.name() == "default" {
                            if self.jest {
                                self.presets.roots.push(specifier.local.name().as_str().to_owned());
                            }
                            self.unread |= export.source.is_some()
                                || !plain_binding(
                                    specifier.local.name().as_str(),
                                    self.program,
                                    &mut self.bindings,
                                    self.jest,
                                );
                        }
                    }
                    walk::walk_export_named_declaration(self, export);
                }
            }
            let mut exports = Exports {
                presets: PresetBindings::default(),
                program: &parsed.program,
                jest,
                bindings: Vec::new(),
                module_refs: 0,
                module_accounted: 0,
                unread: false,
            };
            if can_bind_exports && source.contains("this") && !parsed.module_record.has_module_syntax {
                exports.presets.export_this.visit_program(&parsed.program);
            }
            exports.visit_program(&parsed.program);
            if exports.unread || exports.module_refs > exports.module_accounted {
                return RootScan::Refuse;
            }
            let mut writes = Writes {
                program: &parsed.program,
                preset_roots: if jest {
                    exports.presets.resolve()
                } else {
                    Default::default()
                },
                export_this: exports.presets.export_this,
                followed: Default::default(),
                bindings: exports.bindings,
                unread: false,
            };
            writes.visit_program(&parsed.program);
            if writes.unread {
                return RootScan::Refuse;
            }
            // A CommonJS module that only declares functions leaves its initial
            // exports object untouched. Any call, assignment or export must
            // still pass the conservative root scan, including config factories.
            if can_bind_exports
                && !parsed.module_record.has_module_syntax
                && !parsed.program.body.is_empty()
                && parsed.program.body.iter().all(|statement| {
                    matches!(statement, Statement::FunctionDeclaration(_) | Statement::EmptyStatement(_))
                })
            {
                return RootScan::DeclarationsOnly;
            }
            RootScan::Inspect
        },
    )
    .unwrap_or(RootScan::Refuse)
}
