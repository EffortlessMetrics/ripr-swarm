#!/usr/bin/env bash
# Scratch verification (never merged): with an installed `ripr` first on PATH,
# follow docs/how-to/first-rust-test.md's Bash route verbatim in a fresh
# directory, plus `ripr doctor` and a few QUICKSTART commands. Every step is
# recorded in $OUT/summary.tsv as route, step, exit, note; the job fails at the
# end if any required step failed.
set -u
ROUTE=${1:?route}
HERE=$(cd "$(dirname "$0")" && pwd)
OUT=${OUT:-$PWD/walk-out}
mkdir -p "$OUT"
SUMMARY="$OUT/summary.tsv"
: > "$SUMMARY"
fails=0
record() { printf '%s\t%s\t%s\t%s\n' "$ROUTE" "$1" "$2" "${3:-}" | tee -a "$SUMMARY"; }
run() { # run STEP REQUIRED CMD...
  local step=$1 req=$2; shift 2
  "$@" > "$OUT/$step.out" 2> "$OUT/$step.err"; local rc=$?
  echo "::group::$step (exit $rc)"; cat "$OUT/$step.out"; echo "--- stderr"; cat "$OUT/$step.err"; echo "::endgroup::"
  record "$step" "$rc"
  if [ "$req" = req ] && [ "$rc" != 0 ]; then fails=$((fails+1)); echo "::error::$ROUTE $step exited $rc"; fi
  return $rc
}

git config --global user.name >/dev/null || git config --global user.name "clean install"
git config --global user.email >/dev/null || git config --global user.email "clean-install@example.invalid"

command -v ripr | tee "$OUT/which.txt"
run version req ripr --version
grep -q "0\.11\.0" "$OUT/version.out" || { record version_is_0_11_0 1 "$(cat "$OUT/version.out")"; fails=$((fails+1)); echo "::error::$ROUTE ripr --version is not 0.11.0"; }
run doctor opt ripr doctor
run help req ripr --help
run help_check req ripr help check
run completions_bash req ripr completions bash

WORK=$(mktemp -d)
cd "$WORK" || exit 1
# Section 1, verbatim.
mkdir ripr-first-test &&
  cd ripr-first-test &&
  git init &&
  mkdir src tests || { record create 1; exit 1; }
cat > Cargo.toml <<'EOF'
[package]
name = "ripr-first-test"
version = "0.1.0"
edition = "2024"

[workspace]
EOF
printf '/target/\n' > .gitignore
cat > src/lib.rs <<'EOF'
pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {
    if amount > discount_threshold {
        amount - 10
    } else {
        amount
    }
}
EOF
cat > tests/pricing.rs <<'EOF'
use ripr_first_test::discounted_total;

#[test]
fn below_threshold_has_no_discount() {
    assert_eq!(discounted_total(50, 100), 50);
}

#[test]
fn far_above_threshold_discounts() {
    assert_eq!(discounted_total(10_000, 100), 9_990);
}
EOF
run cargo_test_baseline req cargo test --test pricing
grep -q "2 passed" "$OUT/cargo_test_baseline.out" || { record cargo_test_baseline_count 1 "no '2 passed'"; fails=$((fails+1)); }
git add Cargo.toml .gitignore src/lib.rs tests/pricing.rs
run commit req git commit -m "Baseline before equality change"

# Section 2.
sed -i.bak 's/if amount > discount_threshold/if amount >= discount_threshold/' src/lib.rs && rm src/lib.rs.bak
grep -q 'amount >= discount_threshold' src/lib.rs || { record edit 1; fails=$((fails+1)); }

# Section 3, verbatim Bash block.
run check_human req bash -c 'mkdir -p target/ripr &&
  git diff --no-ext-diff --submodule=short --output=target/ripr/production.diff HEAD -- src/lib.rs &&
  ripr check --root . --diff target/ripr/production.diff'
run check_json req ripr check --root . --diff target/ripr/production.diff --json
python3 "$HERE/classify.py" "$OUT/check_json.out" > "$OUT/before.txt" 2>&1 || python "$HERE/classify.py" "$OUT/check_json.out" > "$OUT/before.txt" 2>&1
record before_class 0 "$(cat "$OUT/before.txt" | tr '\n' ' ')"

# Section 4.
cat >> tests/pricing.rs <<'EOF'

#[test]
fn equality_boundary_discounts() {
    assert_eq!(discounted_total(100, 100), 90);
}
EOF
run cargo_test_equality req cargo test --test pricing equality_boundary_discounts -- --exact
grep -q "1 passed" "$OUT/cargo_test_equality.out" || { record cargo_test_equality_count 1 "no '1 passed'"; fails=$((fails+1)); }

# Section 5.
run recheck_human req ripr check --root . --diff target/ripr/production.diff
run recheck_json req ripr check --root . --diff target/ripr/production.diff --json
python3 "$HERE/classify.py" "$OUT/recheck_json.out" > "$OUT/after.txt" 2>&1 || python "$HERE/classify.py" "$OUT/recheck_json.out" > "$OUT/after.txt" 2>&1
record after_class 0 "$(cat "$OUT/after.txt" | tr '\n' ' ')"

grep -q weakly_exposed "$OUT/before.txt" || { echo "::error::$ROUTE: first check is not weakly_exposed as the how-to says"; fails=$((fails+1)); }
grep -q -w exposed "$OUT/after.txt" || { echo "::error::$ROUTE: recheck is not exposed as the how-to says"; fails=$((fails+1)); }

# QUICKSTART: default `ripr check` on a dirty tree with no origin remote.
run check_default opt ripr check
run doctor_in_repo opt ripr doctor
run init_ci_dry opt ripr init --ci github --dry-run
run init_ci opt ripr init --ci github
run pilot opt ripr pilot --root .

echo "failures: $fails"
exit $(( fails > 0 ))
