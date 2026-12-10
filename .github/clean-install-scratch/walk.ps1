# Scratch verification (never merged): docs/how-to/first-rust-test.md's
# PowerShell blocks, verbatim, with the installed ripr first on PATH.
param([string]$Route = 'unknown')
$ErrorActionPreference = 'Continue'
$fails = 0
$out = Join-Path $env:RUNNER_TEMP "ps-walk-$Route-$($PSVersionTable.PSVersion.Major)"
New-Item -ItemType Directory -Force -Path $out | Out-Null
function Rec($step, $code, $note) { "$Route`tps$($PSVersionTable.PSVersion.Major)-$step`t$code`t$note" | Tee-Object -FilePath (Join-Path $out summary.tsv) -Append }

git config --global user.name *> $null; if ($LASTEXITCODE -ne 0) { git config --global user.name 'clean install' }
git config --global user.email *> $null; if ($LASTEXITCODE -ne 0) { git config --global user.email 'clean-install@example.invalid' }
Set-Location $env:RUNNER_TEMP
(Get-Command ripr -All | ForEach-Object Source) -join '; ' | Write-Host
ripr --version; Rec version $LASTEXITCODE ''
if ($LASTEXITCODE -ne 0) { $fails++ }
ripr doctor; Rec doctor $LASTEXITCODE ''

$work = Join-Path $env:RUNNER_TEMP "ps-$Route-$($PSVersionTable.PSVersion.Major)"
New-Item -ItemType Directory -Force -Path $work | Out-Null
Set-Location $work

# Section 1, verbatim.
New-Item -ItemType Directory -Path ripr-first-test -ErrorAction Stop | Out-Null
Set-Location ripr-first-test -ErrorAction Stop
git init
if ($LASTEXITCODE -ne 0) { throw "git init failed with exit $LASTEXITCODE" }
New-Item -ItemType Directory -Path src, tests -ErrorAction Stop | Out-Null

$utf8 = New-Object System.Text.UTF8Encoding $false
[IO.File]::WriteAllText("$PWD/Cargo.toml", "[package]`nname = `"ripr-first-test`"`nversion = `"0.1.0`"`nedition = `"2024`"`n`n[workspace]`n", $utf8)
[IO.File]::WriteAllText("$PWD/.gitignore", "/target/`n", $utf8)
[IO.File]::WriteAllText("$PWD/src/lib.rs", "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {`n    if amount > discount_threshold {`n        amount - 10`n    } else {`n        amount`n    }`n}`n", $utf8)
[IO.File]::WriteAllText("$PWD/tests/pricing.rs", "use ripr_first_test::discounted_total;`n`n#[test]`nfn below_threshold_has_no_discount() {`n    assert_eq!(discounted_total(50, 100), 50);`n}`n`n#[test]`nfn far_above_threshold_discounts() {`n    assert_eq!(discounted_total(10_000, 100), 9_990);`n}`n", $utf8)

cargo test --test pricing; Rec cargo_test_baseline $LASTEXITCODE ''
git add Cargo.toml .gitignore src/lib.rs tests/pricing.rs
git commit -m "Baseline before equality change"; Rec commit $LASTEXITCODE ''

$lib = [IO.File]::ReadAllText("$PWD/src/lib.rs").Replace('if amount > discount_threshold', 'if amount >= discount_threshold')
[IO.File]::WriteAllText("$PWD/src/lib.rs", $lib, $utf8)

# Section 3, verbatim PowerShell block (throws are caught and recorded).
try {
New-Item -ItemType Directory -Force -Path target/ripr -ErrorAction Stop | Out-Null
git diff --no-ext-diff --submodule=short --output=target/ripr/production.diff HEAD -- src/lib.rs
if ($LASTEXITCODE -ne 0) { throw "git diff failed with exit $LASTEXITCODE" }
ripr check --root . --diff target/ripr/production.diff
if ($LASTEXITCODE -ne 0) { throw "ripr check did not complete; read its diagnostic" }
Rec check_block 0 ''
} catch { Rec check_block 1 "$_"; $fails++ }

ripr check --root . --diff target/ripr/production.diff --json > (Join-Path $out before.json)
Rec check_json $LASTEXITCODE ''
python "$PSScriptRoot/classify.py" (Join-Path $out before.json) | Tee-Object -Variable before | Write-Host
if (-not ($before -match 'weakly_exposed')) { Rec before_class 1 "$before"; $fails++ } else { Rec before_class 0 "$before" }

[IO.File]::AppendAllText("$PWD/tests/pricing.rs", "`n#[test]`nfn equality_boundary_discounts() {`n    assert_eq!(discounted_total(100, 100), 90);`n}`n", $utf8)
cargo test --test pricing equality_boundary_discounts -- --exact; Rec cargo_test_equality $LASTEXITCODE ''

ripr check --root . --diff target/ripr/production.diff
Rec recheck $LASTEXITCODE ''
ripr check --root . --diff target/ripr/production.diff --json > (Join-Path $out after.json)
python "$PSScriptRoot/classify.py" (Join-Path $out after.json) | Tee-Object -Variable after | Write-Host
if (-not ($after -match '=exposed')) { Rec after_class 1 "$after"; $fails++ } else { Rec after_class 0 "$after" }

ripr check; Rec check_default $LASTEXITCODE ''
Write-Host "failures: $fails"
exit [int]($fails -gt 0)
