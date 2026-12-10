import assert from "node:assert/strict"
import { execFile } from "node:child_process"
import { cp, mkdir, mkdtemp, readFile, rm, symlink, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { fileURLToPath } from "node:url"
import { promisify } from "node:util"

const execute = promisify(execFile)
const root = fileURLToPath(new URL("../", import.meta.url))

export async function experiment(change = async () => {}, options = {}) {
  const directory = await mkdtemp(path.join(os.tmpdir(), "ripr-effect-instrument-"))
  const caseId = options.caseId ?? "runsync-value"
  try {
    await cp(root, directory, {
      recursive: true,
      filter: filename => !path.relative(root, filename).split(path.sep)
        .some(part => ["node_modules", ".replay", "reports"].includes(part))
    })
    await mkdir(path.join(directory, "profiles/v4"), { recursive: true })
    await symlink(path.join(root, "profiles/v4/node_modules"), path.join(directory, "profiles/v4/node_modules"), process.platform === "win32" ? "junction" : "dir")
    await change(directory)
    const output = path.join(directory, "report.json")
    const binary = options.noAnalyzer ? path.join(directory, "analyzer-must-not-run") : options.ripr
    const args = [path.join(directory, "runtime/replay.mjs"), "--profile", "v4",
      ...(options.fullSelection ? [] : ["--case", caseId]),
      "--budget-ms", binary ? "30000" : "20000", "--report", output]
    if (binary) args.push("--ripr", binary)
    let exitCode = 0
    try {
      await execute(process.execPath, args, { timeout: 40_000, maxBuffer: 1_000_000 })
    } catch (error) {
      assert.equal(error.killed, false, `The outer instrument test timed out: ${error.stderr}`)
      assert.equal(typeof error.code, "number", `The runner did not terminate normally: ${error.message}`)
      exitCode = error.code
    }
    return { exitCode, report: JSON.parse(await readFile(output, "utf8")) }
  } finally {
    await rm(directory, { recursive: true, force: true })
  }
}

export async function modifyManifest(directory, change, caseId = "runsync-value") {
  const filename = path.join(directory, "corpus.json")
  const manifest = JSON.parse(await readFile(filename, "utf8"))
  change(manifest.cases.find(entry => entry.id === caseId))
  await writeFile(filename, JSON.stringify(manifest))
}
