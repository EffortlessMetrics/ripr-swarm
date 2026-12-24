#!/usr/bin/env bash
# Scratch (never merged): a nonzero product fixture that needs only git and the
# given ripr binary. Prints the first finding's classification; exits nonzero
# unless the changed comparison reads weakly_exposed.
set -euo pipefail
RIPR=${1:?path to ripr}
work=$(mktemp -d)
cd "$work"
mkdir "fixture dir" && cd "fixture dir"
git init -q
git config user.name "closure fixture"; git config user.email "closure@example.invalid"
mkdir src tests
printf '[package]\nname = "ripr-first-test"\nversion = "0.1.0"\nedition = "2024"\n\n[workspace]\n' > Cargo.toml
printf 'pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount > discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n' > src/lib.rs
printf 'use ripr_first_test::discounted_total;\n\n#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n\n#[test]\nfn far_above_threshold_discounts() {\n    assert_eq!(discounted_total(10_000, 100), 9_990);\n}\n' > tests/pricing.rs
git add -A && git commit -q -m baseline
sed -i.bak 's/if amount > discount_threshold/if amount >= discount_threshold/' src/lib.rs && rm src/lib.rs.bak
mkdir -p out
git diff --no-ext-diff HEAD -- src/lib.rs > out/production.diff
"$RIPR" --version
"$RIPR" check --root . --diff out/production.diff --json > out/check.json
grep -o '"classification": *"[a-z_]*"' out/check.json | head -n 3
grep -q '"classification": *"weakly_exposed"' out/check.json
set +e
"$RIPR" check --root . --no-such-flag > /dev/null 2>&1; rc=$?
set -e
echo "bad_flag_exit=$rc"; [ "$rc" != 0 ]
echo "fixture=ok"
