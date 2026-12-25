//! Module aliases a test runner's config points at another file (#20821).
//!
//! ```ts
//! // packages/b/vitest.config.ts
//! export default { resolve: { alias: { '@scope/a': './test/stub-a.ts' } } };
//! // packages/b/package.json
//! // "jest": { "moduleNameMapper": { "^@scope/a$": "<rootDir>/test/stub-a.ts" } }
//! ```
//!
//! Every test the config governs then imports the stub under the real
//! module's name. The relation resolves that name through `tsconfig` `paths`
//! or the workspace package, so it credited the module the test never loads.
//! This pass records such an alias as an inherited mock of the specifier, the
//! same fact a `vi.mock('@scope/a', ...)` in a setup file leaves
//! (`setup_file_mocks`).
//!
//! An alias onto the package's own source is the usual monorepo setup and
//! must keep its credit, so a mock is recorded only on positive evidence:
//!
//! - the test file imports the specifier, and it resolves to a workspace
//!   module;
//! - the first alias of the config that matches the specifier has a readable
//!   target that names an existing workspace file;
//! - that file is not the resolved module, does not load it through a
//!   relative import, and does not belong to the package the specifier names.
//!
//! Read: `alias` (an object, or `{ find, replacement }` entries) and
//! `moduleNameMapper`, at any depth of the runner configs `setup_file_mocks`
//! reads. A key is a literal or a regular expression made of literal text and
//! at most one `(.*)` / `(.+)` group. Any other key or target (a variable, a
//! spread, `pathsToModuleNameMapper(...)`) is not evidence of a stub.

use super::parse::parse_on_worker;
use super::paths::normalized_path;
use super::related_tests::{
    normalized_relative_import_module, package_root_for_file_path,
    strip_typescript_module_extension,
};
use super::setup_file_mocks::{
    ConfigPath, ROOT_KEYS, config_path, dir_contains, is_runner_config_source, join_normalized,
    literal_text, parent_dir, resolve_module_file, runner_json_configs, setup_file_facts,
};
use super::source_type_for;
use super::tsconfig::TsAliasMap;
use super::types::{Shared, TypeScriptMockRegistration, TypeScriptTest};
use oxc_ast::ast::{Expression, ObjectExpression, ObjectProperty, ObjectPropertyKind};
use oxc_parser::Parser;
use oxc_span::GetSpan;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const ALIAS_KEY: &str = "alias";
const MAPPER_KEY: &str = "moduleNameMapper";
const KEYS: [&str; 2] = [ALIAS_KEY, MAPPER_KEY];

/// What an alias key matches.
#[derive(Clone, Debug, PartialEq, Eq)]
enum AliasPattern {
    /// A Vite string key: the specifier itself, or a prefix ending at `/`.
    Prefix(String),
    /// A regular expression of literal text around at most one group.
    Regex {
        anchored_start: bool,
        before: String,
        /// Text after the group; `None` when the expression has no group.
        after_group: Option<String>,
        anchored_end: bool,
    },
}

/// One alias, with the spelled target paths in lookup order.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RunnerAlias {
    pattern: AliasPattern,
    targets: Vec<String>,
    /// 1-indexed line of the entry; `0` when the config is JSON.
    line: usize,
}

/// The aliases of one config file.
struct RunnerConfig {
    dir: String,
    file: PathBuf,
    aliases: Vec<RunnerAlias>,
    roots: Vec<String>,
}

/// Add an inherited mock to every test whose file imports a workspace module
/// that a governing runner config replaces with another file.
/// `local_mock_counts` keeps the number of mocks the test file itself holds.
pub(crate) fn apply_runner_alias_stubs(
    root: &Path,
    workspace_files: &[PathBuf],
    sources: &HashMap<PathBuf, String>,
    alias_map: Option<&TsAliasMap>,
    tests: &mut [TypeScriptTest],
    local_mock_counts: &mut HashMap<PathBuf, usize>,
) {
    if tests.is_empty() {
        return;
    }
    let configs = runner_configs(root, workspace_files, sources, tests);
    if configs.is_empty() {
        return;
    }
    let by_normalized: HashMap<String, &String> = sources
        .iter()
        .map(|(path, source)| (normalized_path(path), source))
        .collect();
    // Tests of one file are contiguous and share one list.
    for same_file in tests.chunk_by_mut(|left, right| left.file == right.file) {
        let Some(first) = same_file.first() else {
            continue;
        };
        let test_file = normalized_path(&first.file);
        let mut merged: Vec<TypeScriptMockRegistration> = first.mocks_in_file.to_vec();
        let before = merged.len();
        for import in &first.imports_in_file {
            let specifier = import.source.as_str();
            if merged.iter().any(|mock| mock.specifier() == specifier) {
                continue;
            }
            let stub = configs
                .iter()
                .filter(|config| dir_contains(&config.dir, &test_file))
                .filter_map(|config| {
                    let alias = config
                        .aliases
                        .iter()
                        .find(|alias| alias.pattern.matched(specifier).is_some())?;
                    Some((config, alias))
                })
                .find(|(config, alias)| {
                    normalized_relative_import_module(&first.file, specifier, alias_map, Some(root))
                        .is_some_and(|module| {
                            names_a_stub(root, &by_normalized, config, alias, specifier, &module)
                        })
                });
            if let Some((config, alias)) = stub {
                merged.push(TypeScriptMockRegistration::new(
                    specifier,
                    config.file.clone(),
                    alias.line,
                ));
            }
        }
        if merged.len() == before {
            continue;
        }
        local_mock_counts
            .entry(first.file.clone())
            .or_insert(before);
        let shared: Shared<TypeScriptMockRegistration> = merged.into();
        for test in same_file {
            test.mocks_in_file = shared.clone();
        }
    }
}

/// Whether `alias` sends `specifier` to an existing workspace file that is
/// not `module`, the module the specifier otherwise resolves to.
fn names_a_stub(
    root: &Path,
    sources: &HashMap<String, &String>,
    config: &RunnerConfig,
    alias: &RunnerAlias,
    specifier: &str,
    module: &str,
) -> bool {
    let mut bases = vec![config.dir.clone()];
    for literal in &config.roots {
        bases.extend(workspace_path(root, &config.dir, literal));
    }
    let mut replaced = false;
    for target in &alias.targets {
        let Some(target) = alias.pattern.substituted(specifier, target) else {
            continue;
        };
        for base in &bases {
            let Some(file) = workspace_path(root, base, &target)
                .and_then(|path| resolve_module_file(root, sources, &path))
            else {
                continue;
            };
            if is_the_module(root, sources, &file, specifier, module) {
                return false;
            }
            replaced = true;
        }
    }
    replaced
}

/// The workspace-relative path a config literal names from `base`.
fn workspace_path(root: &Path, base: &str, literal: &str) -> Option<String> {
    match config_path(root, literal) {
        ConfigPath::Relative(literal) => join_normalized(base, literal),
        ConfigPath::Workspace(path) => join_normalized("", &path),
        ConfigPath::Outside => None,
    }
}

/// Whether `file` stands for the real module: it is `module`, it loads
/// `module` (an entry that re-exports it), or it belongs to the package
/// `specifier` names.
fn is_the_module(
    root: &Path,
    sources: &HashMap<String, &String>,
    file: &str,
    specifier: &str,
    module: &str,
) -> bool {
    if strip_typescript_module_extension(file) == module {
        return true;
    }
    let loads_module = setup_file_facts(root, sources, file).is_some_and(|(_, loads)| {
        loads.iter().any(|load| {
            join_normalized(parent_dir(file), load)
                .and_then(|path| resolve_module_file(root, sources, &path))
                .is_some_and(|loaded| strip_typescript_module_extension(&loaded) == module)
        })
    });
    loads_module
        || package_root_for_file_path(Path::new(file), root)
            .and_then(|dir| {
                super::bounded_read::read_config_capped(root, &root.join(dir).join("package.json"))
                    .ok()
            })
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|manifest| manifest.get("name")?.as_str().map(str::to_string))
            .is_some_and(|name| {
                specifier
                    .strip_prefix(name.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
}

/// Every runner config of the workspace that declares a readable alias.
fn runner_configs(
    root: &Path,
    workspace_files: &[PathBuf],
    sources: &HashMap<PathBuf, String>,
    tests: &[TypeScriptTest],
) -> Vec<RunnerConfig> {
    let mut configs = Vec::new();
    for file in workspace_files {
        if !is_runner_config_source(file) {
            continue;
        }
        let Some(source) = sources
            .get(file)
            .filter(|source| KEYS.iter().any(|key| source.contains(key)))
        else {
            continue;
        };
        let read = parse_on_worker(file, source, |file, source, allocator| {
            use oxc_ast_visit::Visit;
            let ret = Parser::new(allocator, source, source_type_for(file)).parse();
            if !ret.errors.is_empty() {
                return None;
            }
            let mut reader = AliasReader {
                source,
                aliases: Vec::new(),
                roots: Vec::new(),
            };
            reader.visit_program(&ret.program);
            Some((reader.aliases, reader.roots))
        });
        if let Ok(Some((aliases, roots))) = read {
            configs.push(RunnerConfig {
                dir: parent_dir(&normalized_path(file)).to_string(),
                file: file.clone(),
                aliases,
                roots,
            });
        }
    }
    for (dir, file, value) in runner_json_configs(root, tests, &[MAPPER_KEY]) {
        let mut aliases = Vec::new();
        let mut roots = Vec::new();
        json_aliases(&value, &mut aliases, &mut roots);
        // The JSON reader does not keep key order; a key without a group is
        // the specific one a config lists before its catch-all.
        aliases.sort_by_key(|alias| alias.pattern.has_group());
        configs.push(RunnerConfig {
            dir,
            file,
            aliases,
            roots,
        });
    }
    configs.retain(|config| !config.aliases.is_empty());
    configs
}

fn json_aliases(
    value: &serde_json::Value,
    aliases: &mut Vec<RunnerAlias>,
    roots: &mut Vec<String>,
) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                if key == MAPPER_KEY {
                    for (find, target) in value.as_object().into_iter().flatten() {
                        let targets: Vec<String> = match target {
                            serde_json::Value::String(target) => vec![target.clone()],
                            serde_json::Value::Array(items) => items
                                .iter()
                                .filter_map(|item| item.as_str().map(str::to_string))
                                .collect(),
                            _ => Vec::new(),
                        };
                        if let Some(pattern) = AliasPattern::regex(find) {
                            aliases.push(RunnerAlias {
                                pattern,
                                targets,
                                line: 0,
                            });
                        }
                    }
                } else if ROOT_KEYS.contains(&key.as_str()) {
                    roots.extend(value.as_str().map(str::to_string));
                } else {
                    json_aliases(value, aliases, roots);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                json_aliases(item, aliases, roots);
            }
        }
        _ => {}
    }
}

impl AliasPattern {
    fn has_group(&self) -> bool {
        matches!(
            self,
            Self::Regex {
                after_group: Some(_),
                ..
            }
        )
    }

    /// The pattern a regular-expression source spells, or `None` when it uses
    /// anything beyond anchors, escapes and one `(.*)` / `(.+)` group.
    fn regex(source: &str) -> Option<Self> {
        let (anchored_start, rest) = match source.strip_prefix('^') {
            Some(rest) => (true, rest),
            None => (false, source),
        };
        let (anchored_end, rest) = match rest.strip_suffix('$') {
            Some(rest) if !rest.ends_with('\\') => (true, rest),
            _ => (false, rest),
        };
        let group = ["(.*)", "(.+)"]
            .iter()
            .find_map(|group| rest.split_once(group));
        let (before, after_group) = match group {
            Some((before, after)) => (literal_regex(before)?, Some(literal_regex(after)?)),
            None => (literal_regex(rest)?, None),
        };
        (!before.is_empty()).then_some(Self::Regex {
            anchored_start,
            before,
            after_group,
            anchored_end,
        })
    }

    /// The text captured by the pattern's group (empty without a group) and
    /// the specifier text past the match, when `specifier` matches.
    fn matched<'a>(&self, specifier: &'a str) -> Option<(&'a str, &'a str)> {
        match self {
            Self::Prefix(prefix) => {
                let rest = specifier.strip_prefix(prefix.as_str())?;
                (rest.is_empty() || prefix.ends_with('/') || rest.starts_with('/'))
                    .then_some(("", rest))
            }
            Self::Regex {
                anchored_start,
                before,
                after_group,
                anchored_end,
            } => {
                let start = if *anchored_start {
                    specifier.starts_with(before.as_str()).then_some(0)?
                } else {
                    specifier.find(before.as_str())?
                };
                let rest = specifier.get(start + before.len()..)?;
                let Some(after) = after_group else {
                    return (!anchored_end || rest.is_empty()).then_some(("", rest));
                };
                let end = if *anchored_end {
                    rest.len()
                        .checked_sub(after.len())
                        .filter(|_| rest.ends_with(after.as_str()))?
                } else {
                    rest.rfind(after.as_str())?
                };
                Some((rest.get(..end)?, rest.get(end + after.len()..)?))
            }
        }
    }

    /// `target` with the matched part of `specifier` filled in.
    fn substituted(&self, specifier: &str, target: &str) -> Option<String> {
        let (captured, rest) = self.matched(specifier)?;
        Some(match self {
            Self::Prefix(_) => format!("{target}{rest}"),
            Self::Regex { .. } => target.replace("$1", captured),
        })
    }
}

/// The literal text of a regular-expression piece, or `None` when it holds a
/// metacharacter. An unescaped `.` is read as the dot it almost always means.
fn literal_regex(piece: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = piece.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                let escaped = chars.next()?;
                if escaped.is_ascii_alphanumeric() {
                    return None;
                }
                out.push(escaped);
            }
            '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '^' | '$' => return None,
            _ => out.push(ch),
        }
    }
    Some(out)
}

struct AliasReader<'s> {
    source: &'s str,
    aliases: Vec<RunnerAlias>,
    roots: Vec<String>,
}

impl AliasReader<'_> {
    fn push(&mut self, pattern: Option<AliasPattern>, target: &Expression<'_>, offset: u32) {
        let Some(pattern) = pattern else {
            return;
        };
        let targets = match target.get_inner_expression() {
            Expression::ArrayExpression(array) => array
                .elements
                .iter()
                .filter_map(|element| element.as_expression().and_then(path_text))
                .collect(),
            other => path_text(other).into_iter().collect(),
        };
        let line = self
            .source
            .get(..offset as usize)
            .map_or(0, |before| before.matches('\n').count() + 1);
        self.aliases.push(RunnerAlias {
            pattern,
            targets,
            line,
        });
    }

    fn read_object(&mut self, object: &ObjectExpression<'_>, regex_keys: bool) {
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                continue;
            };
            let Some(key) = property.key.static_name().filter(|_| !property.computed) else {
                continue;
            };
            let pattern = if regex_keys {
                AliasPattern::regex(&key)
            } else {
                Some(AliasPattern::Prefix(key.to_string()))
            };
            self.push(pattern, &property.value, property.span.start);
        }
    }

    /// One `{ find, replacement }` entry of an `alias` array.
    fn read_entry(&mut self, entry: &ObjectExpression<'_>) {
        let value_of = |name: &str| {
            entry.properties.iter().find_map(|property| match property {
                ObjectPropertyKind::ObjectProperty(property)
                    if property.key.static_name().as_deref() == Some(name) =>
                {
                    Some(&property.value)
                }
                _ => None,
            })
        };
        let (Some(find), Some(replacement)) = (value_of("find"), value_of("replacement")) else {
            return;
        };
        let pattern = match find.get_inner_expression() {
            Expression::RegExpLiteral(regex) if regex.regex.flags.is_empty() => {
                AliasPattern::regex(&regex.regex.pattern.text)
            }
            other => literal_text(other).map(AliasPattern::Prefix),
        };
        self.push(pattern, replacement, entry.span().start);
    }
}

impl<'a> oxc_ast_visit::Visit<'a> for AliasReader<'_> {
    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        let key = property.key.static_name().filter(|_| !property.computed);
        let value = property.value.get_inner_expression();
        match (key.as_deref(), value) {
            (Some(ALIAS_KEY), Expression::ObjectExpression(object)) => {
                self.read_object(object, false);
                return;
            }
            (Some(ALIAS_KEY), Expression::ArrayExpression(array)) => {
                for element in &array.elements {
                    if let Some(Expression::ObjectExpression(entry)) = element
                        .as_expression()
                        .map(Expression::get_inner_expression)
                    {
                        self.read_entry(entry);
                    }
                }
                return;
            }
            (Some(MAPPER_KEY), Expression::ObjectExpression(object)) => {
                self.read_object(object, true);
                return;
            }
            (Some(key), _) if ROOT_KEYS.contains(&key) => {
                self.roots.extend(literal_text(value));
            }
            _ => {}
        }
        oxc_ast_visit::walk::walk_object_property(self, property);
    }
}

/// The path a config expression spells relative to the config's directory:
/// a literal, `resolve(__dirname, 'a', 'b')`, `new URL('./a', import.meta.url)`
/// with or without `.pathname`, a call around one of these, or
/// `` `${__dirname}/a` ``.
fn path_text(expression: &Expression<'_>) -> Option<String> {
    let expression = expression.get_inner_expression();
    if let Some(literal) = literal_text(expression) {
        return Some(literal);
    }
    match expression {
        Expression::TemplateLiteral(template) => {
            let [head, tail] = template.quasis.as_slice() else {
                return None;
            };
            if !head.value.raw.is_empty() || !template.expressions.iter().all(is_config_directory) {
                return None;
            }
            Some(tail.value.cooked.as_ref()?.trim_start_matches('/').into())
        }
        Expression::StaticMemberExpression(member) if member.property.name == "pathname" => {
            path_text(&member.object)
        }
        Expression::NewExpression(new) if new.callee.is_specific_id("URL") => {
            path_text(new.arguments.first()?.as_expression()?)
        }
        Expression::CallExpression(call) => {
            let mut parts = Vec::new();
            for (index, argument) in call.arguments.iter().enumerate() {
                let argument = argument.as_expression()?;
                if index == 0 && is_config_directory(argument) {
                    continue;
                }
                parts.push(path_text(argument)?);
            }
            (!parts.is_empty()).then(|| parts.join("/"))
        }
        _ => None,
    }
}

/// `__dirname`, `import.meta.dirname` or `process.cwd()`.
fn is_config_directory(expression: &Expression<'_>) -> bool {
    match expression.get_inner_expression() {
        Expression::Identifier(identifier) => identifier.name == "__dirname",
        Expression::StaticMemberExpression(member) => {
            member.property.name == "dirname"
                && matches!(member.object, Expression::MetaProperty(_))
        }
        Expression::CallExpression(call) => {
            call.arguments.is_empty()
                && matches!(&call.callee, Expression::StaticMemberExpression(member)
                    if member.property.name == "cwd" && member.object.is_specific_id("process"))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::AliasPattern;

    fn regex_target(regex: &str, specifier: &str, target: &str) -> Option<String> {
        AliasPattern::regex(regex)?.substituted(specifier, target)
    }

    #[test]
    fn a_string_key_matches_the_specifier_or_a_path_below_it() {
        let alias = |key: &str, specifier: &str| {
            AliasPattern::Prefix(key.to_string()).substituted(specifier, "./stub")
        };
        assert_eq!(alias("@scope/a", "@scope/a").as_deref(), Some("./stub"));
        assert_eq!(
            alias("@scope/a", "@scope/a/sub").as_deref(),
            Some("./stub/sub")
        );
        assert_eq!(alias("@/", "@/api").as_deref(), Some("./stubapi"));
        assert_eq!(alias("@scope/a", "@scope/ab"), None);
    }

    #[test]
    fn a_regex_key_honours_its_anchors_and_single_group() {
        let target = "<rootDir>/stub";
        assert!(regex_target("^@scope\\/a$", "@scope/a", target).is_some());
        assert!(regex_target("^@scope/a$", "@scope/a/sub", target).is_none());
        assert!(regex_target("^scope/a$", "@scope/a", target).is_none());
        assert!(regex_target("scope/a", "@scope/a/sub", target).is_some());
        assert_eq!(
            regex_target("^@/(.*)$", "@/api/client", "<rootDir>/src/$1").as_deref(),
            Some("<rootDir>/src/api/client")
        );
        assert_eq!(
            regex_target("^@/(.+)\\.js$", "@/api.js", "<rootDir>/src/$1").as_deref(),
            Some("<rootDir>/src/api")
        );
        assert!(regex_target("^@/(.+)\\.js$", "@/api.ts", target).is_none());
    }

    #[test]
    fn a_regex_beyond_the_modeled_shapes_is_not_read() {
        for regex in [
            "\\.(css|less)$",
            "^@scope/[ab]$",
            "^(.*)$",
            "^@/(.*)/(.*)$",
            "^\\w+$",
        ] {
            assert_eq!(AliasPattern::regex(regex), None, "{regex}");
        }
    }
}
