//! Asks a Rust project's own tests which wrong versions of a diff they
//! notice. Optional calibration: nothing in `ripr` starts it.

mod coverage;
mod libtest;
mod proc;
mod product;
mod score;
mod session;
mod variant;

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "\
rust-truth run --repo DIR --base REV --head REV --out NEW_DIR [options]
    --package NAME        limit cargo and cargo-mutants to a package (repeatable)
    --cargo-arg ARG       extra argument for every `cargo test` (repeatable)
    --cargo-mutants FILE  the cargo-mutants program (default: from PATH)
    --budget-secs N       start no new version after N seconds (default 600)
    --limit-secs N        shortest time limit for one test program (default 20)
    --memory-gb N         address space for each test process (default 8, 0: none)
    --only TEXT           only versions whose name contains TEXT
    --overlay DIR         copy these files onto the head version first
    --no-doctests         leave documentation tests out, and say so
    --coverage            name tests that run each missed line (needs llvm-tools)
rust-truth score --receipt FILE --check FILE
rust-truth cards --receipt FILE [--limit N]
rust-truth repair --before FILE --after FILE

`run` builds and executes the project's code. Use it only on code you would
run `cargo test` on.";

struct Args(Vec<(String, String)>);

impl Args {
    fn parse(raw: &[String], allowed: &[&str], switches: &[&str]) -> Result<Self, String> {
        let mut pairs = Vec::new();
        let mut raw = raw.iter();
        while let Some(flag) = raw.next() {
            if switches.contains(&flag.as_str()) {
                pairs.push((flag.clone(), String::new()));
            } else if allowed.contains(&flag.as_str()) {
                let value = raw.next().ok_or_else(|| format!("{flag} needs a value"))?;
                pairs.push((flag.clone(), value.clone()));
            } else {
                return Err(format!("unknown argument {flag}\n\n{USAGE}"));
            }
        }
        Ok(Self(pairs))
    }

    fn all(&self, flag: &str) -> Vec<String> {
        let pairs = self.0.iter().filter(|(name, _)| name == flag);
        pairs.map(|(_, value)| value.clone()).collect()
    }

    fn one(&self, flag: &str) -> Option<String> {
        self.all(flag).pop()
    }

    fn need(&self, flag: &str) -> Result<String, String> {
        self.one(flag)
            .ok_or_else(|| format!("{flag} is required\n\n{USAGE}"))
    }

    fn number(&self, flag: &str, default: u64) -> Result<u64, String> {
        match self.one(flag) {
            Some(text) => text
                .parse()
                .map_err(|_| format!("{flag}: not a number: {text}")),
            None => Ok(default),
        }
    }
}

fn read(path: &str) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))
}

fn show(value: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    println!("{text}");
    Ok(())
}

fn run(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(
        raw,
        &[
            "--repo",
            "--base",
            "--head",
            "--out",
            "--package",
            "--cargo-arg",
            "--cargo-mutants",
            "--budget-secs",
            "--only",
            "--memory-gb",
            "--limit-secs",
            "--overlay",
        ],
        &["--no-doctests", "--coverage"],
    )?;
    let options = session::Options {
        repo: PathBuf::from(args.need("--repo")?),
        base: args.need("--base")?,
        head: args.need("--head")?,
        out: PathBuf::from(args.need("--out")?),
        mutants_bin: match args.one("--cargo-mutants") {
            // Commands run in another directory.
            Some(path) if path.contains(std::path::MAIN_SEPARATOR) => {
                std::path::absolute(&path).map_err(|e| format!("{path}: {e}"))?
            }
            name => PathBuf::from(name.unwrap_or_else(|| "cargo-mutants".to_string())),
        },
        packages: args.all("--package"),
        cargo_args: args.all("--cargo-arg"),
        budget: Duration::from_secs(args.number("--budget-secs", 600)?),
        build_limit: Duration::from_secs(900),
        shortest_limit: Duration::from_secs(args.number("--limit-secs", 20)?),
        memory_gb: args.number("--memory-gb", 8)?,
        doctests: args.one("--no-doctests").is_none(),
        coverage: args.one("--coverage").is_some(),
        only: args.one("--only"),
        overlay: args.one("--overlay").map(PathBuf::from),
    };
    let receipt = session::Session::open(&options)?.run()?;
    let path: &Path = &options.out.join("receipt.json");
    let text = serde_json::to_string_pretty(&receipt).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("Receipt: {}", path.display());
    score::usable(&receipt)?;
    print!("{}", score::render(&score::cards(&receipt, 2), &receipt));
    Ok(())
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let rest = raw.get(1..).unwrap_or_default();
    let result = match raw.first().map(String::as_str) {
        Some("run") => run(rest),
        Some("score") => Args::parse(rest, &["--receipt", "--check"], &[]).and_then(|args| {
            show(&score::score(
                &read(&args.need("--receipt")?)?,
                &read(&args.need("--check")?)?,
            )?)
        }),
        Some("cards") => Args::parse(rest, &["--receipt", "--limit"], &[]).and_then(|args| {
            let receipt = read(&args.need("--receipt")?)?;
            score::usable(&receipt)?;
            let limit = usize::try_from(args.number("--limit", 2)?).map_err(|e| e.to_string())?;
            print!(
                "{}",
                score::render(&score::cards(&receipt, limit), &receipt)
            );
            Ok(())
        }),
        Some("repair") => Args::parse(rest, &["--before", "--after"], &[]).and_then(|args| {
            let verdict = score::verify_repair(
                &read(&args.need("--before")?)?,
                &read(&args.need("--after")?)?,
            )?;
            show(&verdict)?;
            if verdict["accepted"] == json!(true) {
                Ok(())
            } else {
                Err("not accepted".to_string())
            }
        }),
        Some("--help" | "-h") => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("rust-truth: {why}");
            ExitCode::FAILURE
        }
    }
}
