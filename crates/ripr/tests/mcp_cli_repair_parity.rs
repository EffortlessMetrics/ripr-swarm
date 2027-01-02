//! #10718: `ripr_prepare_repair` and `ripr_get_repair_card` refuse the same
//! item with the same typed cause `ripr repair` and `ripr agent card` give.
//!
//! One table of committed-branch fixtures drives the MCP server (refresh,
//! list, then per item prepare and card) and the CLI on the same repository,
//! and compares the refusal class each surface names:
//!
//! - an already-gripped seam: `seam_already_gripped` (prepare / `repair`) and
//!   `policy_omitted` (card / `agent card`), never `seam_not_found`;
//! - a route-not-ready seam: `seam_gate_refused` (prepare / `repair`), never
//!   the producer-side `fix_site_not_established`;
//! - a gate-admitted weak repair target (named missing discriminator over a
//!   weak direct test): ready on list, prepare, card and `ripr repair`, all
//!   naming the one test file the repair targets;
//! - a proposal-only seam (#13538): ready on list and prepare exactly when the
//!   CLI start gate admits it, naming the CLI edit cage's file; a seam with no
//!   proposal stays not ready on both;
//! - an item no seam resolves (TypeScript or Python): `seam_not_found`
//!   carrying the CLI's "covers Rust files only" cause on prepare and card
//!   alike; prepare still offers a gap-bound CLI start when the separate
//!   packet gate admits it.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

const CARGO_TOML: &str = "[package]\nname = \"fx\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lib]\npath = \"src/lib.rs\"\n\n[workspace]\n";

fn rust_source(op: &str) -> String {
    format!(
        "pub fn discounted_total(amount: i32, limit: i32) -> i32 {{\n    if amount {op} limit {{\n        amount - 10\n    }} else {{\n        amount\n    }}\n}}\n"
    )
}

#[cfg(feature = "lang-python")]
fn python_source(op: &str) -> String {
    format!(
        "def discounted_total(amount, limit):\n    if amount {op} limit:\n        return amount - 10\n    return amount\n"
    )
}

struct Fixture(PathBuf);

impl Fixture {
    fn create(
        name: &str,
        base: &[(&str, String)],
        head: &[(&str, String)],
    ) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-mcp-cli-parity-{name}-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let fixture = Self(root);
        fixture.git(&["-c", "init.defaultBranch=main", "init", "-q"])?;
        fixture.git(&["config", "user.name", "ripr fixture"])?;
        fixture.git(&["config", "user.email", "fixture@ripr.invalid"])?;
        fixture.git(&["config", "commit.gpgSign", "false"])?;
        fixture.write_all(base)?;
        fixture.git(&["add", "-A"])?;
        fixture.git(&["commit", "-qm", "base"])?;
        fixture.git(&["checkout", "-q", "-b", "journey"])?;
        fixture.write_all(head)?;
        fixture.git(&["add", "-A"])?;
        fixture.git(&["commit", "-qm", "change"])?;
        Ok(fixture)
    }

    fn write_all(&self, files: &[(&str, String)]) -> Result<(), String> {
        for (path, text) in files {
            let target = self.0.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&target, text).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn git(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    fn rust(name: &str, test: Option<&str>) -> Result<Self, String> {
        let mut base = vec![
            ("Cargo.toml", CARGO_TOML.to_string()),
            ("src/lib.rs", rust_source(">=")),
            (".gitignore", "target/\n.ripr/\n".to_string()),
        ];
        if let Some(test) = test {
            base.push(("tests/p.rs", format!("use fx::discounted_total;\n{test}")));
        }
        Self::create(name, &base, &[("src/lib.rs", rust_source(">"))])
    }

    #[cfg(feature = "lang-python")]
    fn python(name: &str, test: &str) -> Result<Self, String> {
        let base = [
            (
                "pyproject.toml",
                "[project]\nname = \"fx\"\nversion = \"0.0.0\"\n".to_string(),
            ),
            ("pricing.py", python_source(">=")),
            (
                "test_p.py",
                format!("from pricing import discounted_total\n{test}"),
            ),
            (".gitignore", ".ripr/\n__pycache__/\n".to_string()),
        ];
        Self::create(name, &base, &[("pricing.py", python_source(">"))])
    }

    #[cfg(feature = "lang-typescript")]
    fn typescript(name: &str) -> Result<Self, String> {
        let source = |op: &str| {
            format!(
                "/** Orders at or above the threshold get the discount. */\nexport const DISCOUNT_THRESHOLD = 10000;\n\nexport function discountedTotal(subtotal: number): number {{\n  if (subtotal {op} DISCOUNT_THRESHOLD) {{\n    return subtotal - 500;\n  }}\n  return subtotal;\n}}\n"
            )
        };
        let base = [
            (
                "package.json",
                "{\n  \"name\": \"discount-threshold-example\",\n  \"version\": \"0.1.0\",\n  \"private\": true,\n  \"scripts\": {\n    \"test\": \"vitest run\"\n  },\n  \"devDependencies\": {\n    \"vitest\": \"^5.1.1\"\n  }\n}\n".to_string(),
            ),
            (
                "tsconfig.json",
                "{\n  \"compilerOptions\": {\n    \"target\": \"ES2022\",\n    \"module\": \"ESNext\",\n    \"moduleResolution\": \"Bundler\",\n    \"strict\": true,\n    \"noEmit\": true\n  },\n  \"include\": [\"src\", \"test\"]\n}\n".to_string(),
            ),
            ("src/pricing.ts", source(">")),
            ("test/pricing.test.ts", typescript_threshold_test().to_string()),
            (".gitignore", ".ripr/\ntarget/\nnode_modules/\n".to_string()),
        ];
        Self::create(name, &base, &[("src/pricing.ts", source(">="))])
    }
}

#[cfg(feature = "lang-typescript")]
fn typescript_threshold_test() -> &'static str {
    "import { describe, expect, it } from \"vitest\";\n\nimport { discountedTotal } from \"../src/pricing\";\n\ndescribe(\"discountedTotal\", () => {\n  it(\"leaves a below-threshold subtotal unchanged\", () => {\n    expect(discountedTotal(9999)).toBe(9999);\n  });\n\n  it(\"discounts an above-threshold subtotal\", () => {\n    expect(discountedTotal(10001)).toBe(9501);\n  });\n});\n"
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ripr() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
}

struct Mcp {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl Mcp {
    fn spawn(root: &Path) -> Result<Self, String> {
        Self::spawn_with(root, ripr())
    }

    fn spawn_with(root: &Path, mut command: Command) -> Result<Self, String> {
        let mut child = command
            .args(["mcp", "--stdio", "--root"])
            .arg(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn ripr mcp: {e}"))?;
        let stdin = child.stdin.take().ok_or("mcp stdin")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("mcp stdout")?);
        Ok(Self {
            child,
            stdin,
            stdout,
            next_id: 0,
        })
    }

    /// One `tools/call`; returns the structured content (document or the
    /// `failure` block's parent).
    fn tool(&mut self, name: &str, arguments: Value) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id.to_string();
        let request = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {
                "name": name,
                "arguments": arguments,
                "_meta": {
                    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                    "io.modelcontextprotocol/clientCapabilities": {},
                    "io.modelcontextprotocol/clientInfo": {"name": "parity", "version": "1"}
                }
            }
        });
        writeln!(self.stdin, "{request}").map_err(|e| e.to_string())?;
        self.stdin.flush().map_err(|e| e.to_string())?;
        loop {
            let mut line = String::new();
            if self
                .stdout
                .read_line(&mut line)
                .map_err(|e| e.to_string())?
                == 0
            {
                return Err(format!("mcp closed before replying to {name}"));
            }
            let reply: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
            if reply.get("id").and_then(Value::as_str) == Some(id.as_str()) {
                return reply
                    .pointer("/result/structuredContent")
                    .cloned()
                    .ok_or_else(|| format!("{name} reply has no structuredContent: {reply}"));
            }
        }
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// What every surface said about the one item of a fixture.
struct Observed {
    check_class: String,
    prepare_reason: String,
    prepare_detail: String,
    card_code: Option<String>,
    card_detail: String,
    /// `next.mcp.tool` of a refused prepare (#16978).
    prepare_next_tool: Option<String>,
    /// The card failure's structured `remedy` (#16978).
    card_remedy: Value,
    repair_text: String,
    cli_card_kind: Option<String>,
    cli_card_text: String,
}

fn observe(fixture: &Fixture) -> Result<Observed, String> {
    observe_listing(fixture, json!({}))
}

/// Like [`observe`] with explicit `ripr_list_gaps` arguments: an already-gripped
/// `exposed` item is left out of the default list (#14327), so those fixtures
/// name `class: "exposed"`.
fn observe_listing(fixture: &Fixture, list_arguments: Value) -> Result<Observed, String> {
    let mut mcp = Mcp::spawn(&fixture.0)?;
    let refresh = mcp.tool("ripr_refresh", json!({}))?;
    if refresh["attempt"]["state"] != "completed" {
        return Err(format!("refresh did not complete: {refresh}"));
    }
    let gaps = mcp.tool("ripr_list_gaps", list_arguments)?;
    let items = gaps["items"].as_array().ok_or("gap list omitted items")?;
    if items.len() != 1 {
        return Err(format!("fixture must yield exactly one item: {gaps}"));
    }
    let item = &items[0];
    let canonical_id = item["canonical_id"].as_str().ok_or("item omitted id")?;
    let finding_id = item["finding_id"].as_str().unwrap_or(canonical_id);

    let prepare = mcp.tool(
        "ripr_prepare_repair",
        json!({ "canonical_id": canonical_id }),
    )?;
    let prepare_reason = prepare["ineligibility"]["reason"]
        .as_str()
        .or_else(|| prepare["failure"]["code"].as_str())
        .unwrap_or("ready")
        .to_string();
    let prepare_detail = prepare["ineligibility"]["detail"]
        .as_str()
        .or_else(|| prepare["failure"]["detail"].as_str())
        .unwrap_or_default()
        .to_string();
    let card = mcp.tool(
        "ripr_get_repair_card",
        json!({ "canonical_id": canonical_id }),
    )?;
    let card_code = card["failure"]["code"].as_str().map(str::to_string);
    let card_detail = card["failure"]["detail"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let prepare_next_tool = prepare["next"]["mcp"]["tool"].as_str().map(str::to_string);
    let card_remedy = card["failure"]["remedy"].clone();

    // The CLI on the same fixture: a refused `repair` publishes no attempt.
    let output = ripr()
        .current_dir(&fixture.0)
        .args(["repair", finding_id, "--root", "."])
        .output()
        .map_err(|e| e.to_string())?;
    let repair_text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    // `agent card` takes a seam id; the CLI's own refusal text names it.
    let seam_id = repair_text
        .split("names gap `")
        .nth(1)
        .and_then(|rest| rest.split('`').next())
        .map(str::to_string);
    let (cli_card_kind, cli_card_text) = match seam_id {
        Some(seam_id) => {
            let output = ripr()
                .current_dir(&fixture.0)
                .args([
                    "agent",
                    "card",
                    "--root",
                    ".",
                    "--seam-id",
                    &seam_id,
                    "--json",
                ])
                .output()
                .map_err(|e| e.to_string())?;
            let stdout = String::from_utf8_lossy(&output.stdout).to_string();
            let kind = serde_json::from_str::<Value>(&stdout)
                .ok()
                .and_then(|doc| doc["error"]["kind"].as_str().map(str::to_string));
            (kind, stdout)
        }
        None => (None, String::new()),
    };
    Ok(Observed {
        check_class: item["class"].as_str().unwrap_or_default().to_string(),
        prepare_reason,
        prepare_detail,
        card_code,
        card_detail,
        prepare_next_tool,
        card_remedy,
        repair_text,
        cli_card_kind,
        cli_card_text,
    })
}

/// #13382: the shared card projects live durable state through the actual
/// stdio transport; inspection does not rewrite or finish the attempt.
#[test]
fn repair_card_next_step_tracks_live_attempt_state_over_stdio() -> Result<(), String> {
    for failed in [false, true] {
        let weak = "#[test]\nfn below() { assert_eq!(discounted_total(50,100),50); }\n#[test]\nfn above() { assert_eq!(discounted_total(10000,100),9990); }\n";
        let fixture = Fixture::rust("attempt-state", Some(weak))?;
        let run = |args: &[&str]| {
            ripr()
                .current_dir(&fixture.0)
                .args(args)
                .output()
                .map_err(|e| e.to_string())
        };
        let start = run(&["repair"])?;
        assert!(
            start.status.success(),
            "{}",
            String::from_utf8_lossy(&start.stderr)
        );
        let manifests = std::fs::read_dir(fixture.0.join("target/ripr/repair-attempts"))
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .map(|entry| entry.path().join("attempt.json"))
            .filter(|path| path.is_file())
            .collect::<Vec<_>>();
        assert_eq!(manifests.len(), 1);
        let path = &manifests[0];
        let before: Value =
            serde_json::from_slice(&std::fs::read(path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        let id = before["repair_attempt_id"]
            .as_str()
            .ok_or("missing attempt id")?;
        let mut mcp = Mcp::spawn(&fixture.0)?;
        for after in [false, true] {
            if after {
                let (file, edit) = if failed {
                    (
                        "src/lib.rs",
                        format!("{}\n// forbidden production edit\n", rust_source(">")),
                    )
                } else {
                    (
                        "tests/p.rs",
                        format!(
                            "use fx::discounted_total;\n{weak}\n#[test]\nfn off_boundary() {{ assert_eq!(discounted_total(150,100),140); }}\n"
                        ),
                    )
                };
                std::fs::write(fixture.0.join(file), edit).map_err(|e| e.to_string())?;
                let result = run(&["continue", "--attempt", id])?;
                assert_eq!(
                    result.status.code(),
                    Some(if failed { 2 } else { 0 }),
                    "{}",
                    String::from_utf8_lossy(&result.stderr)
                );
            }
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            let manifest: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            let state = if !after {
                "awaiting_edit"
            } else if failed {
                "failed"
            } else {
                "ready_to_finish"
            };
            assert_eq!(manifest["state"], state);
            let refresh = mcp.tool("ripr_refresh", json!({ "source": "worktree" }))?;
            assert_eq!(refresh["attempt"]["state"], "completed", "{refresh}");
            let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
            let items = gaps["items"].as_array().ok_or("missing items")?;
            assert_eq!(items.len(), 1, "{gaps}");
            let card = mcp.tool(
                "ripr_get_repair_card",
                json!({"canonical_id": items[0]["canonical_id"]}),
            )?;
            assert!(card.get("failure").is_none(), "{card}");
            assert_eq!(card["card"]["attempt"]["state"], state, "{card}");
            assert_eq!(card["card"]["attempt"]["attempt_id"], id, "{card}");
            let action = card["card"]["canonical_next_action"].to_string();
            assert!(
                action.contains(if after {
                    "ripr agent status"
                } else {
                    "ripr continue"
                }) && action.contains(id),
                "{action}"
            );
            assert!(!action.contains("ripr:agent:packet"), "{action}");
            assert_eq!(
                std::fs::read(path).map_err(|e| e.to_string())?,
                bytes,
                "MCP inspection rewrote the manifest"
            );
        }
    }
    Ok(())
}

#[test]
fn already_gripped_seam_is_refused_with_one_cause_on_every_surface() -> Result<(), String> {
    let fixture = Fixture::rust(
        "gripped",
        Some(
            "#[test]\nfn boundary() {\n    let r = discounted_total(100, 100);\n    assert_eq!(r, 90);\n}\n",
        ),
    )?;
    // #14327: the default list leaves the already-gripped item out and
    // discloses it; `class: "exposed"` recovers it.
    let mut mcp = Mcp::spawn(&fixture.0)?;
    let refresh = mcp.tool("ripr_refresh", json!({}))?;
    if refresh["attempt"]["state"] != "completed" {
        return Err(format!("refresh did not complete: {refresh}"));
    }
    let default_list = mcp.tool("ripr_list_gaps", json!({}))?;
    assert_eq!(default_list["items"], json!([]), "{default_list}");
    assert_eq!(default_list["exposed_omitted"], json!(1), "{default_list}");
    drop(mcp);
    let seen = observe_listing(&fixture, json!({ "class": "exposed" }))?;
    assert!(
        !seen.check_class.is_empty(),
        "the item must be a listed check class"
    );
    assert!(
        seen.repair_text.contains("already check it"),
        "precondition: the CLI repair gate names the seam already gripped:\n{}",
        seen.repair_text
    );
    assert_eq!(
        seen.prepare_reason, "seam_already_gripped",
        "{}",
        seen.prepare_detail
    );
    assert_eq!(
        seen.cli_card_kind.as_deref(),
        Some("policy_omitted"),
        "precondition: the CLI card refuses the gripped seam by policy:\n{}",
        seen.cli_card_text
    );
    assert_eq!(
        seen.card_code.as_deref(),
        seen.cli_card_kind.as_deref(),
        "MCP card must refuse like `agent card` (not seam_not_found): {}",
        seen.card_detail
    );
    assert!(
        !seen.card_detail.contains("no classified seam"),
        "{}",
        seen.card_detail
    );
    Ok(())
}

#[test]
fn route_not_ready_seam_is_seam_gate_refused_not_a_producer_gate() -> Result<(), String> {
    for (name, test) in [
        (
            "weak",
            Some("#[test]\nfn boundary() {\n    assert!(discounted_total(100, 100) > 0);\n}\n"),
        ),
        ("no-test", None),
    ] {
        let fixture = Fixture::rust(name, test)?;
        let seen = observe(&fixture)?;
        assert!(
            seen.repair_text
                .contains("not ready for an automatic repair: repair route not ready"),
            "{name}: precondition, the CLI gate says the route is not ready:\n{}",
            seen.repair_text
        );
        assert_eq!(
            seen.prepare_reason, "seam_gate_refused",
            "{name}: prepare must carry the gate's cause, not a producer gate: {}",
            seen.prepare_detail
        );
        assert!(
            seen.prepare_detail.contains("repair route not ready"),
            "{name}: prepare detail must carry the CLI's cause: {}",
            seen.prepare_detail
        );
        assert_ne!(seen.prepare_reason, "fix_site_not_established", "{name}");
        // The card side already matched: the CLI card and the MCP card agree.
        match seen.cli_card_kind.as_deref() {
            Some(kind) => assert_eq!(seen.card_code.as_deref(), Some(kind), "{name}"),
            None => assert_eq!(
                seen.card_code.as_deref(),
                None,
                "{name}: the CLI mints a card, so MCP must not refuse: {}",
                seen.card_detail
            ),
        }
    }
    Ok(())
}

/// A weakly exposed boundary change whose weak test the repair targets: the
/// shared gate admits the seam, so every route must call the item ready, name
/// the same single edit file, and carry no `fix_site_not_established` claim.
/// Before this, `ripr_list_gaps` / `ripr_prepare_repair` demanded a strong test
/// (which would make the item exposed) while the card and `ripr repair` were
/// ready, and the recovery sent the agent to a `ripr_refresh` that could not
/// change the verdict.
#[test]
fn weak_test_repair_target_is_ready_with_one_fix_site_on_every_route() -> Result<(), String> {
    let lib = |op: &str| {
        format!(
            "pub fn discount(qty: u32) -> u32 {{\n    if qty {op} 10 {{ 5 }} else {{ 0 }}\n}}\n"
        )
    };
    let fixture = Fixture::create(
        "weak-extend",
        &[
            ("Cargo.toml", CARGO_TOML.to_string()),
            ("src/lib.rs", lib(">=")),
            (
                "tests/discount.rs",
                "use fx::discount;\n#[test]\nfn total_positive() {\n    assert!(discount(12) > 0);\n}\n".to_string(),
            ),
            (".gitignore", "target/\n.ripr/\n".to_string()),
        ],
        &[("src/lib.rs", lib(">"))],
    )?;
    let mut mcp = Mcp::spawn(&fixture.0)?;
    let refresh = mcp.tool("ripr_refresh", json!({}))?;
    if refresh["attempt"]["state"] != "completed" {
        return Err(format!("refresh did not complete: {refresh}"));
    }
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let items = gaps["items"].as_array().ok_or("gap list omitted items")?;
    let [item] = items.as_slice() else {
        return Err(format!("fixture must yield exactly one item: {gaps}"));
    };
    assert_eq!(item["class"], "weakly_exposed", "{item}");
    let canonical_id = item["canonical_id"].as_str().ok_or("item omitted id")?;
    let finding_id = item["finding_id"].as_str().unwrap_or(canonical_id);
    assert_eq!(item["repair_packet_ready"], true, "list_gaps: {item}");
    assert!(item["repair_ineligibility"].is_null(), "list_gaps: {item}");

    let prepare = mcp.tool(
        "ripr_prepare_repair",
        json!({ "canonical_id": canonical_id }),
    )?;
    assert_eq!(prepare["repair_packet_ready"], true, "prepare: {prepare}");
    assert_eq!(
        prepare["allowed_edit_surface"],
        json!(["tests/discount.rs"]),
        "{prepare}"
    );
    assert_eq!(prepare["fix_site"]["oracle_strength"], "weak", "{prepare}");

    let card = mcp.tool(
        "ripr_get_repair_card",
        json!({ "canonical_id": canonical_id }),
    )?;
    assert!(card["failure"].is_null(), "card refused: {card}");
    assert_eq!(
        card["card"]["allowed_files"],
        json!(["tests/discount.rs"]),
        "{card}"
    );

    let output = ripr()
        .current_dir(&fixture.0)
        .args(["repair", finding_id, "--root", "."])
        .output()
        .map_err(|e| e.to_string())?;
    let cli = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(
        cli.contains("Ready to repair") && cli.contains("Files you may change: tests/discount.rs"),
        "the CLI names the same ready item and edit file:\n{cli}"
    );
    Ok(())
}

/// #21859: with a second condition in the same function, the check finding of
/// the first names no missing discriminator while the seam packet does. The card
/// said `repair_ready` and `unsupported` at once, and listed "no assertion" as a
/// limit beside the assertion it suggested.
#[test]
fn a_ready_card_offers_a_next_action_and_no_limit_it_answers_itself() -> Result<(), String> {
    let test = "\n#[cfg(test)]\nmod tests {\n    use super::rank;\n    #[test]\n    fn ranks() {\n        assert_eq!(rank(5), 0);\n        assert_eq!(rank(30), 1);\n        assert_eq!(rank(100), 2);\n    }\n}\n";
    let rank = "pub fn rank(len: usize) -> u8 {\n    if len < 20 {\n        0\n    } else if len <= 60 {\n        1\n    } else {\n        2\n    }\n}\n";
    let fixture = Fixture::create(
        "two-conditions",
        &[
            ("Cargo.toml", CARGO_TOML.to_string()),
            ("src/lib.rs", "pub fn keep() {}\n".to_string()),
            (".gitignore", "target/\n.ripr/\nCargo.lock\n".to_string()),
        ],
        &[("src/lib.rs", format!("pub fn keep() {{}}\n{rank}{test}"))],
    )?;
    let mut mcp = Mcp::spawn(&fixture.0)?;
    let refresh = mcp.tool("ripr_refresh", json!({}))?;
    if refresh["attempt"]["state"] != "completed" {
        return Err(format!("refresh did not complete: {refresh}"));
    }
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let items = gaps["items"].as_array().ok_or("gap list omitted items")?;
    for value in ["len==20", "len==60"] {
        let canonical_id = items
            .iter()
            .filter_map(|item| item["canonical_id"].as_str())
            .find(|id| id.contains(value))
            .ok_or_else(|| format!("no {value} item: {gaps}"))?;
        let reply = mcp.tool(
            "ripr_get_repair_card",
            json!({ "canonical_id": canonical_id }),
        )?;
        let card = &reply["card"];
        assert_eq!(card["readiness"]["repair_ready"], true, "{value}: {reply}");
        assert_eq!(
            card["instruction"]["state"], "fix_site_ready",
            "{value}: {card}"
        );
        assert_eq!(
            card["canonical_next_action"]["action_class"], "run_command",
            "{value}: {card}"
        );
        assert!(
            card["canonical_next_action"]["stop"].is_null(),
            "{value}: {card}"
        );
        assert_eq!(
            card["instruction"]["limitation_kinds"],
            json!(["oracle_source_location_unavailable"]),
            "{value}: {card}"
        );
        // The packet spells the value `20 (equality boundary)`, the check
        // finding `len == 60`.
        let blocker = card["exact_blocker"].as_str().unwrap_or_default();
        let number = value.trim_start_matches("len==");
        assert!(blocker.contains(number), "{value}: {card}");
        let goal = card["assertion_goal_detail"].as_str().unwrap_or_default();
        assert!(goal.starts_with("assert_eq!(rank("), "{value}: {card}");
    }
    Ok(())
}

/// #15910: a weak test in a `[[test]]` target the manifest declares outside
/// `tests/` is the repair target on every route, including when its file name
/// holds a literal `%` (spelled `%25` in stable path text): the MCP gate asks
/// the manifest about the native name, as the CLI gate does.
#[test]
fn declared_test_target_is_ready_with_one_fix_site_on_every_route() -> Result<(), String> {
    let lib = |op: &str| {
        format!(
            "pub fn discount(qty: u32) -> u32 {{\n    if qty {op} 10 {{ 5 }} else {{ 0 }}\n}}\n"
        )
    };
    for (native, shown) in [
        ("spec/discount.rs", "spec/discount.rs"),
        ("spec/discount%.rs", "spec/discount%25.rs"),
    ] {
        let fixture = Fixture::create(
            "declared-target",
            &[
                (
                    "Cargo.toml",
                    format!(
                        "{CARGO_TOML}\n[[test]]\nname = \"boundary_checks\"\npath = \"{native}\"\n"
                    ),
                ),
                ("src/lib.rs", lib(">=")),
                (
                    native,
                    "use fx::discount;\n#[test]\nfn total_positive() {\n    assert!(discount(12) > 0);\n}\n".to_string(),
                ),
                (".gitignore", "target/\n.ripr/\n".to_string()),
            ],
            &[("src/lib.rs", lib(">"))],
        )?;
        let mut mcp = Mcp::spawn(&fixture.0)?;
        let refresh = mcp.tool("ripr_refresh", json!({}))?;
        if refresh["attempt"]["state"] != "completed" {
            return Err(format!("{native}: refresh did not complete: {refresh}"));
        }
        let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
        let items = gaps["items"].as_array().ok_or("gap list omitted items")?;
        let [item] = items.as_slice() else {
            return Err(format!(
                "{native}: fixture must yield exactly one item: {gaps}"
            ));
        };
        let canonical_id = item["canonical_id"].as_str().ok_or("item omitted id")?;
        let finding_id = item["finding_id"].as_str().unwrap_or(canonical_id);
        assert_eq!(
            item["repair_packet_ready"], true,
            "{native} list_gaps: {item}"
        );

        let prepare = mcp.tool(
            "ripr_prepare_repair",
            json!({ "canonical_id": canonical_id }),
        )?;
        assert_eq!(
            prepare["repair_packet_ready"], true,
            "{native} prepare: {prepare}"
        );
        assert_eq!(prepare["allowed_edit_surface"], json!([shown]), "{prepare}");

        let card = mcp.tool(
            "ripr_get_repair_card",
            json!({ "canonical_id": canonical_id }),
        )?;
        assert!(card["failure"].is_null(), "{native} card refused: {card}");
        assert_eq!(card["card"]["allowed_files"], json!([shown]), "{card}");

        let output = ripr()
            .current_dir(&fixture.0)
            .args(["repair", finding_id, "--root", "."])
            .output()
            .map_err(|e| e.to_string())?;
        let cli = String::from_utf8_lossy(&output.stdout).to_string();
        assert!(
            cli.contains("Ready to repair")
                && cli.contains(&format!("Files you may change: {shown}")),
            "{native}: the CLI names the same ready item and edit file:\n{cli}"
        );
    }
    Ok(())
}

/// With two weak direct tests the MCP edit surface must be the file the CLI
/// names as the test to extend, not whichever related test sorts first.
#[test]
fn two_weak_tests_name_the_same_edit_file_on_every_route() -> Result<(), String> {
    let lib = |op: &str| {
        format!(
            "pub fn discount(qty: u32) -> u32 {{\n    if qty {op} 10 {{ 5 }} else {{ 0 }}\n}}\n"
        )
    };
    let fixture = Fixture::create(
        "two-weak",
        &[
            ("Cargo.toml", CARGO_TOML.to_string()),
            ("src/lib.rs", lib(">=")),
            (
                "tests/aaa_first.rs",
                "use fx::discount;\n#[test]\nfn also_positive() {\n    assert!(discount(15) >= 1);\n}\n".to_string(),
            ),
            (
                "tests/discount.rs",
                "use fx::discount;\n#[test]\nfn total_positive() {\n    assert!(discount(12) > 0);\n}\n".to_string(),
            ),
            (".gitignore", "target/\n.ripr/\n".to_string()),
        ],
        &[("src/lib.rs", lib(">"))],
    )?;
    let mut mcp = Mcp::spawn(&fixture.0)?;
    mcp.tool("ripr_refresh", json!({}))?;
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let [item] = gaps["items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    else {
        return Err(format!("fixture must yield exactly one item: {gaps}"));
    };
    let canonical_id = item["canonical_id"].as_str().ok_or("item omitted id")?;
    let finding_id = item["finding_id"].as_str().unwrap_or(canonical_id);
    let output = ripr()
        .current_dir(&fixture.0)
        .args(["repair", finding_id, "--root", "."])
        .output()
        .map_err(|e| e.to_string())?;
    let cli = String::from_utf8_lossy(&output.stdout).to_string();
    let cli_file = cli
        .split("Files you may change: ")
        .nth(1)
        .and_then(|rest| rest.lines().next())
        .map(str::trim)
        .ok_or_else(|| format!("CLI named no edit file:\n{cli}"))?
        .to_string();
    let prepare = mcp.tool(
        "ripr_prepare_repair",
        json!({ "canonical_id": canonical_id }),
    )?;
    let card = mcp.tool(
        "ripr_get_repair_card",
        json!({ "canonical_id": canonical_id }),
    )?;
    if prepare["repair_packet_ready"] == true {
        assert_eq!(
            prepare["allowed_edit_surface"],
            json!([cli_file]),
            "{prepare}"
        );
    } else {
        // Fail-closed is acceptable; naming a different edit file is not.
        assert!(prepare["allowed_edit_surface"].is_null(), "{prepare}");
    }
    assert_eq!(card["card"]["allowed_files"], json!([cli_file]), "{card}");
    Ok(())
}

/// #11111 burn-down: `ripr agent stub` refuses an async owner, so neither
/// surface may offer that stub command as the route. The MCP server reads the
/// workspace sources like the CLI does and carries the same named refusal.
#[test]
fn async_owner_refusal_names_the_stub_refusal_on_both_surfaces() -> Result<(), String> {
    let lib = |op: &str| format!("pub async fn dbl(x: i32) -> i32 {{\n    x {op} 2\n}}\n");
    let fixture = Fixture::create(
        "async-owner",
        &[
            ("Cargo.toml", CARGO_TOML.to_string()),
            ("src/lib.rs", lib("*")),
            (
                "tests/p.rs",
                "use fx::dbl;\n\n#[test]\nfn dbl_positive() {\n    let v = block_on(dbl(2));\n    assert!(v > 0);\n}\nfn block_on<T>(_f: impl std::future::Future<Output = T>) -> T {\n    unimplemented!()\n}\n".to_string(),
            ),
            (".gitignore", "target/\n.ripr/\n".to_string()),
        ],
        &[("src/lib.rs", lib("+"))],
    )?;
    let seen = observe(&fixture)?;
    let named = "ripr cannot write a fill-in skeleton here because the owner is async";
    assert!(
        seen.repair_text.contains(named) && !seen.repair_text.contains("--kind return_value"),
        "precondition: the CLI names the stub's own refusal:\n{}",
        seen.repair_text
    );
    assert_eq!(
        seen.prepare_reason, "seam_gate_refused",
        "{}",
        seen.prepare_detail
    );
    assert!(
        seen.prepare_detail.contains(named)
            && !seen.prepare_detail.contains("--kind return_value")
            && !seen.prepare_detail.contains("--root"),
        "MCP must carry the same named refusal, with no stub command and no --root: {}",
        seen.prepare_detail
    );
    Ok(())
}

/// The `ripr agent stub` command quoted in `text`, as argv words after `ripr`.
fn quoted_stub_command(text: &str) -> Option<Vec<String>> {
    text.split('`')
        .find(|part| part.starts_with("ripr agent stub "))
        .map(command_words)
}

/// The words after `ripr` of a printed command. A root such as
/// `RUNNER~1` is printed in quotes, which the shell removes; the
/// fixture paths hold no space.
fn command_words(command: &str) -> Vec<String> {
    command
        .split_whitespace()
        .skip(1)
        .map(|word| word.trim_matches(['"', '\'']).to_string())
        .collect()
}

/// Runs a printed stub command (from `root`, with `--json`) and returns the
/// stub's seam id, or the refusal document when it refuses.
fn replay_stub(root: &Path, words: &[String]) -> Result<String, String> {
    let output = ripr()
        .current_dir(root)
        .args(words)
        .arg("--json")
        .output()
        .map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let doc: Value = serde_json::from_str(&stdout).map_err(|e| format!("{e}: {stdout}"))?;
    if !doc["refusal"].is_null() {
        return Err(format!(
            "printed command {words:?} refused: {}",
            doc["refusal"]
        ));
    }
    doc["seam_id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("stub named no seam: {stdout}"))
}

/// #15641: one changed field on a construction line that holds two
/// field seams. The stub command `ripr repair` prints and the one
/// `ripr_prepare_repair` carries, run exactly as printed, produce the changed
/// field's stub, not its sibling's; the location form for that line refuses as
/// ambiguous (control), and the lone return seam keeps the runnable location
/// form.
#[test]
fn ambiguous_field_line_stub_commands_run_and_target_the_changed_field() -> Result<(), String> {
    let lib = |n: u32| {
        format!(
            "pub struct Config {{\n    pub retries: u32,\n    pub verbose: bool,\n}}\n\npub fn new() -> Config {{\n    Config {{ retries: {n}, verbose: false }}\n}}\n"
        )
    };
    let fixture = Fixture::create(
        "ambiguous-field-line",
        &[
            ("Cargo.toml", CARGO_TOML.to_string()),
            ("src/lib.rs", lib(3)),
            (
                "tests/c.rs",
                "use fx::new;\n#[test]\nfn builds() {\n    let _c = new();\n}\n".to_string(),
            ),
            (".gitignore", "target/\n.ripr/\n".to_string()),
        ],
        &[("src/lib.rs", lib(5))],
    )?;
    let root = fixture.0.as_path();
    // Control: the location form refuses and names both field seams.
    let at = ripr()
        .current_dir(root)
        .args([
            "agent",
            "stub",
            "--root",
            ".",
            "--at",
            "src/lib.rs:7",
            "--kind",
            "field_construction",
            "--json",
        ])
        .output()
        .map_err(|e| e.to_string())?;
    let at: Value = serde_json::from_slice(&at.stdout).map_err(|e| e.to_string())?;
    assert_eq!(at["refusal"]["kind"], "selector_ambiguous", "{at}");
    let reason = at["refusal"]["reason"].as_str().unwrap_or_default();
    let field_ids: Vec<&str> = reason
        .split("--seam-id ")
        .skip(1)
        .filter_map(|rest| rest.split([',', ' ']).next())
        .collect();
    assert_eq!(
        field_ids.len(),
        2,
        "precondition, two field seams: {reason}"
    );

    let mut mcp = Mcp::spawn(root)?;
    let refresh = mcp.tool("ripr_refresh", json!({}))?;
    if refresh["attempt"]["state"] != "completed" {
        return Err(format!("refresh did not complete: {refresh}"));
    }
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let items = gaps["items"].as_array().ok_or("gap list omitted items")?;
    let mut field_seen = false;
    let mut return_seen = false;
    for item in items {
        let canonical_id = item["canonical_id"].as_str().ok_or("item omitted id")?;
        let finding_id = item["finding_id"].as_str().unwrap_or(canonical_id);
        let field = canonical_id.contains(":field_construction:");
        let prepare = mcp.tool(
            "ripr_prepare_repair",
            json!({ "canonical_id": canonical_id }),
        )?;
        let detail = prepare["ineligibility"]["detail"]
            .as_str()
            .unwrap_or_default();
        let repair = ripr()
            .current_dir(root)
            .args(["repair", finding_id, "--root", "."])
            .output()
            .map_err(|e| e.to_string())?;
        let repair_text = String::from_utf8_lossy(&repair.stderr).to_string();
        let gap_seam = repair_text
            .split("names gap `")
            .nth(1)
            .and_then(|rest| rest.split('`').next())
            .ok_or_else(|| format!("repair named no gap: {repair_text}"))?
            .to_string();
        let cli = quoted_stub_command(&repair_text)
            .ok_or_else(|| format!("repair printed no stub command: {repair_text}"))?;
        let from_mcp = quoted_stub_command(detail)
            .ok_or_else(|| format!("prepare carried no stub command: {prepare}"))?;
        let mut commands = vec![cli.clone(), from_mcp.clone()];
        if let Some(route) = prepare["next"]["stub_route"]["command"].as_str() {
            commands.push(command_words(route));
        }
        for words in &commands {
            let stubbed = replay_stub(root, words)?;
            assert_eq!(stubbed, gap_seam, "{words:?} must stub the gap's own seam");
        }
        if field {
            field_seen = true;
            assert!(cli.contains(&"--seam-id".to_string()), "{cli:?}");
            assert!(from_mcp.contains(&"--seam-id".to_string()), "{from_mcp:?}");
            assert!(
                field_ids.contains(&gap_seam.as_str()),
                "{gap_seam} vs {field_ids:?}"
            );
            let sibling = field_ids
                .iter()
                .find(|id| **id != gap_seam)
                .ok_or("no sibling")?;
            assert!(
                !cli.contains(&(*sibling).to_string()),
                "the sibling {sibling} must not be named"
            );
            assert!(
                canonical_id.contains("retries"),
                "the changed field is retries: {canonical_id}"
            );
        } else {
            return_seen = true;
            assert!(
                cli.contains(&"--at".to_string()),
                "lone seam keeps --at: {cli:?}"
            );
        }
    }
    assert!(
        field_seen && return_seen,
        "fixture must yield the field and return gaps: {gaps}"
    );
    Ok(())
}

/// #11978: a changed constant is `static_unknown`, a family `--kind` rejects;
/// its stub is for the consumer's seam. MCP must name the line and kind
/// `ripr check` prints, as a command that runs.
#[test]
fn changed_const_stub_route_names_the_consumer_line_and_kind_check_prints() -> Result<(), String> {
    let lib = |n: u32| {
        format!(
            "pub const LIMIT: u32 = {n};\n\npub fn over(x: u32) -> bool {{\n    x > LIMIT\n}}\n"
        )
    };
    let fixture = Fixture::create(
        "changed-const-stub-route",
        &[
            ("Cargo.toml", CARGO_TOML.to_string()),
            ("src/lib.rs", lib(9)),
            (".gitignore", "target/\n.ripr/\n".to_string()),
        ],
        &[("src/lib.rs", lib(10))],
    )?;
    let root = fixture.0.as_path();
    let check = ripr()
        .current_dir(root)
        .args(["check", "--root", ".", "--base", "main"])
        .output()
        .map_err(|e| e.to_string())?;
    let check = String::from_utf8_lossy(&check.stdout).to_string();

    let mut mcp = Mcp::spawn(root)?;
    let refresh = mcp.tool("ripr_refresh", json!({}))?;
    if refresh["attempt"]["state"] != "completed" {
        return Err(format!("refresh did not complete: {refresh}"));
    }
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let items = gaps["items"].as_array().ok_or("gap list omitted items")?;
    assert_eq!(items.len(), 1, "one changed constant: {gaps}");
    let prepare = mcp.tool(
        "ripr_prepare_repair",
        json!({ "canonical_id": items[0]["canonical_id"] }),
    )?;
    let route = &prepare["next"]["stub_route"];
    let command = route["command"]
        .as_str()
        .ok_or_else(|| format!("no stub route: {prepare}"))?;
    let words: Vec<String> = command
        .split_whitespace()
        .skip(1)
        .map(str::to_string)
        .collect();
    let [.., at_flag, at, kind_flag, kind] = words.as_slice() else {
        return Err(format!("unexpected command shape: {command}"));
    };
    assert_eq!((at_flag.as_str(), at.as_str()), ("--at", "src/lib.rs:4"));
    assert_eq!(kind_flag, "--kind");
    assert_ne!(kind, "static_unknown", "{command}");
    // `check` adds `--root`; the selector itself must be the same.
    assert!(
        check.contains(&format!("--at {at} --kind {kind}\n")),
        "`ripr check` must print the same selector as {command}: {check}"
    );
    assert_eq!(
        route["at_target"],
        json!({ "requested_line": 1, "nearest_line": 4 })
    );
    replay_stub(root, &words)?;
    Ok(())
}

// The Python fixture needs the Python adapter compiled in to yield a listed
// item at all (the Rust-only feature lane builds without it).
#[cfg(feature = "lang-python")]
#[test]
fn item_no_seam_resolves_carries_the_cli_cause_on_prepare_and_card() -> Result<(), String> {
    for (name, test) in [
        (
            "py-weak",
            "def test_boundary():\n    assert discounted_total(100, 100) > 0\n",
        ),
        (
            "py-strong",
            "def test_boundary():\n    assert discounted_total(100, 100) == 90\n    assert discounted_total(101, 100) == 91\n    assert discounted_total(99, 100) == 99\n",
        ),
    ] {
        let fixture = Fixture::python(name, test)?;
        // The strong test pins the boundary, so that item is `exposed`, but the
        // gate refuses it as Rust-only rather than already gripped, so the
        // default list still names it (#14327).
        let seen = observe(&fixture)?;
        let cause = "covers Rust files only";
        assert!(
            seen.repair_text.contains(cause),
            "{name}: precondition, the CLI repair gate names the Rust-only inventory:\n{}",
            seen.repair_text
        );
        assert_eq!(
            seen.prepare_reason, "seam_not_found",
            "{name}: {}",
            seen.prepare_detail
        );
        assert!(
            seen.prepare_detail.contains(cause),
            "{name}: prepare must carry the CLI's cause: {}",
            seen.prepare_detail
        );
        assert_eq!(seen.card_code.as_deref(), Some("seam_not_found"), "{name}");
        assert!(
            seen.card_detail.contains(cause),
            "{name}: card must carry the CLI's cause: {}",
            seen.card_detail
        );
        // #16978: the terminal card refusal routes where prepare routes,
        // never back to re-listing ids and retrying the card forever.
        assert_eq!(
            seen.prepare_next_tool.as_deref(),
            Some("ripr_get_gap"),
            "{name}: prepare routes to the gap read"
        );
        assert_eq!(
            seen.card_remedy["tool"], "ripr_get_gap",
            "{name}: card remedy must match prepare's route: {}",
            seen.card_remedy
        );
        assert_eq!(
            seen.card_remedy["retry_stated"], false,
            "{name}: a terminal card refusal is not retry-safe: {}",
            seen.card_remedy
        );
        assert!(
            !seen.check_class.is_empty(),
            "{name}: the item must be a listed check class"
        );
    }
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn prepare_names_the_runnable_python_gap_route() -> Result<(), String> {
    let tests = "def test_below_boundary():\n    assert discounted_total(99, 100) == 99\n\ndef test_above_boundary():\n    assert discounted_total(101, 100) == 91\n";
    let fixture = Fixture::python("py-gap-route", tests)?;
    let mut mcp = Mcp::spawn(&fixture.0)?;
    let refresh = mcp.tool(
        "ripr_refresh",
        json!({"base": "HEAD~1", "source": "committed"}),
    )?;
    assert_eq!(refresh["attempt"]["state"], "completed", "{refresh}");
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let id = gaps["items"][0]["canonical_id"]
        .as_str()
        .ok_or_else(|| format!("missing canonical gap: {gaps}"))?;
    assert_eq!(gaps["items"][0]["class"], "weakly_exposed", "{gaps}");
    assert!(id.starts_with("gap:python:"), "{id}");
    let prepare = mcp.tool("ripr_prepare_repair", json!({"canonical_id": id}))?;
    assert_eq!(prepare["repair_packet_ready"], false, "{prepare}");
    assert_eq!(
        prepare["ineligibility"]["reason"], "seam_not_found",
        "{prepare}"
    );
    assert_eq!(prepare["attempt"], Value::Null, "{prepare}");
    assert_eq!(prepare["next"]["kind"], "run_cli_repair", "{prepare}");
    let route = &prepare["next"]["cli_repair_route"];
    assert_eq!(route["gap_id"], id, "{route}");
    assert_eq!(route["base"], "HEAD~1", "{route}");
    assert_eq!(route["phase"], "before", "{route}");
    assert_eq!(route["run_from"], "the repository root", "{route}");
    let quote = if cfg!(windows) { '"' } else { '\'' };
    assert_eq!(
        route["command"],
        format!(
            "ripr agent repair --gap-id {quote}{id}{quote} --base {quote}HEAD~1{quote} --phase before"
        ),
        "{route}"
    );
    fixture.write_all(&[("pricing.py", python_source(">="))])?;
    // A source or related test edited after the refresh is refused as a
    // stale snapshot (#20432), so no route is offered over it.
    let dirty = mcp.tool("ripr_prepare_repair", json!({"canonical_id": id}))?;
    assert!(dirty.to_string().contains("stale_snapshot"), "{dirty}");
    assert!(dirty.pointer("/next/cli_repair_route").is_none(), "{dirty}");
    fixture.write_all(&[("pricing.py", python_source(">"))])?;

    let gap_id = route["gap_id"].as_str().ok_or("missing route gap id")?;
    let base = route["base"].as_str().ok_or("missing route base")?;
    let phase = route["phase"].as_str().ok_or("missing route phase")?;
    let run_route = || {
        ripr()
            .current_dir(&fixture.0)
            .args([
                "agent", "repair", "--gap-id", gap_id, "--base", base, "--phase", phase,
            ])
            .output()
            .map_err(|e| e.to_string())
    };

    let committed_tests = format!("from pricing import discounted_total\n{tests}");
    fixture.write_all(&[(
        "test_p.py",
        format!(
            "{committed_tests}\ndef test_exact_boundary():\n    assert discounted_total(100, 100) == 100\n"
        ),
    )])?;
    let refused = run_route()?;
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(3), "{stderr}");
    assert!(
        stderr.contains("the repair packet is not ready"),
        "{stderr}"
    );
    // A source or related test edited after the refresh is refused as a
    // stale snapshot (#20432), so no route is offered over it.
    let dirty = mcp.tool("ripr_prepare_repair", json!({"canonical_id": id}))?;
    assert!(dirty.to_string().contains("stale_snapshot"), "{dirty}");
    assert!(dirty.pointer("/next/cli_repair_route").is_none(), "{dirty}");

    fixture.write_all(&[("test_p.py", committed_tests)])?;
    let restored = mcp.tool("ripr_prepare_repair", json!({"canonical_id": id}))?;
    assert_eq!(restored["next"]["kind"], "run_cli_repair", "{restored}");
    assert_eq!(&restored["next"]["cli_repair_route"], route, "{restored}");
    let output = run_route()?;
    assert!(
        output.status.success(),
        "MCP route did not start:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        fixture
            .0
            .join("target/ripr/workflow/gap-repair-packet.json")
            .is_file()
    );
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn prepare_names_the_runnable_typescript_gap_route() -> Result<(), String> {
    let fixture = Fixture::typescript("ts-gap-route")?;
    let mut mcp = Mcp::spawn(&fixture.0)?;
    let refresh = mcp.tool(
        "ripr_refresh",
        json!({"base": "HEAD~1", "source": "committed"}),
    )?;
    assert_eq!(refresh["attempt"]["state"], "completed", "{refresh}");
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let id = gaps["items"][0]["canonical_id"]
        .as_str()
        .ok_or_else(|| format!("missing canonical gap: {gaps}"))?;
    assert_eq!(gaps["items"][0]["class"], "weakly_exposed", "{gaps}");
    assert!(
        id.starts_with("probe:src_pricing.ts:typescript_preview:"),
        "{id}"
    );
    let prepare = mcp.tool("ripr_prepare_repair", json!({"canonical_id": id}))?;
    assert_eq!(prepare["repair_packet_ready"], false, "{prepare}");
    assert_eq!(
        prepare["ineligibility"]["reason"], "seam_not_found",
        "{prepare}"
    );
    assert_eq!(prepare["attempt"], Value::Null, "{prepare}");
    assert_eq!(prepare["next"]["kind"], "run_cli_repair", "{prepare}");
    let route = &prepare["next"]["cli_repair_route"];
    let route_gap = route["gap_id"]
        .as_str()
        .ok_or_else(|| format!("missing route gap id: {route}"))?;
    assert!(
        route_gap.starts_with("gap:typescript:typescript_preview:"),
        "{route}"
    );
    assert_ne!(route_gap, id, "the CLI gap id is not the MCP probe id");
    assert_eq!(route["base"], "HEAD~1", "{route}");
    assert_eq!(route["phase"], "before", "{route}");
    assert_eq!(route["run_from"], "the repository root", "{route}");
    assert_eq!(
        prepare["next"]["mcp"]["arguments"]["canonical_id"], id,
        "the MCP follow-up keeps the item id MCP can resolve: {prepare}"
    );
    let reread = mcp.tool("ripr_get_gap", prepare["next"]["mcp"]["arguments"].clone())?;
    assert_eq!(reread["item"]["canonical_id"], id, "{reread}");
    let quote = if cfg!(windows) { '"' } else { '\'' };
    assert_eq!(
        route["command"],
        format!(
            "ripr agent repair --gap-id {route_gap} --base {quote}HEAD~1{quote} --phase before"
        ),
        "{route}"
    );

    let pricing_path = fixture.0.join("src/pricing.ts");
    let committed_pricing = std::fs::read_to_string(&pricing_path).map_err(|e| e.to_string())?;
    fixture.write_all(&[(
        "src/pricing.ts",
        committed_pricing.replace(">= DISCOUNT_THRESHOLD", "> DISCOUNT_THRESHOLD"),
    )])?;
    let dirty = mcp.tool("ripr_prepare_repair", json!({"canonical_id": id}))?;
    // The snapshot no longer describes the file, so no route is offered.
    assert_eq!(dirty["failure"]["code"], "stale_snapshot", "{dirty}");
    assert!(dirty.get("next").is_none(), "{dirty}");
    fixture.write_all(&[("src/pricing.ts", committed_pricing)])?;

    let gap_id = route["gap_id"].as_str().ok_or("missing route gap id")?;
    let base = route["base"].as_str().ok_or("missing route base")?;
    let phase = route["phase"].as_str().ok_or("missing route phase")?;
    let run_route = || {
        ripr()
            .current_dir(&fixture.0)
            .args([
                "agent", "repair", "--gap-id", gap_id, "--base", base, "--phase", phase,
            ])
            .output()
            .map_err(|e| e.to_string())
    };

    let committed_tests = typescript_threshold_test().to_string();
    fixture.write_all(&[(
        "test/pricing.test.ts",
        format!(
            "{committed_tests}\ndescribe(\"discountedTotal at the threshold\", () => {{\n  it(\"discounts the threshold itself\", () => {{\n    expect(discountedTotal(10000)).toBe(9500);\n  }});\n}});\n"
        ),
    )])?;
    let refused = run_route()?;
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(3), "{stderr}");
    assert!(
        stderr.contains("the repair packet is not ready"),
        "{stderr}"
    );
    let dirty = mcp.tool("ripr_prepare_repair", json!({"canonical_id": id}))?;
    assert_eq!(dirty["failure"]["code"], "stale_snapshot", "{dirty}");
    assert!(dirty.get("next").is_none(), "{dirty}");

    fixture.write_all(&[("test/pricing.test.ts", committed_tests)])?;
    let restored = mcp.tool("ripr_prepare_repair", json!({"canonical_id": id}))?;
    assert_eq!(restored["next"]["kind"], "run_cli_repair", "{restored}");
    assert_eq!(&restored["next"]["cli_repair_route"], route, "{restored}");
    let output = run_route()?;
    assert!(
        output.status.success(),
        "MCP route did not start:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        fixture
            .0
            .join("target/ripr/workflow/gap-repair-packet.json")
            .is_file()
    );
    Ok(())
}

#[test]
fn prepare_keeps_the_manual_route_for_an_unbound_rust_gap() -> Result<(), String> {
    let lib = |k: &str| format!("pub fn scale() -> u32 {{\n    let k = {k};\n    k + 1\n}}\n");
    let fixture = Fixture::create(
        "rust-unbound-static-unknown",
        &[
            ("Cargo.toml", CARGO_TOML.to_string()),
            ("src/lib.rs", lib("2")),
        ],
        &[("src/lib.rs", lib("3"))],
    )?;
    let mut mcp = Mcp::spawn(&fixture.0)?;
    let refresh = mcp.tool("ripr_refresh", json!({"source": "committed"}))?;
    assert_eq!(refresh["attempt"]["state"], "completed", "{refresh}");
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let id = gaps["items"][0]["canonical_id"]
        .as_str()
        .ok_or_else(|| format!("missing canonical gap: {gaps}"))?;
    assert!(
        id.starts_with("gap:rust:src/lib.rs:scale:static_unknown:"),
        "{id}"
    );
    let prepare = mcp.tool("ripr_prepare_repair", json!({"canonical_id": id}))?;
    assert_eq!(prepare["repair_packet_ready"], false, "{prepare}");
    assert_eq!(
        prepare["ineligibility"]["reason"], "seam_not_found",
        "{prepare}"
    );
    assert_eq!(prepare["attempt"], Value::Null, "{prepare}");
    assert_eq!(prepare["next"]["kind"], "write_test_by_hand", "{prepare}");
    assert_eq!(prepare["next"]["mcp"]["tool"], "ripr_get_gap", "{prepare}");
    assert!(
        prepare["next"].get("cli_repair_route").is_none(),
        "{prepare}"
    );
    Ok(())
}

/// RIPR-SPEC-0370: an inclusive loop-range edit is a `return_value` gap, not
/// `static_unknown`. Prepare must stay on the manual route, not invent a packet.
#[test]
fn prepare_keeps_the_manual_route_for_loop_range_return_value_gap() -> Result<(), String> {
    let lib = |range: &str| {
        format!(
            "pub fn sum_to(n: u32) -> u32 {{\n    let mut total = 0;\n    for i in {range} {{\n        total += i;\n    }}\n    total\n}}\n"
        )
    };
    let fixture = Fixture::create(
        "rust-loop-range-return-value",
        &[
            ("Cargo.toml", CARGO_TOML.to_string()),
            ("src/lib.rs", lib("0..n")),
        ],
        &[("src/lib.rs", lib("0..=n"))],
    )?;
    let mut mcp = Mcp::spawn(&fixture.0)?;
    let refresh = mcp.tool("ripr_refresh", json!({"source": "committed"}))?;
    assert_eq!(refresh["attempt"]["state"], "completed", "{refresh}");
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let id = gaps["items"][0]["canonical_id"]
        .as_str()
        .ok_or_else(|| format!("missing canonical gap: {gaps}"))?;
    assert_eq!(
        id, "gap:rust:src/lib.rs:sum_to:return_value:return_value:0..=n",
        "{gaps}"
    );
    let prepare = mcp.tool("ripr_prepare_repair", json!({"canonical_id": id}))?;
    assert_eq!(prepare["repair_packet_ready"], false, "{prepare}");
    assert_eq!(
        prepare["ineligibility"]["reason"], "seam_gate_refused",
        "{prepare}"
    );
    assert!(
        prepare["ineligibility"]["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("repair route not ready")),
        "{prepare}"
    );
    assert_eq!(prepare["attempt"], Value::Null, "{prepare}");
    assert_eq!(prepare["next"]["kind"], "write_test_by_hand", "{prepare}");
    assert_eq!(prepare["next"]["mcp"]["tool"], "ripr_get_gap", "{prepare}");
    assert!(
        prepare["next"].get("cli_repair_route").is_none(),
        "{prepare}"
    );
    Ok(())
}

const WEAK_TESTS: &str = "#[test]\nfn below() { assert_eq!(discounted_total(50,100),50); }\n#[test]\nfn above() { assert_eq!(discounted_total(10000,100),9990); }\n";

/// Run a projected command string through the shell, exactly as printed, with
/// the built binary first on `PATH`.
#[cfg(unix)]
fn run_as_printed(root: &Path, command: &str) -> Result<std::process::Output, String> {
    let binary_dir = Path::new(env!("CARGO_BIN_EXE_ripr"))
        .parent()
        .ok_or("the ripr binary has no parent directory")?;
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(
        std::iter::once(binary_dir.to_path_buf()).chain(std::env::split_paths(&path)),
    )
    .map_err(|e| e.to_string())?;
    Command::new("sh")
        .args(["-c", command])
        .env("PATH", path)
        .current_dir(root)
        .output()
        .map_err(|e| e.to_string())
}

/// #20435: an agent that follows only the prepare packet reaches a durable
/// receipt. The projected command carries the gap id and the analyzed base
/// (the resolved default, or the caller's explicit one, including a ref name
/// that needs shell quoting), runs as printed from the repository root, starts
/// the attempt for the same item, and that attempt's receipt reads `improved`
/// after the focused test edit.
#[cfg(unix)]
#[test]
fn ready_prepare_packet_command_reaches_a_durable_receipt() -> Result<(), String> {
    const HOSTILE_REF: &str = "it's$(x)";
    for (refresh_arguments, base) in [
        (json!({}), "main"),
        (json!({ "base": "HEAD~1" }), "HEAD~1"),
        (json!({ "base": HOSTILE_REF }), HOSTILE_REF),
    ] {
        let fixture = Fixture::rust("durable-route", Some(WEAK_TESTS))?;
        fixture.git(&["branch", HOSTILE_REF, "main"])?;
        let mut mcp = Mcp::spawn(&fixture.0)?;
        let (id, prepare) = refresh_and_prepare(&mut mcp, refresh_arguments.clone())?;
        assert_eq!(prepare["repair_packet_ready"], true, "{prepare}");
        let route = &prepare["next"]["cli_repair_route"];
        assert_eq!(route["gap_id"], id.as_str(), "{prepare}");
        assert_eq!(route["base"], base, "{prepare}");
        assert_eq!(route["phase"], "before", "{prepare}");
        assert_eq!(route["run_from"], "the repository root", "{prepare}");
        let limitation = prepare["command_route_limitation"]
            .as_str()
            .ok_or("missing limitation")?;
        assert!(
            limitation.contains("next.cli_repair_route.command"),
            "{limitation}"
        );

        let command = route["command"].as_str().ok_or("missing command")?;
        assert!(
            command.starts_with("ripr agent repair --gap-id ")
                && command.ends_with(" --root . --phase before"),
            "{command}"
        );
        let started = run_as_printed(&fixture.0, command)?;
        assert!(
            started.status.success(),
            "projected command did not start: {command}\n{}",
            String::from_utf8_lossy(&started.stderr)
        );
        let held = mcp.tool("ripr_prepare_repair", json!({ "canonical_id": id }))?;
        assert_eq!(
            held["ineligibility"]["reason"], "durable_attempt_awaiting",
            "the CLI attempt must be the one for this item: {held}"
        );
        assert!(held["next"].get("cli_repair_route").is_none(), "{held}");
        let attempt = held["existing_attempt"]["attempt_id"]
            .as_str()
            .ok_or("missing attempt id")?;

        fixture.write_all(&[(
            "tests/p.rs",
            format!(
                "use fx::discounted_total;\n{WEAK_TESTS}#[test]\nfn boundary() {{ assert_eq!(discounted_total(100, 100), 100); }}\n"
            ),
        )])?;
        let finished = ripr()
            .current_dir(&fixture.0)
            .args(["continue", "--root", ".", "--attempt", attempt])
            .output()
            .map_err(|e| e.to_string())?;
        assert!(
            finished.status.success(),
            "{}",
            String::from_utf8_lossy(&finished.stderr)
        );
        let mut recheck = refresh_arguments.clone();
        recheck["source"] = json!("worktree");
        let refreshed = mcp.tool("ripr_refresh", recheck)?;
        assert_eq!(refreshed["attempt"]["state"], "completed", "{refreshed}");
        let receipt = mcp.tool("ripr_get_receipt_status", json!({ "receipt_id": attempt }))?;
        assert_eq!(receipt["status"], "improved", "{receipt}");
    }
    Ok(())
}

fn refresh_and_prepare(mcp: &mut Mcp, arguments: Value) -> Result<(String, Value), String> {
    let refresh = mcp.tool("ripr_refresh", arguments)?;
    assert_eq!(refresh["attempt"]["state"], "completed", "{refresh}");
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let id = gaps["items"][0]["canonical_id"]
        .as_str()
        .ok_or_else(|| format!("missing canonical gap: {gaps}"))?
        .to_string();
    let packet = mcp.tool("ripr_prepare_repair", json!({ "canonical_id": id }))?;
    Ok((id, packet))
}

fn assert_offered(packet: &Value) {
    assert_eq!(packet["repair_packet_ready"], true, "{packet}");
    assert!(
        packet["next"]["cli_repair_route"]["command"].is_string(),
        "{packet}"
    );
}

fn assert_withheld(packet: &Value, reason: &str) {
    assert_eq!(packet["repair_packet_ready"], true, "{packet}");
    assert!(packet["next"].get("cli_repair_route").is_none(), "{packet}");
    let limitation = packet["command_route_limitation"]
        .as_str()
        .unwrap_or_default();
    assert!(limitation.contains(reason), "{reason}: {packet}");
}

/// A hold that names its own way out does not also send the caller to
/// `ripr pilot`, whose commands would be refused for the same reason
/// (#21582 item 8).
fn assert_withheld_with_own_route(packet: &Value, reason: &str, route: &str) {
    assert_withheld(packet, reason);
    let limitation = packet["command_route_limitation"]
        .as_str()
        .unwrap_or_default();
    assert!(limitation.contains(route), "{route}: {limitation}");
    assert!(!limitation.contains("ripr pilot"), "{limitation}");
}

/// #20435 controls: a replayed prepare answers for the workspace as it is now.
/// The command is withdrawn when the tree turns dirty, `HEAD` moves or the
/// base moves, and offered again once that is undone or re-analyzed, while the
/// session transaction stays the same one.
#[test]
fn replayed_prepare_reads_the_durable_command_again() -> Result<(), String> {
    let fixture = Fixture::rust("durable-route-replay", Some(WEAK_TESTS))?;
    fixture.write_all(&[("README.md", "fixture\n".to_string())])?;
    fixture.git(&["add", "-A"])?;
    fixture.git(&["commit", "-qm", "readme"])?;
    let mut mcp = Mcp::spawn(&fixture.0)?;

    // Withheld when the transaction is created, offered after the restore.
    fixture.write_all(&[("README.md", "edited\n".to_string())])?;
    let committed = json!({ "source": "committed" });
    let (id, dirty) = refresh_and_prepare(&mut mcp, committed.clone())?;
    assert_withheld_with_own_route(
        &dirty,
        "uncommitted README.md",
        "commit or stash the change, then run ripr_refresh and call ripr_prepare_repair again",
    );
    fixture.write_all(&[("README.md", "fixture\n".to_string())])?;
    let (_, restored) = refresh_and_prepare(&mut mcp, committed.clone())?;
    assert_offered(&restored);
    assert_eq!(dirty["attempt"], restored["attempt"], "same transaction");

    let prepare = |mcp: &mut Mcp| mcp.tool("ripr_prepare_repair", json!({ "canonical_id": id }));
    fixture.write_all(&[("README.md", "edited again\n".to_string())])?;
    assert_withheld(&prepare(&mut mcp)?, "uncommitted README.md");
    fixture.write_all(&[("README.md", "fixture\n".to_string())])?;
    assert_offered(&prepare(&mut mcp)?);

    // The default build directory is gone: the reason names the directory to
    // create under the root, and creating it brings the command back.
    let target = fixture.0.join("target");
    std::fs::remove_dir_all(&target).map_err(|e| format!("remove target: {e}"))?;
    assert_withheld_with_own_route(
        &prepare(&mut mcp)?,
        "default build directory `target/` under the root, wherever CARGO_TARGET_DIR points",
        "create the directory `target/` under the root, then call ripr_prepare_repair again",
    );
    std::fs::create_dir(&target).map_err(|e| format!("create target: {e}"))?;
    assert_offered(&prepare(&mut mcp)?);

    fixture.git(&["commit", "-qm", "empty", "--allow-empty"])?;
    assert_withheld_with_own_route(
        &prepare(&mut mcp)?,
        "HEAD is not the commit this snapshot analyzed",
        "run ripr_refresh, then call ripr_prepare_repair again",
    );
    let (_, refreshed) = refresh_and_prepare(&mut mcp, committed)?;
    assert_offered(&refreshed);

    fixture.git(&["branch", "-f", "main", "HEAD"])?;
    assert_withheld_with_own_route(
        &prepare(&mut mcp)?,
        "the base no longer names the commit",
        "run ripr_refresh, then call ripr_prepare_repair again",
    );

    // The stored transaction carries no route to go stale.
    let attempt = refreshed["attempt"]["attempt_id"]
        .as_str()
        .ok_or("missing attempt id")?;
    let stored = mcp.tool("ripr_get_repair_attempt", json!({ "attempt_id": attempt }))?;
    assert_eq!(stored["packet"]["repair_packet_ready"], true, "{stored}");
    assert!(
        stored["packet"]["next"].get("cli_repair_route").is_none(),
        "{stored}"
    );
    Ok(())
}

/// #20435: the CLI refuses a Rust repair whose build directory Git does not
/// ignore, so the packet withholds the command with that precondition's text.
#[test]
fn prepare_withholds_the_command_until_the_build_directory_is_ignored() -> Result<(), String> {
    let fixture = Fixture::rust("durable-route-noignore", Some(WEAK_TESTS))?;
    fixture.git(&["rm", "-q", ".gitignore"])?;
    fixture.git(&["commit", "-qm", "no ignore rules"])?;
    let mut mcp = Mcp::spawn(&fixture.0)?;
    let (id, refused) = refresh_and_prepare(&mut mcp, json!({}))?;
    assert_withheld(&refused, "Add `/target/` to the repository's .gitignore");
    let cli = ripr()
        .current_dir(&fixture.0)
        .args([
            "agent", "repair", "--gap-id", &id, "--base", "main", "--root", ".", "--phase",
            "before",
        ])
        .output()
        .map_err(|e| e.to_string())?;
    let stderr = String::from_utf8_lossy(&cli.stderr);
    assert!(
        !cli.status.success() && stderr.contains("to be Git-ignored"),
        "the CLI gate must be the one the packet quotes: {stderr}"
    );
    fixture.write_all(&[(".git/info/exclude", "/target/\n".to_string())])?;
    assert_offered(&mcp.tool("ripr_prepare_repair", json!({ "canonical_id": id }))?);
    Ok(())
}

/// #20435: a staged edit to the inline target refuses the start even when the
/// working copy is back at `HEAD`; the packet reads the same hold.
#[test]
fn prepare_withholds_the_command_over_a_staged_inline_target() -> Result<(), String> {
    let lib = |op: &str| {
        format!(
            "fn discounted_total(amount: i32, limit: i32) -> i32 {{\n    if amount {op} limit {{\n        amount - 10\n    }} else {{\n        amount\n    }}\n}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n}}\n"
        )
    };
    let fixture = Fixture::create(
        "inline-staged",
        &[
            ("Cargo.toml", CARGO_TOML.to_string()),
            ("src/lib.rs", lib(">=")),
            (".gitignore", "target/\n.ripr/\n".to_string()),
        ],
        &[("src/lib.rs", lib(">"))],
    )?;
    let mut mcp = Mcp::spawn(&fixture.0)?;
    let (id, offered) = refresh_and_prepare(&mut mcp, json!({}))?;
    assert_offered(&offered);
    fixture.write_all(&[("src/lib.rs", format!("{}// staged\n", lib(">")))])?;
    fixture.git(&["add", "src/lib.rs"])?;
    fixture.write_all(&[("src/lib.rs", lib(">"))])?;
    let held = mcp.tool("ripr_prepare_repair", json!({ "canonical_id": id }))?;
    assert_withheld(&held, "uncommitted src/lib.rs");
    Ok(())
}

/// #20435: below the Git top-level no attempt can start, and the packet says
/// which restart fixes that.
#[test]
fn prepare_below_the_git_top_level_names_the_server_restart() -> Result<(), String> {
    let base = [
        ("crate/Cargo.toml", CARGO_TOML.to_string()),
        ("crate/src/lib.rs", rust_source(">=")),
        (
            "crate/tests/p.rs",
            format!("use fx::discounted_total;\n{WEAK_TESTS}"),
        ),
        (".gitignore", "target/\n.ripr/\n".to_string()),
    ];
    let fixture = Fixture::create(
        "durable-route-subdirectory",
        &base,
        &[("crate/src/lib.rs", rust_source(">"))],
    )?;
    let mut mcp = Mcp::spawn(&fixture.0.join("crate"))?;
    let (_, packet) = refresh_and_prepare(&mut mcp, json!({}))?;
    assert_withheld(
        &packet,
        "restart the server with `ripr mcp --stdio --root <Git top-level>`",
    );
    Ok(())
}

/// The first object tagged `"kind": "proposed"` anywhere in a card document.
fn proposed_target(value: &Value) -> Option<&Value> {
    match value {
        Value::Object(map) => {
            if map.get("kind").and_then(Value::as_str) == Some("proposed")
                && map.contains_key("file")
            {
                return Some(value);
            }
            map.values().find_map(proposed_target)
        }
        Value::Array(items) => items.iter().find_map(proposed_target),
        _ => None,
    }
}

/// The fixture's first repo-exposure seam id.
fn first_seam_id(fixture: &Fixture) -> Result<String, String> {
    let output = ripr()
        .current_dir(&fixture.0)
        .args([
            "check",
            "--root",
            ".",
            "--mode",
            "draft",
            "--format",
            "repo-exposure-json",
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "repo-exposure failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let seams: Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    seams
        .pointer("/seams/0/seam_id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("fixture produced no seam: {seams}"))
}

/// `ripr agent repair --phase before` on the fixture's first seam: the CLI
/// start gate. `Ok(Some(path))` is the edit cage's `selected_target.path` of
/// the started attempt; `Ok(None)` is a refusal that published no attempt.
fn cli_start_cage_target(fixture: &Fixture) -> Result<Option<String>, String> {
    Ok(cli_start_policy(fixture)?.and_then(|policy| {
        policy
            .pointer("/selected_target/path")
            .and_then(Value::as_str)
            .map(str::to_string)
    }))
}

/// The retained edit-cage policy of a started attempt, or `None` on refusal.
fn cli_start_policy(fixture: &Fixture) -> Result<Option<Value>, String> {
    let seam = first_seam_id(fixture)?;
    let output = ripr()
        .current_dir(&fixture.0)
        .args([
            "agent",
            "repair",
            "--json",
            "--root",
            ".",
            "--seam-id",
            &seam,
            "--phase",
            "before",
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        let published = std::fs::read_dir(fixture.0.join("target/ripr/repair-attempts"))
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
                    .count()
            })
            .unwrap_or(0);
        if published != 0 {
            return Err("a refused start must publish no attempt".to_string());
        }
        return Ok(None);
    }
    let started: Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    let attempt = started
        .pointer("/repair_attempt/attempt_id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("start named no attempt: {started}"))?;
    let read = |path: PathBuf| -> Result<Value, String> {
        let bytes = std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    };
    let manifest = read(
        fixture
            .0
            .join("target/ripr/repair-attempts")
            .join(attempt)
            .join("attempt.json"),
    )?;
    let baseline_path = manifest["artifacts"]
        .as_array()
        .and_then(|artifacts| artifacts.iter().find(|a| a["role"] == "edit_cage_baseline"))
        .and_then(|a| a["path"].as_str())
        .ok_or_else(|| format!("manifest has no edit_cage_baseline: {manifest}"))?;
    let baseline = read(fixture.0.join(baseline_path))?;
    baseline
        .pointer("/policy")
        .cloned()
        .map(Some)
        .ok_or_else(|| format!("baseline has no policy: {baseline}"))
}

/// Move only HEAD during the shared evidence probe, after seam selection.
/// Identical bytes keep dirty-state and source-digest checks from masking a race.
#[cfg(unix)]
fn moving_card_command(fixture: &Fixture) -> Result<Command, String> {
    use std::os::unix::fs::PermissionsExt;
    let dir = fixture.0.join(".git/card-probe");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let git = dir.join("git");
    std::fs::write(
        &git,
        r#"#!/bin/sh
export PATH="$ORIGINAL_PATH"
case " $* " in
  *" --porcelain -z --ignored -- "*)
    git -C "$CARD_ROOT" commit -q --allow-empty -m during-card || exit 1
    ;;
esac
exec git "$@"
"#,
    )
    .map_err(|e| e.to_string())?;
    std::fs::set_permissions(git, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())?;
    let path = std::env::var_os("PATH").ok_or("missing PATH")?;
    let mut command = ripr();
    command
        .env("CARD_ROOT", &fixture.0)
        .env("ORIGINAL_PATH", &path)
        .env(
            "PATH",
            std::env::join_paths(std::iter::once(dir).chain(std::env::split_paths(&path)))
                .map_err(|e| e.to_string())?,
        );
    Ok(command)
}

#[cfg(unix)]
const CARD_TEST: &str = "#[test]\nfn below() { assert_eq!(discounted_total(50,100),50); }\n#[test]\nfn above() { assert_eq!(discounted_total(10000,100),9990); }\n";

#[cfg(unix)]
#[test]
fn cli_card_checks_analysis_head() -> Result<(), String> {
    let fixture = Fixture::rust("cli-head", Some(CARD_TEST))?;
    let head = fixture.git(&["rev-parse", "HEAD"])?;
    let (code, card) = cli_card_for_first_seam(&fixture)?;
    assert_eq!(code, Some(0), "{card}");
    assert_eq!(card["snapshot"]["repository_head"], head);
    fixture.write_all(&[("src/lib.rs", format!("{}\n// draft\n", rust_source(">")))])?;
    let (_, dirty) = cli_card_for_first_seam(&fixture)?;
    assert_eq!(dirty["snapshot"]["currentness"], "accepted_dirty_draft");
    assert_eq!(dirty["snapshot"]["repository_head"], head);
    let output = moving_card_command(&fixture)?
        .current_dir(&fixture.0)
        .args([
            "agent",
            "card",
            "--seam-id",
            first_seam(&fixture)?.as_str(),
            "--json",
        ])
        .output()
        .map_err(|e| e.to_string())?;
    assert_ne!(head, fixture.git(&["rev-parse", "HEAD"])?);
    assert!(!output.status.success(), "issued a card after HEAD moved");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("HEAD changed"),
        "{output:?}"
    );
    assert!(output.stdout.is_empty());
    Ok(())
}

#[cfg(unix)]
#[test]
fn mcp_card_checks_analysis_head() -> Result<(), String> {
    for source in ["committed", "worktree"] {
        let fixture = Fixture::rust(source, Some(CARD_TEST))?;
        let head = fixture.git(&["rev-parse", "HEAD"])?;
        let mut server = Mcp::spawn(&fixture.0)?;
        let args = json!({"source":source});
        let refresh = server.tool("ripr_refresh", args.clone())?;
        assert_eq!(refresh["attempt"]["state"], "completed", "{refresh}");
        let gaps = server.tool("ripr_list_gaps", json!({}))?;
        let id = gaps["items"][0]["canonical_id"]
            .as_str()
            .ok_or("missing canonical id")?;
        let reply = server.tool("ripr_get_repair_card", json!({"canonical_id": id}))?;
        assert_eq!(
            reply["card"]["snapshot"]["repository_head"], head,
            "{reply}"
        );
        drop(server);
        let mut moving = Mcp::spawn_with(&fixture.0, moving_card_command(&fixture)?)?;
        let result = moving.tool("ripr_refresh", args)?;
        assert_ne!(head, fixture.git(&["rev-parse", "HEAD"])?);
        assert!(result.to_string().contains("HEAD changed"), "{result}");
        assert_ne!(result["attempt"]["state"], "completed");
        let reply = moving.tool("ripr_get_repair_card", json!({"canonical_id": id}))?;
        assert!(reply.get("card").is_none(), "{reply}");
    }
    Ok(())
}

fn first_seam(fixture: &Fixture) -> Result<String, String> {
    let seam_output = ripr()
        .current_dir(&fixture.0)
        .args([
            "check",
            "--root",
            ".",
            "--mode",
            "draft",
            "--format",
            "repo-exposure-json",
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if !seam_output.status.success() {
        return Err(format!(
            "repo-exposure failed: {}",
            String::from_utf8_lossy(&seam_output.stderr)
        ));
    }
    let seams: Value = serde_json::from_slice(&seam_output.stdout).map_err(|e| {
        format!(
            "repo-exposure is not JSON ({e}): {}",
            String::from_utf8_lossy(&seam_output.stderr)
                .chars()
                .take(500)
                .collect::<String>()
        )
    })?;
    let seam_id = seams
        .pointer("/seams/0/seam_id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("fixture produced no seam: {seams}"))?;
    Ok(seam_id.to_string())
}

/// `ripr agent card --json` for the fixture's first repo-exposure seam. Both
/// commands must exit successfully so a failed command cannot pass as "none".
fn cli_card_for_first_seam(fixture: &Fixture) -> Result<(Option<i32>, Value), String> {
    let seam_id = first_seam(fixture)?;
    let card_output = ripr()
        .current_dir(&fixture.0)
        .args([
            "agent",
            "card",
            "--root",
            ".",
            "--seam-id",
            &seam_id,
            "--json",
        ])
        .output()
        .map_err(|e| e.to_string())?;
    // A typed refusal (exit 3) legitimately carries its JSON envelope; any
    // other status is an operational failure that must not read as "none".
    let code = card_output.status.code();
    if !matches!(code, Some(0 | 3)) {
        return Err(format!(
            "agent card failed ({code:?}): {}",
            String::from_utf8_lossy(&card_output.stderr)
                .chars()
                .take(500)
                .collect::<String>()
        ));
    }
    let card = serde_json::from_slice(&card_output.stdout).map_err(|e| {
        format!(
            "card is not JSON ({e}): {}",
            String::from_utf8_lossy(&card_output.stderr)
        )
    })?;
    Ok((code, card))
}

/// #13204: a seam whose only repair target is the producer-owned new-test
/// proposal. Through a real finding (real producer, real seam inventory, the
/// MCP server over stdio), MCP discloses the same
/// `proposed_new_test` kind and file the CLI `agent card` projects for the same
/// seam; a seam with no test layout to propose into discloses none.
#[test]
fn proposed_new_test_is_disclosed_by_mcp_and_agrees_with_the_cli_card() -> Result<(), String> {
    let base = [
        ("Cargo.toml", CARGO_TOML.to_string()),
        ("src/lib.rs", rust_source(">=")),
        ("tests/smoke.rs", "#[test]\nfn smoke() {}\n".to_string()),
        (".gitignore", "target/\n.ripr/\n".to_string()),
    ];
    let fixture = Fixture::create("proposed", &base, &[("src/lib.rs", rust_source(">"))])?;

    let mut mcp = Mcp::spawn(&fixture.0)?;
    let refresh = mcp.tool("ripr_refresh", json!({}))?;
    if refresh["attempt"]["state"] != "completed" {
        return Err(format!("refresh did not complete: {refresh}"));
    }
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let items = gaps["items"].as_array().ok_or("gap list omitted items")?;
    if items.len() != 1 {
        return Err(format!("fixture must yield exactly one item: {gaps}"));
    }
    let item = &items[0];
    // #13538: the shared gate admits the proposal as the seam's one repair
    // target, so the item is ready exactly when the CLI start gate admits it.
    assert_eq!(item["repair_packet_ready"], true, "{item}");
    assert!(item["repair_ineligibility"].is_null(), "{item}");
    let disclosed = &item["proposed_new_test"];
    assert_eq!(disclosed["kind"], "integration", "{item}");
    let mcp_file = disclosed["file"]
        .as_str()
        .ok_or_else(|| format!("MCP disclosed no proposed file: {item}"))?;
    assert_eq!(mcp_file, "tests/discounted_total.rs", "{item}");

    // The CLI card for the same seam projects the same kind and file.
    let (card_code, card) = cli_card_for_first_seam(&fixture)?;
    assert_eq!(card_code, Some(0), "the proposal-only card starts: {card}");
    let cli = proposed_target(&card)
        .ok_or_else(|| format!("the CLI card projects no proposed target: {card}"))?;
    assert_eq!(cli["file"].as_str(), Some(mcp_file), "{cli} vs {item}");
    assert_eq!(cli["proposal_kind"], disclosed["kind"], "{cli} vs {item}");

    // Readiness agreement: the CLI start gate admits the same seam, and the
    // edit cage it enforces is the file `ripr_prepare_repair` names. MCP
    // prepares first: once the CLI has started a durable attempt for the
    // seam, MCP discloses it instead of preparing a rival (#15244).
    let canonical_id = item["canonical_id"].as_str().ok_or("item omitted id")?;
    let prepare = mcp.tool(
        "ripr_prepare_repair",
        json!({ "canonical_id": canonical_id }),
    )?;
    assert_eq!(prepare["repair_packet_ready"], true, "{prepare}");
    let cage = cli_start_cage_target(&fixture)?
        .ok_or("the CLI start gate refused the seam MCP lists as ready")?;
    assert_eq!(cage, mcp_file, "CLI cage vs MCP disclosure: {item}");
    assert_eq!(prepare["allowed_edit_surface"], json!([cage]), "{prepare}");
    assert_eq!(prepare["fix_site"]["file"], json!(cage), "{prepare}");
    assert_eq!(
        prepare["fix_site"]["new_test_kind"], "integration",
        "{prepare}"
    );

    // Negative: with no tests/ layout the producer admits no proposal to
    // propose into, so the same item is still held and both surfaces name
    // none (the fixture varies only the layout: the unrelated smoke test).
    let no_layout = Fixture::rust("proposed-none", None)?;
    let mut mcp = Mcp::spawn(&no_layout.0)?;
    mcp.tool("ripr_refresh", json!({}))?;
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let item = gaps["items"]
        .as_array()
        .and_then(|items| items.first())
        .ok_or_else(|| format!("no-layout fixture listed no item: {gaps}"))?;
    assert_eq!(
        item["repair_packet_ready"], false,
        "control stays held: {item}"
    );
    assert!(
        cli_start_cage_target(&no_layout)?.is_none(),
        "the CLI start gate must also refuse the seam with no proposal"
    );
    let no_layout_id = item["canonical_id"].as_str().ok_or("item omitted id")?;
    let held = mcp.tool(
        "ripr_prepare_repair",
        json!({ "canonical_id": no_layout_id }),
    )?;
    assert_eq!(held["repair_packet_ready"], false, "{held}");
    assert!(held["allowed_edit_surface"].is_null(), "{held}");
    assert!(
        item.get("proposed_new_test").is_none(),
        "no proposal may be disclosed without one: {item}"
    );
    let (_, card) = cli_card_for_first_seam(&no_layout)?;
    assert!(
        proposed_target(&card).is_none(),
        "the CLI card must also project no proposal: {card}"
    );
    Ok(())
}

/// #13538: the inline proposal-only path. A private owner with one governed,
/// empty inline test module and no `tests/` layout has the module as its only
/// producer-owned target. The shared verdict is the proposal (not a plain
/// inline test), MCP lists the item ready, and `ripr_prepare_repair` stays
/// confined to the governed module exactly as the CLI cage is, while naming the
/// proposal (no existing test) as its fix site.
#[test]
fn inline_proposal_only_item_is_ready_and_confined_like_the_cli_cage() -> Result<(), String> {
    let lib = |op: &str| {
        format!(
            "fn discounted_total(amount: i32, limit: i32) -> i32 {{\n    if amount {op} limit {{\n        amount - 10\n    }} else {{\n        amount\n    }}\n}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n}}\n"
        )
    };
    let fixture = Fixture::create(
        "inline-proposed",
        &[
            ("Cargo.toml", CARGO_TOML.to_string()),
            ("src/lib.rs", lib(">=")),
            (".gitignore", "target/\n.ripr/\n".to_string()),
        ],
        &[("src/lib.rs", lib(">"))],
    )?;
    let mut mcp = Mcp::spawn(&fixture.0)?;
    mcp.tool("ripr_refresh", json!({}))?;
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let [item] = gaps["items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    else {
        return Err(format!("fixture must yield exactly one item: {gaps}"));
    };
    assert_eq!(item["proposed_new_test"]["kind"], "inline_unit", "{item}");
    assert_eq!(item["proposed_new_test"]["module"], "tests", "{item}");
    assert_eq!(item["repair_packet_ready"], true, "{item}");
    assert!(item["repair_ineligibility"].is_null(), "{item}");

    // MCP prepares before the CLI starts its durable attempt: afterwards MCP
    // discloses that attempt instead of preparing a rival (#15244).
    let canonical_id = item["canonical_id"].as_str().ok_or("item omitted id")?;
    let prepare = mcp.tool(
        "ripr_prepare_repair",
        json!({ "canonical_id": canonical_id }),
    )?;
    let policy = cli_start_policy(&fixture)?
        .ok_or("the CLI start gate refused the seam MCP lists as ready")?;
    assert_eq!(policy["selected_target"]["path"], "src/lib.rs", "{policy}");
    assert_eq!(policy["inline_test_module_target"], true, "{policy}");

    assert_eq!(prepare["repair_packet_ready"], true, "{prepare}");
    assert_eq!(
        prepare["allowed_edit_surface"],
        json!(["src/lib.rs"]),
        "{prepare}"
    );
    assert_eq!(
        prepare["fix_site"]["new_test_kind"], "inline_unit",
        "{prepare}"
    );
    assert_eq!(
        prepare["inline_test_module"]["module"], "tests",
        "{prepare}"
    );
    assert_eq!(
        prepare["inline_test_module"]["file"], "src/lib.rs",
        "{prepare}"
    );
    Ok(())
}

/// What the caller reports about its own run of the focused test at finish.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReportedRun {
    /// The agent passes no `--test-result`.
    None,
    /// The agent reports the new test ran and passed.
    Passed,
    /// The agent reports the new test ran and failed.
    Failed,
    /// The agent reports only an untouched sibling test, which passed
    /// (#16311): the edited test has no reported run.
    SiblingOnly,
}

/// The last line of a `check --format agent` report: its `verify=` record.
fn agent_check_verify_line(fixture: &Fixture, worktree: bool) -> Result<String, String> {
    let mut command = ripr();
    command
        .current_dir(&fixture.0)
        .args(["check", "--quiet", "--format", "agent", "--base", "main"]);
    if worktree {
        command.arg("--worktree");
    }
    let output = command.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "agent check failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .last()
        .map(str::to_string)
        .ok_or_else(|| "agent check printed nothing".to_string())
}

/// #14079: the six-step agent contract, end to end through the portable CLI
/// and the MCP server on one repository, for each thing a caller can report
/// about its own test run.
///
/// 1. both surfaces identify the one gap;
/// 2. both hand out one bounded unit naming the one test file, and edit
///    nothing;
/// 3. the caller makes one test change inside that file;
/// 4. the finish re-records static evidence as `improved`, and both surfaces
///    read the gap as noticed afterwards;
/// 5. execution stays a separate axis: the receipt records that ripr ran
///    nothing, and the caller's reported run (passed, failed or absent) is
///    read back as exactly that, never as the static result and never as
///    "none recorded" once one was recorded;
/// 6. the result is durable: a new MCP server process reads the same attempt,
///    receipt state and digest-bound retained evidence.
#[test]
fn six_step_agent_contract_holds_through_cli_and_mcp() -> Result<(), String> {
    for reported in [
        ReportedRun::None,
        ReportedRun::Passed,
        ReportedRun::Failed,
        ReportedRun::SiblingOnly,
    ] {
        six_step_agent_contract(reported).map_err(|error| format!("{reported:?}: {error}"))?;
    }
    Ok(())
}

fn six_step_agent_contract(reported: ReportedRun) -> Result<(), String> {
    use sha2::{Digest as _, Sha256};
    const TEST_FILE: &str = "tests/p.rs";
    const NEW_TEST: &str = "discounted_total_boundary_test";
    let weak = "#[test]\nfn below() { assert_eq!(discounted_total(50,100),50); }\n#[test]\nfn above() { assert_eq!(discounted_total(10000,100),9990); }\n";
    let fixture = Fixture::rust("six-step", Some(weak))?;
    let read = |path: &str| std::fs::read(fixture.0.join(path)).map_err(|e| format!("{path}: {e}"));
    let run = |args: &[&str]| {
        ripr()
            .current_dir(&fixture.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())
    };
    let stdout_json = |output: &std::process::Output| -> Result<Value, String> {
        serde_json::from_slice(&output.stdout).map_err(|e| {
            format!(
                "stdout is not JSON ({e}): {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            )
        })
    };
    let production_before = read("src/lib.rs")?;
    let test_before = read(TEST_FILE)?;

    // 1. Gap identified, by the CLI and by MCP.
    let verify = agent_check_verify_line(&fixture, false)?;
    assert!(
        verify.starts_with("verify=refused|")
            && verify.contains("reason=unexposed_findings_remain"),
        "{verify}"
    );
    let mut mcp = Mcp::spawn(&fixture.0)?;
    let refresh = mcp.tool("ripr_refresh", json!({}))?;
    assert_eq!(refresh["attempt"]["state"], "completed", "{refresh}");
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let items = gaps["items"].as_array().ok_or("gap list omitted items")?;
    assert_eq!(items.len(), 1, "{gaps}");
    assert_eq!(items[0]["class"], "weakly_exposed", "{gaps}");
    assert_eq!(items[0]["repair_packet_ready"], true, "{gaps}");
    let canonical_id = items[0]["canonical_id"].clone();

    // 2. One bounded unit: the same single test file on both surfaces, no
    //    command route from MCP, and no edit by either.
    let prepare = mcp.tool(
        "ripr_prepare_repair",
        json!({ "canonical_id": canonical_id }),
    )?;
    assert_eq!(prepare["repair_packet_ready"], true, "{prepare}");
    assert_eq!(
        prepare["allowed_edit_surface"],
        json!([TEST_FILE]),
        "{prepare}"
    );
    assert_eq!(prepare["command_routes"], json!([]), "{prepare}");
    let start = run(&["repair", "--root", ".", "--base", "main", "--json"])?;
    assert!(
        start.status.success(),
        "{}",
        String::from_utf8_lossy(&start.stderr)
    );
    let packet = stdout_json(&start)?;
    let id = packet["repair_attempt"]["attempt_id"]
        .as_str()
        .ok_or_else(|| format!("repair --json omitted the attempt id: {packet}"))?
        .to_string();
    let manifest_path = fixture
        .0
        .join("target/ripr/repair-attempts")
        .join(&id)
        .join("attempt.json");
    let manifest = |label: &str| -> Result<Value, String> {
        let bytes = std::fs::read(&manifest_path).map_err(|e| format!("{label}: {e}"))?;
        serde_json::from_slice(&bytes).map_err(|e| format!("{label}: {e}"))
    };
    assert_eq!(manifest("after start")?["state"], "awaiting_edit");
    let waiting = mcp.tool("ripr_get_receipt_status", json!({ "receipt_id": id }))?;
    assert_eq!(waiting["status"], "awaiting_edit", "{waiting}");
    assert!(waiting.get("test_run").is_none(), "{waiting}");
    assert!(
        waiting["limitations"]
            .to_string()
            .contains("this document reports static receipt state only"),
        "{waiting}"
    );
    assert_eq!(
        read("src/lib.rs")?,
        production_before,
        "ripr edited production"
    );
    assert_eq!(read(TEST_FILE)?, test_before, "ripr edited the test file");

    // 3. One test change, inside the one allowed file.
    let mut edited = test_before.clone();
    edited.extend_from_slice(
        format!("#[test]\nfn {NEW_TEST}() {{ assert_eq!(discounted_total(100, 100), 100); }}\n")
            .as_bytes(),
    );
    std::fs::write(fixture.0.join(TEST_FILE), &edited).map_err(|e| e.to_string())?;

    // 4. Finish: static evidence is re-recorded. The caller's own test run,
    //    when it reports one, is a claim bound to this attempt and HEAD.
    let result_file = fixture.0.with_extension("focused-result.json");
    let mut finish = vec![
        "agent",
        "repair",
        "--root",
        ".",
        "--attempt",
        &id,
        "--phase",
        "after",
    ];
    let result_arg = result_file.display().to_string();
    if reported != ReportedRun::None {
        let head = ripr_fixture_head(&fixture)?;
        let (name, event) = match reported {
            ReportedRun::Failed => (NEW_TEST, "failed"),
            ReportedRun::SiblingOnly => ("below", "ok"),
            _ => (NEW_TEST, "ok"),
        };
        let document = json!({
            "schema_version": "0.1",
            "kind": "focused_test_result",
            "attempt_id": id,
            "head": head,
            "test_file": TEST_FILE,
            "libtest_events": [
                {"type": "test", "event": "started", "name": name},
                {"type": "test", "event": event, "name": name}
            ]
        });
        std::fs::write(&result_file, document.to_string()).map_err(|e| e.to_string())?;
        finish.extend(["--test-result", &result_arg]);
    }
    let finished = run(&finish)?;
    let _ = std::fs::remove_file(&result_file);
    let finish_stdout = String::from_utf8_lossy(&finished.stdout).to_string();
    assert!(
        finished.status.success(),
        "{finish_stdout}\n{}",
        String::from_utf8_lossy(&finished.stderr)
    );
    assert!(finish_stdout.contains("improved"), "{finish_stdout}");
    let receipt = mcp.tool("ripr_get_receipt_status", json!({ "receipt_id": id }))?;
    assert_eq!(receipt["status"], "improved", "{receipt}");
    // A new server process, with no session state, reads the same improved
    // receipt for the same attempt at the same HEAD.
    {
        let mut fresh = Mcp::spawn(&fixture.0)?;
        let listing = fresh.tool("ripr_list_repair_attempts", json!({}))?;
        let rows = listing["items"].as_array().ok_or("listing omitted items")?;
        assert_eq!(rows.len(), 1, "{listing}");
        assert_eq!(rows[0]["attempt_id"], id.as_str(), "{listing}");
        assert_eq!(rows[0]["receipt_status"], "improved", "{listing}");
        assert_eq!(rows[0]["currentness"]["head_current"], true, "{listing}");
    }
    // The finish does not bind the derived module-tree scan bundle (#15060),
    // which every check rewrites in place.
    let bound = manifest("after finish")?;
    let bound_paths = &bound["after"]["verdict"]["changed_paths"];
    assert!(
        bound_paths
            .as_array()
            .is_some_and(|paths| !paths.iter().any(|path| path == SCAN_BUNDLE)),
        "{bound}"
    );
    // The finish asks `ripr check` itself (#23045), so the bundle is already
    // current. Replace it, so the receipt is read over another bundle than the
    // one at the finish and the next check has something to rewrite.
    let bundle_before_recheck = b"{}".to_vec();
    std::fs::write(fixture.0.join(SCAN_BUNDLE), &bundle_before_recheck)
        .map_err(|error| format!("replace {SCAN_BUNDLE}: {error}"))?;
    let receipt = mcp.tool("ripr_get_receipt_status", json!({ "receipt_id": id }))?;
    assert_eq!(receipt["status"], "improved", "{receipt}");
    let verify = agent_check_verify_line(&fixture, true)?;
    assert!(
        verify.starts_with("verify=complete|") && verify.ends_with("findings=1|exposed=1"),
        "{verify}"
    );
    // The re-check really rewrote the bundle, so the reads below exercise it.
    assert_ne!(
        read(SCAN_BUNDLE)?,
        bundle_before_recheck,
        "the re-check did not rewrite {SCAN_BUNDLE}"
    );
    let refresh = mcp.tool("ripr_refresh", json!({ "source": "worktree" }))?;
    assert_eq!(refresh["attempt"]["state"], "completed", "{refresh}");
    // The default working set no longer lists the closed gap; it discloses one
    // exposed item and the route to it.
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    assert_eq!(gaps["items"].as_array().map(Vec::len), Some(0), "{gaps}");
    assert_eq!(gaps["exposed_omitted"], 1, "{gaps}");
    let gaps = mcp.tool("ripr_list_gaps", json!({ "class": "exposed" }))?;
    assert_eq!(gaps["items"][0]["class"], "exposed", "{gaps}");
    assert_eq!(gaps["items"].as_array().map(Vec::len), Some(1), "{gaps}");

    // 5. Execution is a separate axis. ripr ran nothing in every variant;
    //    the static movement is `improved` in every variant, a reported
    //    failure included; and the caller's report reads back as itself.
    let verification = &receipt["receipt"]["document"]["verification"];
    assert_eq!(verification["status"], "verification_not_run", "{receipt}");
    assert_eq!(verification["commands_run"], json!([]), "{receipt}");
    let status = stdout_json(&run(&[
        "agent",
        "status",
        "--root",
        ".",
        "--attempt",
        &id,
        "--json",
    ])?)?;
    assert_eq!(
        status["attempt"]["receipt"]["movement"], "improved",
        "{status}"
    );
    assert_eq!(
        status["attempt"]["receipt"]["verification_status"], "verification_not_run",
        "{status}"
    );
    let test_run = &status["test_run"];
    // The aggregate `agent status --json` document carries the same reading
    // and conforms to the published schema in every variant (#16311).
    let published = stdout_json(&run(&["agent", "status", "--root", ".", "--json"])?)?;
    let schema = published_schema::read("schemas/ripr/agent-status.schema.json")?;
    assert_eq!(
        published_schema::unsupported_keywords(&schema),
        Vec::<String>::new()
    );
    published_schema::check(&published, &schema, &schema, "agent_status")?;
    assert_eq!(
        published["test_run"].get("edited_test"),
        test_run.get("edited_test"),
        "{published}"
    );
    let aggregate = run(&["status", "--root", "."])?;
    let aggregate = String::from_utf8_lossy(&aggregate.stdout).to_string();
    let counts = |passed: u64, failed: u64| {
        format!(
            "reported by the caller, not run by ripr: 1 test(s) ran in `{TEST_FILE}` ({passed} passed, {failed} failed)"
        )
    };
    match reported {
        ReportedRun::None => {
            assert_eq!(test_run["status"], "not_recorded", "{status}");
            assert!(test_run.get("passed").is_none(), "{status}");
            for text in [&aggregate, &finish_stdout] {
                assert!(text.contains("Test run: none recorded."), "{text}");
                assert!(!text.contains("reported by the caller"), "{text}");
            }
            // #16263: with no reported run, the receipt's own step stands.
            assert!(
                finish_stdout
                    .contains("\nNext: Run the focused test and keep it only if it passes"),
                "{finish_stdout}"
            );
        }
        ReportedRun::Passed | ReportedRun::Failed | ReportedRun::SiblingOnly => {
            let (passed, failed) = if reported == ReportedRun::Failed {
                (0, 1)
            } else {
                (1, 0)
            };
            // #16311: only the run that included the new test covers the
            // edit; a passing sibling does not.
            let edited_test = match reported {
                ReportedRun::SiblingOnly => "not_covered",
                _ => "covered",
            };
            assert_eq!(test_run["edited_test"], edited_test, "{status}");
            assert_eq!(test_run["status"], "caller_reported", "{status}");
            assert_eq!(test_run["file"], TEST_FILE, "{status}");
            assert_eq!(test_run["ran"], 1, "{status}");
            assert_eq!(test_run["passed"], passed, "{status}");
            assert_eq!(test_run["failed"], failed, "{status}");
            let next_step = test_run["next_step"].as_str().unwrap_or_default();
            assert_eq!(
                next_step.contains("failing test"),
                reported == ReportedRun::Failed,
                "{status}"
            );
            for text in [&aggregate, &finish_stdout] {
                assert!(text.contains(&counts(passed, failed)), "{text}");
                assert!(!text.contains("none recorded"), "{text}");
                assert_eq!(
                    text.contains("The reported run has a failing test"),
                    reported == ReportedRun::Failed,
                    "{text}"
                );
            }
            // #16263: the finish's next step reads the reported run back
            // instead of asking for the run it just recorded.
            let expected_next = match reported {
                ReportedRun::Passed => {
                    "\nNext: Keep the focused test (the reported run included the test you added or edited; ripr ran nothing) and include this receipt in review.\n"
                }
                ReportedRun::SiblingOnly => {
                    "\nNext: Run the test you added or edited and keep it only if it passes: the reported run did not include it, and ripr ran nothing. Then include this receipt in review.\n"
                }
                _ => {
                    "\nNext: Make the focused test pass before keeping it; ripr did not run it. A fix that edits the patch leaves this receipt stale, so do not include it in review; re-check the gap with `ripr check` after the fix.\n"
                }
            };
            assert!(finish_stdout.contains(expected_next), "{finish_stdout}");
            assert!(
                !finish_stdout.contains("Next: Run the focused test"),
                "{finish_stdout}"
            );
        }
    }

    // 6. Durable: a new server process, with no session state, reads the
    //    same attempt and receipt state, and every retained terminal file
    //    still matches the bytes the manifest binds.
    drop(mcp);
    let mut restarted = Mcp::spawn(&fixture.0)?;
    let listing = restarted.tool("ripr_list_repair_attempts", json!({}))?;
    let rows = listing["items"].as_array().ok_or("listing omitted items")?;
    assert_eq!(rows.len(), 1, "{listing}");
    assert_eq!(rows[0]["attempt_id"], id.as_str(), "{listing}");
    assert_eq!(rows[0]["validation"], "valid", "{listing}");
    // The re-check in step 4 rewrote the derived scan bundle; the finished
    // attempt is still current (#15060).
    assert_eq!(rows[0]["receipt_status"], "improved", "{listing}");
    assert_eq!(rows[0]["currentness"]["head_current"], true, "{listing}");
    let attempt = restarted.tool("ripr_get_repair_attempt", json!({ "attempt_id": id }))?;
    assert_eq!(attempt["origin"], "durable_store", "{attempt}");
    assert_eq!(attempt["terminal_receipt"], "issued", "{attempt}");
    // #16251: a new MCP process reads back the same test-run object CLI
    // status emits for this attempt, a reported failure included.
    let mcp_receipt = restarted.tool("ripr_get_receipt_status", json!({ "receipt_id": id }))?;
    assert_eq!(mcp_receipt["test_run"], *test_run, "{mcp_receipt}");
    assert_eq!(mcp_receipt["status"], "improved", "{mcp_receipt}");
    // The scope limitation names the relayed report instead of claiming
    // the document is static-only while it carries test counts.
    assert!(
        mcp_receipt["limitations"]
            .to_string()
            .contains("`test_run` relays the caller's own test report, which RIPR did not execute"),
        "{mcp_receipt}"
    );
    let finished_manifest = manifest("after finish")?;
    let terminal = finished_manifest["terminal_artifacts"]
        .as_array()
        .ok_or("manifest omitted terminal_artifacts")?;
    let mut roles = Vec::new();
    for artifact in terminal {
        let path = artifact["path"].as_str().ok_or("terminal artifact path")?;
        let bytes = read(path)?;
        assert_eq!(artifact["bytes"], bytes.len() as u64, "{artifact}");
        assert_eq!(
            artifact["sha256"],
            format!("sha256:{:x}", Sha256::digest(&bytes)),
            "{artifact}"
        );
        roles.push(artifact["role"].as_str().unwrap_or_default().to_string());
    }
    roles.sort();
    let mut expected_roles = vec!["agent_receipt", "agent_verify"];
    if reported != ReportedRun::None {
        expected_roles.push("focused_test_result");
    }
    assert_eq!(roles, expected_roles, "{finished_manifest}");
    assert_eq!(read("src/lib.rs")?, production_before, "production changed");
    assert_eq!(
        read(TEST_FILE)?,
        edited,
        "the test file changed after the edit"
    );
    drop(restarted);

    // Controls: the bundle exception covers only its unstaged bytes, and every
    // other bound path keeps its binding. HEAD does not move in any of them.
    let receipt_status = || -> Result<Value, String> {
        let mut fresh = Mcp::spawn(&fixture.0)?;
        let listing = fresh.tool("ripr_list_repair_attempts", json!({}))?;
        Ok(listing["items"][0]["receipt_status"].clone())
    };
    let head = ripr_fixture_head(&fixture)?;
    fixture.git(&["add", "-f", SCAN_BUNDLE])?;
    assert_eq!(
        receipt_status()?,
        "stale",
        "a staged bundle must break the binding"
    );
    fixture.git(&["reset", "-q", "--", SCAN_BUNDLE])?;
    assert_eq!(
        receipt_status()?,
        "improved",
        "unstaging restores the binding"
    );
    let mut later = edited.clone();
    later.extend_from_slice(b"// a later edit\n");
    std::fs::write(fixture.0.join(TEST_FILE), &later).map_err(|e| e.to_string())?;
    assert_eq!(
        receipt_status()?,
        "stale",
        "a later test edit must break the binding"
    );
    assert_eq!(ripr_fixture_head(&fixture)?, head, "a control moved HEAD");
    Ok(())
}

/// The derived module-tree scan bundle every Rust check rewrites in place.
const SCAN_BUNDLE: &str = "target/ripr/cache/repo-module-tree-scans/0.3/scans.json";

/// The fixture repository's HEAD, read from its git metadata without another
/// process: `.git/HEAD` names the branch ref the fixture committed on.
fn ripr_fixture_head(fixture: &Fixture) -> Result<String, String> {
    let git = fixture.0.join(".git");
    let head = std::fs::read_to_string(git.join("HEAD")).map_err(|e| e.to_string())?;
    let reference = head
        .trim()
        .strip_prefix("ref: ")
        .ok_or_else(|| format!("fixture HEAD is not a branch ref: {head}"))?;
    std::fs::read_to_string(git.join(reference))
        .map(|sha| sha.trim().to_string())
        .map_err(|e| format!("read {reference}: {e}"))
}

#[path = "common/repair_start_fixture.rs"]
mod repair_start_fixture;

#[path = "common/published_schema.rs"]
mod published_schema;

/// The packet gate and the compact inspection card keep their own contracts.
/// An approved proposal on the card does not permit preparing a transaction
/// for a called-but-unreached seam.
#[test]
fn called_unreached_proposal_cannot_prepare_a_repair_over_stdio() -> Result<(), String> {
    use repair_start_fixture::{CALLED_BASE, CALLED_NEW, LOYALTY_BASE, LOYALTY_NEW, LOYALTY_TEST};

    const CANONICAL_GAP: &str =
        "gap:rust:src/lib.rs:loyalty_price:predicate_boundary:predicate:member_years==5";

    for (base, changed, line, inspection) in [
        (LOYALTY_BASE, LOYALTY_NEW, 6, true),
        (CALLED_BASE, CALLED_NEW, 10, false),
    ] {
        let fixture = Fixture::create(
            "packet-vs-card",
            &[
                ("Cargo.toml", CARGO_TOML.to_string()),
                ("src/lib.rs", base.to_string()),
                ("tests/t.rs", LOYALTY_TEST.to_string()),
                (".gitignore", "target/\n.ripr/\n".to_string()),
            ],
            &[("src/lib.rs", changed.to_string())],
        )?;
        let mut mcp = Mcp::spawn(&fixture.0)?;
        let refresh = mcp.tool("ripr_refresh", json!({"base":"main","source":"committed"}))?;
        let snapshot = refresh
            .pointer("/snapshot/snapshot_id")
            .and_then(Value::as_str)
            .ok_or("missing committed snapshot")?;
        let list = mcp.tool("ripr_list_gaps", json!({"snapshot_id":snapshot}))?;
        assert_eq!(list["snapshot_id"], snapshot);
        let item = list["items"]
            .as_array()
            .ok_or("missing listed items")?
            .iter()
            .find(|item| item["canonical_id"] == CANONICAL_GAP)
            .ok_or("missing canonical changed seam")?;
        assert_eq!(item["line"], line);
        assert_eq!(item["class"], "no_static_path");
        let subject = json!({"canonical_id":CANONICAL_GAP,"snapshot_id":snapshot});
        let detail = mcp.tool("ripr_get_gap", subject.clone())?;
        let response = mcp.tool("ripr_get_repair_card", subject.clone())?;
        assert_eq!(detail["snapshot_id"], snapshot);
        assert_eq!(response["snapshot_id"], snapshot);
        let card = &response["card"];
        assert_eq!(card["snapshot"]["currentness"], "current");
        assert_eq!(
            card["snapshot"]["repository_head"],
            response["currentness"]["repository_head"]
        );
        assert_eq!(card["subject"]["canonical_gap_id"], CANONICAL_GAP);
        assert_eq!(card["subject"]["finding_id"], detail["item"]["finding_id"]);
        assert_eq!(card["selected_target"]["file"], "tests/loyalty_price.rs");
        if inspection {
            assert_eq!(
                card["canonical_next_action"]["command"]["command_id"],
                "ripr:agent:packet"
            );
            assert_eq!(
                card["canonical_next_action"]["command"]["role"],
                "inspection"
            );
        } else {
            assert_eq!(card["instruction"]["state"], "static_limitation");
            assert!(card["next_action"].is_null(), "{card}");
        }

        assert_eq!(item["repair_packet_ready"], inspection, "{item}");
        assert_eq!(
            detail["item"]["readiness"]["repair_packet_ready"],
            inspection
        );
        if inspection {
            assert_eq!(item["proposed_new_test"]["file"], "tests/loyalty_price.rs");
            assert!(item["repair_ineligibility"].is_null());
        } else {
            // Prepare only after the list gate refuses. The negative tool
            // response must match the stored verdict and create no attempt.
            assert_eq!(item["repair_ineligibility"], "seam_gate_refused");
            let refusal = mcp.tool("ripr_prepare_repair", subject)?;
            assert_eq!(refusal["repair_packet_ready"], false, "{refusal}");
            assert_eq!(refusal["ineligibility"]["reason"], "seam_gate_refused");
            assert!(refusal["attempt"].is_null(), "{refusal}");
        }
        assert!(!fixture.0.join("tests/loyalty_price.rs").exists());
        assert!(!fixture.0.join("target/ripr/repair-attempts").exists());
    }
    Ok(())
}

/// #18063: a re-check after a test edit says what changed. The first refresh
/// carries no `since_previous`; a worktree refresh after adding a direct test
/// of the changed owner reports the item's class or related-test change
/// against the previous snapshot, and an unchanged re-check says the snapshot
/// is identical instead of leaving only a new snapshot id to compare.
#[test]
fn recheck_refresh_reports_what_changed_since_the_previous_snapshot() -> Result<(), String> {
    let lib = |op: &str| {
        format!(
            "pub fn discount(qty: u32) -> u32 {{\n    if qty {op} 10 {{ 5 }} else {{ 0 }}\n}}\n"
        )
    };
    let fixture = Fixture::create(
        "recheck-delta",
        &[
            ("Cargo.toml", CARGO_TOML.to_string()),
            ("src/lib.rs", lib(">=")),
            (
                "tests/discount.rs",
                "use fx::discount;\n#[test]\nfn total_positive() {\n    assert!(discount(12) > 0);\n}\n".to_string(),
            ),
            (".gitignore", "target/\n.ripr/\n".to_string()),
        ],
        &[("src/lib.rs", lib(">"))],
    )?;
    let mut mcp = Mcp::spawn(&fixture.0)?;
    let first = mcp.tool("ripr_refresh", json!({}))?;
    assert_eq!(first["attempt"]["state"], "completed", "{first}");
    assert!(
        first.get("since_previous").is_none(),
        "a first refresh has nothing to compare: {first}"
    );
    let before = mcp.tool("ripr_list_gaps", json!({}))?;
    let items = before["items"].as_array().ok_or("list omitted items")?;
    assert!(
        !items.is_empty(),
        "precondition: the weak test leaves a gap: {before}"
    );

    // Unchanged re-check: identical snapshot, said so.
    let same = mcp.tool("ripr_refresh", json!({}))?;
    let delta = &same["since_previous"];
    assert_eq!(delta["identical"], true, "{same}");
    assert_eq!(delta["class_changed_total"], 0, "{same}");
    assert_eq!(delta["unchanged"], json!(items.len()), "{same}");
    assert!(
        delta["note"]
            .as_str()
            .unwrap_or_default()
            .contains("identical"),
        "{same}"
    );

    // Saved test edit: pin the boundary exactly.
    std::fs::write(
        fixture.0.join("tests/discount.rs"),
        "use fx::discount;\n#[test]\nfn total_positive() {\n    assert!(discount(12) > 0);\n}\n#[test]\nfn boundary() {\n    assert_eq!(discount(10), 0);\n    assert_eq!(discount(11), 5);\n}\n",
    )
    .map_err(|e| e.to_string())?;
    let after = mcp.tool("ripr_refresh", json!({ "source": "worktree" }))?;
    assert_eq!(after["attempt"]["state"], "completed", "{after}");
    let delta = &after["since_previous"];
    assert_eq!(delta["identical"], false, "{after}");
    assert_eq!(
        delta["previous_snapshot_id"], same["snapshot"]["snapshot_id"],
        "{after}"
    );
    assert_eq!(
        delta["comparable"], true,
        "committed then worktree is a re-check: {delta}"
    );
    assert_eq!(delta["previous_source"], "committed", "{delta}");
    // The edited item must be the one that moved, as a class change, a
    // related-test count change, or a removal (the gap closed).
    let gap_id = items[0]["canonical_id"].clone();
    let named = |list: &str, key: Option<&str>| {
        delta[list].as_array().is_some_and(|entries| {
            entries.iter().any(|entry| match key {
                Some(key) => entry[key] == gap_id,
                None => *entry == gap_id,
            })
        })
    };
    assert!(
        named("class_changed", Some("canonical_id"))
            || named("related_tests_changed", Some("canonical_id"))
            || named("removed", None),
        "the edited gap {gap_id} must show as moved: {delta}"
    );

    // Another base is a different subject, not a re-check.
    let other = mcp.tool("ripr_refresh", json!({ "base": "HEAD" }))?;
    assert_eq!(other["attempt"]["state"], "completed", "{other}");
    assert_eq!(other["since_previous"]["comparable"], false, "{other}");
    Ok(())
}

/// #18039: a changed arm whose only test reaches it through a helper the
/// analysis does not trace resolves to a seam the shared repair gate refuses,
/// and the card read binds no seam for it. The card refusal must say what
/// `ripr_list_gaps` (`seam_gate_refused`), `ripr_prepare_repair` and
/// `ripr agent card` say for the same item: it names the refused seam and the
/// gate's reason, and routes to the manual `ripr_get_gap` route without a
/// retry. Before, it said "no classified seam owner-discriminated binds", which
/// agents read as a contradiction of the list and of the prepare refusal.
#[test]
fn gate_refused_unbound_item_card_names_the_refused_seam() -> Result<(), String> {
    let lib = |arm: &str| {
        format!(
            "pub fn matches(version: u32, minor: Option<u32>) -> bool {{\n    greater(version, minor)\n}}\n\nfn greater(version: u32, minor: Option<u32>) -> bool {{\n    match minor {{\n        None => return {arm},\n        Some(m) => version > m,\n    }}\n}}\n"
        )
    };
    let test = "fn assert_all(cases: &[(u32, Option<u32>)]) {\n    for (v, m) in cases {\n        assert!(fx::matches(*v, *m));\n    }\n}\n\n#[test]\nfn basic() {\n    assert_all(&[(3, Some(2))]);\n}\n";
    let fixture = Fixture::create(
        "gate-refused-card",
        &[
            ("Cargo.toml", CARGO_TOML.to_string()),
            ("src/lib.rs", lib("false")),
            ("tests/req.rs", test.to_string()),
            (".gitignore", "target/\n.ripr/\n".to_string()),
        ],
        &[("src/lib.rs", lib("true"))],
    )?;
    let mut mcp = Mcp::spawn(&fixture.0)?;
    let refresh = mcp.tool("ripr_refresh", json!({}))?;
    if refresh["attempt"]["state"] != "completed" {
        return Err(format!("refresh did not complete: {refresh}"));
    }
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let items = gaps["items"].as_array().ok_or("gap list omitted items")?;
    assert!(
        !items.is_empty(),
        "fixture must list the changed arm: {gaps}"
    );
    for item in items {
        let canonical_id = item["canonical_id"].as_str().ok_or("item omitted id")?;
        // Precondition: the list reports the gate's refusal for this item.
        assert_eq!(
            item["repair_ineligibility"], "seam_gate_refused",
            "precondition: {item}"
        );
        let prepare = mcp.tool(
            "ripr_prepare_repair",
            json!({ "canonical_id": canonical_id }),
        )?;
        let prepare_detail = prepare["ineligibility"]["detail"]
            .as_str()
            .unwrap_or_default();
        let seam = prepare_detail
            .split("names seam `")
            .nth(1)
            .and_then(|rest| rest.split('`').next())
            .ok_or_else(|| format!("prepare must name the refused seam: {prepare}"))?;
        let card = mcp.tool(
            "ripr_get_repair_card",
            json!({ "canonical_id": canonical_id }),
        )?;
        let failure = &card["failure"];
        let detail = failure["detail"].as_str().unwrap_or_default();
        assert_eq!(failure["code"], "seam_not_found", "{card}");
        assert!(
            !detail.contains("no classified seam"),
            "the card must not deny the seam the list and prepare name: {detail}"
        );
        assert!(
            detail.contains(&format!("seam `{seam}`")) && detail.contains("not repair-eligible"),
            "the card must name the same refused seam as prepare ({seam}): {detail}"
        );
        assert!(
            detail.contains("could not establish which test runs this code"),
            "the card must carry the gate's own reason: {detail}"
        );
        assert_eq!(failure["remedy"]["kind"], "mcp_tool", "{card}");
        assert_eq!(failure["remedy"]["tool"], "ripr_get_gap", "{card}");
        assert_eq!(failure["remedy"]["retry_stated"], false, "{card}");
    }
    Ok(())
}

/// #18039: two same-text `None =>` arms in one owner make the changed arm's
/// probe id name both arm seams, so the list reads `seam_ambiguous`. The card
/// refusal must name both candidate seams (as `ripr_prepare_repair`'s count
/// and `ripr agent card` do) and route to `ripr_get_gap` as an MCP tool
/// remedy, never a CLI command with a placeholder to fill.
#[test]
fn ambiguous_unbound_item_card_names_the_candidate_seams() -> Result<(), String> {
    let lib = |arm: &str| {
        format!(
            "pub struct Cmp {{\n    pub major: u64,\n    pub minor: Option<u64>,\n    pub patch: Option<u64>,\n}}\n\npub fn matches(cmp: &Cmp, major: u64, minor: u64) -> bool {{\n    greater(cmp, major, minor)\n}}\n\nfn greater(cmp: &Cmp, major: u64, minor: u64) -> bool {{\n    if major != cmp.major {{\n        return major > cmp.major;\n    }}\n    match cmp.minor {{\n        None => return {arm},\n        Some(m) => {{\n            if minor != m {{\n                return minor > m;\n            }}\n        }}\n    }}\n    match cmp.patch {{\n        None => return false,\n        Some(p) => p > 0,\n    }}\n}}\n"
        )
    };
    let test = "fn assert_all(cmp: &fx::Cmp, cases: &[(u64, u64)]) {\n    for (a, b) in cases {\n        assert!(fx::matches(cmp, *a, *b));\n    }\n}\n\n#[test]\nfn basic() {\n    assert_all(&fx::Cmp { major: 1, minor: Some(0), patch: None }, &[(2, 0)]);\n}\n";
    let fixture = Fixture::create(
        "ambiguous-card",
        &[
            ("Cargo.toml", CARGO_TOML.to_string()),
            ("src/lib.rs", lib("false")),
            ("tests/req.rs", test.to_string()),
            (".gitignore", "target/\n.ripr/\n".to_string()),
        ],
        &[("src/lib.rs", lib("true"))],
    )?;
    let mut mcp = Mcp::spawn(&fixture.0)?;
    let refresh = mcp.tool("ripr_refresh", json!({}))?;
    if refresh["attempt"]["state"] != "completed" {
        return Err(format!("refresh did not complete: {refresh}"));
    }
    let gaps = mcp.tool("ripr_list_gaps", json!({}))?;
    let items = gaps["items"].as_array().ok_or("gap list omitted items")?;
    let ambiguous = items
        .iter()
        .find(|item| item["repair_ineligibility"] == "seam_ambiguous")
        .ok_or_else(|| format!("precondition: one item must read seam_ambiguous: {gaps}"))?;
    let canonical_id = ambiguous["canonical_id"]
        .as_str()
        .ok_or("item omitted id")?;
    let card = mcp.tool(
        "ripr_get_repair_card",
        json!({ "canonical_id": canonical_id }),
    )?;
    let failure = &card["failure"];
    let detail = failure["detail"].as_str().unwrap_or_default();
    assert_eq!(failure["code"], "seam_not_found", "{card}");
    assert!(
        !detail.contains("no classified seam"),
        "the card must not deny the seams the list names: {detail}"
    );
    assert!(
        detail.contains("names 2 seams") && detail.matches("match_arm `None =>`").count() == 2,
        "the card must name both candidate seams: {detail}"
    );
    assert_eq!(failure["remedy"]["kind"], "mcp_tool", "{card}");
    assert_eq!(failure["remedy"]["tool"], "ripr_get_gap", "{card}");
    assert_eq!(failure["remedy"]["retry_stated"], false, "{card}");
    Ok(())
}
