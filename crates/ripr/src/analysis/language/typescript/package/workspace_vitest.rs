//! #17529: a private npm workspace can collect a member's tests directly
//! from the root. Package membership and the root runner are independent
//! facts. Neither permits replacing a member's own route.

use super::*;
use oxc_ast::ast::{
    Argument, BindingPattern, BindingProperty, CallExpression, ComputedMemberExpression,
    ObjectExpression, ObjectProperty, ObjectPropertyKind, StaticMemberExpression,
};
use oxc_ast_visit::{Visit, walk};
use std::collections::BTreeSet;

pub(crate) struct WorkspaceVitest {
    discovery: PackageDiscovery,
    members: Vec<String>,
}

impl WorkspaceVitest {
    /// Only the stock npm/Vitest route. A custom config can exclude the
    /// member entirely, even when the CLI is given its exact test path.
    pub(crate) fn discover(root: &Path) -> Option<Self> {
        if !root.join("package-lock.json").is_file() {
            return None;
        }
        let manifest = manifest_at(root, root)?;
        let entries = manifest.get("workspaces")?.as_array()?;
        let members = entries
            .iter()
            .map(|entry| {
                let pattern = entry.as_str()?;
                plain_path(pattern.strip_suffix("/*").unwrap_or(pattern))
                    .then(|| pattern.to_owned())
            })
            .collect::<Option<Vec<_>>>()?;
        let scripts = manifest.get("scripts")?.as_object()?;
        if members.is_empty()
            || !manifest.get("private")?.as_bool()?
            || !matches!(scripts.get("test")?.as_str()?, "vitest" | "vitest run")
            || scripts.contains_key("pretest")
            || scripts.contains_key("posttest")
            || !declares_vitest(&manifest)
            || manifest
                .get("packageManager")
                .is_some_and(|pm| !pm.as_str().is_some_and(|name| name.starts_with("npm@")))
            || manifest.contains_key("jest")
            || root.join("pnpm-workspace.yaml").exists()
            || has_config(root)
            || scripts
                .iter()
                .any(|(name, script)| name != "test" && changes_root_test_setup(script))
            || has_config_above(root)
        {
            return None;
        }
        let discovery = resolve_package_discovery(Path::new("package.json"), root);
        (discovery.framework_hint == Some(TsFramework::Vitest)
            && discovery.runner_hint == Some(TsRunner::Npm)
            && discovery.limitations.is_empty())
        .then_some(Self { discovery, members })
    }

    /// Ask about the registration last: readiness needs a parse only for
    /// otherwise eligible files. Diff analysis reuses its existing extraction.
    pub(crate) fn route(
        &self,
        local: &PackageDiscovery,
        file: &Path,
        root: &Path,
        registered: impl FnOnce() -> bool,
    ) -> Option<&PackageDiscovery> {
        let member = local.package_root.as_deref()?;
        if local.workspace_root.as_deref() != Some(Path::new("."))
            // Typings such as `@types/node` set `framework_hint` but are
            // not a runner of the member's own.
            || local.own_manifest_framework.is_some()
            || local.own_config_framework.is_some()
            || local.own_test_script_runs_file
            || !file.starts_with(member)
            || !default_vitest_file(file)
        {
            return None;
        }
        let name = normalized_path(member);
        if !self.members.iter().any(|pattern| {
            pattern == &name
                || pattern.strip_suffix("/*").is_some_and(|prefix| {
                    name.rsplit_once('/').is_some_and(|(dir, _)| prefix == dir)
                })
        }) {
            return None;
        }
        let dir = root.join(member);
        let manifest = manifest_at(root, &dir)?;
        if manifest.get("scripts").is_some_and(|scripts| {
            scripts.as_object().is_none_or(|scripts| {
                scripts.iter().any(|(name, script)| {
                    name == "test" || name.starts_with("test:") || may_run_tests(script)
                })
            })
        }) || manifest.contains_key("packageManager")
            || manifest.contains_key("jest")
            || detect_runner_from_lockfile(&dir, &dir).is_some()
            || has_config(&dir)
            || !registered()
        {
            return None;
        }
        Some(&self.discovery)
    }
}

/// Whether the manifest installs Vitest from the registry, directly or through
/// a pnpm catalog.
pub(super) fn declares_vitest(manifest: &serde_json::Map<String, serde_json::Value>) -> bool {
    ["dependencies", "devDependencies"].iter().any(|section| {
        manifest
            .get(*section)
            .and_then(|deps| deps.get("vitest"))
            .and_then(|v| v.as_str())
            .is_some_and(|v| !v.is_empty() && (!v.contains(':') || v.starts_with("catalog:")))
    })
}

/// Whether one command starts Vitest, or a wrapper that names it.
pub(super) fn script_names_vitest(words: &[&str]) -> bool {
    words
        .iter()
        .any(|word| word.rsplit('/').next() == Some("vitest"))
}

pub(super) fn manifest_at(
    root: &Path,
    dir: &Path,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    let text = read_config_capped(root, &dir.join("package.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// Command names that run tests. A name ending in `-runner` also counts.
const TEST_RUNNERS: &[&str] = &[
    "vitest",
    "jest",
    "mocha",
    "ava",
    "tap",
    "tape",
    "ts-mocha",
    "qunit",
    "react-scripts",
    "vue-cli-service",
    "uvu",
    "ubq",
    "jasmine",
    "karma",
    "playwright",
    "cypress",
    "wdio",
    "wtr",
    "ng",
    "bun",
    "deno",
];

/// The commands of a shell script, each as its words. Surrounding quotes are
/// dropped, so a quoted or nested command still shows its words.
pub(super) fn script_commands_words(script: &str) -> impl Iterator<Item = Vec<&str>> {
    script.split(['&', '|', ';', '\n']).map(|command| {
        command
            .split(|c: char| c.is_whitespace() || matches!(c, '=' | '<' | '>'))
            .map(|word| word.trim_matches(['\'', '"', '`', '(', ')', '$']))
            .filter(|word| !word.is_empty())
            .collect()
    })
}

/// Whether one whole word names a test runner. A file name that merely
/// contains one, such as `tsconfig.vitest.json`, does not.
fn names_test_runner(word: &str) -> bool {
    if word == "--test" {
        return true;
    }
    if word.starts_with('-') {
        return false;
    }
    if word.ends_with("-runner") {
        return true;
    }
    // `node_modules/.bin/jest` and `node_modules/jest/bin/jest.js`.
    let name = match word.rsplit_once("node_modules/") {
        Some((_, installed)) => installed
            .strip_prefix(".bin/")
            .unwrap_or(installed)
            .split('/')
            .next()
            .unwrap_or(installed)
            .trim_start_matches('@'),
        None => word,
    };
    // `npx jest@29`.
    TEST_RUNNERS.contains(&name.split('@').next().unwrap_or(name))
}

/// Whether one command names a test runner anywhere, so that wrappers such as
/// `concurrently 'mocha'` count. The command word may also be a path.
fn runs_tests(words: &[&str]) -> bool {
    words.iter().any(|word| names_test_runner(word))
        || words
            .first()
            .and_then(|command| command.rsplit('/').next())
            .is_some_and(names_test_runner)
}

/// Vitest itself with arguments that leave its configuration alone.
pub(super) fn is_plain_vitest(mut words: &[&str]) -> bool {
    let launchers: [&[&str]; 7] = [
        &["npx", "--no-install"],
        &["npx"],
        &["npm", "exec", "--"],
        &["npm", "exec"],
        &["pnpm", "exec"],
        &["pnpm"],
        &["yarn"],
    ];
    if let Some(rest) = launchers
        .iter()
        .find_map(|launcher| words.strip_prefix(*launcher))
    {
        words = rest;
    }
    let Some((command, args)) = words.split_first() else {
        return false;
    };
    if !matches!(
        command.strip_prefix("./").unwrap_or(command),
        "vitest" | "node_modules/.bin/vitest"
    ) {
        return false;
    }
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "run" | "watch" | "--run" | "--watch" | "--coverage" | "--ui" => {}
            "--reporter" if args.next().is_some_and(|v| !v.starts_with('-')) => {}
            _ => return false,
        }
    }
    true
}

/// Whether a member script, under any name, may run tests. A value that is not
/// a string is not understood.
pub(super) fn may_run_tests(script: &serde_json::Value) -> bool {
    script
        .as_str()
        .is_none_or(|script| script_commands_words(script).any(|words| runs_tests(&words)))
}

/// Whether a root script may run tests some other way than the stock Vitest
/// setup. A value that is not a string is not understood.
fn changes_root_test_setup(script: &serde_json::Value) -> bool {
    script.as_str().is_none_or(|script| {
        script_commands_words(script).any(|words| {
            reruns_test_script_with_args(&words) || runs_tests(&words) && !is_plain_vitest(&words)
        })
    })
}

/// Whether one command re-invokes a `test` or `test:*` package script with
/// anything after the name, which can select another config or suite. Without
/// arguments the target script is judged on its own.
fn reruns_test_script_with_args(words: &[&str]) -> bool {
    let mut words = words.iter();
    words.any(|word| matches!(word.rsplit('/').next(), Some("npm" | "pnpm" | "yarn")))
        && words.any(|word| matches!(*word, "test" | "t" | "tst") || word.starts_with("test:"))
        && words.next().is_some()
}

/// Vitest also searches parent directories for a config. An unknown
/// repository boundary refuses.
pub(super) fn has_config_above(root: &Path) -> bool {
    crate::analysis::language::typescript::committed_snapshot::directories_above_root(root, 16)
        .is_none_or(|above| above.iter().any(|dir| has_config(dir)))
}

pub(super) fn has_config(dir: &Path) -> bool {
    [
        "vitest.config",
        "vitest.workspace",
        // Vitest 3 reads this name as well as `vitest.workspace`.
        "vitest.projects",
        "vite.config",
        "jest.config",
    ]
    .iter()
    .any(|stem| {
        ["js", "ts", "mjs", "mts", "cjs", "cts", "json"]
            .iter()
            .any(|extension| {
                dir.join(format!("{stem}.{extension}"))
                    .try_exists()
                    .unwrap_or(true)
            })
    })
}

/// Only literals and one trailing slash-star are understood. A negation,
/// recursive glob or other unsupported syntax invalidates the whole list.
pub(super) fn plain_path(name: &str) -> bool {
    name.split('/').all(|part| {
        !part.is_empty()
            && !part.starts_with(['.', '-'])
            && part != "node_modules"
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    })
}

/// Tools whose `<tool>.config.*` files Vitest 3 and earlier exclude by
/// default, even when the name also ends in `.test` or `.spec`.
const EXCLUDED_CONFIG_TOOLS: &[&str] = &[
    "karma", "rollup", "webpack", "vite", "vitest", "jest", "ava", "babel", "nyc", "cypress",
    "tsup", "build", "eslint", "prettier",
];

fn default_vitest_file(file: &Path) -> bool {
    let name = normalized_path(file);
    plain_path(&name)
        // Vitest 3 and earlier exclude these directories by default.
        && !name.split('/').any(|part| matches!(part, "cypress" | "dist"))
        && !file
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.split_once(".config."))
            .is_some_and(|(tool, _)| EXCLUDED_CONFIG_TOOLS.contains(&tool))
        && matches!(file.extension().and_then(|x| x.to_str()), Some("ts" | "js"))
        && file
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|stem| stem.ends_with(".test") || stem.ends_with(".spec"))
}

/// Match the actual test declaration to a runtime Vitest binding. A
/// different test in the same file or a commented import cannot opt it in.
/// Every returned line holds a test that Vitest runs: see [`RunningTests`].
pub(crate) fn direct_vitest_lines(source: &str, tests: &[TypeScriptTest]) -> BTreeSet<usize> {
    let Some(first) = tests.first() else {
        return BTreeSet::new();
    };
    let imports = &first.imports_in_file;
    if !imports.iter().any(|i| i.source == "vitest")
        || imports.iter().any(|i| {
            matches!(
                i.source.as_str(),
                "node:test" | "bun:test" | "@jest/globals" | "mocha" | "ava"
            )
        })
    {
        return BTreeSet::new();
    }
    // A line-only related-test position cannot distinguish two runners
    // registering suites on the same line.
    let mut seen = BTreeSet::new();
    let ambiguous: BTreeSet<_> = tests
        .iter()
        .filter_map(|test| (!seen.insert(test.line)).then_some(test.line))
        .collect();
    // The byte offset where each line's code starts.
    let mut offset = 0;
    let lines: Vec<_> = source
        .split_inclusive('\n')
        .map(|line| {
            let code = line.trim_start();
            let start = offset + line.len() - code.len();
            offset += line.len();
            (start, code)
        })
        .collect();
    let candidates: Vec<_> = tests
        .iter()
        .filter_map(|test| {
            if ambiguous.contains(&test.line)
                || !test.describe_names.is_empty()
                || test.conditional_registration.is_some()
            {
                return None;
            }
            let (start, line) = *lines.get(test.line.checked_sub(1)?)?;
            let (name, _) = line.split_once('(')?;
            // Whitespace is harmless. Keep modifiers such as test.only out of the root fallback.
            let name = name.trim_end();
            (matches!(name, "it" | "test")
                && imports.iter().any(|i| {
                    i.source == "vitest" && i.local == name && i.imported.as_deref() == Some(name)
                }))
            .then_some((test.line, start))
        })
        .collect();
    if candidates.is_empty() {
        return BTreeSet::new();
    }
    let running = RunningTests::read(&first.file, source, imports);
    candidates
        .into_iter()
        .filter_map(|(line, start)| running.contains(&start).then_some(line))
        .collect()
}

/// Reads which direct registrations Vitest surely runs, and runs as written.
/// The root command runs the whole file, so a focused sibling or a test that
/// skips itself makes it pass on broken code. Everything not understood here
/// withholds the command.
struct RunningTests {
    /// Locals bound to Vitest's `test`, `it`, `describe` or `suite`.
    registrars: Vec<String>,
    /// Locals bound to the hooks that receive the context of each test.
    hooks: Vec<String>,
    /// A focus, an unread option or a hook that may skip affects every test.
    unsure: bool,
    /// Start offsets of the registrations that run.
    starts: BTreeSet<usize>,
}

impl RunningTests {
    fn read(file: &Path, source: &str, imports: &[TypeScriptImport]) -> BTreeSet<usize> {
        let locals = |names: &[&str]| -> Vec<String> {
            imports
                .iter()
                .filter(|import| {
                    import.source == "vitest"
                        && import
                            .imported
                            .as_deref()
                            .map_or(import.namespace, |name| names.contains(&name))
                })
                .map(|import| import.local.clone())
                .collect()
        };
        let mut reader = Self {
            registrars: locals(&["test", "it", "describe", "suite"]),
            hooks: locals(&["beforeEach", "aroundEach"]),
            unsure: false,
            starts: BTreeSet::new(),
        };
        super::super::parse::parse_on_worker(file, source, move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            if parsed.errors.is_empty() {
                reader.visit_program(&parsed.program);
            }
            if reader.unsure {
                BTreeSet::new()
            } else {
                reader.starts
            }
        })
        .unwrap_or_default()
    }

    /// Whether the callee chain (`test`, `test.each(rows)`, `v.describe`)
    /// starts at a Vitest registration.
    fn is_registrar(&self, callee: &Expression<'_>) -> bool {
        match callee {
            Expression::Identifier(root) => self
                .registrars
                .iter()
                .any(|name| name == root.name.as_str()),
            Expression::StaticMemberExpression(member) => self.is_registrar(&member.object),
            Expression::CallExpression(call) => self.is_registrar(&call.callee),
            Expression::TaggedTemplateExpression(tagged) => self.is_registrar(&tagged.tag),
            _ => false,
        }
    }

    fn is_hook(&self, callee: &Expression<'_>) -> bool {
        match callee {
            Expression::Identifier(root) => {
                self.hooks.iter().any(|name| name == root.name.as_str())
            }
            Expression::StaticMemberExpression(member) => {
                matches!(member.property.name.as_str(), "beforeEach" | "aroundEach")
            }
            _ => false,
        }
    }
}

impl<'a> Visit<'a> for RunningTests {
    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        self.unsure |= member.property.name == "only";
        walk::walk_static_member_expression(self, member);
    }

    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        self.unsure |= self.is_registrar(&member.object);
        walk::walk_computed_member_expression(self, member);
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        self.unsure |=
            property.key.static_name().as_deref() == Some("only") && !is_false(&property.value);
        walk::walk_object_property(self, property);
    }

    fn visit_binding_property(&mut self, property: &BindingProperty<'a>) {
        self.unsure |= property.key.static_name().as_deref() == Some("only");
        walk::walk_binding_property(self, property);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if self.is_registrar(&call.callee) {
            self.unsure |= !arguments_are_read(call);
            if matches!(call.callee, Expression::Identifier(_)) && runs_as_written(call) {
                self.starts.insert(call.span.start as usize);
            }
        } else if self.is_hook(&call.callee) {
            self.unsure |= !call.arguments.first().is_some_and(callback_cannot_skip);
        }
        walk::walk_call_expression(self, call);
    }
}

fn is_false(value: &Expression<'_>) -> bool {
    matches!(value, Expression::BooleanLiteral(literal) if !literal.value)
}

/// The name and value of every option, or `None` for a spread or a computed
/// name.
fn options<'s, 'a>(object: &'s ObjectExpression<'a>) -> Option<Vec<(String, &'s Expression<'a>)>> {
    object
        .properties
        .iter()
        .map(|property| match property {
            ObjectPropertyKind::ObjectProperty(property) => {
                Some((property.key.static_name()?.into_owned(), &property.value))
            }
            ObjectPropertyKind::SpreadProperty(_) => None,
        })
        .collect()
}

/// Whether each argument after the title is a callback, a timeout or options
/// with only plain names. Any other value could hold `only: true`.
fn arguments_are_read(call: &CallExpression<'_>) -> bool {
    let is_function = |argument: &Argument<'_>| {
        matches!(
            argument,
            Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_)
        )
    };
    let literal_callback = call.arguments.iter().any(is_function);
    call.arguments
        .iter()
        .enumerate()
        .skip(1)
        .all(|(index, argument)| match argument {
            Argument::ObjectExpression(object) => options(object).is_some(),
            Argument::NumericLiteral(_) | Argument::BinaryExpression(_) => true,
            // `test('x', callback)` names its callback.
            _ => is_function(argument) || index == 1 && !literal_callback,
        })
}

/// Whether a direct registration has a callback that cannot skip itself and
/// no option that stops it or inverts its result.
fn runs_as_written(call: &CallExpression<'_>) -> bool {
    let mut callback = false;
    for argument in call.arguments.iter().skip(1) {
        if let Argument::ObjectExpression(object) = argument {
            let harmless = options(object).is_some_and(|options| {
                options.iter().all(|(name, value)| match name.as_str() {
                    "timeout" | "retry" | "repeats" | "concurrent" | "sequential" => true,
                    "only" | "skip" | "todo" | "fails" => is_false(value),
                    _ => false,
                })
            });
            if !harmless {
                return false;
            }
        }
        callback |= callback_cannot_skip(argument);
    }
    callback
}

/// Only the test context can skip a running test. A callback written in place
/// that takes nothing from it but `expect` cannot.
fn callback_cannot_skip(argument: &Argument<'_>) -> bool {
    let params = match argument {
        Argument::ArrowFunctionExpression(arrow) => &arrow.params,
        Argument::FunctionExpression(function) => &function.params,
        _ => return false,
    };
    params.rest.is_none()
        && params.items.iter().all(|param| {
            matches!(&param.pattern, BindingPattern::ObjectPattern(pattern)
                if pattern.rest.is_none()
                    && pattern
                        .properties
                        .iter()
                        .all(|property| property.key.static_name().as_deref() == Some("expect")))
        })
}

pub(crate) fn file_has_direct_vitest(workspace_root: &Path, path: &Path) -> bool {
    let Ok(source) = read_config_capped(workspace_root, path) else {
        return false;
    };
    source.contains("vitest")
        && !direct_vitest_lines(
            &source,
            &super::super::tests_extract::extract_tests(path, &source),
        )
        .is_empty()
}
