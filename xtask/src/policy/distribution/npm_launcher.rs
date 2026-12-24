use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use super::contract::{DistributionContract, TargetContract};

pub(super) const MANIFEST_PATH: &str = "packaging/npm/launcher/package.json";
pub(super) const BIN_PATH: &str = "packaging/npm/launcher/bin/ripr.cjs";
pub(super) const LIBRARY_PATH: &str = "packaging/npm/launcher/lib/launcher.cjs";
pub(super) const TEST_PATH: &str = "packaging/npm/launcher/test/launcher.test.cjs";
pub(super) const TEST_RUNNER_PATH: &str = "packaging/npm/launcher/test/run-tests.test.cjs";
pub(super) const TEST_RUNNER_TEXT: &str =
    include_str!("../../../../packaging/npm/launcher/test/run-tests.test.cjs");
pub(super) const LICENSE_APACHE_PATH: &str = "packaging/npm/launcher/LICENSE-APACHE";
pub(super) const LICENSE_MIT_PATH: &str = "packaging/npm/launcher/LICENSE-MIT";

const EXPECTED_FILES: &[&str] = &[
    "LICENSE-APACHE",
    "LICENSE-MIT",
    "README.md",
    "bin/ripr.cjs",
    "lib/launcher.cjs",
];
const FORBIDDEN_LIFECYCLE_SCRIPTS: &[&str] = &[
    "preinstall",
    "install",
    "postinstall",
    "preprepare",
    "prepare",
    "postprepare",
];

#[derive(Debug, Deserialize)]
struct LauncherManifest {
    name: String,
    version: String,
    license: String,
    #[serde(rename = "type")]
    module_type: String,
    bin: BTreeMap<String, String>,
    files: Vec<String>,
    engines: BTreeMap<String, String>,
    #[serde(default)]
    scripts: BTreeMap<String, String>,
    #[serde(rename = "publishConfig")]
    publish_config: PublishConfig,
    #[serde(rename = "optionalDependencies")]
    optional_dependencies: BTreeMap<String, String>,
    ripr: LauncherMetadata,
}

#[derive(Debug, Deserialize)]
struct PublishConfig {
    access: String,
    #[serde(default)]
    tag: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LauncherMetadata {
    #[serde(rename = "schemaVersion")]
    schema_version: u32,
    product: String,
    executable: String,
    platforms: Vec<LauncherPlatform>,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
struct LauncherPlatform {
    #[serde(rename = "nodePlatform")]
    node_platform: String,
    #[serde(rename = "nodeArch")]
    node_arch: String,
    libc: Option<String>,
    #[serde(rename = "rustTarget")]
    rust_target: String,
    package: String,
    executable: String,
}

pub(super) fn validate_launcher(
    path: &str,
    text: &str,
    workspace_version: &str,
    contract: &DistributionContract,
    violations: &mut Vec<String>,
) {
    let manifest: LauncherManifest = match serde_json::from_str(text) {
        Ok(manifest) => manifest,
        Err(err) => {
            violations.push(format!(
                "{path}: invalid npm launcher package manifest: {err}"
            ));
            return;
        }
    };

    check_equal(
        path,
        "name",
        &manifest.name,
        &contract.npm.launcher,
        violations,
    );
    check_equal(
        path,
        "version",
        &manifest.version,
        workspace_version,
        violations,
    );
    check_equal(
        path,
        "license",
        &manifest.license,
        "MIT OR Apache-2.0",
        violations,
    );
    check_equal(path, "type", &manifest.module_type, "commonjs", violations);
    check_equal(
        path,
        "bin.ripr",
        manifest
            .bin
            .get("ripr")
            .map(String::as_str)
            .unwrap_or_default(),
        "bin/ripr.cjs",
        violations,
    );
    if manifest.bin.len() != 1 {
        violations.push(format!(
            "{path}: bin must contain only the public `ripr` executable, got {:?}",
            manifest.bin.keys().collect::<Vec<_>>()
        ));
    }

    let actual_files = manifest
        .files
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let expected_files = EXPECTED_FILES.iter().copied().collect::<BTreeSet<_>>();
    if actual_files.len() != manifest.files.len() {
        violations.push(format!("{path}: files contains duplicate entries"));
    }
    if actual_files != expected_files {
        violations.push(format!(
            "{path}: files must be the explicit launcher package set {:?}, got {:?}",
            expected_files, actual_files
        ));
    }

    check_equal(
        path,
        "engines.node",
        manifest
            .engines
            .get("node")
            .map(String::as_str)
            .unwrap_or_default(),
        ">=20",
        violations,
    );
    check_equal(
        path,
        "publishConfig.access",
        &manifest.publish_config.access,
        "public",
        violations,
    );
    validate_publish_tag(
        path,
        &manifest.version,
        manifest.publish_config.tag.as_deref(),
        violations,
    );
    for script in FORBIDDEN_LIFECYCLE_SCRIPTS {
        if manifest.scripts.contains_key(*script) {
            violations.push(format!(
                "{path}: scripts.{script} is forbidden; installation cannot depend on npm lifecycle scripts"
            ));
        }
    }
    check_equal(
        path,
        "scripts.test",
        manifest
            .scripts
            .get("test")
            .map(String::as_str)
            .unwrap_or_default(),
        "node test/run-tests.test.cjs",
        violations,
    );

    if manifest.ripr.schema_version != 1 {
        violations.push(format!(
            "{path}: ripr.schemaVersion must be 1, got {}",
            manifest.ripr.schema_version
        ));
    }
    check_equal(
        path,
        "ripr.product",
        &manifest.ripr.product,
        &contract.product.name,
        violations,
    );
    check_equal(
        path,
        "ripr.executable",
        &manifest.ripr.executable,
        &contract.npm.executable,
        violations,
    );

    let expected_dependencies = contract
        .target
        .iter()
        .map(|target| (target.npm_package.as_str(), workspace_version))
        .collect::<BTreeMap<_, _>>();
    let actual_dependencies = manifest
        .optional_dependencies
        .iter()
        .map(|(name, version)| (name.as_str(), version.as_str()))
        .collect::<BTreeMap<_, _>>();
    if actual_dependencies != expected_dependencies {
        violations.push(format!(
            "{path}: optionalDependencies must equal the five exact-version native packages {:?}, got {:?}",
            expected_dependencies, actual_dependencies
        ));
    }

    let mut expected_platforms = contract
        .target
        .iter()
        .map(expected_platform)
        .collect::<Vec<_>>();
    expected_platforms.sort();
    let mut actual_platforms = manifest.ripr.platforms.clone();
    actual_platforms.sort();
    if actual_platforms.windows(2).any(|rows| rows[0] == rows[1]) {
        violations.push(format!("{path}: ripr.platforms contains duplicate rows"));
    }
    if actual_platforms != expected_platforms {
        violations.push(format!(
            "{path}: ripr.platforms must project policy/distribution.toml exactly; expected {expected_platforms:?}, got {actual_platforms:?}"
        ));
    }
}

/// SemVer prerelease detection ignores build metadata after `+`.
pub(crate) fn is_prerelease_version(version: &str) -> bool {
    version.split('+').next().unwrap_or_default().contains('-')
}

/// A SemVer prerelease (version containing `-`) must publish under an explicit
/// non-`latest` dist-tag; a stable version must not be diverted off `latest`.
pub(super) fn validate_publish_tag(
    path: &str,
    version: &str,
    tag: Option<&str>,
    violations: &mut Vec<String>,
) {
    let is_prerelease = is_prerelease_version(version);
    match (is_prerelease, tag) {
        (true, None) => violations.push(format!(
            "{path}: prerelease version `{version}` must set publishConfig.tag to an explicit non-`latest` dist-tag so a plain `npm publish` cannot take `latest`"
        )),
        (true, Some(tag)) if tag.trim().is_empty() || tag.trim().eq_ignore_ascii_case("latest") => {
            violations.push(format!(
                "{path}: prerelease version `{version}` must not publish with publishConfig.tag `{tag}`; use a non-`latest` dist-tag such as `next`"
            ));
        }
        (false, Some(tag)) if !tag.trim().eq_ignore_ascii_case("latest") => violations.push(format!(
            "{path}: stable version `{version}` must not set publishConfig.tag `{tag}`; stable releases take `latest` only through the reviewed operator step"
        )),
        _ => {}
    }
}

/// Returns the line without a shell or PowerShell continuation marker when the
/// marker is operative. A comment cannot continue into executable code, and a
/// closing backtick is command substitution rather than PowerShell continuation.
fn continuation_stripped<'a>(current: &str, code: &'a str) -> Option<&'a str> {
    if let Some(stripped) = code.strip_suffix('\\') {
        let (_, commented, open_quote) = shell_scan(&format!("{current}{stripped}"));
        // A backslash inside single quotes is literal in a shell, not a continuation.
        if !commented && open_quote != Some('\'') {
            return Some(stripped);
        }
    }
    if let Some(stripped) = code.strip_suffix('`') {
        let (_, commented, open_quote) = shell_scan(&format!("{current}{code}"));
        if !commented && open_quote == Some('`') {
            return Some(stripped);
        }
    }
    None
}

/// Joins shell `\`-continued and PowerShell backtick-continued lines so a
/// command split across physical lines is evaluated as one logical command.
/// Returns each logical line with the one-based number of its first physical line.
fn logical_lines(physical: &[(usize, String)]) -> Vec<(usize, String)> {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut start = 0;
    for (number, raw) in physical {
        if current.is_empty() {
            start = *number;
        }
        let code = raw.trim_end_matches('\r');
        if let Some(stripped) = continuation_stripped(&current, code) {
            current.push_str(stripped);
            current.push(' ');
            continue;
        }
        current.push_str(code);
        lines.push((start, std::mem::take(&mut current)));
    }
    if !current.is_empty() {
        lines.push((start, current));
    }
    lines
}

fn is_block_scalar_header(value: &str) -> bool {
    let value = value.trim();
    (value.starts_with('|') || value.starts_with('>'))
        && value[1..]
            .chars()
            .all(|c| c.is_ascii_digit() || c == '+' || c == '-')
}

/// Splits a YAML line into `(key, value)` when it is a mapping entry such as
/// `name: x`, `- run: npm publish` or `run: |`.
fn yaml_key_value(content: &str) -> Option<(&str, &str)> {
    let colon = content.find(':')?;
    let key = &content[..colon];
    let rest = &content[colon + 1..];
    let key_like = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    let value_boundary = rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t');
    (key_like && value_boundary).then(|| (key, rest.trim_start()))
}

/// Extracts only text the shell can run from workflow YAML: the value of a
/// `run:` key, the body of a `run:` block scalar, and plain non-key lines.
/// Other keys (`name:`, `description:`, `if:`, `env:` values, ...) and their
/// block-scalar bodies are skipped. Returns one-based physical line numbers.
fn workflow_script_lines(text: &str) -> Vec<(usize, String)> {
    let mut scripts = Vec::new();
    // (indent of the block header line, whether the body is shell script)
    let mut block: Option<(usize, bool)> = None;
    for (index, raw) in text.lines().enumerate() {
        let number = index + 1;
        let indent = raw.len() - raw.trim_start().len();
        let trimmed = raw.trim();
        if let Some((header_indent, is_script)) = block {
            if trimmed.is_empty() || indent > header_indent {
                if is_script {
                    scripts.push((number, raw.to_string()));
                }
                continue;
            }
            block = None;
        }
        let mut content = raw.trim_start();
        while let Some(rest) = content.strip_prefix("- ") {
            content = rest.trim_start();
        }
        // YAML ends a block scalar at the key's column, which for a `- key:`
        // list item is past the dash.
        let key_column = raw.len() - content.len();
        match yaml_key_value(content) {
            Some((key, value)) => {
                let is_run = key == "run";
                if is_block_scalar_header(value) {
                    block = Some((key_column, is_run));
                } else if is_run {
                    scripts.push((number, value.to_string()));
                }
            }
            None => scripts.push((number, content.to_string())),
        }
    }
    scripts
}

/// A dist-tag is acceptable only when it is a literal, valid, non-`latest`
/// word. Variables, expressions, command substitution and quoting tricks are
/// rejected because they can expand to `latest` at run time.
fn literal_non_latest_tag(token: &str) -> Result<(), String> {
    let value = token.trim_matches(|c| c == '"' || c == '\'');
    let valid = value
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !valid {
        return Err(format!(
            "tag `{token}` is not a literal dist-tag (variables and expressions can expand to `latest`)"
        ));
    }
    if value.eq_ignore_ascii_case("latest") {
        return Err("tag `latest` is forbidden".to_string());
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum ShellToken {
    Word(String),
    Separator,
}

/// True when a token names the npm CLI, including platform spellings and
/// `npx npm@<version>` package selectors.
fn is_npm_executable(token: &str) -> bool {
    let token = token.trim().to_ascii_lowercase();
    if token == "npm" || token == "npm.cmd" {
        return true;
    }
    if token.starts_with("npm@")
        && token
            .chars()
            .skip(4)
            .all(|c| c.is_ascii_digit() || c == '.')
    {
        return true;
    }
    token.ends_with("/npm")
        || token.ends_with("\\npm")
        || token.ends_with("/npm.cmd")
        || token.ends_with("\\npm.cmd")
}

fn word_embeds_npm_command(text: &str) -> bool {
    // Tabs and other whitespace separate shell words exactly like a space.
    let lower: String = text
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    if lower.trim_start().starts_with("npm ") || is_npm_executable(text.trim()) {
        return true;
    }
    if lower.contains("$(") || lower.contains('`') {
        return true;
    }
    for marker in [
        "&& npm",
        "; npm",
        "| npm",
        "|| npm",
        "(npm",
        " npm publish",
        " npm dist-tag",
    ] {
        if lower.contains(marker) {
            return true;
        }
    }
    lower.contains("npm")
        && (lower.contains("publish") || lower.contains(" pub") || lower.contains("dist-tag"))
}

fn find_balanced_paren_end(text: &str) -> Option<usize> {
    let mut depth = 1usize;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Re-tokenizes nested shell text inside quotes, `$()` and backticks so
/// `bash -c "cd && npm publish"` and `$(npm publish)` are not skipped.
fn expand_embedded_shell_content(text: &str) -> Vec<ShellToken> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while cursor < text.len() {
        let rest = &text[cursor..];
        if let Some(dollar) = rest.find("$(") {
            let before = &rest[..dollar];
            if !before.is_empty() {
                out.extend(shell_tokens(before));
            }
            let inner_start = cursor + dollar + 2;
            let inner_text = &text[inner_start..];
            if let Some(end) = find_balanced_paren_end(inner_text) {
                out.push(ShellToken::Separator);
                out.extend(shell_tokens(&inner_text[..end]));
                out.push(ShellToken::Separator);
                cursor = inner_start + end + 1;
                continue;
            }
        }
        out.extend(shell_tokens(rest));
        break;
    }
    out
}

fn push_word_tokens(tokens: &mut Vec<ShellToken>, text: String, quoted: bool) {
    if (quoted && word_embeds_npm_command(&text)) || text.contains("$(") {
        tokens.push(ShellToken::Separator);
        tokens.extend(expand_embedded_shell_content(&text));
        tokens.push(ShellToken::Separator);
    } else {
        tokens.push(ShellToken::Word(text));
    }
}

/// Small shell-aware tokenizer: quotes group words (and are stripped), `#` at
/// the start of a word outside quotes begins a comment, and `;`, `&`, `|`, `(`
/// and `)` outside quotes end a command even when glued to a word. Backslash
/// escapes keep the next byte inside the current word, and redirection `&` does
/// not split a command. Quoted words, `$()` bodies and backticks that embed an
/// npm command are re-tokenized so `bash -c 'npm publish'` and `$(npm publish)`
/// are still seen.
fn shell_tokens(line: &str) -> Vec<ShellToken> {
    shell_scan(line).0
}

/// Tokenizes `line`, reports whether an unquoted comment began on it, and
/// reports the quote left open at end of line for continuation joining.
fn shell_scan(line: &str) -> (Vec<ShellToken>, bool, Option<char>) {
    let mut commented = false;
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut quoted_word = false;
    let flush =
        |tokens: &mut Vec<ShellToken>, word: &mut String, in_word: &mut bool, quoted: &mut bool| {
            if *in_word {
                let text = std::mem::take(word);
                push_word_tokens(tokens, text, *quoted);
            }
            *in_word = false;
            *quoted = false;
        };
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(open) = quote {
            if ch == '\\' && open != '\'' {
                if let Some(next) = chars.next() {
                    word.push(next);
                } else {
                    word.push(ch);
                }
            } else if ch == open {
                quote = None;
            } else {
                word.push(ch);
            }
            continue;
        }
        match ch {
            '\\' => {
                if let Some(next) = chars.next() {
                    word.push(next);
                } else {
                    word.push(ch);
                }
                in_word = true;
            }
            '"' | '\'' | '`' => {
                quote = Some(ch);
                in_word = true;
                quoted_word = true;
            }
            '#' if !in_word => {
                commented = true;
                break;
            }
            '&' if word.ends_with('>') || word.ends_with('<') || chars.peek() == Some(&'>') => {
                word.push(ch);
                in_word = true;
            }
            ';' | '&' | '|' | '(' | ')' => {
                flush(&mut tokens, &mut word, &mut in_word, &mut quoted_word);
                if tokens.last() != Some(&ShellToken::Separator) {
                    tokens.push(ShellToken::Separator);
                }
            }
            c if c.is_whitespace() => {
                flush(&mut tokens, &mut word, &mut in_word, &mut quoted_word);
            }
            c => {
                word.push(c);
                in_word = true;
            }
        }
    }
    flush(&mut tokens, &mut word, &mut in_word, &mut quoted_word);
    (tokens, commented, quote)
}

const VALUE_FLAGS: &[&str] = &[
    "--otp",
    "--registry",
    "--workspace",
    "-w",
    "--userconfig",
    "--access",
    "--provenance-file",
    "--prefix",
    "-C",
    "--cache",
    "--scope",
];

/// Fails when a workflow publishes or tags npm without exactly one literal
/// non-`latest` tag. Shell and PowerShell continuations are joined first, global
/// npm flags may precede the subcommand, and only bare/--true dry-run publishes
/// are exempt. In-tree workflows have no npm publish step; this keeps it that
/// way. Out of scope: `pnpm`/`yarn publish`, `NPM_CONFIG_TAG`, and composite or
/// reusable actions.
pub(super) fn validate_workflow_npm_tags(path: &str, text: &str, violations: &mut Vec<String>) {
    for (number, line) in logical_lines(&workflow_script_lines(text)) {
        let mut command: Vec<String> = Vec::new();
        let mut commands: Vec<Vec<String>> = Vec::new();
        for token in shell_tokens(&line) {
            match token {
                ShellToken::Word(word) => command.push(word),
                ShellToken::Separator => commands.push(std::mem::take(&mut command)),
            }
        }
        commands.push(command);
        for command in commands {
            inspect_command_for_npm_tags(path, number, &command, violations);
        }
    }
}

fn inspect_command_for_npm_tags(
    path: &str,
    number: usize,
    command: &[String],
    violations: &mut Vec<String>,
) {
    for (index, token) in command.iter().enumerate() {
        if is_npm_executable(token) {
            let args = command[index + 1..]
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>();
            handle_npm_args(path, number, &args, violations);
            continue;
        }
        if token == "npx" {
            let Some(next) = command.get(index + 1) else {
                continue;
            };
            if is_npm_executable(next) {
                let args = command[index + 2..]
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>();
                handle_npm_args(path, number, &args, violations);
            }
        }
    }
}

fn handle_npm_args(path: &str, number: usize, args: &[&str], violations: &mut Vec<String>) {
    let Some(sub) = subcommand_index(args) else {
        return;
    };
    match args[sub] {
        "publish" | "pub" => check_publish_args(path, number, args, violations),
        "dist-tag" | "dist-tags" => check_dist_tag_args(path, number, &args[sub + 1..], violations),
        "exec" | "x" => {
            let nested_args = exec_payload(&args[sub + 1..]);
            let nested = nested_args
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>();
            if !nested.is_empty() {
                inspect_command_for_npm_tags(path, number, &nested, violations);
            }
        }
        _ => {}
    }
}

fn exec_payload<'a>(args: &'a [&'a str]) -> &'a [&'a str] {
    if let Some(dashdash) = args.iter().position(|arg| *arg == "--") {
        &args[dashdash + 1..]
    } else {
        args
    }
}

/// Index of the npm subcommand of interest, skipping the values of
/// value-taking global flags so `npm --workspace x publish` is not misread.
fn subcommand_index(args: &[&str]) -> Option<usize> {
    let mut position = 0;
    while position < args.len() {
        let arg = args[position];
        if VALUE_FLAGS.contains(&arg) || is_tag_flag(arg) {
            position += 2;
            continue;
        }
        if matches!(
            arg,
            "publish" | "pub" | "dist-tag" | "dist-tags" | "run" | "run-script" | "exec" | "x"
        ) {
            return Some(position);
        }
        position += 1;
    }
    None
}

fn is_tag_flag(arg: &str) -> bool {
    matches!(arg, "--t" | "--ta" | "--tag")
}

fn inline_tag_value(arg: &str) -> Option<&str> {
    for prefix in ["--t=", "--ta=", "--tag="] {
        if let Some(value) = arg.strip_prefix(prefix) {
            return Some(value);
        }
    }
    None
}

/// Final effective `--dry-run` setting. npm options are last-wins, so a later
/// `--dry-run=false`, `--no-dry-run` or `--dry-run false` overrides an earlier
/// `--dry-run`. Only a bare flag or an explicit `true` value enables it; any
/// other value is treated conservatively as a real publish.
fn effective_dry_run(args: &[&str]) -> bool {
    let mut dry_run = false;
    for (position, arg) in args.iter().enumerate() {
        match *arg {
            "--dry-run" => {
                dry_run = !matches!(args.get(position + 1), Some(&"false"));
            }
            "--no-dry-run" => dry_run = false,
            other => {
                if let Some(value) = other.strip_prefix("--dry-run=") {
                    dry_run = value == "true";
                }
            }
        }
    }
    dry_run
}

fn check_publish_args(path: &str, number: usize, args: &[&str], violations: &mut Vec<String>) {
    if effective_dry_run(args) {
        return;
    }
    let mut tags = Vec::new();
    let mut position = 0;
    while position < args.len() {
        let arg = args[position];
        if is_tag_flag(arg) {
            tags.push(args.get(position + 1).copied().unwrap_or_default());
            position += 1;
        } else if let Some(value) = inline_tag_value(arg) {
            tags.push(value);
        }
        position += 1;
    }
    match tags.as_slice() {
        [] => violations.push(format!(
            "{path}:{number}: `npm publish` must pass an explicit non-`latest` --tag"
        )),
        [tag] => {
            if let Err(reason) = literal_non_latest_tag(tag) {
                violations.push(format!("{path}:{number}: `npm publish` {reason}"));
            }
        }
        _ => violations.push(format!(
            "{path}:{number}: `npm publish` must pass exactly one --tag; repeated or mixed --tag options are ambiguous"
        )),
    }
}

fn check_dist_tag_args(path: &str, number: usize, args: &[&str], violations: &mut Vec<String>) {
    let mut positionals = Vec::new();
    let mut position = 0;
    while position < args.len() {
        let arg = args[position];
        if VALUE_FLAGS.contains(&arg) {
            position += 1;
        } else if !arg.starts_with('-') {
            positionals.push(arg);
        }
        position += 1;
    }
    if let ["add" | "set", rest @ ..] = positionals.as_slice() {
        match rest {
            [_package] => violations.push(format!(
                "{path}:{number}: `npm dist-tag` without a tag argument defaults to `latest`"
            )),
            [_package, tag, ..] => {
                if let Err(reason) = literal_non_latest_tag(tag) {
                    violations.push(format!("{path}:{number}: `npm dist-tag` {reason}"));
                }
            }
            [] => {}
        }
    }
}

pub(super) fn validate_license_copy(
    root_path: &str,
    root_text: &str,
    package_path: &str,
    package_text: &str,
    violations: &mut Vec<String>,
) {
    if package_text != root_text {
        violations.push(format!(
            "{package_path}: license copy must be byte-identical to {root_path}"
        ));
    }
}

pub(super) fn validate_launcher_sources(
    bin_path: &str,
    bin_text: &str,
    library_path: &str,
    library_text: &str,
    test_path: &str,
    test_text: &str,
    violations: &mut Vec<String>,
) {
    if !bin_text.starts_with("#!/usr/bin/env node\n") {
        violations.push(format!(
            "{bin_path}: launcher bin must use the Node env shebang"
        ));
    }
    for (needle, explanation) in [
        ("shell: false", "spawn must disable shell interpretation"),
        (
            "stdio: \"inherit\"",
            "native stdio must be inherited without wrapper output",
        ),
        (
            "createRequire",
            "native packages must resolve relative to the launcher",
        ),
        (
            "realpathSync",
            "native package/executable confinement must use real paths",
        ),
        (
            "optional dependencies enabled",
            "missing-payload recovery must be actionable",
        ),
        (
            "process.exitCode = signalExitCode",
            "a consumed child signal must still produce a nonzero launcher exit",
        ),
        (
            "SIGNALS_TO_OBSERVE",
            "terminal process-group signals must be observed without duplicate forwarding",
        ),
        (
            "const effectiveSignal = receivedSignal || signal",
            "the first observed termination signal must survive a graceful child exit",
        ),
    ] {
        if !library_text.contains(needle) {
            violations.push(format!("{library_path}: {explanation}; missing `{needle}`"));
        }
    }
    for forbidden in ["curl ", "wget ", "https.get", "execSync(", "shell: true"] {
        for (path, text) in [(bin_path, bin_text), (library_path, library_text)] {
            if text.contains(forbidden) {
                violations.push(format!(
                    "{path}: launcher cannot download, shell out, or enable shell interpolation; found `{forbidden}`"
                ));
            }
        }
    }
    validate_test_runner(
        TEST_RUNNER_PATH,
        TEST_RUNNER_TEXT,
        test_path,
        test_text,
        violations,
    );
}

const REQUIRED_EXECUTED_TESTS: &[&str] = &[
    "non-executable native payload gives exact recovery for each POSIX target",
    "public bin non-executable recovery survives a directory move and restores launch",
    "distinguishes native resolution failures from missing optional packages",
    "rejects non-object native manifests with a contextual typed error",
    "public bin identifies corrupt package metadata and recovers after restoration",
    "public bin retains missing-manifest and missing-exports reasons without claiming package absence",
    "rejects lifecycle scripts, version ranges, and dependency drift",
    "rejects missing, wrong-version, wrong-target, traversal, symlink, directory, and non-executable payloads",
    "forwards direct SIGTERM to native child exactly once and re-emits signal",
    "retains the first observed signal when a supervisor escalates SIGINT to SIGTERM",
    "observes terminal SIGINT and SIGHUP without forwarding duplicates to the native child",
    "source bin missing-package failure never falls back to PATH or writes stdout",
    "npm package contents are explicit and exclude tests and build residue",
];

pub(super) fn validate_test_runner(
    runner_path: &str,
    runner_text: &str,
    test_path: &str,
    test_text: &str,
    violations: &mut Vec<String>,
) {
    for (needle, explanation) in [
        (
            "--test-reporter=tap",
            "runner must consume a machine-readable test report",
        ),
        (
            "result.status !== 0",
            "runner must propagate the Node test process failure",
        ),
        (
            "missing.length > 0",
            "runner must fail when a required named control did not pass",
        ),
        (
            "SKIP|TODO",
            "runner must not count skipped or todo controls as passed",
        ),
    ] {
        if !runner_text.contains(needle) {
            violations.push(format!("{runner_path}: {explanation}; missing `{needle}`"));
        }
    }
    for required_test in REQUIRED_EXECUTED_TESTS {
        let quoted = format!("\"{required_test}\"");
        if !runner_text.contains(&quoted) {
            violations.push(format!(
                "{runner_path}: required executed-control admission is missing `{required_test}`"
            ));
        }
        if !test_text.contains(required_test) {
            violations.push(format!(
                "{test_path}: required launcher control is missing `{required_test}`"
            ));
        }
    }
}

fn expected_platform(target: &TargetContract) -> LauncherPlatform {
    LauncherPlatform {
        node_platform: target.npm_os.clone(),
        node_arch: target.npm_cpu.clone(),
        libc: target.npm_libc.clone(),
        rust_target: target.rust_target.clone(),
        package: target.npm_package.clone(),
        executable: format!("bin/{}", target.executable),
    }
}

fn check_equal(
    path: &str,
    field: &str,
    actual: &str,
    expected: &str,
    violations: &mut Vec<String>,
) {
    if actual != expected {
        violations.push(format!(
            "{path}: {field} must be `{expected}`, got `{actual}`"
        ));
    }
}
