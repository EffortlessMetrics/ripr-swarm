//! The class under test taken from a testing module (#22401): NestJS's
//! `Test.createTestingModule` in its common forms and Angular's `TestBed`.
//!
//! Every case runs `ripr check`, the production path. Each group of related
//! forms has a group where the setup may hand out another object.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The classification and related-test count of one finding.
struct OwnerFinding {
    class: String,
    related: usize,
}

/// Writes `files` plus a diff that changes line `line` of `owner_file` from
/// `old` to its current text, runs the check, and returns the finding whose
/// owner ends with `owner_name`.
fn owner_finding(
    label: &str,
    files: &[(&str, &str)],
    owner_file: &str,
    (line, old): (usize, &str),
    owner_name: &str,
) -> Result<OwnerFinding, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-testing-module-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    let mut owner_source = None;
    for (path, contents) in files {
        write_file(root, path, contents)?;
        if *path == owner_file {
            owner_source = Some(*contents);
        }
    }
    let owner_source = owner_source.ok_or_else(|| format!("{label}: no owner file"))?;
    let lines: Vec<&str> = owner_source.lines().collect();
    let new = lines
        .get(line - 1)
        .ok_or_else(|| format!("{label}: owner file has no line {line}"))?;
    let mut body = String::new();
    for (index, text) in lines.iter().enumerate() {
        if index + 1 == line {
            body.push_str(&format!("-{old}\n+{new}\n"));
        } else {
            body.push_str(&format!(" {text}\n"));
        }
    }
    let count = lines.len();
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{owner_file} b/{owner_file}\n--- a/{owner_file}\n+++ b/{owner_file}\n@@ -1,{count} +1,{count} @@\n{body}"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{label}: run ripr: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{label}: check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{label}: no findings array"))?;
    let finding = findings
        .iter()
        .find(|finding| {
            finding["probe"]["owner"]
                .as_str()
                .is_some_and(|owner| owner.ends_with(owner_name))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `{owner_name}` in {findings:?}"))?;
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("{label}: finding has no classification"))?
        .to_string();
    let related = finding["related_tests"].as_array().map_or(0, Vec::len);
    Ok(OwnerFinding { class, related })
}

const USERS: &str = "export class Users {\n  constructor(private readonly repo: Repo) {}\n  fee(age: number): number {\n    if (age >= 100) return 10;\n    return 1;\n  }\n}\n";
const OLD_LINE: &str = "    if (age > 100) return 10;";
const CHECK: &str = "expect(users.fee(100)).toBe(10);";
const NEST: &str = "import { Test, TestingModule } from '@nestjs/testing';\n";
const ANGULAR: &str = "import { TestBed, ComponentFixture } from '@angular/core/testing';\nimport { provideHttpClient } from '@angular/common/http';\nimport { MockProviders, MockBuilder } from 'ng-mocks';\nimport { UsersMockProvider, MOCKS, Mocks, provideUsersTesting } from './mocks';\n";

/// Runs one spec that imports `Users` and holds `suite` in its `describe`.
fn verdict(label: &str, runner: &str, suite: &str) -> Result<OwnerFinding, String> {
    let users = format!("import {{ Repo }} from './repo';\n{USERS}");
    let spec = format!(
        "{runner}import {{ Users }} from './users';\nimport {{ Repo }} from './repo';\n\ndescribe('Users', () => {{\n{suite}\n}});\n"
    );
    owner_finding(
        label,
        &[
            ("src/repo.ts", "export class Repo {}\n"),
            ("src/users.ts", &users),
            ("src/users.spec.ts", &spec),
        ],
        "src/users.ts",
        (5, OLD_LINE),
        "fee",
    )
}

/// `users` is written by one hook that runs `setup`.
fn hook(setup: &str) -> String {
    format!(
        "  let m: TestingModule;\n  let fixture: ComponentFixture<Users>;\n  let users: Users;\n  beforeEach(async () => {{\n    {setup}\n  }});\n  it('charges from 100', () => {{ {CHECK} }});"
    )
}

/// The test body runs `setup` itself.
fn body(setup: &str) -> String {
    format!("  it('charges from 100', async () => {{\n    {setup}\n    {CHECK}\n  }});")
}

fn expect_related(runner: &str, rows: &[(&str, String)]) -> Result<(), String> {
    for (label, suite) in rows {
        let finding = verdict(label, runner, suite)?;
        assert_eq!(finding.class, "exposed", "{label}");
        assert_eq!(finding.related, 1, "{label}");
    }
    Ok(())
}

fn expect_unrelated(runner: &str, rows: &[(&str, String)]) -> Result<(), String> {
    for (label, suite) in rows {
        let finding = verdict(label, runner, suite)?;
        assert_eq!(finding.class, "no_static_path", "{label}");
        assert_eq!(finding.related, 0, "{label}");
    }
    Ok(())
}

fn nest(providers: &str, chain: &str) -> String {
    format!("await Test.createTestingModule({{ providers: [{providers}] }}){chain}.compile()")
}

#[test]
fn a_nest_module_that_gives_the_class_relates_its_tests() -> Result<(), String> {
    let get = "users = m.get(Users);";
    expect_related(
        NEST,
        &[
            (
                "class-list",
                hook(&format!(
                    "const all = [Users, Repo]; m = {}; {get}",
                    nest("Users", "")
                )),
            ),
            (
                "outer",
                hook(&format!("m = {}; {get}", nest("Users, Repo", ""))),
            ),
            (
                "let",
                hook(&format!("let m = {}; {get}", nest("Users, Repo", ""))),
            ),
            (
                "repository-token",
                hook(&format!(
                    "m = {}; {get}",
                    nest(
                        "Users, { provide: getRepositoryToken(User), useValue: {} }",
                        ""
                    )
                )),
            ),
            (
                "string-token",
                hook(&format!(
                    "m = {}; {get}",
                    nest("Users, { provide: 'CONFIG', useValue }", "")
                )),
            ),
            (
                "member-token",
                hook(&format!(
                    "m = {}; {get}",
                    nest("Users, { provide: config.KEY, useValue: 1 }", "")
                )),
            ),
            (
                "use-mocker",
                hook(&format!(
                    "m = {}; {get}",
                    nest("Users", ".useMocker(createMock)")
                )),
            ),
            (
                "override-other",
                hook(&format!(
                    "m = {}; {get}",
                    nest(
                        "Users, Repo",
                        ".overrideProvider(Repo).useValue({}).overrideGuard(Auth).useClass(Open)"
                    )
                )),
            ),
            (
                "body",
                body(&format!(
                    "const m = {}; const users = m.get(Users);",
                    nest("Users", ".useMocker(() => ({}))")
                )),
            ),
        ],
    )
}

#[test]
fn a_nest_module_that_may_give_another_object_stays_unrelated() -> Result<(), String> {
    let get = "users = m.get(Users);";
    let plain = nest("Users, Repo", "");
    expect_unrelated(
        NEST,
        &[
            (
                "class-alias",
                hook(&format!(
                    "const TOKEN = Users; m = {}; {get}",
                    nest("Users", ".overrideProvider(TOKEN).useValue({})")
                )),
            ),
            (
                "override-class",
                hook(&format!(
                    "m = {}; {get}",
                    nest(
                        "Users, Repo",
                        ".overrideProvider(Users).useValue({ fee: () => 10 })"
                    )
                )),
            ),
            (
                "override-module",
                hook(&format!(
                    "m = {}; {get}",
                    nest("Users", ".overrideModule(A).useModule(B)")
                )),
            ),
            (
                "token-call",
                hook(&format!(
                    "m = {}; {get}",
                    nest("Users, { provide: tokenOf(1), useValue: 1 }", "")
                )),
            ),
            (
                "token-of-class",
                hook(&format!(
                    "m = {}; {get}",
                    nest(
                        "Users, { provide: getRepositoryToken(Users), useValue: 1 }",
                        ""
                    )
                )),
            ),
            (
                "quoted-provide",
                hook(&format!(
                    "m = {}; {get}",
                    nest("Users, { 'provide': Users, useValue }", "")
                )),
            ),
            (
                "written-twice",
                hook(&format!("m = {plain}; if (slow) m = other; {get}")),
            ),
            (
                "shorthand-write",
                hook(&format!("m = {plain}; ({{ m }} = other); {get}")),
            ),
            ("read-first", hook(&format!("{get} m = {plain};"))),
            (
                "let-rewritten",
                hook(&format!("let m = {plain}; m = other; {get}")),
            ),
        ],
    )?;
    // Without the Nest import the same calls are another library's.
    expect_unrelated("", &[("no-import", hook(&format!("m = {plain}; {get}")))])
}

#[test]
fn an_angular_test_bed_that_gives_the_class_relates_its_tests() -> Result<(), String> {
    let configure = "TestBed.configureTestingModule({ providers: [Users, { provide: Repo, useValue: {} }, provideHttpClient()] });";
    expect_related(
        ANGULAR,
        &[
            (
                "override-other",
                hook(
                    "TestBed.overrideProvider(Repo, { useValue: {} }); users = TestBed.inject(Users);",
                ),
            ),
            (
                "own-token-and-class",
                format!(
                    "  const LIMIT = new InjectionToken<number>('limit');\n  class Local {{}}\n{}",
                    hook(
                        "TestBed.configureTestingModule({ providers: [Users, Local, { provide: LIMIT, useValue: 1 }, { provide: Local, useValue: {} }] }); users = TestBed.inject(Users);",
                    )
                ),
            ),
            (
                "token-forward-other",
                hook(
                    "TestBed.configureTestingModule({ providers: [Users, { provide: forwardRef(() => Repo), useValue: {} }] }); users = TestBed.inject(Users);",
                ),
            ),
            (
                "token-in-two-tests",
                format!(
                    "  it('a', () => {{ const TOKEN = new InjectionToken('a'); TestBed.configureTestingModule({{ providers: [{{ provide: TOKEN, useValue: 1 }}] }}); }});\n  it('b', () => {{ const TOKEN = new InjectionToken('b'); TestBed.configureTestingModule({{ providers: [{{ provide: TOKEN, useValue: 2 }}] }}); }});\n{}",
                    hook("users = TestBed.inject(Users);")
                ),
            ),
            (
                "mock-other",
                hook(
                    "TestBed.configureTestingModule({ providers: [Users, MockProviders(Repo)] }); users = TestBed.inject(Users);",
                ),
            ),
            ("body-let", body("let users = TestBed.inject(Users);")),
            (
                "inject",
                hook(&format!("{configure} users = TestBed.inject(Users);")),
            ),
            (
                "inject-typed",
                hook("users = TestBed.inject<Users>(Users);"),
            ),
            (
                "get",
                hook("TestBed.configureTestingModule({}); users = TestBed.get(Users);"),
            ),
            (
                "fixture",
                hook(
                    "fixture = TestBed.createComponent(Users); users = fixture.componentInstance; fixture.detectChanges();",
                ),
            ),
            (
                "fixture-local",
                hook("const f = TestBed.createComponent(Users); users = f.componentInstance;"),
            ),
            (
                "direct",
                hook("users = TestBed.createComponent(Users).componentInstance;"),
            ),
            (
                "split-hooks",
                format!(
                    "  beforeEach(async () => {{ await TestBed.configureTestingModule({{ imports: [Users] }}).compileComponents(); }});\n{}",
                    hook(
                        "fixture = TestBed.createComponent(Users); users = fixture.componentInstance;"
                    )
                ),
            ),
            (
                "body",
                body(&format!("{configure} const users = TestBed.inject(Users);")),
            ),
            (
                "body-fixture",
                body(
                    "const fixture = TestBed.createComponent(Users); const users = fixture.componentInstance;",
                ),
            ),
        ],
    )
}

#[test]
fn an_angular_test_bed_that_may_give_another_object_stays_unrelated() -> Result<(), String> {
    let inject = "users = TestBed.inject(Users);";
    let providers = |list: &str| {
        hook(&format!(
            "TestBed.configureTestingModule({{ providers: {list} }}); {inject}"
        ))
    };
    expect_unrelated(
        ANGULAR,
        &[
            (
                "token-forward-block",
                providers("[{ provide: forwardRef(() => { return Users; }), useValue: {} }]"),
            ),
            (
                "token-forward-loop",
                hook(&format!(
                    "for (const T of [Users]) TestBed.configureTestingModule({{ providers: [{{ provide: forwardRef(() => T), useValue: {{}} }}] }}); {inject}"
                )),
            ),
            (
                "token-forward",
                providers("[{ provide: forwardRef(() => Users), useValue: {} }]"),
            ),
            (
                "token-call",
                providers("[{ provide: pick(), useValue: {} }]"),
            ),
            (
                "builder-second-name",
                format!(
                    "  const build = MockBuilder;\n  beforeEach(() => build(Cart, CartModule));\n{}",
                    hook(inject)
                ),
            ),
            (
                "component-replaced",
                hook(
                    "jest.spyOn(TestBed, 'createComponent').mockReturnValue(fake); users = TestBed.createComponent(Users).componentInstance;",
                ),
            ),
            (
                "fixture-replaced",
                hook(
                    "jest.spyOn(TestBed, 'createComponent').mockReturnValue(fake); fixture = TestBed.createComponent(Users); users = fixture.componentInstance;",
                ),
            ),
            (
                "token-pattern",
                hook(&format!(
                    "const [T] = [Users]; TestBed.configureTestingModule({{ providers: [{{ provide: T, useValue: {{}} }}] }}); {inject}"
                )),
            ),
            (
                "token-loop",
                hook(&format!(
                    "for (const T of [Users]) TestBed.configureTestingModule({{ providers: [{{ provide: T, useValue: {{}} }}] }}); {inject}"
                )),
            ),
            (
                "token-parameter",
                hook(&format!(
                    "pairs.forEach(([t, v]: any) => TestBed.configureTestingModule({{ providers: [{{ provide: t, useValue: v }}] }})); {inject}"
                )),
            ),
            (
                "token-member",
                providers("[{ provide: module.Users, useValue: {} }]"),
            ),
            (
                "entry-pattern",
                format!(
                    "  const {{ UsersDouble }} = doubles();\n{}",
                    providers("[Users, UsersDouble]")
                ),
            ),
            (
                "entry-parameter",
                hook(&format!(
                    "const setup = (Extra: any) => TestBed.configureTestingModule({{ providers: [Users, Extra] }}); setup(double); {inject}"
                )),
            ),
            (
                "own-test-bed",
                hook(&format!(
                    "const TestBed = {{ inject: () => fake }} as any; {inject}"
                )),
            ),
            (
                "override-loop",
                hook(&format!(
                    "[Users].forEach((token) => TestBed.overrideProvider(token, {{ useValue: {{}} }})); {inject}"
                )),
            ),
            (
                "mock-builder-component",
                hook(
                    "await MockBuilder(Cart, CartModule); users = TestBed.createComponent(Users).componentInstance;",
                ),
            ),
            ("mock-list", providers("[MockProviders(Repo, Users)]")),
            ("mock-constant", providers("[UsersMockProvider]")),
            ("constant", providers("[MOCKS]")),
            ("member", providers("[Mocks.users]")),
            ("own-function", providers("[provideUsersTesting()]")),
            ("concat", providers("[Users].concat(mocks)")),
            (
                "local-value",
                format!(
                    "  const Local = {{ fee: () => 10 }};\n{}",
                    providers("[Local]")
                ),
            ),
            (
                "choice",
                providers("[{ provide: flag ? Repo : Users, useValue: {} }]"),
            ),
            (
                "mock-builder",
                format!(
                    "  beforeEach(() => MockBuilder(Cart, CartModule));\n{}",
                    hook(inject)
                ),
            ),
            (
                "injector-replaced",
                hook(&format!("jest.spyOn(TestBed, 'inject'); {inject}")),
            ),
            (
                "provide",
                providers("[{ provide: Users, useValue: { fee: () => 10 } }]"),
            ),
            (
                "provide-quoted",
                providers("[{ 'provide': Users, useValue: {} }]"),
            ),
            ("provide-hidden", providers("[{ provide, useValue: {} }]")),
            ("mock-provider", providers("[MockProvider(Users)]")),
            ("spread", providers("[...mocks]")),
            ("variable", providers("mocks")),
            ("entry-variable", providers("[usersMock]")),
            (
                "whole-argument",
                hook(&format!(
                    "TestBed.configureTestingModule(options); {inject}"
                )),
            ),
            (
                "whole-spread",
                hook(&format!(
                    "TestBed.configureTestingModule({{ imports: [], ...options }}); {inject}"
                )),
            ),
            (
                "override",
                hook(&format!(
                    "TestBed.overrideProvider(Users, {{ useValue: {{}} }}); {inject}"
                )),
            ),
            (
                "alias",
                hook(&format!(
                    "const TOKEN = Users; TestBed.configureTestingModule({{ providers: [{{ provide: TOKEN, useValue: 1 }}] }}); {inject}"
                )),
            ),
            (
                "second-argument",
                hook("users = TestBed.inject(Users, null);"),
            ),
            (
                "fixture-rewritten",
                hook(
                    "fixture = TestBed.createComponent(Users); fixture = other; users = fixture.componentInstance;",
                ),
            ),
            (
                "other-component",
                hook("fixture = TestBed.createComponent(Repo); users = fixture.componentInstance;"),
            ),
            (
                "fixture-debug",
                hook("fixture = TestBed.createComponent(Users); users = fixture.nativeElement;"),
            ),
        ],
    )?;
    for (label, import, setup) in [
        (
            "builder-renamed",
            "import { MockBuilder as buildMocks } from 'ng-mocks';",
            "buildMocks(Cart, CartModule);",
        ),
        (
            "builder-namespace",
            "import * as mocks from 'ng-mocks';",
            "const build = mocks.MockBuilder; build(Cart, CartModule);",
        ),
        (
            "replace-as-get",
            "import { get as stub } from './mocks';",
            "stub(Users);",
        ),
        (
            "replace-as-inject",
            "import { replace as inject } from './mocks';",
            "inject(Users, fake);",
        ),
    ] {
        expect_unrelated(
            &format!("{ANGULAR}{import}\n"),
            &[(label, hook(&format!("{setup} {inject}")))],
        )?;
    }
    expect_unrelated("", &[("no-import", hook(inject))])
}
