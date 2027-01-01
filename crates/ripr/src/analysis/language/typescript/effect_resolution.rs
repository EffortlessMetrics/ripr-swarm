//! Import identity fences for the Effect interpreter.
//!
//! A package-looking specifier is not proof of package identity: TypeScript
//! paths, workspace packages and runner aliases can replace it. This pass only
//! withholds Effect credit. It never executes a config or resolves a replacement
//! into an Effect implementation. Configuration is read at analysis time, not
//! persisted with source-only facts.

use super::bounded_read::read_config_capped;
use super::owners::extract_imports_for_test_file;
use super::parse::parse_on_worker;
use super::tsconfig::{TsAliasMap, config_file_owns_paths};
use super::types::TypeScriptImport;
use oxc_ast::ast::{Expression, ObjectPropertyKind, PropertyKind, Statement};
use oxc_parser::Parser;
use std::path::{Component, Path, PathBuf};

const MAX_ANCESTORS: usize = 32;
const MAX_CONFIGS: usize = 32;
const MAX_CONFIG_BYTES: u64 = 256 * 1024;
const CONFIG_STEMS: [&str; 3] = ["vitest.config", "vite.config", "vitest.workspace"];
const CONFIG_EXTENSIONS: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EffectResolutionGap {
    pub(crate) reason: &'static str,
    pub(crate) config: Option<PathBuf>,
}

impl EffectResolutionGap {
    fn unknown(config: Option<PathBuf>) -> Self {
        Self {
            reason: "effect_resolution_config_unresolved",
            config,
        }
    }

    fn remapped(config: Option<PathBuf>) -> Self {
        Self {
            reason: "effect_import_remapped",
            config,
        }
    }
}

/// Check one owner or test file before promoting its Effect semantics. Callers
/// must apply this to both files, using each file's own imports. Eager ordinary
/// witnesses that do not use Effect need no such package-identity check.
pub(crate) fn limitation(
    file: &Path,
    imports: &[TypeScriptImport],
    alias_map: Option<&TsAliasMap>,
    root: &Path,
) -> Option<EffectResolutionGap> {
    let specifiers: Vec<&str> = imports
        .iter()
        .map(|import| import.source.as_str())
        .filter(|source| is_effect_source(source))
        .collect();
    if specifiers.is_empty() {
        return None;
    }
    check_resolution(file, &specifiers, alias_map, root).err()
}

fn is_effect_source(source: &str) -> bool {
    source == "effect"
        || source.starts_with("effect/")
        || source == "@effect/vitest"
        || source.starts_with("@effect/vitest/")
}

fn check_resolution(
    file: &Path,
    specifiers: &[&str],
    alias_map: Option<&TsAliasMap>,
    root: &Path,
) -> Result<(), EffectResolutionGap> {
    let workspace_root = root;
    let (root, directories) = checked_directories(file, root)?;
    let roots = ConfigRoots {
        workspace: workspace_root,
        canonical: &root,
    };
    let mut read_count = 0;
    let mut nearest_paths = None;
    // A nearer config owns its own paths; a root mapping must not stand in for
    // a nested package's explicit, unrelated paths map.
    for directory in &directories {
        let mut declaring = Vec::new();
        for name in ["tsconfig.json", "jsconfig.json"] {
            let path = directory.join(name);
            let Some(source) = read_optional_config(roots, &path, &mut read_count)? else {
                continue;
            };
            let value = super::tsconfig::strip_jsonc(&source)
                .ok()
                .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
                .filter(serde_json::Value::is_object)
                .ok_or_else(|| EffectResolutionGap::unknown(Some(path.clone())))?;
            if value
                .get("compilerOptions")
                .and_then(|options| options.get("baseUrl"))
                .is_some_and(|value| !value.is_null())
            {
                // The paths authority does not model baseUrl's fallback lookup
                // for a bare package name; absence of a paths match is not proof.
                return Err(EffectResolutionGap::unknown(Some(path)));
            }
            if config_file_owns_paths(&root, &path) {
                declaring.push(path);
            } else if value.get("extends").is_some() {
                // An unmodeled extends chain may supply paths. Do not turn an
                // unavailable map into a claim that the package is untouched.
                return Err(EffectResolutionGap::unknown(Some(path)));
            }
        }
        if !declaring.is_empty() {
            nearest_paths = Some((directory, declaring));
            break;
        }
    }

    let empty_map = TsAliasMap::workspace_packages_only(
        &root,
        super::workspace_packages::WorkspacePackages::default(),
    );
    let root_map = alias_map.unwrap_or(&empty_map);
    if let Some((directory, declaring)) = nearest_paths {
        let nested;
        let effective = if declaring.iter().all(|path| root_map.models_config(path)) {
            Some(root_map)
        } else {
            nested = root_map.nested_for(directory).ok();
            nested.as_ref()
        };
        if let Some(map) = effective {
            if specifiers
                .iter()
                .any(|source| map.paths_key_matches(source))
            {
                return Err(EffectResolutionGap::remapped(declaring.first().cloned()));
            }
            if map.base_url_in_effect() || map.base_url_absolute() {
                return Err(EffectResolutionGap::unknown(declaring.first().cloned()));
            }
            if let Some(package) = specifiers
                .iter()
                .find_map(|source| map.workspace_package_dir_for(source))
            {
                return Err(EffectResolutionGap::remapped(Some(
                    root.join(package).join("package.json"),
                )));
            }
        } else {
            // `package_config_claims` can prove the local paths keys disjoint,
            // but an unobservable extends chain can still supply baseUrl or
            // other resolution settings. Only an established effective map
            // can justify keeping package identity here.
            return Err(EffectResolutionGap::unknown(declaring.first().cloned()));
        }
    } else if specifiers.iter().any(|source| {
        root_map.paths_key_matches(source)
            || root_map.workspace_package_dir_for(source).is_some()
            || root_map.resolve(source).is_some()
    }) {
        return Err(EffectResolutionGap::remapped(None));
    }

    // A parent runner may govern this package too. Reading every ancestor is
    // conservative when a nearer config overrides it; siblings never govern
    // this importer and are deliberately not scanned.
    for directory in &directories {
        for stem in CONFIG_STEMS {
            for extension in CONFIG_EXTENSIONS {
                let path = directory.join(format!("{stem}.{extension}"));
                let Some(source) = read_optional_config(roots, &path, &mut read_count)? else {
                    continue;
                };
                match runner_aliases(&path, &source) {
                    AliasCheck::Clear => {}
                    AliasCheck::Remapped => {
                        return Err(EffectResolutionGap::remapped(Some(path)));
                    }
                    AliasCheck::Unknown => {
                        return Err(EffectResolutionGap::unknown(Some(path)));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Reject escaping or symlinked importer ancestry before any config read.
fn checked_directories(
    file: &Path,
    root: &Path,
) -> Result<(PathBuf, Vec<PathBuf>), EffectResolutionGap> {
    let relative = if file.is_absolute() {
        file.strip_prefix(root)
            .map_err(|_strip_prefix_error| EffectResolutionGap::unknown(None))?
    } else {
        file
    };
    if relative
        .components()
        .any(|component| !matches!(component, Component::Normal(_) | Component::CurDir))
    {
        return Err(EffectResolutionGap::unknown(None));
    }
    let root = std::fs::canonicalize(root)
        .map_err(|_canonicalize_error| EffectResolutionGap::unknown(None))?;
    let absolute = root.join(relative);
    let mut directory = absolute
        .parent()
        .ok_or_else(|| EffectResolutionGap::unknown(None))?;
    let mut directories = Vec::new();
    loop {
        if !directory.starts_with(&root) || directories.len() >= MAX_ANCESTORS {
            return Err(EffectResolutionGap::unknown(None));
        }
        let metadata = std::fs::symlink_metadata(directory).map_err(|_metadata_error| {
            EffectResolutionGap::unknown(Some(directory.to_path_buf()))
        })?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(EffectResolutionGap::unknown(Some(directory.to_path_buf())));
        }
        directories.push(directory.to_path_buf());
        if directory == root {
            return Ok((root, directories));
        }
        directory = directory
            .parent()
            .ok_or_else(|| EffectResolutionGap::unknown(None))?;
    }
}

/// The workspace root as the caller spelled it, which keys the bounded
/// reader, and its canonical form, under which every checked path lies.
#[derive(Clone, Copy)]
struct ConfigRoots<'a> {
    workspace: &'a Path,
    canonical: &'a Path,
}

fn read_optional_config(
    roots: ConfigRoots<'_>,
    path: &Path,
    read_count: &mut usize,
) -> Result<Option<String>, EffectResolutionGap> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(EffectResolutionGap::unknown(Some(path.to_path_buf()))),
    };
    *read_count += 1;
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.len() > MAX_CONFIG_BYTES
        || *read_count > MAX_CONFIGS
    {
        return Err(EffectResolutionGap::unknown(Some(path.to_path_buf())));
    }
    let relative = path
        .strip_prefix(roots.canonical)
        .map_err(|_prefix_error| EffectResolutionGap::unknown(Some(path.to_path_buf())))?;
    let source = read_config_capped(roots.workspace, &roots.workspace.join(relative))
        .map_err(|_read_error| EffectResolutionGap::unknown(Some(path.to_path_buf())))?;
    if source.len() as u64 > MAX_CONFIG_BYTES {
        return Err(EffectResolutionGap::unknown(Some(path.to_path_buf())));
    }
    Ok(Some(source))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AliasCheck {
    Clear,
    Remapped,
    Unknown,
}

fn runner_aliases(path: &Path, source: &str) -> AliasCheck {
    parse_on_worker(path, source, |file, source, allocator| {
        let parsed = Parser::new(allocator, source, super::source_type_for(file)).parse();
        if !parsed.errors.is_empty() {
            return AliasCheck::Unknown;
        }
        let imports = extract_imports_for_test_file(&parsed.program.body);
        let mut exported = None;
        for statement in &parsed.program.body {
            match statement {
                Statement::ImportDeclaration(_) | Statement::EmptyStatement(_) => {}
                Statement::ExportDefaultDeclaration(export) if exported.is_none() => {
                    exported = export.declaration.as_expression();
                }
                // A config variable, assignment, merge or environment callback
                // can add aliases. Only the inline static export is modeled.
                _ => return AliasCheck::Unknown,
            }
        }
        exported.map_or(AliasCheck::Unknown, |expression| {
            let expression = expression.get_inner_expression();
            let expression = if let Expression::CallExpression(call) = expression {
                if !config_wrapper(&call.callee, &imports) || call.arguments.len() != 1 {
                    return AliasCheck::Unknown;
                }
                let Some(argument) = call.arguments[0].as_expression() else {
                    return AliasCheck::Unknown;
                };
                argument.get_inner_expression()
            } else {
                expression
            };
            config_object(expression, false)
        })
    })
    .unwrap_or(AliasCheck::Unknown)
}

fn config_wrapper(expression: &Expression<'_>, imports: &[TypeScriptImport]) -> bool {
    let (local, member) = match expression.get_inner_expression() {
        Expression::Identifier(identifier) => (identifier.name.as_str(), None),
        Expression::StaticMemberExpression(member) => {
            let Expression::Identifier(identifier) = member.object.get_inner_expression() else {
                return false;
            };
            (
                identifier.name.as_str(),
                Some(member.property.name.as_str()),
            )
        }
        _ => return false,
    };
    imports.iter().any(|import| {
        import.local == local
            && matches!(import.source.as_str(), "vite" | "vitest/config")
            && match member {
                Some(member) => {
                    import.namespace && matches!(member, "defineConfig" | "defineProject")
                }
                None => matches!(
                    import.imported.as_deref(),
                    Some("defineConfig" | "defineProject")
                ),
            }
    })
}

fn config_object(expression: &Expression<'_>, resolving: bool) -> AliasCheck {
    let Expression::ObjectExpression(object) = expression.get_inner_expression() else {
        return AliasCheck::Unknown;
    };
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return AliasCheck::Unknown;
        };
        let Some(key) = property.key.static_name() else {
            return AliasCheck::Unknown;
        };
        if property.computed || property.kind != PropertyKind::Init || property.method {
            return AliasCheck::Unknown;
        }
        let check = match key.as_ref() {
            "alias" => alias_entries(&property.value),
            "resolve" if !resolving => config_object(&property.value, true),
            // Vitest also accepts aliases in its test options.
            "test" if !resolving => config_object(&property.value, false),
            "plugins" if !resolving => match property.value.get_inner_expression() {
                Expression::ArrayExpression(array) if array.elements.is_empty() => {
                    AliasCheck::Clear
                }
                _ => AliasCheck::Unknown,
            },
            "__proto__" => AliasCheck::Unknown,
            "extends" | "projects" if !resolving => AliasCheck::Unknown,
            _ => AliasCheck::Clear,
        };
        if check != AliasCheck::Clear {
            return check;
        }
    }
    AliasCheck::Clear
}

fn alias_entries(expression: &Expression<'_>) -> AliasCheck {
    match expression.get_inner_expression() {
        Expression::ObjectExpression(object) => {
            for property in &object.properties {
                let ObjectPropertyKind::ObjectProperty(property) = property else {
                    return AliasCheck::Unknown;
                };
                let Some(key) = property.key.static_name() else {
                    return AliasCheck::Unknown;
                };
                if property.computed || property.kind != PropertyKind::Init || property.method {
                    return AliasCheck::Unknown;
                }
                if alias_matches_effect(&key) {
                    return AliasCheck::Remapped;
                }
            }
            AliasCheck::Clear
        }
        Expression::ArrayExpression(array) => {
            for entry in &array.elements {
                let Some(Expression::ObjectExpression(object)) =
                    entry.as_expression().map(Expression::get_inner_expression)
                else {
                    return AliasCheck::Unknown;
                };
                let mut find = None;
                for property in &object.properties {
                    let ObjectPropertyKind::ObjectProperty(property) = property else {
                        return AliasCheck::Unknown;
                    };
                    let Some(key) = property.key.static_name() else {
                        return AliasCheck::Unknown;
                    };
                    if property.computed || property.kind != PropertyKind::Init || property.method {
                        return AliasCheck::Unknown;
                    }
                    if key == "find" {
                        if find.is_some() {
                            return AliasCheck::Unknown;
                        }
                        let Expression::StringLiteral(literal) =
                            property.value.get_inner_expression()
                        else {
                            // Regex and dynamic find values are never assumed
                            // disjoint, even when their source looks unrelated.
                            return AliasCheck::Unknown;
                        };
                        find = Some(literal.value.as_str());
                    }
                }
                let Some(find) = find else {
                    return AliasCheck::Unknown;
                };
                if alias_matches_effect(find) {
                    return AliasCheck::Remapped;
                }
            }
            AliasCheck::Clear
        }
        _ => AliasCheck::Unknown,
    }
}

fn alias_matches_effect(key: &str) -> bool {
    is_effect_source(key) || key == "@effect"
}

#[cfg(test)]
mod tests;
