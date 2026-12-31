//! One subject: a commit pair in a disposable clone, its prepared baseline,
//! and what its own tests do to each wrong version of the change.

use crate::libtest::{self, TestResult};
use crate::proc::{self, Finished};
use crate::product::{self, Product, Runner, WHOLE};
use crate::variant::{self, Kind, Variant};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub struct Options {
    pub repo: PathBuf,
    pub base: String,
    pub head: String,
    pub out: PathBuf,
    pub mutants_bin: PathBuf,
    pub packages: Vec<String>,
    pub cargo_args: Vec<String>,
    pub budget: Duration,
    pub build_limit: Duration,
    /// Test programs get three times what the head version took, but at least
    /// this long.
    pub shortest_limit: Duration,
    /// Address space for each test process; 0 for no limit.
    pub memory_gb: u64,
    pub doctests: bool,
    pub coverage: bool,
    pub only: Option<String>,
    /// Extra files copied onto the head tree: a candidate repair.
    pub overlay: Option<PathBuf>,
}

/// No test program holds a trace of the variant.
const NO_DIFFERENCE: &str = "no_program_difference";
/// The compiler reads the place, coverage says nothing runs it, and no test
/// program holds a trace of the variant.
const UNUSED: &str = "in_no_test_program";

type Roster = BTreeMap<String, Option<BTreeSet<String>>>;

pub struct Session<'a> {
    options: &'a Options,
    /// Full commit ids, resolved in the caller's repository.
    base: String,
    head: String,
    root: PathBuf,
    target: PathBuf,
    scratch: PathBuf,
    library_path: String,
    /// Cargo reads one place for compiler flags. This is the one the project
    /// uses, so that its own flags stay.
    flags_key: &'static str,
}

/// Outcome of the tests on one variant, before it is written down.
struct Observed {
    verdict: &'static str,
    detail: String,
    noticed: Option<Noticed>,
    tests_run: usize,
    test_ms: u128,
}

/// A test that failed with a wrong version in place, twice.
#[derive(Clone)]
enum Noticed {
    /// Target label and test name.
    Test(String, String),
    Doc(String),
}

/// What [`Session::judge`] found, and how to check it against the head version.
struct Judged {
    noticed: Option<Noticed>,
    /// A program that is no test differs from the head version.
    program_changed: bool,
    programs: BTreeMap<String, String>,
}

struct Change {
    variants: Vec<Variant>,
    refused: Vec<Value>,
    /// Changed lines of shipped code in the head version.
    lines: BTreeSet<(String, usize)>,
    /// Changed files of packages that were not selected.
    outside: BTreeSet<String>,
    /// Shipped files that the change deletes. No version brings them back.
    deleted: Vec<String>,
    sha256: String,
}

type Lines = BTreeSet<(String, usize)>;

/// What one coverage build says about the changed lines.
struct Reach {
    /// Changed lines with code that no stable test runs.
    not_run: Lines,
    /// Lines something may run without coverage seeing it.
    left_open: Lines,
    tests: BTreeMap<(String, usize), Vec<String>>,
}

/// Whether the package that holds `file` was selected. The innermost package
/// directory owns a file; without a selection every file is in.
/// How often a test that failed must fail again before it counts. On a busy
/// machine a test that depends on time can fail twice in a row by chance.
const AGAIN: usize = 4;

fn in_selection(file: &str, owners: &[(PathBuf, String)], selected: &[String]) -> bool {
    let owner = owners
        .iter()
        .filter(|(dir, _)| Path::new(file).starts_with(dir))
        .max_by_key(|(dir, _)| dir.components().count());
    selected.is_empty() || owner.is_some_and(|(_, name)| selected.contains(name))
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().rev().take(30).collect();
    lines.into_iter().rev().collect::<Vec<_>>().join("\n")
}

fn first_error(text: &str) -> String {
    text.lines()
        .find(|line| line.starts_with("error"))
        .unwrap_or("build failed")
        .to_string()
}

impl<'a> Session<'a> {
    pub fn open(options: &'a Options) -> Result<Self, String> {
        std::fs::create_dir_all(&options.out).map_err(io(&options.out))?;
        let out = options.out.canonicalize().map_err(io(&options.out))?;
        let root = out.join("tree");
        if root.exists() {
            return Err(format!("{} exists; give a fresh --out", root.display()));
        }
        let scratch = out.join("scratch");
        std::fs::create_dir_all(&scratch).map_err(io(&scratch))?;
        let mut session = Self {
            options,
            base: String::new(),
            head: String::new(),
            target: out.join("target"),
            root,
            scratch,
            library_path: String::new(),
            flags_key: "build.rustflags",
        };
        let repo = options.repo.canonicalize().map_err(io(&options.repo))?;
        let limit = Duration::from_secs(300);
        // Names mean what they mean to the caller: inside a clone,
        // `origin/main` would be the caller's own `main`.
        let ask = |args: &[&str]| {
            let mut git = Command::new("git");
            git.arg("-C").arg(&repo).args(args);
            session
                .must(&mut git, limit)
                .map(|done| done.stdout.trim().to_string())
        };
        let commit = |name: &str| ask(&["rev-parse", "--verify", &format!("{name}^{{commit}}")]);
        let (base, head) = (commit(&options.base)?, commit(&options.head)?);
        let objects = repo.join(ask(&["rev-parse", "--git-path", "objects"])?);
        (session.base, session.head) = (base, head);
        let mut clone = Command::new("git");
        clone
            .args(["clone", "--quiet", "--no-checkout"])
            .arg(&repo)
            .arg(&session.root);
        session.must(&mut clone, limit)?;
        // Commits that no branch holds are readable too.
        let alternates = session.root.join(".git/objects/info/alternates");
        std::fs::write(&alternates, format!("{}\n", objects.display())).map_err(io(&alternates))?;
        session.git(&["checkout", "--quiet", "--detach", &session.head])?;
        // Libraries often leave Cargo.lock untracked; the caller's own choice
        // of versions is part of the subject.
        let lock = repo.join("Cargo.lock");
        if lock.is_file() && !session.root.join("Cargo.lock").exists() {
            std::fs::copy(&lock, session.root.join("Cargo.lock")).map_err(io(&lock))?;
        }
        if let Some(overlay) = &options.overlay {
            let mut copy = Command::new("cp");
            copy.arg("-R").arg(overlay.join(".")).arg(&session.root);
            session.must(&mut copy, limit)?;
        }
        let mut config = Command::new("cargo");
        config
            .args([
                "-Zunstable-options",
                "config",
                "get",
                "--format=json",
                "target",
            ])
            .env("RUSTC_BOOTSTRAP", "1")
            .current_dir(&session.root);
        // It fails when no `target` table is set, and leaves out variables.
        let config = proc::run(&mut config, &session.scratch, limit)?;
        let by_variable = std::env::vars()
            .any(|(key, _)| key.starts_with("CARGO_TARGET_") && key.ends_with("_RUSTFLAGS"));
        if config.stdout.contains("\"rustflags\"") || by_variable {
            let mut build = Command::new("cargo");
            build
                .args(["-Zunstable-options", "config", "get", "build.rustflags"])
                .env("RUSTC_BOOTSTRAP", "1")
                .current_dir(&session.root);
            let both = proc::run(&mut build, &session.scratch, limit)?.success();
            if both && std::env::var_os("RUSTFLAGS").is_none() {
                return Err(
                    "the project sets compiler flags both for a target and for every \
                     build, and Cargo uses one of them; choose by setting RUSTFLAGS"
                        .to_string(),
                );
            }
            session.flags_key = "target.'cfg(all())'.rustflags";
        }
        // A setting or a file of settings could replace the flags set here.
        if options
            .cargo_args
            .iter()
            .any(|arg| arg.starts_with("--config"))
        {
            return Err(
                "--config in --cargo-arg could replace compiler flags; put settings in the \
                 project, or use RUSTFLAGS"
                    .to_string(),
            );
        }
        if std::env::var_os("CARGO_ENCODED_RUSTFLAGS").is_some() {
            return Err(
                "CARGO_ENCODED_RUSTFLAGS hides every other flag; use RUSTFLAGS".to_string(),
            );
        }
        let mut sysroot = Command::new("rustc");
        sysroot
            .args(["--print", "sysroot"])
            .current_dir(&session.root);
        let sysroot = session.must(&mut sysroot, limit)?;
        let mut libdir = Command::new("rustc");
        libdir
            .args(["--print", "target-libdir"])
            .current_dir(&session.root);
        let libdir = session.must(&mut libdir, limit)?;
        // The last one holds `std` for tests of a proc-macro crate.
        session.library_path = format!(
            "{0}/debug:{0}/debug/deps:{1}/lib:{2}",
            session.target.display(),
            sysroot.stdout.trim(),
            libdir.stdout.trim()
        );
        Ok(session)
    }

    fn must(&self, command: &mut Command, limit: Duration) -> Result<Finished, String> {
        let done = proc::run(command, &self.scratch, limit)?;
        if done.success() {
            return Ok(done);
        }
        Err(format!("{command:?} failed:\n{}", tail(&done.stderr)))
    }

    fn git(&self, args: &[&str]) -> Result<String, String> {
        let mut command = Command::new("git");
        command.arg("-C").arg(&self.root).args(args);
        self.must(&mut command, Duration::from_secs(300))
            .map(|done| done.stdout)
    }

    /// Makes the tree as it stands the state to return to: the head version,
    /// the lock file, a repair, and whatever the first build wrote. It goes
    /// into git's index and not into a commit, because a program may hold the
    /// name of the commit it was built from.
    fn keep(&self) -> Result<(), String> {
        self.git(&["add", "--all", "--force"]).map(|_| ())
    }

    /// Back to the kept state, whatever a test or a variant left behind.
    fn reset(&self) -> Result<(), String> {
        self.git(&["checkout", "--quiet", "--force", "--", "."])?;
        self.git(&["clean", "-ffdxq"]).map(|_| ())
    }

    fn selection(&self) -> Vec<String> {
        let packages = self.options.packages.iter();
        packages
            .flat_map(|p| ["--package".to_string(), p.clone()])
            .chain(self.options.cargo_args.iter().cloned())
            .collect()
    }

    fn cargo_test(&self, extra: &[&str]) -> Command {
        self.cargo_test_with(extra, &[])
    }

    /// A lint is no test: with warnings as errors, an edit that leaves a name
    /// unused would look as if it could not be tried. The cap applies to the
    /// head version too.
    fn cargo_test_with(&self, extra: &[&str], flags: &[&str]) -> Command {
        let mut command = Command::new("cargo");
        let flags = [&["--cap-lints=warn"][..], flags].concat();
        match std::env::var("RUSTFLAGS") {
            Ok(own) => {
                command.env("RUSTFLAGS", format!("{own} {}", flags.join(" ")));
            }
            Err(_) => {
                command.arg("--config");
                command.arg(format!("{}={flags:?}", self.flags_key));
            }
        }
        command
            .arg("test")
            .args(extra)
            .args(self.selection())
            .current_dir(&self.root)
            .env("CARGO_TARGET_DIR", &self.target)
            .env("CARGO_PROFILE_DEV_DEBUG", "0")
            .env("CARGO_PROFILE_TEST_DEBUG", "0")
            .env("CARGO_TERM_COLOR", "never");
        command
    }

    fn build(&self, extra: &[&str]) -> Result<(Finished, Vec<Product>), String> {
        let mut args = vec!["--no-run", "--message-format=json"];
        args.extend(extra);
        let done = proc::run(
            &mut self.cargo_test(&args),
            &self.scratch,
            self.options.build_limit,
        )?;
        let products = if done.success() {
            product::from_messages(&done.stdout, &self.root)?
        } else {
            Vec::new()
        };
        Ok((done, products))
    }

    fn runner(&self) -> Runner<'_> {
        Runner {
            library_path: self.library_path.clone(),
            scratch: &self.scratch,
            memory_gb: self.options.memory_gb,
        }
    }

    /// Results of the documentation tests; empty for a package without a
    /// library, which `cargo test --doc` refuses.
    fn doc_results(&self) -> Result<BTreeMap<String, TestResult>, String> {
        self.doctests()
            .map(|done| libtest::parse_doc_results(&done.stdout))
    }

    fn doctests(&self) -> Result<Finished, String> {
        proc::run(
            &mut self.cargo_test(&["--doc", "--no-fail-fast"]),
            &self.scratch,
            self.options.build_limit,
        )
    }

    /// Tests that pass on the head version twice. Anything else is named and
    /// can never count as noticing a variant.
    fn baseline(
        &self,
        products: &[Product],
    ) -> Result<(Roster, Roster, Vec<Value>, Duration), String> {
        let limit = Duration::from_secs(600);
        let runner = self.runner();
        let (mut listed, mut stable) = (Roster::new(), Roster::new());
        let mut unstable = Vec::new();
        let mut slowest = Duration::ZERO;
        for product in products.iter().filter(|p| p.is_test) {
            let names = runner.list(product, Duration::from_secs(60))?;
            let is_listed = names.is_some();
            let expected: BTreeSet<String> = match &names {
                Some(names) => names.iter().cloned().collect(),
                None => BTreeSet::from([WHOLE.to_string()]),
            };
            let mut passing = expected.clone();
            for _ in 0..2 {
                let run = runner.run(product, None, limit, None)?;
                slowest = slowest.max(run.elapsed);
                let results = product::results_of(&run, is_listed);
                passing.retain(|name| results.get(name) == Some(&TestResult::Passed));
            }
            for name in expected.difference(&passing) {
                unstable.push(json!(format!("{} {name}", product.label)));
            }
            listed.insert(
                product.label.clone(),
                names.map(|n| n.into_iter().collect()),
            );
            stable.insert(product.label.clone(), Some(passing));
        }
        Ok((listed, stable, unstable, slowest))
    }

    /// Runs every test program, changed or not: a test may start another
    /// program, load a library or read the source itself.
    fn observe(
        &self,
        products: &[Product],
        listed: &Roster,
        stable: &Roster,
        limit: Duration,
    ) -> Result<Observed, String> {
        let runner = self.runner();
        let mut seen = Observed {
            verdict: "missed",
            detail: String::new(),
            noticed: None,
            tests_run: 0,
            test_ms: 0,
        };
        let stop = |mut seen: Observed, verdict, detail: String| {
            seen.verdict = verdict;
            seen.detail = detail;
            Ok(seen)
        };
        for product in products.iter().filter(|p| p.is_test) {
            let Some(Some(expected)) = stable.get(&product.label) else {
                return stop(
                    seen,
                    "inconclusive",
                    format!("new target {}", product.label),
                );
            };
            // A program without a list ignores the question and just runs.
            let known = listed.get(&product.label).cloned().flatten();
            let is_listed = known.is_some();
            if let Some(known) = known {
                let names = runner.list(product, limit)?.unwrap_or_default();
                if names.into_iter().collect::<BTreeSet<_>>() != known {
                    return stop(
                        seen,
                        "inconclusive",
                        format!("{} lists other tests", product.label),
                    );
                }
            }
            let run = runner.run(product, None, limit, None)?;
            seen.test_ms += run.elapsed.as_millis();
            let results = product::results_of(&run, is_listed);
            let failed: Vec<&String> = expected
                .iter()
                .filter(|name| results.get(*name) == Some(&TestResult::Failed))
                .collect();
            seen.tests_run += expected.iter().filter(|n| results.contains_key(*n)).count();
            for name in &failed {
                let only = is_listed.then_some(name.as_str());
                let mut again = 0;
                while again < AGAIN {
                    let run = runner.run(product, only, limit, None)?;
                    seen.test_ms += run.elapsed.as_millis();
                    let results = product::results_of(&run, is_listed);
                    if results.get(*name) != Some(&TestResult::Failed) {
                        break;
                    }
                    again += 1;
                }
                if again == AGAIN {
                    seen.noticed = Some(Noticed::Test(product.label.clone(), name.to_string()));
                    break;
                }
            }
            if seen.noticed.is_some() {
                return stop(seen, "caught", format!("{} tests failed", failed.len()));
            }
            if run.stopped_by_system() || run.out_of_memory() {
                return stop(
                    seen,
                    "inconclusive",
                    "the test process ran out of memory".to_string(),
                );
            }
            if !failed.is_empty() {
                return stop(
                    seen,
                    "flaky",
                    format!("{} does not fail every time", failed[0]),
                );
            }
            if run.timed_out() {
                return stop(seen, "timeout", product.label.clone());
            }
            let silent = expected.iter().filter(|n| !results.contains_key(*n));
            let silent: Vec<&String> = silent.collect();
            if !silent.is_empty() {
                // An abort takes the whole process with it. Name the test
                // that does so alone.
                for name in silent.iter().take(200) {
                    let mut again = 0;
                    while again < AGAIN {
                        let alone = runner.run(product, Some(name), limit, None)?;
                        seen.test_ms += alone.elapsed.as_millis();
                        if alone.success() || alone.cut_short() {
                            break;
                        }
                        again += 1;
                    }
                    if again == AGAIN {
                        seen.noticed = Some(Noticed::Test(product.label.clone(), name.to_string()));
                        return stop(seen, "caught", "the test process aborted".to_string());
                    }
                }
                let detail = format!("{} tests gave no result", silent.len());
                return stop(seen, "inconclusive", detail);
            }
        }
        Ok(seen)
    }

    /// Directory and name of each workspace package, relative to the root.
    fn package_dirs(&self) -> Result<Vec<(PathBuf, String)>, String> {
        let mut ask = Command::new("cargo");
        ask.args(["metadata", "--no-deps", "--format-version", "1"])
            .current_dir(&self.root);
        let done = self.must(&mut ask, Duration::from_secs(120))?;
        let metadata: Value =
            serde_json::from_str(&done.stdout).map_err(|e| format!("cargo metadata: {e}"))?;
        let packages = metadata["packages"].as_array().into_iter().flatten();
        Ok(packages
            .filter_map(|package| {
                let manifest = Path::new(package["manifest_path"].as_str()?);
                let dir = manifest.parent()?.strip_prefix(&self.root).ok()?;
                Some((dir.to_path_buf(), package["name"].as_str()?.to_string()))
            })
            .collect())
    }

    fn variants(&self) -> Result<Change, String> {
        let (base, head) = (&self.base, &self.head);
        // The caller's git settings must not change what the diff looks like.
        let common = [
            "-c",
            "core.quotePath=false",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ];
        let range = [base.as_str(), head.as_str(), "--", "*.rs"];
        let zero = self.git(&[&common[..], &["-U0"], &range[..]].concat())?;
        let full = self.git(&[&common[..], &range[..]].concat())?;
        let gone = ["--name-only", "--diff-filter=D"];
        let deleted = self.git(&[&common[..], &gone, &range[..]].concat())?;
        let deleted: Vec<String> = deleted
            .lines()
            .filter(|file| !variant::is_support_path(file))
            .map(str::to_string)
            .collect();
        let mut variants = Vec::new();
        let mut refused = Vec::new();
        let mut sources: BTreeMap<String, String> = BTreeMap::new();
        let mut lines: BTreeSet<(String, usize)> = BTreeSet::new();
        let mut undo = Vec::new();
        let owners = self.package_dirs()?;
        let mut outside = BTreeSet::new();
        for hunk in variant::parse_hunks(&zero)? {
            if variant::is_support_path(&hunk.file) {
                continue;
            }
            if !in_selection(&hunk.file, &owners, &self.options.packages) {
                outside.insert(hunk.file);
                continue;
            }
            let path = self.root.join(&hunk.file);
            let source = std::fs::read_to_string(&path).map_err(io(&path))?;
            let at = hunk.new_start.max(1);
            let tests = variant::test_ranges(&source);
            let in_tests = |line: &usize| tests.iter().any(|(a, b)| (*a..=*b).contains(line));
            if !in_tests(&at) {
                variants.push(variant::revert_checked(&source, &hunk)?);
                let changed: Vec<usize> = (at..at + hunk.new_lines.len())
                    .filter(|line| !in_tests(line))
                    .collect();
                variants.extend(variant::deletions(&hunk.file, &source, &changed));
                undo.push(hunk.clone());
                lines.extend(changed.into_iter().map(|line| (hunk.file.clone(), line)));
            }
            sources.insert(hunk.file.clone(), source);
        }
        if undo.len() > 1 {
            variants.extend(variant::revert_all(&sources, &undo)?);
        }
        if !variants.is_empty() {
            let diff = self.scratch.join("change.diff");
            std::fs::write(&diff, full.as_bytes()).map_err(io(&diff))?;
            let mut list = Command::new(&self.options.mutants_bin);
            list.args(["mutants", "--list", "--json", "--no-shuffle", "--in-diff"])
                .arg(&diff)
                .current_dir(&self.root);
            for package in &self.options.packages {
                list.args(["--package", package]);
            }
            let listed = self.must(&mut list, Duration::from_secs(120))?;
            // cargo-mutants prints nothing at all for an empty selection.
            let text = listed.stdout.trim();
            let records: Vec<Value> = if text.is_empty() {
                Vec::new()
            } else {
                serde_json::from_str(text).map_err(|e| format!("cargo mutants --list: {e}"))?
            };
            for record in &records {
                let file = record["file"].as_str().unwrap_or_default();
                let made = sources
                    .get(file)
                    .ok_or_else(|| format!("{file}: not in the diff"))
                    .and_then(|source| variant::from_mutant(source, record));
                match made {
                    // cargo-mutants also lists the unchanged lines around a hunk.
                    Ok(v)
                        if !(v.first_line..=v.last_line)
                            .any(|line| lines.contains(&(v.file.clone(), line))) =>
                    {
                        refused.push(json!({"name": v.name, "why": "on an unchanged line"}));
                    }
                    Ok(variant) => variants.push(variant),
                    Err(why) => refused.push(json!({"name": record["name"], "why": why})),
                }
            }
        }
        let variants = variant::in_order(variants);
        Ok(Change {
            variants,
            refused,
            lines,
            outside,
            deleted,
            sha256: product::sha256(full.as_bytes()),
        })
    }

    /// Whether anything in the project's Rust code looks like starting another
    /// program. Only then can a program end before it writes its coverage.
    fn tests_start_programs(&self) -> Result<bool, String> {
        let signs =
            r"Command\b|CARGO_BIN_EXE|cargo_bin|assert_cmd|snapbox|trycmd|escargot|xshell|duct::";
        self.mentions(signs, &["*.rs"])
    }

    /// Whether a file of the project holds a match.
    fn mentions(&self, pattern: &str, files: &[&str]) -> Result<bool, String> {
        let mut search = Command::new("git");
        search
            .arg("-C")
            .arg(&self.root)
            .args(["grep", "--quiet", "--extended-regexp", "-e", pattern, "--"])
            .args(files);
        let done = proc::run(&mut search, &self.scratch, Duration::from_secs(60))?;
        match done.status.and_then(|status| status.code()) {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(format!("git grep failed: {}", tail(&done.stderr))),
        }
    }

    /// Which changed lines the tests run, and up to three tests for each of
    /// `wanted`. It explains answers; it never decides which tests to run.
    fn reach(
        &self,
        changed: &Lines,
        wanted: &Lines,
        noticed: &Lines,
        stable: &Roster,
        doc_roster: &BTreeSet<String>,
    ) -> Result<Reach, String> {
        let mut libdir = Command::new("rustc");
        libdir
            .args(["--print", "target-libdir"])
            .current_dir(&self.root);
        let libdir = self.must(&mut libdir, Duration::from_secs(60))?;
        let tools = Path::new(libdir.stdout.trim()).with_file_name("bin");
        let (profdata, cov) = (tools.join("llvm-profdata"), tools.join("llvm-cov"));
        if !profdata.is_file() || !cov.is_file() {
            return Err("llvm-tools is not installed for this toolchain".to_string());
        }
        let raw = self.scratch.join("raw");
        let mut build = self.cargo_test_with(
            &["--no-run", "--message-format=json"],
            &["-Cinstrument-coverage"],
        );
        build
            .env(
                "CARGO_TARGET_DIR",
                self.target.with_file_name("target-coverage"),
            )
            .env("LLVM_PROFILE_FILE", self.scratch.join("build-%p.profraw"));
        let built = self.must(&mut build, self.options.build_limit)?;
        let products = product::from_messages(&built.stdout, &self.root)?;
        let programs: Vec<&Product> = products.iter().filter(|p| !p.is_test).collect();
        let merged = self.scratch.join("one.profdata");
        let files: BTreeSet<&String> = changed.iter().map(|(file, _)| file).collect();
        // Counts per line, from this test program and the programs it starts.
        let lines_of = |product: &Product, only: Option<&str>| -> Result<_, String> {
            let _ = std::fs::remove_dir_all(&raw);
            std::fs::create_dir_all(&raw).map_err(io(&raw))?;
            let pattern = raw.join("%p-%m.profraw");
            let env = Some(("LLVM_PROFILE_FILE", pattern.as_path()));
            let done = self
                .runner()
                .run(product, only, Duration::from_secs(600), env)?;
            if done.cut_short() {
                return Err(format!(
                    "{}: the coverage run did not finish",
                    product.label
                ));
            }
            let mut merge = Command::new(&profdata);
            merge.args(["merge", "-sparse", "--failure-mode=all", "-o"]);
            merge.arg(&merged).arg(&raw);
            self.must(&mut merge, Duration::from_secs(120))?;
            let mut export = Command::new(&cov);
            export
                .args(["export", "-format=lcov", "-instr-profile"])
                .arg(&merged)
                .arg(&product.path);
            for program in &programs {
                export.arg("-object").arg(&program.path);
            }
            export
                .arg("-sources")
                .args(files.iter().map(|file| self.root.join(file)));
            let lcov = self.must(&mut export, Duration::from_secs(120))?;
            Ok(crate::coverage::counts(&lcov.stdout, &self.root))
        };
        let mut counts: BTreeMap<(String, usize), bool> = BTreeMap::new();
        let mut tests: BTreeMap<(String, usize), Vec<String>> = BTreeMap::new();
        for product in products.iter().filter(|p| p.is_test) {
            let Some(Some(names)) = stable.get(&product.label) else {
                continue;
            };
            let mut open = Lines::new();
            // A program without any workspace code has no coverage map.
            let all = match lines_of(product, None) {
                Err(why) if why.contains("no coverage data found") => continue,
                all => all?,
            };
            for (line, ran) in all {
                if ran && wanted.contains(&line) {
                    open.insert(line.clone());
                }
                *counts.entry(line).or_default() |= ran;
            }
            let started = Instant::now();
            for name in names.iter().filter(|name| *name != WHOLE) {
                if open.is_empty() || started.elapsed() > Duration::from_secs(60) {
                    break;
                }
                for (line, _) in lines_of(product, Some(name))?.into_iter().filter(|l| l.1) {
                    if open.contains(&line) {
                        let found = tests.entry(line.clone()).or_default();
                        found.push(format!("{} {name}", product.label));
                        if found.len() >= 3 {
                            open.remove(&line);
                        }
                    }
                }
            }
            for line in open {
                let found = tests.entry(line).or_default();
                if found.is_empty() {
                    found.push(format!("{} (test not singled out)", product.label));
                }
            }
        }
        let mut not_run: Lines = changed
            .iter()
            .filter(|line| counts.get(*line) == Some(&false))
            .cloned()
            .collect();
        // Coverage is blind where a program is ended before it writes its
        // counts, and where the compiler runs the code: a `const fn`, a macro
        // crate. A line that a failing test already answered for is no gap
        // either.
        let ran: BTreeSet<&String> = counts
            .iter()
            .filter(|(_, ran)| **ran)
            .map(|((file, _), _)| file)
            .collect();
        let started = !programs.is_empty() && self.tests_start_programs()?;
        let in_macro_crate = |file: &str| {
            products.iter().any(|p| {
                p.label.contains(":proc-macro:") && self.root.join(file).starts_with(&p.harness_dir)
            })
        };
        let mut left_open = Lines::new();
        for (file, line) in &not_run {
            let source = std::fs::read_to_string(self.root.join(file)).unwrap_or_default();
            if noticed.contains(&(file.clone(), *line))
                || (started && !ran.contains(file))
                || in_macro_crate(file)
                || variant::in_const_fn(&source, *line)
            {
                left_open.insert((file.clone(), *line));
            }
        }
        not_run.retain(|line| !left_open.contains(line));
        if !doc_roster.is_empty() && !not_run.is_empty() {
            left_open.extend(self.run_by_doctests(&not_run, doc_roster)?);
        }
        not_run.retain(|line| !left_open.contains(line));
        Ok(Reach {
            not_run,
            left_open,
            tests,
        })
    }

    /// Lines of `asked` that a documentation test may run. Coverage cannot
    /// see those tests, so each statement gets an alarm and they run once
    /// more. A block of lines without any alarm stays open, and so does every
    /// line of a file in which an alarm went off or did not compile. An example
    /// that expects a panic passes when it meets an alarm. Such examples run once
    /// more as ordinary ones: they fail and say why, in the alarm's words or not.
    fn run_by_doctests(&self, asked: &Lines, doc: &BTreeSet<String>) -> Result<Lines, String> {
        let mut find = Command::new("git");
        find.arg("-C").arg(&self.root).args(["grep", "-lE", "-e"]);
        find.args(["(```|~~~).*should_panic", "--", "*.rs", "*.md"]);
        let found = proc::run(&mut find, &self.scratch, Duration::from_secs(60))?;
        let panicking: Vec<&str> = found.stdout.lines().collect();
        let files: BTreeSet<&String> = asked.iter().map(|(file, _)| file).collect();
        let mut open = Lines::new();
        for file in files {
            let lines: Vec<usize> = asked
                .iter()
                .filter(|(f, _)| f == file)
                .map(|(_, line)| *line)
                .collect();
            let path = self.root.join(file);
            let original = std::fs::read_to_string(&path).map_err(io(&path))?;
            let (source, alarmed) = variant::with_alarms(&original, &lines);
            std::fs::write(&path, source).map_err(io(&path))?;
            let results = self.doc_results();
            let mut heard = false;
            if !panicking.is_empty() {
                for name in &panicking {
                    let path = self.root.join(name);
                    let text = std::fs::read_to_string(&path).map_err(io(&path))?;
                    std::fs::write(&path, variant::without_should_panic(&text))
                        .map_err(io(&path))?;
                }
                let run = self.doctests()?;
                heard = run.timed_out()
                    || run.stdout.contains(variant::ALARM)
                    || run.stderr.contains(variant::ALARM);
            }
            self.reset()?;
            let results = results?;
            let quiet = !heard
                && doc
                    .iter()
                    .all(|name| results.get(name) == Some(&TestResult::Passed));
            let unasked = if quiet {
                crate::coverage::unmarked_blocks(&lines, &alarmed)
            } else {
                lines
            };
            open.extend(unasked.into_iter().map(|line| (file.clone(), line)));
        }
        Ok(open)
    }

    pub fn run(&self) -> Result<Value, String> {
        let options = self.options;
        let started = Instant::now();
        let ask = |program: &str, args: &[&str]| -> Result<String, String> {
            let mut command = Command::new(program);
            command.args(args).current_dir(&self.root);
            self.must(&mut command, Duration::from_secs(60))
                .map(|done| done.stdout.trim().to_string())
        };
        let Change {
            variants,
            refused,
            lines: changed_lines,
            outside,
            deleted,
            sha256: diff_sha,
        } = self.variants()?;
        if !self.root.join("Cargo.lock").exists() {
            // The first build would write it, after the state was kept.
            let mut lock = Command::new("cargo");
            lock.arg("generate-lockfile").current_dir(&self.root);
            self.must(&mut lock, Duration::from_secs(300))?;
        }
        self.keep()?;
        let (built, products) = self.build(&[])?;
        if !built.success() {
            return Err(format!(
                "the head version does not build:\n{}",
                tail(&built.stderr)
            ));
        }
        let before = product::digests(&products);
        for product in products.iter().filter(|p| p.is_test) {
            let copy = product.head_copy();
            std::fs::copy(&product.path, &copy).map_err(io(&copy))?;
        }
        self.keep()?;
        let lock_path = self.root.join("Cargo.lock");
        let lock = product::sha256_file(&lock_path)?;
        let baseline_started = Instant::now();
        let (listed, stable, unstable, slowest) = self.baseline(&products)?;
        let roster: usize = stable.values().flatten().map(BTreeSet::len).sum();
        let mut doc_roster = BTreeSet::new();
        if options.doctests {
            let (first, second) = (self.doc_results()?, self.doc_results()?);
            let passed = |results: &BTreeMap<String, TestResult>, name: &String| {
                results.get(name) == Some(&TestResult::Passed)
            };
            doc_roster.extend(
                first
                    .keys()
                    .filter(|name| passed(&first, name) && passed(&second, name))
                    .cloned(),
            );
        }
        if roster == 0 && doc_roster.is_empty() {
            return Err("no test passes on the head version; nothing could notice".to_string());
        }
        self.reset()?;
        let baseline_ms = baseline_started.elapsed().as_millis();
        let limit = (slowest * 3).max(options.shortest_limit);

        let mut rows = Vec::new();
        let mut hopeless: BTreeMap<(String, usize), usize> = BTreeMap::new();
        let loop_started = Instant::now();
        for variant in &variants {
            if options
                .only
                .as_ref()
                .is_some_and(|o| !variant.name.contains(o))
            {
                continue;
            }
            // Not the whole file: a repair may add tests elsewhere in it.
            let place: Vec<&str> = variant
                .source
                .lines()
                .skip(variant.first_line.saturating_sub(1))
                .take(variant.last_line + 1 - variant.first_line)
                .collect();
            let id = product::sha256(
                format!("{}\0{}\0{}", variant.file, variant.name, place.join("\n")).as_bytes(),
            );
            let mut row = json!({
                "id": id.get(..16), "kind": variant.kind.as_str(), "name": variant.name,
                "file": variant.file, "first_line": variant.first_line,
                "last_line": variant.last_line,
            });
            if loop_started.elapsed() > options.budget {
                row["verdict"] = json!("not_run_budget");
                rows.push(row);
                continue;
            }
            // cargo-mutants guesses return values. When three guesses for one
            // body do not compile, the rest seldom do.
            let body = (variant.file.clone(), variant.first_line);
            if variant.kind == Kind::Body && hopeless.get(&body).is_some_and(|n| *n >= 3) {
                row["verdict"] = json!("skipped_after_unviable");
                rows.push(row);
                continue;
            }
            let first = (&variant.file, &variant.source);
            let files = || std::iter::once(first).chain(variant.others.iter().map(|(a, b)| (a, b)));
            let mut same = true;
            for (file, source) in files() {
                let path = self.root.join(file);
                let original = std::fs::read_to_string(&path).map_err(io(&path))?;
                same &= variant::same_code(&original, source);
            }
            if same {
                row["verdict"] = json!("same_code");
                rows.push(row);
                continue;
            }
            self.write(files())?;
            let judged = self.judge(&before, &listed, &stable, &doc_roster, limit, &mut row)?;
            self.reset()?;
            let shifted = || variant.shifted.iter().map(|(a, b)| (a, b));
            if row["verdict"] == "missed" && shifted().next().is_some() {
                self.write(shifted())?;
                let (_, control) = self.build(&[])?;
                self.reset()?;
                if product::digests(&control) == judged.programs {
                    row["verdict"] = json!(NO_DIFFERENCE);
                    row["detail"] = json!("only line numbers moved in the programs");
                }
            }
            if row["verdict"] == NO_DIFFERENCE
                && let Some(probe) = &variant.probe
            {
                self.write([(&variant.file, probe)].into_iter())?;
                let (built, _) = self.build(&[])?;
                self.reset()?;
                if built.success() {
                    row["verdict"] = json!("not_in_this_build");
                } else if crate::coverage::diagnostics(&built.stdout).contains(variant::UNKNOWN) {
                    // Unused code, or code that compiles to the same thing.
                    // Coverage tells them apart below.
                    row["verdict"] = json!(UNUSED);
                }
            }
            if let Some(noticed) = &judged.noticed {
                let passes =
                    self.passes_on_head(noticed, &products, judged.program_changed, limit)?;
                // Even a test that passes may leave files behind.
                self.reset()?;
                if !passes {
                    row["verdict"] = json!("inconclusive");
                    row["noticed_by"] = json!([]);
                    row["detail"] = json!(
                        "the test that failed fails on the head version too, after it had passed"
                    );
                }
            }
            if variant.kind == Kind::Body && row["verdict"] == "unviable" {
                *hopeless.entry(body).or_default() += 1;
            }
            rows.push(row);
        }
        let loop_ms = loop_started.elapsed().as_millis();

        // The head version must come back, or the rows cannot be compared.
        let (_, after) = self.build(&[])?;
        let after = product::digests(&after);
        let moved: Vec<&String> = before
            .iter()
            .filter(|(label, sha)| after.get(*label) != Some(sha))
            .map(|(label, _)| label)
            .collect();
        let restored = moved.is_empty()
            && after.len() == before.len()
            && product::sha256_file(&lock_path)? == lock;
        let span = |row: &Value| {
            let line = |key: &str| row[key].as_u64().and_then(|n| usize::try_from(n).ok());
            let file = row["file"].as_str().unwrap_or_default().to_string();
            let first = line("first_line").unwrap_or(0);
            let last = line("last_line").unwrap_or(first);
            (first..=last).map(move |line| (file.clone(), line))
        };
        let noticed: Lines = rows
            .iter()
            .filter(|row| row["verdict"] == "caught")
            .filter(|row| {
                !row["kind"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("revert")
                    || row["first_line"] == row["last_line"]
            })
            .flat_map(span)
            .collect();
        let missed = |row: &Value| row["verdict"] == "missed";
        let wanted: Lines = rows.iter().filter(|r| missed(r)).flat_map(span).collect();
        let mut coverage = json!({"state": "not_requested"});
        let mut lines = json!([]);
        let mut unused = Lines::new();
        if options.coverage && !changed_lines.is_empty() {
            let coverage_started = Instant::now();
            match self.reach(&changed_lines, &wanted, &noticed, &stable, &doc_roster) {
                Ok(reach) => {
                    for row in rows.iter_mut().filter(|row| missed(row)) {
                        let tests: BTreeSet<&String> = span(row)
                            .filter_map(|line| reach.tests.get(&line))
                            .flatten()
                            .collect();
                        row["reached_by"] = json!(tests.into_iter().take(5).collect::<Vec<_>>());
                    }
                    let state = |line: &(String, usize), state: &str| json!({"file": line.0, "line": line.1, "state": state});
                    let open = reach.left_open.iter().map(|l| {
                        state(
                            l,
                            if noticed.contains(l) {
                                "noticed"
                            } else {
                                "open"
                            },
                        )
                    });
                    let not_run = reach.not_run.iter().map(|l| state(l, "not_run"));
                    lines = not_run.chain(open).collect();
                    unused = reach.not_run;
                    let ms = coverage_started.elapsed().as_millis();
                    coverage = json!({"state": "measured", "ms": u64::try_from(ms).ok()});
                }
                Err(why) => coverage = json!({"state": "unavailable", "why": why}),
            }
        }
        for row in rows.iter_mut().filter(|row| row["verdict"] == UNUSED) {
            if !span(row).any(|line| unused.contains(&line)) {
                row["verdict"] = json!(NO_DIFFERENCE);
                row["detail"] = json!("unused code, or code that compiles to the same program");
            }
        }
        let env: BTreeMap<String, String> = std::env::vars()
            .filter(|(key, _)| {
                matches!(
                    key.as_str(),
                    "RUSTFLAGS"
                        | "RUSTDOCFLAGS"
                        | "RUSTC_WRAPPER"
                        | "RUSTUP_TOOLCHAIN"
                        | "CARGO_BUILD_TARGET"
                ) || key.ends_with("_RUSTFLAGS")
            })
            .collect();
        let mut mutants_version = Command::new(&options.mutants_bin);
        mutants_version.args(["mutants", "--version"]);
        Ok(json!({
            "schema": "rust-truth/1",
            "subject": {
                "head": self.head, "base": self.base,
                "tree": self.git(&["rev-parse", &format!("{}^{{tree}}", self.head)])?.trim(),
                "diff_sha256": diff_sha, "cargo_lock_sha256": lock,
                "overlay": options.overlay,
            },
            "build": {
                "rustc": ask("rustc", &["-vV"])?, "cargo": ask("cargo", &["-V"])?,
                "cargo_mutants": self.must(&mut mutants_version, Duration::from_secs(60))?
                    .stdout.trim(),
                "selection": self.selection(), "profile": "test, debug info off, lints capped at warn",
                "environment": env, "products": before,
            },
            "tests": {
                "stable": roster, "stable_doctests": doc_roster.len(),
                "doctests": if options.doctests { "included" } else { "left out" },
                "unstable_or_failing_at_head": unstable,
                "names": stable, "doc_names": doc_roster,
                "roster_sha256": product::sha256(format!("{stable:?}{doc_roster:?}").as_bytes()),
                "memory_limit_gb": options.memory_gb,
                "limit_ms": u64::try_from(limit.as_millis()).ok(),
            },
            "restored": restored, "products_not_restored": moved,
            "coverage": coverage,
            "changed_lines": changed_lines.len(),
            "changed_files_outside_selection": outside,
            "deleted_files": deleted,
            "lines_not_run": lines,
            "refused_mutants": refused,
            "variants": rows,
            "timing_ms": {
                "cold_build": u64::try_from(built.elapsed.as_millis()).ok(),
                "baseline": u64::try_from(baseline_ms).ok(),
                "variants": u64::try_from(loop_ms).ok(),
                "total": u64::try_from(started.elapsed().as_millis()).ok(),
            },
        }))
    }

    /// Whether a compiler error points into test code of the current tree.
    fn is_test_code(&self, (file, line): &(String, usize)) -> bool {
        variant::is_support_path(file)
            || std::fs::read_to_string(self.root.join(file)).is_ok_and(|source| {
                variant::test_ranges(&source)
                    .iter()
                    .any(|(first, last)| (first..=last).contains(&line))
            })
    }

    fn judge(
        &self,
        before: &BTreeMap<String, String>,
        listed: &Roster,
        stable: &Roster,
        doc_roster: &BTreeSet<String>,
        limit: Duration,
        row: &mut Value,
    ) -> Result<Judged, String> {
        let mut build_ms = 0;
        let mut test_ms = 0;
        let mut tests_run = 0;
        let mut verdict = "missed";
        let mut detail = String::new();
        let mut noticed = None;
        let mut programs = BTreeMap::new();
        let mut program_changed = false;
        // Unit tests alone settle most variants, but only as "caught": every
        // other answer needs the complete roster. A build of the library alone
        // leaves other programs as the last variant made them, so it is no
        // shortcut where a test could start one.
        let has_lib = before.keys().any(|label| product::is_library_test(label));
        let more = before
            .keys()
            .filter(|label| label.ends_with(":test"))
            .count()
            > 1;
        let alone = before.keys().all(|label| label.ends_with(":test"));
        let stages: &[&[&str]] = if has_lib && more && alone {
            &[&["--lib"], &[]]
        } else {
            &[&[]]
        };
        let mut changed = Vec::new();
        for (index, stage) in stages.iter().enumerate() {
            let last = index + 1 == stages.len();
            let (built, products) = self.build(stage)?;
            build_ms += built.elapsed.as_millis();
            if built.timed_out() {
                (verdict, detail) = ("inconclusive", "build ran out of time".to_string());
                break;
            }
            if !built.success() {
                let diagnostics = crate::coverage::diagnostics(&built.stdout);
                let text = if diagnostics.is_empty() {
                    built.stderr
                } else {
                    diagnostics
                };
                let places = crate::coverage::error_places(&built.stdout);
                verdict = if !places.is_empty() && places.iter().all(|p| self.is_test_code(p)) {
                    "tests_do_not_build"
                } else {
                    "unviable"
                };
                detail = first_error(&text);
                break;
            }
            let differ = |p: &&Product| before.get(&p.label) != Some(&p.sha256);
            changed = products
                .iter()
                .filter(differ)
                .map(|p| p.label.clone())
                .collect();
            program_changed = products.iter().filter(differ).any(|p| !p.is_test);
            programs = product::digests(&products);
            if changed.is_empty() && !last {
                continue;
            }
            let seen = self.observe(&products, listed, stable, limit)?;
            test_ms += seen.test_ms;
            tests_run += seen.tests_run;
            (verdict, detail, noticed) = (seen.verdict, seen.detail, seen.noticed);
            if changed.is_empty() && verdict == "missed" {
                (verdict, detail) = (
                    NO_DIFFERENCE,
                    "every program is byte-identical to the head version".to_string(),
                );
            }
            if matches!(verdict, "caught" | "timeout") {
                break;
            }
        }
        // Documentation tests link the library afresh, so they can notice code
        // that no test program holds.
        if matches!(verdict, "missed" | NO_DIFFERENCE) && !doc_roster.is_empty() {
            let started = Instant::now();
            let results = self.doc_results()?;
            tests_run += doc_roster
                .iter()
                .filter(|n| results.contains_key(*n))
                .count();
            let failed = |results: &BTreeMap<String, TestResult>, name: &String| {
                results.get(name) == Some(&TestResult::Failed)
            };
            let first: Vec<&String> = doc_roster.iter().filter(|n| failed(&results, n)).collect();
            if !first.is_empty() {
                let again = [self.doc_results()?, self.doc_results()?];
                let every_time = |name: &&&String| again.iter().all(|run| failed(run, name));
                if let Some(name) = first.iter().find(every_time) {
                    verdict = "caught";
                    detail = "a documentation test failed".to_string();
                    noticed = Some(Noticed::Doc(name.to_string()));
                } else {
                    (verdict, detail) = (
                        "flaky",
                        format!("doc {} does not fail every time", first[0]),
                    );
                }
            } else if let Some(name) = doc_roster.iter().find(|n| !results.contains_key(*n)) {
                (verdict, detail) = ("inconclusive", format!("no result for doc test {name}"));
            }
            test_ms += started.elapsed().as_millis();
        }
        row["verdict"] = json!(verdict);
        row["detail"] = json!(detail);
        row["noticed_by"] = json!(
            noticed
                .iter()
                .map(|noticed| match noticed {
                    Noticed::Test(label, name) => format!("{label} {name}"),
                    Noticed::Doc(name) => format!("doc {name}"),
                })
                .collect::<Vec<_>>()
        );
        row["changed_products"] = json!(changed);
        row["tests_run"] = json!(tests_run);
        row["build_ms"] = json!(u64::try_from(build_ms).ok());
        row["test_ms"] = json!(u64::try_from(test_ms).ok());
        Ok(Judged {
            noticed,
            program_changed,
            programs,
        })
    }

    fn write<'f>(
        &self,
        files: impl Iterator<Item = (&'f String, &'f String)>,
    ) -> Result<(), String> {
        for (file, source) in files {
            let path = self.root.join(file);
            std::fs::write(&path, source).map_err(io(&path))?;
        }
        Ok(())
    }

    /// Whether the test that failed passes on the head version right now. It
    /// passed before, but an earlier failure may have left something behind
    /// that fails it for good. Uses the kept test program, or a fresh build
    /// where the test may start a program that the variant changed.
    fn passes_on_head(
        &self,
        noticed: &Noticed,
        head: &[Product],
        program_changed: bool,
        limit: Duration,
    ) -> Result<bool, String> {
        let (label, name) = match noticed {
            Noticed::Doc(name) => {
                return Ok(self.doc_results()?.get(name) == Some(&TestResult::Passed));
            }
            Noticed::Test(label, name) => (label, name),
        };
        let product = head
            .iter()
            .find(|p| p.label == *label)
            .ok_or_else(|| format!("{label}: not a head target"))?;
        let only = (name != WHOLE).then_some(name.as_str());
        let run = if program_changed {
            self.build(&[])?;
            self.runner().run(product, only, limit, None)
        } else {
            // At its own place, since a test may look at its own name. Cargo
            // gets its file back afterwards.
            let aside = product.path.with_extension("variant");
            std::fs::rename(&product.path, &aside).map_err(io(&aside))?;
            std::fs::copy(product.head_copy(), &product.path).map_err(io(&product.path))?;
            let run = self.runner().run(product, only, limit, None);
            std::fs::rename(&aside, &product.path).map_err(io(&aside))?;
            run
        }?;
        let results = product::results_of(&run, only.is_some());
        Ok(results.get(name) == Some(&TestResult::Passed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_belongs_to_its_innermost_package() {
        let owners = [
            (PathBuf::new(), "root".to_string()),
            (PathBuf::from("a"), "a".to_string()),
        ];
        let root = ["root".to_string()];
        assert!(in_selection("src/x.rs", &owners, &root));
        assert!(!in_selection("a/src/x.rs", &owners, &root));
        assert!(in_selection("a/src/x.rs", &owners, &["a".to_string()]));
        assert!(!in_selection("ab/src/x.rs", &owners, &["a".to_string()]));
        assert!(in_selection("a/src/x.rs", &owners, &[]));
    }
}
