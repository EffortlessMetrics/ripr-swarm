import * as path from 'path';
import * as fs from 'fs';
import { execFileSync, spawn } from 'child_process';
import { createHash, randomUUID } from 'crypto';
import { runTests, TestRunFailedError } from '@vscode/test-electron';
import { downloadVSCodeWithRetry, editorDownloadFailure, requireEditorDisplay, resetEditorSetupEvidence, verifyHostPrerequisites } from './hostPrerequisites';
import { stageGenuineActionableQueue } from './actionableQueueFixture';
import { fullTitle, PACKAGED_REPAIR_START, REQUIRED_TITLE_SEPARATOR, requiredJourneyTitles } from './requiredJourneys';
import { observeEditorLaunch, finalizeHostRun, resetHostLogDir, resolveUserDataDir } from './hostDiagnostics';
import { REPAIR_START_OBSERVATION, type RepairStartRun, validateRepairStartObservation } from './repairStartObservation';

// #19781: VS Code 1.151 starts a chat session in a fresh profile at window
// start. Its chat input model is created while the tests request code
// actions, and the renderer cancelled an explicit code-action request in that
// window. ripr uses no chat or language-model API, so the isolated test
// profiles turn the AI features off and keep the chat side bar closed.
export const QUIET_EDITOR_SETTINGS = {
  'chat.disableAIFeatures': true,
  'workbench.secondarySideBar.defaultVisibility': 'hidden',
} as const;

export function runGit(workspacePath: string, args: string[]): string {
  return execFileSync('git', args, {
    cwd: workspacePath,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe']
  }).trim();
}

function assertRepairStartFixture(workspace: string, head: string, base?: string): string {
  if (fs.realpathSync(runGit(workspace, ['rev-parse', '--show-toplevel'])) !== workspace
    || runGit(workspace, ['rev-parse', 'HEAD']) !== head
    || runGit(workspace, ['status', '--porcelain', '--untracked-files=all']) !== '') {
    throw new Error('repair Start fixture must be clean and at the supplied staged HEAD');
  }
  const currentBase = runGit(workspace, ['rev-parse', '--verify', 'refs/heads/main']);
  if (currentBase !== (base ?? runGit(workspace, ['rev-parse', 'HEAD^']))) {
    throw new Error('repair Start fixture base must match the staged main commit');
  }
  return currentBase;
}

function assertRepairStartServer(server: string, digest: string): void {
  let bytes: Buffer;
  try {
    if (!fs.statSync(server).isFile()) {
      throw new Error('expected a regular executable file');
    }
    bytes = fs.readFileSync(server);
  } catch (error) {
    throw new Error(`repair Start could not read the supplied server executable ${JSON.stringify(server)}`, { cause: error });
  }
  if (createHash('sha256').update(bytes).digest('hex') !== digest) {
    throw new Error('repair Start proof server does not match the supplied SHA-256');
  }
}

function stageIntegrationWorkspace(templatePath: string, workspacePath: string): string {
  fs.rmSync(workspacePath, { force: true, recursive: true });
  fs.cpSync(templatePath, workspacePath, { recursive: true });
  // The template carries editor fixtures, not a valid analysis cache for the
  // newly-created Git repository. Reusing it can make the server downgrade a
  // full refresh to `cache_limited` and suppress the evidence this composition
  // test is meant to exercise.
  fs.rmSync(path.join(workspacePath, 'target'), { force: true, recursive: true });
  fs.mkdirSync(path.join(workspacePath, 'src'), { recursive: true });
  fs.mkdirSync(path.join(workspacePath, 'tests'), { recursive: true });
  fs.mkdirSync(path.join(workspacePath, '.vscode'), { recursive: true });
  fs.writeFileSync(
    path.join(workspacePath, '.vscode', 'settings.json'),
    `${JSON.stringify({
      'ripr.seamDiagnostics': true,
      'ripr.diagnosticProfile': 'actionable'
    }, null, 2)}\n`
  );
  fs.writeFileSync(
    path.join(workspacePath, 'ripr.toml'),
    '[languages]\nenabled = ["rust", "typescript"]\n'
  );
  fs.writeFileSync(
    path.join(workspacePath, 'src', 'lib.rs'),
    [
      'pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {',
      '    if amount > discount_threshold {',
      '        amount - 10',
      '    } else {',
      '        amount',
      '    }',
      '}',
      ''
    ].join('\n')
  );
  fs.writeFileSync(
    path.join(workspacePath, 'src', 'pricing.ts'),
    [
      'export function discountedTotal(amount: number, threshold: number): number {',
      '    if (amount > threshold) {',
      '        return amount - 10;',
      '    }',
      '    return amount;',
      '}',
      ''
    ].join('\n')
  );
  fs.writeFileSync(
    path.join(workspacePath, 'tests', 'pricing.rs'),
    [
      'use boundary_gap_fixture::discounted_total;',
      '',
      '#[test]',
      'fn below_threshold_has_no_discount() {',
      '    assert_eq!(discounted_total(50, 100), 50);',
      '}',
      '',
      '#[test]',
      'fn far_above_threshold_discounts() {',
      '    assert_eq!(discounted_total(10_000, 100), 9_990);',
      '}',
      ''
    ].join('\n')
  );
  fs.writeFileSync(
    path.join(workspacePath, 'tests', 'pricing.test.ts'),
    [
      "import { discountedTotal } from '../src/pricing';",
      '',
      "test('below threshold has no discount', () => {",
      '    const result = discountedTotal(50, 100);',
      '    if (result !== 50) {',
      "        throw new Error('expected 50');",
      '    }',
      '});',
      ''
    ].join('\n')
  );

  runGit(workspacePath, ['init', '--initial-branch', 'main']);
  runGit(workspacePath, ['config', 'user.name', 'ripr packaged integration']);
  runGit(workspacePath, ['config', 'user.email', 'ripr-packaged-integration@example.invalid']);
  runGit(workspacePath, ['add', '.']);
  runGit(workspacePath, ['commit', '-m', 'fixture: establish packaged integration baseline']);
  const baseRef = runGit(workspacePath, ['rev-parse', 'HEAD']);

  fs.writeFileSync(
    path.join(workspacePath, 'src', 'lib.rs'),
    fs.readFileSync(path.join(workspacePath, 'src', 'lib.rs'), 'utf8').replace('amount > discount_threshold', 'amount >= discount_threshold')
  );
  fs.writeFileSync(
    path.join(workspacePath, 'src', 'pricing.ts'),
    fs.readFileSync(path.join(workspacePath, 'src', 'pricing.ts'), 'utf8').replace('amount > threshold', 'amount >= threshold')
  );
  runGit(workspacePath, ['add', '.']);
  runGit(workspacePath, ['commit', '-m', 'fixture: publish changed behavior']);
  return baseRef;
}

export function stageMultiRootWorkspace(templatePath: string, workspacePath: string): string {
  // This run owns a fresh directory. Never erase another host's fixture or cache.
  fs.mkdirSync(workspacePath);
  for (const name of ['root-a', 'root-b']) {
    const root = path.join(workspacePath, name);
    fs.cpSync(path.join(templatePath, name, 'base'), root, { recursive: true });
    runGit(root, ['init', '--initial-branch', 'main']);
    runGit(root, ['config', 'user.name', 'ripr multi-root acceptance']);
    runGit(root, ['config', 'user.email', 'ripr-multiroot@example.invalid']);
    runGit(root, ['add', '.']);
    runGit(root, ['commit', '-m', 'fixture: baseline']);
    fs.cpSync(path.join(templatePath, name, 'head'), root, { recursive: true });
    runGit(root, ['add', '.']);
    runGit(root, ['commit', '-m', 'fixture: changed boundary']);
    const changed = runGit(root, ['diff', '--name-only', 'HEAD~1', 'HEAD']);
    if (changed !== (name === 'root-a' ? 'src/alpha.rs' : 'src/beta.rs')) {
      throw new Error(`multi-root fixture ${name} has an unexpected diff: ${changed}`);
    }
  }
  const workspaceFile = path.join(workspacePath, 'two-roots.code-workspace');
  fs.copyFileSync(path.join(templatePath, 'two-roots.code-workspace'), workspaceFile);
  return workspaceFile;
}

async function runUntrustedTests(
  vscodeExecutablePath: string,
  extensionDevelopmentPath: string,
  extensionTestsPath: string,
  launchArgs: string[],
  testEnv: NodeJS.ProcessEnv
): Promise<number> {
  const args = [
    '--no-sandbox',
    '--disable-gpu-sandbox',
    '--disable-updates',
    '--skip-welcome',
    '--skip-release-notes',
    `--extensionTestsPath=${extensionTestsPath}`,
    `--extensionDevelopmentPath=${extensionDevelopmentPath}`,
    ...launchArgs
  ];

  return new Promise<number>((resolve, reject) => {
    const child = spawn(vscodeExecutablePath, args, {
      env: { ...process.env, ...testEnv },
      shell: false,
      stdio: 'inherit'
    });
    child.once('error', reject);
    child.once('close', (code, signal) => {
      if (code === 0) {
        resolve(code);
        return;
      }
      reject(new TestRunFailedError(code ?? undefined, signal ?? undefined));
    });
  });
}

export interface TestHostRuntime {
  downloadVSCode: typeof downloadVSCodeWithRetry;
  stageGenuineActionableQueue: typeof stageGenuineActionableQueue;
  verifyHostPrerequisites: typeof verifyHostPrerequisites;
  requireEditorDisplay: typeof requireEditorDisplay;
  runTests: typeof runTests;
  runUntrustedTests: typeof runUntrustedTests;
  exit: (code: number) => void;
}

const defaultTestHostRuntime: TestHostRuntime = {
  downloadVSCode: downloadVSCodeWithRetry,
  verifyHostPrerequisites,
  requireEditorDisplay,
  stageGenuineActionableQueue,
  runTests,
  runUntrustedTests,
  exit: (code) => process.exit(code),
};

// Keep the real entry point testable without downloading a host or compiling
// the producer. Ordinary invocation always uses the genuine runtime above.
export async function main(runtime: TestHostRuntime = defaultTestHostRuntime) {
  const artifactRoot = path.resolve(
    process.env.RIPR_TEST_ARTIFACT_ROOT ??
      path.resolve(__dirname, '../../../../target/ripr')
  );
  let userDataPath = resolveUserDataDir(artifactRoot);
  let matrixDiagnostics: { userDataDir: string; receiptPath: string } | undefined;
  let error: unknown;
  let downloading = false;
  try {
    const repairStartCase = process.env.RIPR_TEST_REPAIR_START_CASE;
    const repairStart = repairStartCase !== undefined;
    const observationPath = path.join(artifactRoot, REPAIR_START_OBSERVATION);
    if (repairStart && fs.lstatSync(observationPath, { throwIfNoEntry: false })) {
      throw new Error('repair Start artifact root already contains an observation; use a fresh root');
    }
    resetEditorSetupEvidence(artifactRoot);
    resetHostLogDir(userDataPath);
    let testServerPath = process.env.RIPR_TEST_SERVER_PATH;
    const packagedServerPath = process.env.RIPR_TEST_PACKAGED_SERVER_PATH;
    const workspaceTrustMode = parseWorkspaceTrustMode(process.env.RIPR_TEST_WORKSPACE_TRUST);
    const repairWorkspace = process.env.RIPR_TEST_REPAIR_START_WORKSPACE;
    const suppliedExtension = process.env.RIPR_TEST_EXTENSION_PATH;
    let repairRun: RepairStartRun | undefined;
    if (repairStart) {
      const serverDigest = process.env.RIPR_TEST_PACKAGED_SERVER_SHA256 ?? '';
      const fixtureHead = process.env.RIPR_TEST_REPAIR_START_HEAD ?? '';
      if (repairStartCase !== 'called' && repairStartCase !== 'uncalled') {
        throw new Error('RIPR_TEST_REPAIR_START_CASE must be called or uncalled');
      }
      if (workspaceTrustMode !== 'trusted' || process.env.RIPR_TEST_MULTIROOT_ONLY === '1'
        || !process.env.RIPR_TEST_ARTIFACT_ROOT || !repairWorkspace || !path.isAbsolute(repairWorkspace)
        || !suppliedExtension || !path.isAbsolute(suppliedExtension) || !testServerPath
        || !path.isAbsolute(testServerPath) || testServerPath !== packagedServerPath
        || !/^[a-f0-9]{40}$/.test(fixtureHead)
        || !/^[a-f0-9]{64}$/.test(serverDigest)) {
        throw new Error('repair Start proof requires a trusted isolated profile, staged fixture HEAD, supplied extension and digest-pinned server');
      }
      if (testServerPath !== testServerPath.trim()) {
        throw new Error('repair Start server path must be unchanged by configured-path normalization');
      }
      assertRepairStartServer(testServerPath, serverDigest);
      testServerPath = fs.realpathSync(testServerPath);
      if (testServerPath !== testServerPath.trim()
        || (process.platform === 'win32' && !/\.exe$/i.test(testServerPath))) {
        throw new Error('repair Start requires a canonical direct executable path');
      }
      assertRepairStartServer(testServerPath, serverDigest);
      const workspace = fs.realpathSync(repairWorkspace);
      const base = assertRepairStartFixture(workspace, fixtureHead);
      const extension = fs.realpathSync(suppliedExtension);
      fs.mkdirSync(artifactRoot, { recursive: true });
      const attemptDir = fs.mkdtempSync(path.join(artifactRoot, 'repair-start-attempt-'));
      userDataPath = resolveUserDataDir(attemptDir);
      repairRun = { case: repairStartCase, nonce: randomUUID(), output: path.join(attemptDir, REPAIR_START_OBSERVATION),
        workspace, head: fixtureHead, base, extension, server: testServerPath, serverSha256: serverDigest };
      process.env.RIPR_REPO_EXPOSURE_SEAM_LIMIT = '0';
    }
    const extensionDevelopmentPath = path.resolve(
      repairRun?.extension ?? suppliedExtension ?? path.resolve(__dirname, '../../')
    );
    const extensionTestsPath = path.resolve(__dirname, './suite/index');
    const templatePath = path.resolve(
      process.env.RIPR_TEST_WORKSPACE_PATH ??
        path.resolve(__dirname, '../../test-fixtures/workspace')
    );
    const cachePath = path.join(artifactRoot, 'vscode-test-cache');
    const runId = repairRun?.nonce ?? String(process.pid);
    const extensionsPath = path.join(artifactRoot, 'vscode-test-extensions', runId);
    const workspacePath = repairRun?.workspace ?? path.join(artifactRoot, 'workspace');
    const baseRef = repairStart ? 'main' : stageIntegrationWorkspace(templatePath, workspacePath);
    process.env.RIPR_TEST_BASE_REF = baseRef;
    fs.mkdirSync(cachePath, { recursive: true });
    fs.mkdirSync(extensionsPath, { recursive: true });
    fs.mkdirSync(userDataPath, { recursive: true });
    const clipboardCapturePath = path.join(userDataPath, 'ripr-test-clipboard.txt');
    fs.rmSync(clipboardCapturePath, { force: true });
    process.env.RIPR_TEST_CLIPBOARD_CAPTURE_PATH = clipboardCapturePath;

    // Host acquisition can fail before a test can run. Resolve it before the
    // genuine producer, which may compile the separate xtask test harness.
    runtime.requireEditorDisplay(process.platform, process.env);
    downloading = true;
    const vscodeExecutablePath = await runtime.downloadVSCode(cachePath, extensionDevelopmentPath);
    downloading = false;
    await runtime.verifyHostPrerequisites(vscodeExecutablePath, artifactRoot);
    if (!repairStart && workspaceTrustMode === 'trusted' && process.env.RIPR_TEST_MULTIROOT_ONLY !== '1'
      && !process.env.RIPR_TEST_ACTIONABLE_QUEUE_ROOT) {
      process.env.RIPR_TEST_ACTIONABLE_QUEUE_ROOT = await runtime.stageGenuineActionableQueue(
        path.resolve(__dirname, '../../../../'), path.join(artifactRoot, `actionable-queue-${runId}`)
      );
    }

    // VS Code parses workspace trust switches before the workspace path.
    // This affects only the isolated extension-test host; production keeps
    // defaultRuntime.isWorkspaceTrusted() bound to vscode.workspace.isTrusted.
    const launchArgs = [
      ...(workspaceTrustMode === 'untrusted' ? [] : ['--disable-workspace-trust']),
      workspacePath,
      '--disable-extensions',
      '--extensions-dir',
      extensionsPath,
      '--user-data-dir',
      userDataPath,
    ];
    if (testServerPath) {
      const userSettingsPath = path.join(userDataPath, 'User');
      fs.mkdirSync(userSettingsPath, { recursive: true });
      fs.writeFileSync(
        path.join(userSettingsPath, 'settings.json'),
        `${JSON.stringify({
          'ripr.server.path': testServerPath,
          'ripr.server.autoDownload': false,
          'ripr.baseRef': baseRef,
          'ripr.check.mode': repairStart ? 'deep' : 'draft',
          'ripr.seamDiagnostics': true,
          'ripr.diagnosticProfile': repairStart ? 'full' : 'actionable',
          'security.workspace.trust.enabled': workspaceTrustMode !== 'trusted',
          ...QUIET_EDITOR_SETTINGS,
        }, null, 2)}\n`
      );
    }

    if (repairStart) {
      process.env.RIPR_TEST_GREP = `^${PACKAGED_REPAIR_START.suite} `;
      process.env.RIPR_TEST_REQUIRE_RAN = fullTitle(PACKAGED_REPAIR_START);
    } else if (process.env.RIPR_TEST_MULTIROOT_ONLY !== '1') {
      process.env.RIPR_TEST_REQUIRE_RAN = requiredJourneyTitles(
        workspaceTrustMode,
        testServerPath,
        packagedServerPath
      ).join(
        REQUIRED_TITLE_SEPARATOR
      );
    }
    if (workspaceTrustMode === 'untrusted') {
      await observeEditorLaunch(userDataPath, 'untrusted', env =>
        runtime.runUntrustedTests(vscodeExecutablePath, extensionDevelopmentPath, extensionTestsPath, launchArgs, env));
    } else if (process.env.RIPR_TEST_MULTIROOT_ONLY !== '1') {
      await observeEditorLaunch(userDataPath, 'trusted', extensionTestsEnv => runtime.runTests({
        extensionTestsEnv: repairRun
          ? { ...extensionTestsEnv, RIPR_TEST_REPAIR_START_RUN: JSON.stringify(repairRun) }
          : extensionTestsEnv,
        vscodeExecutablePath,
        extensionDevelopmentPath,
        extensionTestsPath,
        launchArgs,
      }));
      if (repairRun) {
        if (!fs.existsSync(repairRun.output)) {
          throw new Error('repair Start host did not produce a fresh observation with a successful exit');
        }
        const observation = JSON.parse(fs.readFileSync(repairRun.output, 'utf8'));
        validateRepairStartObservation(repairRun, observation);
        assertRepairStartFixture(repairRun.workspace, repairRun.head, repairRun.base);
        assertRepairStartServer(repairRun.server, repairRun.serverSha256);
        // Publish only a complete observation from this successful invocation.
        // An older receipt (including one written by a race) cannot be replaced.
        fs.linkSync(repairRun.output, observationPath);
        fs.unlinkSync(repairRun.output);
      }
    }

    // The multi-root host greps a different suite, so the main host's required
    // journeys are not registered there.
    delete process.env.RIPR_TEST_REQUIRE_RAN;
    if (!repairStart && workspaceTrustMode === 'trusted') {
      // Same test-host lane, separate empty profile: other suites open files,
      // mutate configuration and restart servers, which would mask ambiguity.
      if (!testServerPath || !fs.existsSync(testServerPath)) {
        throw new Error('real multi-root acceptance requires RIPR_TEST_SERVER_PATH');
      }
      const matrixRoot = path.join(artifactRoot, `multiroot-${runId}`);
      const matrixWorkspace = stageMultiRootWorkspace(
        path.resolve(__dirname, '../../test-fixtures/multiroot'),
        matrixRoot
      );
      const matrixUserData = path.join(userDataPath, 'multiroot');
      // This disposable test profile is reused. Its historical logs must not
      // consume the bounded retention budget before the current host's logs.
      resetHostLogDir(matrixUserData);
      fs.mkdirSync(path.join(matrixUserData, 'User'), { recursive: true });
      fs.writeFileSync(path.join(matrixUserData, 'User', 'settings.json'),
        `${JSON.stringify({
          'ripr.server.path': testServerPath,
          'ripr.server.autoDownload': false,
          // The matrix asserts real full-seam evidence (ripr-seam-weakly-gripped
          // diagnostics, seam code actions and packets). That evidence only
          // exists under the full diagnostic profile (RIPR-SPEC-0105 gates the
          // seam inventory on it), so the matrix host must negotiate it
          // explicitly instead of inheriting the actionable UI default.
          'ripr.diagnosticProfile': 'full',
          'security.workspace.trust.enabled': false,
          ...QUIET_EDITOR_SETTINGS,
        }, null, 2)}\n`);
      process.env.RIPR_TEST_MULTIROOT = '1';
      process.env.RIPR_TEST_GREP = '^Real multi-root server acceptance';
      process.env.RIPR_TEST_MULTIROOT_PATH = matrixRoot;
      const matrixReceiptPath = path.join(matrixRoot, 'acceptance.json');
      process.env.RIPR_TEST_MULTIROOT_RECEIPT = matrixReceiptPath;
      process.env.RIPR_TEST_CLIPBOARD_CAPTURE_PATH = path.join(matrixUserData, 'clipboard.txt');
      matrixDiagnostics = { userDataDir: matrixUserData,
        receiptPath: matrixReceiptPath };
      await observeEditorLaunch(userDataPath, 'multiroot', extensionTestsEnv => runtime.runTests({
        extensionTestsEnv,
        vscodeExecutablePath,
        extensionDevelopmentPath,
        extensionTestsPath,
        launchArgs: [
          '--disable-workspace-trust', matrixWorkspace,
          '--disable-extensions', '--extensions-dir', extensionsPath,
          '--user-data-dir', matrixUserData,
        ],
      }));
    }
  } catch (caught) {
    error = caught;
  }
  const { exitCode } = finalizeHostRun({
    artifactRoot,
    userDataDir: userDataPath,
    matrix: matrixDiagnostics,
    error,
    downloadFailure: downloading ? editorDownloadFailure(error, process.env) : undefined,
  });
  if (exitCode !== 0) {
    runtime.exit(exitCode);
  }
}

if (require.main === module) {
  main();
}

function parseWorkspaceTrustMode(value: string | undefined): 'trusted' | 'untrusted' {
  const mode = value ?? 'trusted';
  if (mode === 'trusted' || mode === 'untrusted') {
    return mode;
  }
  throw new Error(
    `RIPR_TEST_WORKSPACE_TRUST must be exactly 'trusted' or 'untrusted', got ${JSON.stringify(value)}`
  );
}
