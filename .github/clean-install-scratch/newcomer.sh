#!/usr/bin/env bash
# Scratch (never merged): newcomer first run on fresh projects. Records every
# output; only crashes (exit >= 101 or a panic) count as failures here, the
# rest is read by hand.
set -u
ROUTE=${1:?route}
OUT=${OUT:-$PWD/newcomer-out}; mkdir -p "$OUT"; SUMMARY="$OUT/summary.tsv"; : > "$SUMMARY"
fails=0
run() { local step=$1; shift
  "$@" > "$OUT/$step.out" 2> "$OUT/$step.err"; local rc=$?
  echo "::group::$step (exit $rc)"; cat "$OUT/$step.out"; echo "--- stderr"; cat "$OUT/$step.err"; echo "::endgroup::"
  printf '%s\t%s\t%s\n' "$ROUTE" "$step" "$rc" | tee -a "$SUMMARY"
  if [ "$rc" -ge 101 ] || grep -q "panicked at" "$OUT/$step.err"; then fails=$((fails+1)); echo "::error::$ROUTE $step crashed ($rc)"; fi; }
git config --global user.name >/dev/null || git config --global user.name "clean install"
git config --global user.email >/dev/null || git config --global user.email "clean-install@example.invalid"
git config --global init.defaultBranch >/dev/null || git config --global init.defaultBranch main
W=$(mktemp -d)
# Rust lib from cargo new, change committed on a branch.
cd "$W" && cargo new --lib --quiet rlib && cd rlib && git add -A && git commit -qm init
run rust_check_clean ripr check
git checkout -qb feature
cat > src/lib.rs <<'R'
pub fn add(left: u64, right: u64) -> u64 {
    if left > 100 { left + right + 1 } else { left + right }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_works() {
        let result = add(2, 2);
        assert_eq!(result, 4);
    }
}
R
run rust_check_worktree ripr check
git commit -qam change
run rust_check_committed ripr check
run rust_doctor ripr doctor
run rust_init ripr init
run rust_pilot ripr pilot --root .
run rust_explain_help ripr explain --help
# Rust bin with no tests at all.
cd "$W" && cargo new --quiet rbin && cd rbin && git add -A && git commit -qm init && git checkout -qb f
printf 'fn main() {\n    let n = 3;\n    if n > 2 { println!("big"); }\n}\n' > src/main.rs && git commit -qam c
run rbin_check ripr check
# Python project.
mkdir -p "$W/py/src/shop" "$W/py/tests" && cd "$W/py" && git init -q
printf '[project]\nname = "shop"\nversion = "0.1.0"\n' > pyproject.toml
printf 'def price(n):\n    if n > 10:\n        return n * 9\n    return n * 10\n' > src/shop/__init__.py
printf 'from shop import price\n\ndef test_small():\n    assert price(1) == 10\n\ndef test_big():\n    assert price(20) == 180\n' > tests/test_shop.py
git add -A && git commit -qm init && git checkout -qb f
sed -i.bak 's/n > 10/n >= 10/' src/shop/__init__.py && rm src/shop/__init__.py.bak && git commit -qam c
run py_check ripr check
run py_doctor ripr doctor
run py_init ripr init
# TypeScript project, dependencies not installed.
mkdir -p "$W/ts/src" "$W/ts/test" && cd "$W/ts" && git init -q
printf '{"name":"ts","private":true,"scripts":{"test":"vitest run"},"devDependencies":{"vitest":"^3.0.0"}}\n' > package.json
printf '{"compilerOptions":{"strict":true}}\n' > tsconfig.json
printf 'export function price(n: number): number {\n  if (n > 10) {\n    return n * 9;\n  }\n  return n * 10;\n}\n' > src/price.ts
printf 'import { expect, test } from "vitest";\nimport { price } from "../src/price";\n\ntest("small", () => {\n  expect(price(1)).toBe(10);\n});\ntest("big", () => {\n  expect(price(20)).toBe(180);\n});\n' > test/price.test.ts
printf 'node_modules/\n' > .gitignore
git add -A && git commit -qm init && git checkout -qb f
sed -i.bak 's/n > 10/n >= 10/' src/price.ts && rm src/price.ts.bak && git commit -qam c
run ts_check ripr check
run ts_doctor ripr doctor
# Not a git repository, and a repository with no commits.
mkdir "$W/nogit" && cd "$W/nogit" && printf 'fn main() {}\n' > main.rs
run nogit_check ripr check
run nogit_doctor ripr doctor
mkdir "$W/zero" && cd "$W/zero" && git init -q && cargo init --quiet --lib
run zero_check ripr check
echo "failures: $fails"; exit $(( fails > 0 ))
