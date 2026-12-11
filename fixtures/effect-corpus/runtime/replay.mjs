#!/usr/bin/env node
/** Opt-in runtime evidence. This module is never imported by normal ripr analysis. */
import { spawn, spawnSync } from "node:child_process"
import { createHash } from "node:crypto"
import { copyFile, mkdir, mkdtemp, readFile, realpath, rename, rm, symlink, writeFile } from "node:fs/promises"
import path from "node:path"
import { fileURLToPath } from "node:url"

const corpusRoot = fileURLToPath(new URL("../", import.meta.url))
const manifestPath = path.join(corpusRoot, "corpus.json")
const options = parseOptions(process.argv.slice(2))
const started = Date.now()
const deadline = started + options.budgetMs
const report = {
  schema_version: 1,
  evidence_kind: "executed_effect_semantics",
  generated_at: new Date().toISOString(),
  node: process.version,
  platform: process.platform,
  mode: options.typecheckOnly ? "typecheck_only" : options.baselineOnly ? "baseline_only" : "semantic_replay",
  success_scope: options.ripr ? "runtime_and_selected_static_contracts" : "runtime_only",
  static_contracts_expected: 0,
  profiles: [],
  baselines: [],
  mutants: [],
  errors: []
}
let workRoot

function parseOptions(args) {
  const parsed = {
    profile: "all", caseIds: [], baselineOnly: false, typecheckOnly: false,
    list: false, keepWorkdirs: false, budgetMs: 600_000,
    reportPath: path.join(corpusRoot, "reports", "runtime.json")
  }
  for (let index = 0; index < args.length; index++) {
    const argument = args[index]
    if (argument === "--baseline-only") parsed.baselineOnly = true
    else if (argument === "--typecheck-only") parsed.typecheckOnly = true
    else if (argument === "--list") parsed.list = true
    else if (argument === "--keep-workdirs") parsed.keepWorkdirs = true
    else if (["--profile", "--case", "--report", "--budget-ms", "--ripr"].includes(argument)) {
      const value = args[++index]
      if (!value || value.startsWith("--")) throw new Error(`Missing value for ${argument}`)
      if (argument === "--profile") parsed.profile = value
      else if (argument === "--case") parsed.caseIds.push(value)
      else if (argument === "--report") parsed.reportPath = path.resolve(value)
      else if (argument === "--ripr") parsed.ripr = value
      else parsed.budgetMs = Number(value)
    } else throw new Error(`Unknown option: ${argument}`)
  }
  if (!Number.isSafeInteger(parsed.budgetMs) || parsed.budgetMs < 1_000 || parsed.budgetMs > 3_600_000) {
    throw new Error("--budget-ms must be an integer from 1000 through 3600000")
  }
  if (parsed.ripr && (!path.isAbsolute(parsed.ripr) || parsed.baselineOnly || parsed.typecheckOnly)) {
    throw new Error("--ripr requires an absolute executable path and a semantic replay")
  }
  return parsed
}

function fail(message) { throw new Error(message) }
const hash = (bytes) => createHash("sha256").update(bytes).digest("hex")
const readJson = async (filename) => JSON.parse(await readFile(filename, "utf8"))
const applyEdit = (source, edit) => source.replace(edit.find, () => edit.replace)

// Independent of the mutable manifest: full qualification must retain its core.
const requiredStaticCore = [
  ["yielded-sync-value", "exposed"],
  ["runsync-value", "exposed"],
  ["runpromise-awaited", "exposed"],
  ["aliased-effect-registration", "exposed"],
  ["empty-layer-registration", "exposed"],
  ["deferred-unrun", "not_exposed"],
  ["raw-returned-effect", "not_exposed"]
]

function validateFullStaticCore(manifest, profiles) {
  for (const [id, classification] of requiredStaticCore) {
    const entry = manifest.cases.find(item => item.id === id)
    for (const profile of profiles) {
      if (entry?.analyzer_support !== "static_contract" || !entry.profiles.includes(profile) ||
          entry.static_expectation.classification !== classification || entry.static_expectation.finding_count !== 1) {
        fail(`Full static qualification requires ${id}/${profile}: static_contract ${classification} with exactly one finding`)
      }
    }
  }
}

function inputPath(relative) {
  if (typeof relative !== "string" || path.isAbsolute(relative)) fail(`Invalid relative path: ${relative}`)
  const resolved = path.resolve(corpusRoot, relative)
  if (!resolved.startsWith(`${path.resolve(corpusRoot)}${path.sep}`)) fail(`Path escapes corpus: ${relative}`)
  return resolved
}

async function validateManifest(manifest) {
  if (manifest.schema_version !== 1 || manifest.evidence_kind !== "executed_effect_semantics") fail("Unsupported corpus manifest")
  if (!Array.isArray(manifest.profiles) || !manifest.profiles.length) fail("No profiles in corpus manifest")
  if (!Array.isArray(manifest.cases) || !manifest.cases.length) fail("No cases in corpus manifest")
  const profileIds = new Set()
  for (const profile of manifest.profiles) {
    if (!/^[a-z0-9][a-z0-9-]*$/.test(profile.id) || profileIds.has(profile.id)) fail(`Invalid or duplicate profile: ${profile.id}`)
    profileIds.add(profile.id)
    inputPath(profile.directory)
    for (const name of ["effect", "vitest_adapter", "vitest", "typescript"]) {
      if (!/^\d+\.\d+\.\d+$/.test(profile.versions?.[name])) fail(`Missing exact ${name} pin in ${profile.id}`)
    }
  }
  const caseIds = new Set()
  const files = new Set()
  for (const entry of manifest.cases) {
    if (!/^[a-z0-9][a-z0-9-]*$/.test(entry.id) || caseIds.has(entry.id)) fail(`Invalid or duplicate case: ${entry.id}`)
    caseIds.add(entry.id)
    if (!entry.profiles?.length || entry.profiles.some(id => !profileIds.has(id))) fail(`Unknown profile in ${entry.id}`)
    if (new Set(entry.profiles).size !== entry.profiles.length) fail(`Duplicate profile in ${entry.id}`)
    if (!Number.isSafeInteger(entry.expected_tests) || !Number.isSafeInteger(entry.expected_active_tests) ||
        entry.expected_active_tests < 1 || entry.expected_tests < entry.expected_active_tests) fail(`Nonempty test expectations required in ${entry.id}`)
    if (!["runtime_only", "static_contract"].includes(entry.analyzer_support)) fail(`Unknown analyzer support in ${entry.id}`)
    if (entry.analyzer_support === "static_contract") {
      const expectation = entry.static_expectation
      if (!["exposed", "not_exposed", "static_unknown"].includes(expectation?.classification) ||
          !Number.isSafeInteger(expectation?.finding_count) || expectation.finding_count < 1 ||
          typeof expectation?.rationale !== "string" || !expectation.rationale.trim()) fail(`Invalid static expectation in ${entry.id}`)
    } else if (entry.static_expectation !== undefined) fail(`Runtime-only case cannot carry an unenforced static expectation: ${entry.id}`)
    if (typeof entry.rationale !== "string" || !entry.rationale.trim()) fail(`Missing semantic rationale in ${entry.id}`)
    for (const filename of [entry.source, entry.test]) {
      if (files.has(filename) || !filename.endsWith(".ts")) fail(`Invalid or shared fixture path: ${filename}`)
      files.add(filename)
      const actual = await realpath(inputPath(filename))
      if (!actual.startsWith(`${await realpath(corpusRoot)}${path.sep}`)) fail(`Symlink escapes corpus: ${filename}`)
    }
    const source = await readFile(inputPath(entry.source), "utf8")
    if (!entry.mutants?.length) fail(`No semantic mutants in ${entry.id}`)
    const mutantIds = new Set()
    for (const mutant of entry.mutants) {
      if (!/^[a-z0-9][a-z0-9-]*$/.test(mutant.id) || mutantIds.has(mutant.id)) fail(`Invalid or duplicate mutant in ${entry.id}`)
      mutantIds.add(mutant.id)
      if (typeof mutant.find !== "string" || !mutant.find || typeof mutant.replace !== "string" || mutant.find === mutant.replace) fail(`Invalid edit in ${entry.id}`)
      if (source.split(mutant.find).length !== 2) fail(`Mutant must match exactly once in ${entry.id}`)
      if (!["killed", "survived", "timeout"].includes(mutant.expected)) fail(`Unknown expected outcome in ${entry.id}`)
    }
  }
}

async function verifyProfile(profile) {
  const directory = inputPath(profile.directory)
  const pkg = await readJson(path.join(directory, "package.json"))
  const lockPath = path.join(directory, "package-lock.json")
  const lock = await readJson(lockPath)
  if (!pkg.private || pkg.type !== "module" || lock.lockfileVersion !== 3) fail(`Invalid private locked profile ${profile.id}`)
  const pins = {
    effect: profile.versions.effect,
    "@effect/vitest": profile.versions.vitest_adapter,
    vitest: profile.versions.vitest,
    typescript: profile.versions.typescript
  }
  for (const [name, version] of Object.entries(pins)) {
    if ((pkg.dependencies?.[name] ?? pkg.devDependencies?.[name]) !== version || lock.packages?.[`node_modules/${name}`]?.version !== version) {
      fail(`Manifest/lock pin mismatch for ${profile.id}/${name}`)
    }
    let installed
    try { installed = await readJson(path.join(directory, "node_modules", name, "package.json")) }
    catch { fail(`Dependencies missing for ${profile.id}; run npm ci --ignore-scripts --prefix ${path.relative(process.cwd(), directory)} explicitly`) }
    if (installed.version !== version) fail(`Installed ${profile.id}/${name}@${installed.version} does not match ${version}; use npm ci`)
  }
  const inputs = {}
  for (const name of ["package.json", "package-lock.json", "tsconfig.json", "vitest.config.ts", "version.ts"]) {
    inputs[name] = hash(await readFile(path.join(directory, name)))
  }
  report.profiles.push({ id: profile.id, versions: pins, input_sha256: inputs })
  return directory
}

async function stage(profileDirectory, label, entries, edit) {
  const directory = path.join(workRoot, label)
  await mkdir(directory, { recursive: true })
  for (const name of ["package.json", "tsconfig.json", "vitest.config.ts", "version.ts"]) {
    await copyFile(path.join(profileDirectory, name), path.join(directory, name))
  }
  await copyFile(path.join(corpusRoot, "runtime/timeout-observer.ts"), path.join(directory, "timeout-observer.ts"))
  await symlink(path.join(profileDirectory, "node_modules"), path.join(directory, "node_modules"), process.platform === "win32" ? "junction" : "dir")
  for (const entry of entries) {
    const caseDirectory = path.join(directory, "cases", entry.id)
    await mkdir(caseDirectory, { recursive: true })
    const source = await readFile(inputPath(entry.source), "utf8")
    await writeFile(path.join(caseDirectory, "subject.ts"), edit ? applyEdit(source, edit) : source)
    await copyFile(inputPath(entry.test), path.join(caseDirectory, "subject.test.ts"))
  }
  return directory
}

function stopOwnedProcess(child) {
  if (!child.pid) return
  try {
    if (process.platform === "win32") spawnSync("taskkill", ["/pid", String(child.pid), "/t", "/f"], { stdio: "ignore", timeout: 5_000 })
    else process.kill(-child.pid, "SIGKILL")
  } catch { child.kill("SIGKILL") }
}

async function runProcess(args, directory, phaseBudget, executable = process.execPath) {
  const remaining = deadline - Date.now()
  if (remaining <= 0) fail("Corpus wall-clock budget exhausted")
  const timeout = Math.min(remaining, phaseBudget)
  return await new Promise((resolve) => {
    const begin = Date.now()
    const child = spawn(executable, args, {
      cwd: directory, shell: false, detached: process.platform !== "win32",
      env: { ...process.env, CI: "1", NO_COLOR: "1", FORCE_COLOR: "0" },
      stdio: ["ignore", "pipe", "pipe"]
    })
    let output = "", stdout = "", stderr = "", timedOut = false, outputLimited = false, spawnError
    const collect = (stream) => (chunk) => {
      if (output.length < 1_000_000) {
        const text = chunk.toString()
        output += text
        if (stream === "stdout") stdout += text
        else stderr += text
      }
      else if (!outputLimited) { outputLimited = true; stopOwnedProcess(child) }
    }
    child.stdout.on("data", collect("stdout"))
    child.stderr.on("data", collect("stderr"))
    child.on("error", error => { spawnError = error.message })
    const timer = setTimeout(() => { timedOut = true; stopOwnedProcess(child) }, timeout)
    child.on("close", (code, signal) => {
      clearTimeout(timer)
      resolve({ code, signal, timed_out: timedOut, output_limited: outputLimited,
        spawn_error: spawnError, elapsed_ms: Date.now() - begin, output, stdout, stderr })
    })
  })
}

async function typecheck(profileDirectory, directory) {
  const result = await runProcess([path.join(profileDirectory, "node_modules/typescript/bin/tsc"), "--project", "tsconfig.json", "--noEmit"], directory, 30_000)
  const instrumentFailure = result.timed_out || result.spawn_error || result.output_limited || result.signal
  return { status: instrumentFailure ? "instrument_error" : result.code === 0 ? "passed" : "compile_invalid",
    elapsed_ms: result.elapsed_ms, ...(result.code === 0 && !instrumentFailure ? {} : { detail: result.output.slice(-12_000), exit_code: result.code,
      timed_out: result.timed_out, spawn_error: result.spawn_error }) }
}

function unifiedDiff(filename, before, after) {
  const left = before.replace(/\n$/, "").split("\n")
  const right = after.replace(/\n$/, "").split("\n")
  let prefix = 0, suffix = 0
  while (prefix < left.length && prefix < right.length && left[prefix] === right[prefix]) prefix++
  while (suffix < left.length - prefix && suffix < right.length - prefix && left.at(-1 - suffix) === right.at(-1 - suffix)) suffix++
  const start = Math.max(0, prefix - 3)
  const trailing = Math.min(3, suffix)
  const leftEnd = left.length - suffix + trailing
  const rightEnd = right.length - suffix + trailing
  const lines = [
    `diff --git a/${filename} b/${filename}`, `--- a/${filename}`, `+++ b/${filename}`,
    `@@ -${start + 1},${leftEnd - start} +${start + 1},${rightEnd - start} @@`,
    ...left.slice(start, prefix).map(line => ` ${line}`),
    ...left.slice(prefix, left.length - suffix).map(line => `-${line}`),
    ...right.slice(prefix, right.length - suffix).map(line => `+${line}`),
    ...left.slice(left.length - suffix, leftEnd).map(line => ` ${line}`)
  ]
  return `${lines.join("\n")}\n`
}

async function compareStatic(directory, entry, original, mutated, observed) {
  const diffPath = path.join(directory, "change.diff")
  await writeFile(path.join(directory, "ripr.toml"), '[languages]\nenabled = ["typescript"]\n')
  await writeFile(diffPath, unifiedDiff(`cases/${entry.id}/subject.ts`, original, mutated))
  const execution = await runProcess(["check", "--quiet", "--format", "json", "--root", directory, "--diff", diffPath], directory, 30_000, options.ripr)
  if (execution.timed_out || execution.spawn_error || execution.output_limited || execution.signal || ![0, 1].includes(execution.code)) {
    return { status: "instrument_error", detail: execution.spawn_error ?? execution.stderr.slice(-2_000), exit_code: execution.code, timed_out: execution.timed_out }
  }
  let data
  try { data = JSON.parse(execution.stdout) }
  catch { return { status: "instrument_error", detail: "ripr did not emit readable JSON", output: execution.stdout.slice(-2_000) } }
  if (!Array.isArray(data.findings)) return { status: "instrument_error", detail: "ripr JSON has no findings array" }
  const allowed = new Set(["exposed", "weakly_exposed", "reachable_unrevealed", "no_static_path", "infection_unknown", "propagation_unknown", "static_unknown"])
  if (data.findings.some(finding => !allowed.has(finding.classification))) return { status: "instrument_error", detail: "Unrecognized static classification" }
  const findings = data.findings.map(finding => ({ classification: finding.classification, probe: finding.probe }))
  return { status: findings.length ? "classified" : "no_probe", findings,
    false_exposed: observed === "survived" && findings.some(finding => finding.classification === "exposed"),
    unknown_findings: findings.filter(finding => finding.classification.endsWith("_unknown")).length }
}

function staticContract(entry, comparison) {
  const expectation = entry.static_expectation
  const result = {
    expected_classification: expectation.classification,
    expected_findings: expectation.finding_count,
    status: "not_run",
    observed_classifications: []
  }
  if (!comparison) return result
  if (comparison.status === "instrument_error") return { ...result, status: "instrument_error" }
  result.observed_classifications = comparison.findings.map(finding => finding.classification)
  const correctCount = result.observed_classifications.length === expectation.finding_count
  const correctClasses = result.observed_classifications.every(classification =>
    expectation.classification === "not_exposed" ? classification !== "exposed" : classification === expectation.classification)
  result.status = correctCount && correctClasses ? "fulfilled" : "failed"
  return result
}

function staticQualification() {
  const contracts = report.mutants.map(record => record.static_contract).filter(Boolean)
  const fulfilled = contracts.filter(contract => contract.status === "fulfilled").length
  const failed = contracts.filter(contract => contract.status === "failed").length
  const instrumentErrors = contracts.filter(contract => contract.status === "instrument_error").length
  const expected = report.static_contracts_expected
  const evaluated = fulfilled + failed
  const status = !options.ripr ? "not_run" : expected === 0 ? "no_contracts_selected"
    : failed || instrumentErrors ? "failed" : fulfilled === expected ? "passed" : "incomplete"
  return { status, expected, evaluated, fulfilled, failed, instrument_errors: instrumentErrors,
    not_run: expected - evaluated - instrumentErrors }
}

function testShape(suites, expectedTests, expectedActive) {
  const assertions = suites.flatMap(suite => suite.assertionResults ?? [])
  const active = assertions.filter(test => ["passed", "failed"].includes(test.status))
  if (assertions.length !== expectedTests || active.length !== expectedActive) {
    return `Expected ${expectedTests} tests (${expectedActive} active), received ${assertions.length} (${active.length} active)`
  }
  if (assertions.some(test => !["passed", "failed", "pending", "skipped", "todo", "disabled"].includes(test.status))) return "Unknown test status"
  return undefined
}

async function runTests(profileDirectory, directory, entries) {
  const outputPath = path.join(directory, "vitest-result.json")
  const execution = await runProcess([path.join(profileDirectory, "node_modules/vitest/vitest.mjs"), "run", "--config", "vitest.config.ts", "--reporter=json", `--outputFile=${outputPath}`], directory, entries.length > 1 ? 120_000 : 30_000)
  if (execution.timed_out) return { status: "timeout", timeout_origin: "process", elapsed_ms: execution.elapsed_ms }
  if (execution.spawn_error || execution.output_limited || execution.signal) return { status: "instrument_error", detail: execution.spawn_error ?? execution.signal ?? "Output limit exceeded" }
  let data
  try { data = await readJson(outputPath) }
  catch { return { status: "instrument_error", detail: "Vitest did not produce readable JSON", output: execution.output.slice(-4_000), exit_code: execution.code } }
  if (!Array.isArray(data.testResults) || data.numRuntimeErrorTestSuites > 0) return { status: "instrument_error", detail: "Vitest suite/import failure", output: execution.output.slice(-4_000) }
  const expectedTests = entries.reduce((sum, entry) => sum + entry.expected_tests, 0)
  const expectedActive = entries.reduce((sum, entry) => sum + entry.expected_active_tests, 0)
  const badShape = testShape(data.testResults, expectedTests, expectedActive)
  if (badShape || data.testResults.length !== entries.length) return { status: "instrument_error", detail: badShape ?? "Unexpected suite count", output: execution.output.slice(-4_000) }
  for (const entry of entries) {
    const expectedFile = path.join(directory, "cases", entry.id, "subject.test.ts")
    const suites = data.testResults.filter(suite => path.resolve(suite.name) === expectedFile)
    if (suites.length !== 1 || testShape(suites, entry.expected_tests, entry.expected_active_tests)) return { status: "instrument_error", detail: `Missing or malformed suite for ${entry.id}` }
  }
  const assertions = data.testResults.flatMap(suite => suite.assertionResults)
  const timeoutReasons = assertions.map(test => test.meta?.riprEffectTimeout).filter(Boolean)
  const failures = assertions.filter(test => test.status === "failed")
    .flatMap(test => test.failureMessages ?? [])
  const hookTimeout = timeoutReasons.some(reason => reason.origin === "hook") || failures.some(message => /Hook timed out|hook timeout/i.test(message))
  const testTimeout = timeoutReasons.some(reason => reason.origin === "test") || failures.some(message => /Test timed out|test timeout|Timeout of \d+ms exceeded/i.test(message))
  const evidence = { elapsed_ms: execution.elapsed_ms, tests: expectedTests, active_tests: expectedActive,
    passed: data.numPassedTests, failed: data.numFailedTests, skipped: data.numPendingTests ?? 0,
    ...(failures.length ? { failures: failures.slice(0, 3).map(message => message.slice(0, 2_000)) } : {}),
    ...(timeoutReasons.length ? { timeout_reasons: timeoutReasons } : {}) }
  if (hookTimeout) return { status: "instrument_error", detail: "Hook timed out", ...evidence }
  if (testTimeout) return { status: "timeout", timeout_origin: "test", ...evidence }
  if (execution.code === 0 && data.numFailedTests === 0 && data.success === true) return { status: "passed", ...evidence }
  if (execution.code === 1 && data.numFailedTests > 0 && failures.length) return { status: "failed", ...evidence }
  return { status: "instrument_error", detail: "Contradictory Vitest process and test results", exit_code: execution.code, ...evidence }
}

async function executeProfile(profile, entries) {
  const profileDirectory = await verifyProfile(profile)
  const baseline = await stage(profileDirectory, `${profile.id}-baseline`, entries)
  const compilation = await typecheck(profileDirectory, baseline)
  const runtime = compilation.status === "passed" && !options.typecheckOnly ? await runTests(profileDirectory, baseline, entries) : undefined
  report.baselines.push({ profile: profile.id, cases: entries.map(entry => entry.id), typecheck: compilation, runtime })
  if (compilation.status !== "passed") { report.errors.push(`${profile.id}: baseline compilation failed`); return }
  if (options.typecheckOnly) return
  if (runtime.status !== "passed") { report.errors.push(`${profile.id}: baseline runtime ${runtime.status}`); return }
  console.log(`${profile.id}: baseline passed (${runtime.tests} tests, ${runtime.active_tests} active)`)
  if (options.baselineOnly) return
  for (const entry of entries) {
    for (const mutant of entry.mutants) {
      const directory = await stage(profileDirectory, `${profile.id}-${entry.id}-${mutant.id}`, [entry], mutant)
      const original = await readFile(inputPath(entry.source), "utf8")
      const record = { profile: profile.id, case: entry.id, mutant: mutant.id,
        expected: mutant.expected, analyzer_support: entry.analyzer_support,
        original_sha256: hash(original), mutant_sha256: hash(applyEdit(original, mutant)),
        test_sha256: hash(await readFile(inputPath(entry.test))) }
      if (entry.analyzer_support === "static_contract") record.static_contract = staticContract(entry)
      record.typecheck = await typecheck(profileDirectory, directory)
      if (record.typecheck.status !== "passed") record.observed = record.typecheck.status
      else {
        record.runtime = await runTests(profileDirectory, directory, [entry])
        record.observed = ({ passed: "survived", failed: "killed", timeout: "timeout" })[record.runtime.status] ?? "instrument_error"
      }
      record.accepted = record.observed === record.expected
      record.runtime_accepted = record.accepted
      if (options.ripr && record.typecheck.status === "passed") {
        record.static = await compareStatic(directory, entry, original, applyEdit(original, mutant), record.observed)
        if (record.static.status === "instrument_error" || record.static.false_exposed) {
          record.accepted = false
          report.errors.push(`${profile.id}/${entry.id}: ${record.static.false_exposed ? "static exposed contradicts runtime survival" : "static comparison instrument failure"}`)
        }
        if (entry.analyzer_support === "static_contract") {
          record.static_contract = staticContract(entry, record.static)
          if (record.static_contract.status !== "fulfilled") {
            record.accepted = false
            if (record.static_contract.status === "failed") report.errors.push(
              `${profile.id}/${entry.id}: static expectation ${entry.static_expectation.classification} (${entry.static_expectation.finding_count} finding) unfulfilled; observed ${JSON.stringify(record.static_contract.observed_classifications)}`)
          }
        }
      }
      report.mutants.push(record)
      if (!record.accepted) {
        if (record.observed !== record.expected) report.errors.push(`${profile.id}/${entry.id}: expected ${record.expected}, observed ${record.observed}`)
        console.error(report.errors.at(-1))
      }
      if (!options.keepWorkdirs) await rm(directory, { recursive: true, force: true })
    }
  }
}

async function main() {
  const manifestBytes = await readFile(manifestPath)
  const manifest = JSON.parse(manifestBytes)
  report.manifest_sha256 = hash(manifestBytes)
  report.runner_sha256 = hash(await readFile(fileURLToPath(import.meta.url)))
  report.timeout_observer_sha256 = hash(await readFile(path.join(corpusRoot, "runtime/timeout-observer.ts")))
  await validateManifest(manifest)
  if (options.profile !== "all" && !manifest.profiles.some(profile => profile.id === options.profile)) fail(`Unknown profile: ${options.profile}`)
  for (const id of options.caseIds) if (!manifest.cases.some(entry => entry.id === id)) fail(`Unknown case: ${id}`)
  const profiles = manifest.profiles.filter(profile => options.profile === "all" || profile.id === options.profile)
  const selected = profiles.map(profile => ({ profile, entries: manifest.cases.filter(entry => entry.profiles.includes(profile.id) && (!options.caseIds.length || options.caseIds.includes(entry.id))) }))
  if (!selected.some(item => item.entries.length)) fail("Selection contains no executable cases")
  report.static_contracts_expected = selected.reduce((sum, item) => sum + item.entries
    .filter(entry => entry.analyzer_support === "static_contract")
    .reduce((count, entry) => count + entry.mutants.length, 0), 0)
  report.success_scope = options.ripr && report.static_contracts_expected > 0
    ? "runtime_and_selected_static_contracts" : "runtime_only"
  if (options.ripr && !options.caseIds.length && !options.list) {
    validateFullStaticCore(manifest, options.profile === "all" ? ["v3", "v4"] : [options.profile])
  }
  if (options.list) {
    console.log(JSON.stringify(selected.map(({ profile, entries }) => ({ profile: profile.id, cases: entries.map(entry => entry.id) })), null, 2))
    return
  }
  report.inputs = []
  for (const entry of manifest.cases.filter(entry => selected.some(item => item.entries.includes(entry)))) {
    report.inputs.push({ case: entry.id, source_sha256: hash(await readFile(inputPath(entry.source))), test_sha256: hash(await readFile(inputPath(entry.test))) })
  }
  if (options.ripr) {
    const version = await runProcess(["--version"], corpusRoot, 10_000, options.ripr)
    if (version.code !== 0 || version.timed_out || version.spawn_error) fail("Could not read the selected ripr executable version")
    report.analyzer = { executable: await realpath(options.ripr), executable_sha256: hash(await readFile(options.ripr)), version: version.stdout.trim() }
  }
  await mkdir(path.join(corpusRoot, ".replay"), { recursive: true })
  workRoot = await mkdtemp(path.join(corpusRoot, ".replay", "run-"))
  for (const { profile, entries } of selected) if (entries.length) await executeProfile(profile, entries)
}

try {
  await main()
} catch (error) {
  report.errors.push(error instanceof Error ? error.message : String(error))
  console.error(report.errors.at(-1))
} finally {
  if (!options.list) {
    report.elapsed_ms = Date.now() - started
    report.summary = {
      baselines: report.baselines.length,
      compiling_mutants: report.mutants.filter(record => record.typecheck.status === "passed").length,
      killed: report.mutants.filter(record => record.observed === "killed").length,
      survived: report.mutants.filter(record => record.observed === "survived").length,
      timeouts: report.mutants.filter(record => record.observed === "timeout").length,
      mismatches: report.mutants.filter(record => !record.accepted).length,
      runtime_mismatches: report.mutants.filter(record => !record.runtime_accepted).length,
      static_contract_failures: report.mutants.filter(record => record.static_contract?.status === "failed").length,
      errors: report.errors.length
    }
    report.static_qualification = staticQualification()
    report.success = report.errors.length === 0 && report.baselines.length > 0 &&
      (!options.ripr || ["passed", "no_contracts_selected"].includes(report.static_qualification.status))
    if (options.ripr) report.static_summary = {
      compared_mutants: report.mutants.filter(record => record.static).length,
      false_exposed: report.mutants.filter(record => record.static?.false_exposed).length,
      no_probe: report.mutants.filter(record => record.static?.status === "no_probe").length,
      unknown_findings: report.mutants.reduce((sum, record) => sum + (record.static?.unknown_findings ?? 0), 0)
    }
    if (options.keepWorkdirs) report.work_directory = workRoot
    await mkdir(path.dirname(options.reportPath), { recursive: true })
    const temporary = `${options.reportPath}.tmp-${process.pid}`
    await writeFile(temporary, `${JSON.stringify(report, null, 2)}\n`)
    await rename(temporary, options.reportPath)
    if (workRoot && !options.keepWorkdirs) await rm(workRoot, { recursive: true, force: true })
    console.log(JSON.stringify(report.summary))
    console.log(`Static qualification: ${report.static_qualification.status} (${report.static_qualification.fulfilled}/${report.static_qualification.expected} fulfilled)`)
    console.log(`Report: ${options.reportPath}`)
    if (!report.success) process.exitCode = 1
  } else if (report.errors.length) process.exitCode = 1
}
