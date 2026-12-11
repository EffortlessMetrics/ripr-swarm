import assert from "node:assert/strict"
import { readFile, writeFile } from "node:fs/promises"
import path from "node:path"
import test from "node:test"
import { experiment, modifyManifest } from "./test-support.mjs"

test("a compile-invalid edit never counts as a killed mutant", async () => {
  const result = await experiment(directory => modifyManifest(directory, entry => {
    entry.mutants[0].replace = 'value > "not-a-number"'
  }))
  assert.equal(result.exitCode, 1)
  assert.equal(result.report.baselines[0].runtime.status, "passed")
  assert.equal(result.report.mutants[0].observed, "compile_invalid")
  assert.equal(result.report.mutants[0].runtime, undefined)
  assert.equal(result.report.summary.killed, 0)
})

test("a failing baseline cannot certify any mutant", async () => {
  const result = await experiment(async directory => {
    const filename = path.join(directory, "runtime/cases/runsync-value/subject.test.ts")
    await writeFile(filename, (await readFile(filename, "utf8")).replace('toBe("eligible")', 'toBe("wrong")'))
  })
  assert.equal(result.exitCode, 1)
  assert.equal(result.report.baselines[0].runtime.status, "failed")
  assert.equal(result.report.mutants.length, 0)
  assert.equal(result.report.success, false)
})

test("a suite with zero tests is an instrument failure", async () => {
  const result = await experiment(directory => writeFile(path.join(directory, "runtime/cases/runsync-value/subject.test.ts"), "export {}\n"))
  assert.equal(result.exitCode, 1)
  assert.equal(result.report.baselines[0].typecheck.status, "passed")
  assert.equal(result.report.baselines[0].runtime.status, "instrument_error")
  assert.equal(result.report.mutants.length, 0)
})

test("a manifest expectation cannot change the observed outcome", async () => {
  const result = await experiment(directory => modifyManifest(directory, entry => {
    entry.mutants[0].expected = "survived"
  }))
  assert.equal(result.exitCode, 1)
  assert.equal(result.report.mutants[0].observed, "killed")
  assert.equal(result.report.mutants[0].accepted, false)
  assert.equal(result.report.summary.mismatches, 1)
})

test("a replacement that does not match exactly once is rejected before execution", async () => {
  const result = await experiment(directory => modifyManifest(directory, entry => {
    entry.mutants[0].find = "not present in the subject"
  }))
  assert.equal(result.exitCode, 1)
  assert.equal(result.report.baselines.length, 0)
  assert.equal(result.report.mutants.length, 0)
  assert.match(result.report.errors[0], /must match exactly once/)
})

test("explicit interruption is not relabeled as a timeout", async () => {
  const result = await experiment(directory => modifyManifest(directory, entry => {
    entry.mutants[0].find = 'Effect.sync(() => value >= 10 ? "eligible" : "blocked")'
    entry.mutants[0].replace = "Effect.interrupt"
  }))
  assert.equal(result.exitCode, 0)
  assert.equal(result.report.mutants[0].typecheck.status, "passed")
  assert.equal(result.report.mutants[0].observed, "killed")
  assert.equal(result.report.mutants[0].runtime.timeout_reasons, undefined)
  assert.equal(result.report.summary.timeouts, 0)
})

test("replacement dollar tokens remain literal source bytes", async () => {
  const result = await experiment(directory => modifyManifest(directory, entry => {
    entry.mutants[0].find = '"eligible"'
    entry.mutants[0].replace = '"special-$&"'
  }))
  assert.equal(result.report.baselines[0].runtime.status, "passed")
  assert.equal(result.report.mutants[0].typecheck.status, "passed")
  assert.equal(result.report.mutants[0].observed, "killed")
  assert.match(result.report.mutants[0].runtime.failures.join("\n"), /special-\$&/)
  assert.equal(result.exitCode, 0)
})

test("runtime-only evidence leaves static contracts explicitly unqualified", async () => {
  const result = await experiment()
  assert.equal(result.exitCode, 0)
  assert.equal(result.report.success, true)
  assert.equal(result.report.success_scope, "runtime_only")
  assert.equal(result.report.mutants[0].runtime_accepted, true)
  assert.equal(result.report.mutants[0].static_contract.status, "not_run")
  assert.deepEqual(result.report.static_qualification, {
    status: "not_run", expected: 1, evaluated: 0, fulfilled: 0, failed: 0,
    instrument_errors: 0, not_run: 1
  })
})

test("full static qualification rejects erased core contracts before launching an analyzer", async () => {
  const result = await experiment(async directory => {
    const filename = path.join(directory, "corpus.json")
    const manifest = JSON.parse(await readFile(filename, "utf8"))
    for (const entry of manifest.cases) {
      entry.analyzer_support = "runtime_only"
      delete entry.static_expectation
    }
    await writeFile(filename, JSON.stringify(manifest))
  }, { fullSelection: true, noAnalyzer: true })
  assert.equal(result.exitCode, 1)
  assert.equal(result.report.success, false)
  assert.equal(result.report.analyzer, undefined)
  assert.equal(result.report.baselines.length, 0)
  assert.equal(result.report.mutants.length, 0)
  assert.match(result.report.errors.join("\n"), /Full static qualification requires/)
})

test("full static qualification rejects a downgraded positive core", async () => {
  const result = await experiment(directory => modifyManifest(directory, entry => {
    entry.static_expectation.classification = "not_exposed"
  }, "yielded-sync-value"), { fullSelection: true, noAnalyzer: true })
  assert.equal(result.exitCode, 1)
  assert.equal(result.report.success, false)
  assert.equal(result.report.analyzer, undefined)
  assert.equal(result.report.baselines.length, 0)
  assert.match(result.report.errors.join("\n"), /Full static qualification requires yielded-sync-value\/v4/)
})

test("an intact full static core passes admission before analyzer startup", async () => {
  const result = await experiment(undefined, { fullSelection: true, noAnalyzer: true })
  assert.equal(result.exitCode, 1)
  assert.equal(result.report.static_contracts_expected, 7)
  assert.equal(result.report.baselines.length, 0)
  assert.match(result.report.errors.join("\n"), /Could not read the selected ripr executable version/)
  assert.doesNotMatch(result.report.errors.join("\n"), /Full static qualification requires/)
})
