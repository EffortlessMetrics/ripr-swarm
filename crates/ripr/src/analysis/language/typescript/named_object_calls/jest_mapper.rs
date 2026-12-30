use super::*;

/// Only an exact literal Jest mapper can identify a package subpath here.
/// The mapping supplies a possible source for an advisory, never runtime proof.
pub(super) fn jest_targets(sources: &HashMap<PathBuf, String>) -> BTreeMap<String, String> {
    let file = Path::new("jest.config.js");
    let Some(source) = sources.get(file) else {
        return BTreeMap::new();
    };
    parse_on_worker(file, source, |file, source, allocator| {
        let tree = Parser::new(allocator, source, source_type_for(file)).parse();
        if !tree.errors.is_empty() {
            return None;
        }
        let mut exports = tree.program.body.iter().filter_map(|stmt| {
            if let Statement::ExportDefaultDeclaration(export) = stmt {
                export.declaration.as_expression()
            } else {
                None
            }
        });
        let (Some(expr), None) = (exports.next(), exports.next()) else {
            return None;
        };
        let object = match expr {
            Expression::ObjectExpression(obj) if tree.program.body.len() == 1 => obj,
            // An extra statement or initializer could change the mapping before
            // export. Only the declaration and its default export are needed.
            Expression::Identifier(id) if tree.program.body.len() == 2 => {
                tree.program.body.iter().find_map(|stmt| {
                    let Statement::VariableDeclaration(vars) = stmt else {
                        return None;
                    };
                    if vars.kind != VariableDeclarationKind::Const || vars.declarations.len() != 1 {
                        return None;
                    }
                    vars.declarations.iter().find_map(|v| {
                        if let BindingPattern::BindingIdentifier(local) = &v.id
                            && local.name == id.name
                            && let Some(Expression::ObjectExpression(obj)) = &v.init
                        {
                            Some(obj)
                        } else {
                            None
                        }
                    })
                })?
            }
            _ => return None,
        };
        let mut targets = BTreeMap::new();
        let mut mapped = false;
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(prop) = property else {
                return None;
            };
            if prop.computed || prop.kind != PropertyKind::Init {
                return None;
            }
            let name = prop.key.static_name();
            if matches!(name.as_deref(), Some("rootDir" | "projects" | "preset")) {
                return None;
            }
            if name.as_deref() != Some("moduleNameMapper") {
                continue;
            }
            if mapped {
                return None;
            }
            mapped = true;
            let Expression::ObjectExpression(map) = &prop.value else {
                return None;
            };
            for property in &map.properties {
                let ObjectPropertyKind::ObjectProperty(rule) = property else {
                    return None;
                };
                if rule.computed || rule.kind != PropertyKind::Init {
                    return None;
                }
                let (PropertyKey::StringLiteral(pattern), Expression::StringLiteral(target)) =
                    (&rule.key, &rule.value)
                else {
                    return None;
                };
                let specifier = pattern.value.strip_prefix('^')?.strip_suffix('$')?;
                if !specifier
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '@'))
                {
                    return None;
                }
                let path = Path::new(target.value.strip_prefix("<rootDir>/")?);
                if path
                    .components()
                    .any(|p| !matches!(p, std::path::Component::Normal(_)))
                {
                    return None;
                }
                if targets
                    .insert(specifier.to_string(), normalized_module_path(path))
                    .is_some()
                {
                    return None;
                }
            }
        }
        Some(targets)
    })
    .ok()
    .flatten()
    .unwrap_or_default()
}
