import assert from "node:assert/strict"
import { writeFile } from "node:fs/promises"
import path from "node:path"
import test from "node:test"
import { experiment } from "./test-support.mjs"

test("a real analyzer missing required exposure cannot qualify the static core", async context => {
  const binary = process.env.RIPR_EFFECT_BASELINE_BIN
  assert.ok(binary && path.isAbsolute(binary), "Set RIPR_EFFECT_BASELINE_BIN to a frozen real ripr binary that misses the yielded-sync-value contract")
  const result = await experiment(undefined, { caseId: "yielded-sync-value", ripr: binary })
  assert.equal(result.report.baselines[0].runtime.status, "passed")
  const mutant = result.report.mutants[0]
  assert.equal(mutant.typecheck.status, "passed")
  assert.equal(mutant.observed, "killed")
  assert.equal(mutant.runtime_accepted, true)
  assert.equal(mutant.static.findings.length, 1)
  assert.notEqual(mutant.static.findings[0].classification, "exposed", "The selected binary already fulfills this contract; use the retained pre-fix binary")
  assert.equal(mutant.static_contract.expected_classification, "exposed")
  assert.equal(mutant.static_contract.status, "failed")
  assert.equal(result.report.static_qualification.status, "failed")
  assert.equal(result.report.static_qualification.expected, 1)
  assert.equal(result.report.static_qualification.evaluated, 1)
  assert.equal(result.report.static_qualification.fulfilled, 0)
  assert.equal(result.report.static_qualification.failed, 1)
  assert.equal(result.report.success, false)
  assert.equal(result.exitCode, 1)
  context.diagnostic(`Real binary ${result.report.analyzer.executable_sha256}: runtime killed; required exposed; observed ${mutant.static.findings[0].classification}; static qualification failed; exit 1`)
  if (process.env.RIPR_EFFECT_BASELINE_REPORT) {
    await writeFile(path.resolve(process.env.RIPR_EFFECT_BASELINE_REPORT), `${JSON.stringify(result.report, null, 2)}\n`)
  }
})

test("a selective runtime-only comparison does not claim static qualification", async context => {
  const binary = process.env.RIPR_EFFECT_BASELINE_BIN
  assert.ok(binary && path.isAbsolute(binary), "Set RIPR_EFFECT_BASELINE_BIN to the retained real baseline binary")
  const result = await experiment(undefined, { caseId: "caught-assertion", ripr: binary })
  assert.equal(result.report.baselines[0].runtime.status, "passed")
  assert.equal(result.report.mutants[0].observed, "survived")
  assert.equal(result.report.mutants[0].static.findings.length, 1)
  assert.equal(result.report.static_summary.compared_mutants, 1)
  assert.equal(result.report.static_summary.false_exposed, 0)
  assert.equal(result.report.static_qualification.status, "no_contracts_selected")
  assert.equal(result.report.static_qualification.expected, 0)
  assert.equal(result.report.static_qualification.fulfilled, 0)
  assert.equal(result.report.success_scope, "runtime_only")
  assert.equal(result.report.success, true)
  assert.equal(result.exitCode, 0)
  context.diagnostic(`Real binary ${result.report.analyzer.executable_sha256}: one selected runtime survivor, safety comparison completed, no static contracts qualified`)
})
