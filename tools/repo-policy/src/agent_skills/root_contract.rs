use std::collections::BTreeSet;
use std::fs;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

#[cfg(test)]
const GATE_DECLARATION: &str = "const PRECOMMIT_GATE_COMMANDS: &[&str] = &[";
const GATES_START: &str = "<!-- required-precommit-gates:start -->";
const GATES_END: &str = "<!-- required-precommit-gates:end -->";
const EVIDENCE_START: &str = "<!-- shared-evidence-contract:start -->";
const EVIDENCE_END: &str = "<!-- shared-evidence-contract:end -->";

pub(super) fn validate(findings: &mut Vec<String>) {
    let read = |path: &str, findings: &mut Vec<String>| match fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) => {
            findings.push(format!("root-contract: {path} unreadable: {error}"));
            None
        }
    };
    let source = read("xtask/src/main.rs", findings);
    let agents = read("AGENTS.md", findings);
    let claude = read("CLAUDE.md", findings);
    let (Some(source), Some(agents), Some(claude)) = (source, agents, claude) else {
        return;
    };
    let required = match required_gates(&source) {
        Ok(required) => required,
        Err(error) => {
            findings.push(format!("root-contract: xtask/src/main.rs {error}"));
            return;
        }
    };
    for (path, text) in [
        ("AGENTS.md", agents.as_str()),
        ("CLAUDE.md", claude.as_str()),
    ] {
        findings.extend(
            inventory_findings(&required, text)
                .into_iter()
                .map(|finding| format!("root-contract: {path} {finding}")),
        );
    }
    findings.extend(evidence_findings(&agents, &claude));
}

// Tokenize the existing owner: comment/string contents and nested declarations
// cannot stand in for the root const. A changed literal shape requires an
// explicit reader update; it cannot silently select zero gates. Existing xtask
// tests bind this owner to execution. proc-macro2 is already a locked dependency.
fn required_gates(source: &str) -> Result<BTreeSet<String>, String> {
    let tokens = source
        .parse::<TokenStream>()
        .map_err(|error| format!("cannot tokenize the precommit gate owner: {error}"))?
        .into_iter()
        .collect::<Vec<_>>();
    let mut declarations = tokens
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| token_sequence(pair, &["const", "PRECOMMIT_GATE_COMMANDS"]));
    let (start, _) = declarations
        .next()
        .ok_or("is missing the literal PRECOMMIT_GATE_COMMANDS owner")?;
    if declarations.next().is_some() {
        return Err("declares PRECOMMIT_GATE_COMMANDS more than once".into());
    }
    check_owner_attributes(&tokens, start)?;
    let [
        _,
        _,
        colon,
        reference,
        TokenTree::Group(ty),
        equals,
        borrow,
        TokenTree::Group(array),
        semicolon,
        ..,
    ] = &tokens[start..]
    else {
        return Err("has an unsupported PRECOMMIT_GATE_COMMANDS declaration".into());
    };
    let type_tokens = ty.stream().into_iter().collect::<Vec<_>>();
    if colon.to_string() != ":"
        || reference.to_string() != "&"
        || ty.delimiter() != Delimiter::Bracket
        || !token_sequence(&type_tokens, &["&", "str"])
        || equals.to_string() != "="
        || borrow.to_string() != "&"
        || array.delimiter() != Delimiter::Bracket
        || semicolon.to_string() != ";"
    {
        return Err("has an unsupported PRECOMMIT_GATE_COMMANDS declaration".into());
    }
    let entries = array.stream().into_iter().collect::<Vec<_>>();
    if entries.is_empty() {
        return Err("declares an empty PRECOMMIT_GATE_COMMANDS owner".into());
    }
    let mut gates = BTreeSet::new();
    for entry in entries.chunks(2) {
        let [TokenTree::Literal(literal), comma] = entry else {
            return Err("has an unsupported precommit gate entry".into());
        };
        if comma.to_string() != "," {
            return Err("has an unsupported precommit gate separator".into());
        }
        let spelling = literal.to_string();
        let gate = spelling
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .filter(|value| command_name(value))
            .ok_or_else(|| format!("has an unsupported precommit gate entry: {spelling}"))?;
        if !gates.insert(gate.to_string()) {
            return Err(format!("declares duplicate precommit gate {gate}"));
        }
    }
    Ok(gates)
}

fn token_sequence(tokens: &[TokenTree], expected: &[&str]) -> bool {
    tokens.len() == expected.len()
        && tokens
            .iter()
            .zip(expected)
            .all(|(token, expected)| token.to_string() == *expected)
}

// The reader does not evaluate cfg or expand attributes/macros. A disabled
// literal cannot impersonate an owner supplied by an active macro. Existing
// /// comments tokenize as #[doc = "..."] and remain valid documentation.
fn check_owner_attributes(tokens: &[TokenTree], start: usize) -> Result<(), String> {
    for window in tokens.windows(3) {
        if token_sequence(&window[..2], &["#", "!"])
            && let TokenTree::Group(attribute) = &window[2]
            && attribute.delimiter() == Delimiter::Bracket
            && let Some(TokenTree::Ident(name)) = attribute.stream().into_iter().next()
            && matches!(name.to_string().as_str(), "cfg" | "cfg_attr")
        {
            return Err("cannot establish a conditionally compiled precommit gate owner".into());
        }
    }
    let prefix = &tokens[..start];
    if matches!(prefix.last(), Some(TokenTree::Ident(name)) if name == "pub")
        || matches!(prefix, [.., TokenTree::Ident(name), TokenTree::Group(_)] if name == "pub")
    {
        return Err("has unsupported visibility on the precommit gate owner".into());
    }
    let mut cursor = start;
    while cursor >= 2 {
        let TokenTree::Group(attribute) = &tokens[cursor - 1] else {
            break;
        };
        if attribute.delimiter() != Delimiter::Bracket || tokens[cursor - 2].to_string() != "#" {
            break;
        }
        let parts = attribute.stream().into_iter().collect::<Vec<_>>();
        if !matches!(parts.as_slice(), [TokenTree::Ident(name), equals, TokenTree::Literal(_)]
            if name == "doc" && equals.to_string() == "=")
        {
            return Err("has an unsupported attribute on the precommit gate owner".into());
        }
        cursor -= 2;
    }
    Ok(())
}

fn command_name(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn marked_block<'a>(text: &'a str, start: &str, end: &str) -> Result<&'a str, String> {
    if text.matches(start).count() != 1
        || text.matches(end).count() != 1
        || text.lines().filter(|line| line.trim() == start).count() != 1
        || text.lines().filter(|line| line.trim() == end).count() != 1
    {
        return Err(format!("requires exactly one {start} / {end} block"));
    }
    let block = text
        .split_once(start)
        .and_then(|(_, rest)| rest.split_once(end))
        .map(|(block, _)| block.trim())
        .filter(|block| !block.is_empty())
        .ok_or_else(|| format!("has an empty or reversed {start} block"))?;
    Ok(block)
}

fn inventory_findings(required: &BTreeSet<String>, text: &str) -> Vec<String> {
    let block = match marked_block(text, GATES_START, GATES_END) {
        Ok(block) => block.replace("\r\n", "\n"),
        Err(error) => return vec![error],
    };
    let Some(commands) = block
        .strip_prefix("```bash\n")
        .and_then(|value| value.strip_suffix("\n```"))
    else {
        return vec!["required precommit inventory must be one bash command block".into()];
    };
    let mut findings = Vec::new();
    let mut named = BTreeSet::new();
    for line in commands
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let Some(gate) = line
            .strip_prefix("cargo xtask ")
            .filter(|gate| command_name(gate))
        else {
            findings.push(format!(
                "invalid required precommit inventory entry: {line}"
            ));
            continue;
        };
        if !named.insert(gate.to_string()) {
            findings.push(format!(
                "duplicates required precommit inventory entry {gate}"
            ));
        }
    }
    for gate in required.difference(&named) {
        findings.push(format!("omits required precommit gate {gate}"));
    }
    for gate in named.difference(required) {
        findings.push(format!(
            "lists non-precommit gate {gate} in the required inventory"
        ));
    }
    findings
}

// Equality covers only this explicitly shared block. It establishes neither
// semantic correctness of the text nor provider loading or compliance.
fn evidence_findings(agents: &str, claude: &str) -> Vec<String> {
    let mut findings = Vec::new();
    let mut blocks = Vec::new();
    for (path, text) in [("AGENTS.md", agents), ("CLAUDE.md", claude)] {
        match marked_block(text, EVIDENCE_START, EVIDENCE_END) {
            Ok(block) => blocks.push(block.replace("\r\n", "\n")),
            Err(error) => findings.push(format!("root-contract: {path} {error}")),
        }
    }
    if let [agents, claude] = blocks.as_slice()
        && agents != claude
    {
        findings.push(
            "root-contract: CLAUDE.md shared evidence contract differs from AGENTS.md".into(),
        );
    }
    findings
}

#[cfg(test)]
mod tests;
