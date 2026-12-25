import * as assert from 'assert';
import { createHash } from 'crypto';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { runTests } from '@vscode/test-electron';
import { runFixtureProducer } from '../actionableQueueFixture';
import { observeEditorLaunch, recordEditorSuitePhase } from '../hostDiagnostics';
import { editorDownloadFailure } from '../hostPrerequisites';
import { main, runGit, type TestHostRuntime } from '../runTest';
import { assertResolvedRepairStartServer, inspectRepairStartCard, REPAIR_START_ADMISSION, REPAIR_START_EVIDENCE,
  REPAIR_START_GAP, REPAIR_START_OBSERVATION, REPAIR_START_TARGET, type RepairStartRun } from '../repairStartObservation';

// Exercise the retained runner with real workspace staging and failure
// finalization. Only the host/producer/process-exit boundaries are substituted;
// these controls do not claim to run the genuine Rust producer or VS Code.
suite('VS Code test host setup', () => {
  const environmentKeys = [
    'RIPR_TEST_ARTIFACT_ROOT', 'RIPR_TEST_EXTENSION_PATH',
    'RIPR_TEST_WORKSPACE_PATH', 'RIPR_TEST_WORKSPACE_TRUST',
    'RIPR_TEST_MULTIROOT_ONLY', 'RIPR_TEST_ACTIONABLE_QUEUE_ROOT',
    'RIPR_TEST_BASE_REF', 'RIPR_TEST_CLIPBOARD_CAPTURE_PATH',
    'RIPR_TEST_SERVER_PATH', 'RIPR_TEST_PACKAGED_SERVER_PATH',
    'RIPR_TEST_PACKAGED_SERVER_SHA256', 'RIPR_TEST_REPAIR_START_CASE',
    'RIPR_TEST_REPAIR_START_WORKSPACE', 'RIPR_TEST_REPAIR_START_HEAD', 'RIPR_REPO_EXPOSURE_SEAM_LIMIT',
    'RIPR_TEST_REQUIRE_RAN', 'RIPR_TEST_MULTIROOT', 'RIPR_TEST_GREP',
    'RIPR_TEST_MULTIROOT_PATH', 'RIPR_TEST_MULTIROOT_RECEIPT',
  ];
  let previousEnvironment: Map<string, string | undefined>;
  let root: string;
  let artifactRoot: string;
  let vscodeExecutablePath: string;
  let queueRoot: string;
  let events: string[];
  let producerCalls: Array<{ repoRoot: string; exportPrefix: string }>;
  let hostCalls: Array<{ executable: string | undefined; queue: string | undefined }>;
  let exits: number[];
  let runtime: TestHostRuntime;

  setup(() => {
    previousEnvironment = new Map(environmentKeys.map(key => [key, process.env[key]]));
    for (const key of environmentKeys) {
      delete process.env[key];
    }
    fs.mkdirSync(os.tmpdir(), { recursive: true });
    root = fs.mkdtempSync(path.join(os.tmpdir(), 'ripr-host-setup-'));
    artifactRoot = path.join(root, 'artifacts');
    const templatePath = path.join(root, 'template');
    fs.mkdirSync(templatePath);
    fs.writeFileSync(path.join(templatePath, 'Cargo.toml'),
      '[package]\nname = "boundary_gap_fixture"\nversion = "0.1.0"\nedition = "2024"\n');
    const serverPath = path.join(root, 'ripr-server.exe');
    fs.writeFileSync(serverPath, 'not executed by these setup controls\n');
    vscodeExecutablePath = path.join(root, 'vscode-host');
    queueRoot = path.join(root, 'producer-queue');
    fs.mkdirSync(queueRoot);
    process.env.RIPR_TEST_ARTIFACT_ROOT = artifactRoot;
    process.env.RIPR_TEST_WORKSPACE_PATH = templatePath;
    process.env.RIPR_TEST_SERVER_PATH = serverPath;
    events = [];
    producerCalls = [];
    hostCalls = [];
    exits = [];
    runtime = {
      requireEditorDisplay: () => {},
      verifyHostPrerequisites: async () => ({ schema_version: 1, check_id: 'editor_native_host', status: 'pass',
        nonce: 'test-control', vscode_version: '1.91.0', electron_version: '30.0.0', platform: process.platform,
        native_exit_code: 0, smoke_cases: 1, host_executable: vscodeExecutablePath, full_editor_suite: 'not_run' }),
      downloadVSCode: async (cachePath, extensionDevelopmentPath) => {
        assert.strictEqual(cachePath, path.join(artifactRoot, 'vscode-test-cache'));
        assert.strictEqual(extensionDevelopmentPath, path.resolve(__dirname, '../../..'));
        events.push('download');
        return vscodeExecutablePath;
      },
      stageGenuineActionableQueue: async (repoRoot, exportPrefix) => {
        events.push('producer');
        producerCalls.push({ repoRoot, exportPrefix });
        return queueRoot;
      },
      runTests: async (options) => {
        recordEditorSuitePhase('suite-passed', options.extensionTestsEnv);
        events.push('host');
        hostCalls.push({ executable: options.vscodeExecutablePath,
          queue: process.env.RIPR_TEST_ACTIONABLE_QUEUE_ROOT });
        return 0;
      },
      runUntrustedTests: async (executable, _extension, _suite, _args, env) => {
        recordEditorSuitePhase('suite-passed', env);
        events.push('untrusted-host');
        hostCalls.push({ executable, queue: process.env.RIPR_TEST_ACTIONABLE_QUEUE_ROOT });
        return 0;
      },
      exit: (code) => { exits.push(code); },
    };
  });

  teardown(() => {
    for (const [key, value] of previousEnvironment) {
      if (value === undefined) {
        delete process.env[key];
      } else {
        process.env[key] = value;
      }
    }
    // Windows can hold a just-written retention file or directory handle open
    // briefly after `main` returns (EPERM in Windows packaged run 45006905751
    // and Windows Editor Hang Hunt run 45013537301 at 10x100ms); retry the
    // removal instead of failing the hook.
    // Git writes loose objects read-only, and on Windows this host's rmSync
    // refuses a read-only file with EPERM however often it retries: in packaged
    // run 46195085053 the removal stopped at the first object of the staged
    // workspace with every object directory intact. The failed hook also ended
    // the suite, so its remaining tests never ran there. Clear the attribute
    // before removing.
    if (process.platform === 'win32') {
      for (const entry of fs.readdirSync(root, { recursive: true, withFileTypes: true })) {
        if (entry.isFile()) {
          try {
            fs.chmodSync(path.join(entry.parentPath, entry.name), 0o666);
          } catch {
            // A file this cannot reach is left for the retrying removal
            // below, which reports what remains.
          }
        }
      }
    }
    try {
      fs.rmSync(root, { recursive: true, force: true, maxRetries: 25, retryDelay: 200 });
    } catch (error) {
      // Name what is still there: the entries that survive the removal are
      // the ones something holds or protects.
      let remaining: string[];
      try {
        remaining = (fs.readdirSync(root, { recursive: true }) as string[]).slice(0, 40);
      } catch (listError) {
        remaining = [`<unreadable: ${listError instanceof Error ? listError.message : String(listError)}>`];
      }
      throw new Error(
        `${error instanceof Error ? error.message : String(error)}; remaining under root: ${JSON.stringify(remaining)}`
      );
    }
  });

  function assertFailure(message: string) {
    assert.deepStrictEqual(exits, [1]);
    const retention = JSON.parse(fs.readFileSync(path.join(artifactRoot,
      'vscode-test-host-diagnostics', 'retention.json'), 'utf8'));
    assert.strictEqual(retention.retained_because, 'test_host_failure');
    assert.strictEqual(retention.error.message, message);
  }

  test('a focused repair Start run requires an explicit packaged server', async () => {
    process.env.RIPR_TEST_REPAIR_START_CASE = 'called';
    await main(runtime);
    assert.deepStrictEqual(events, []);
    assertFailure('repair Start proof requires a trusted isolated profile, staged fixture HEAD, supplied extension and digest-pinned server');
  });

  function configureRepairStartRun() {
    const fixture = path.join(root, 'fixture');
    const extension = path.join(root, 'extension');
    fs.mkdirSync(fixture);
    fs.mkdirSync(extension);
    runGit(fixture, ['init', '--initial-branch', 'main']);
    runGit(fixture, ['config', 'user.name', 'RIPR fixture']);
    runGit(fixture, ['config', 'user.email', 'fixture@ripr.invalid']);
    runGit(fixture, ['config', 'commit.gpgSign', 'false']);
    runGit(fixture, ['commit', '--allow-empty', '-m', 'base']);
    runGit(fixture, ['checkout', '-b', 'feature']);
    fs.writeFileSync(path.join(fixture, 'sentinel'), 'pre-staged fixture');
    runGit(fixture, ['add', 'sentinel']);
    runGit(fixture, ['commit', '-m', 'fixture']);
    process.env.RIPR_TEST_REPAIR_START_CASE = 'uncalled';
    process.env.RIPR_TEST_REPAIR_START_WORKSPACE = fixture;
    process.env.RIPR_TEST_REPAIR_START_HEAD = runGit(fixture, ['rev-parse', 'HEAD']);
    process.env.RIPR_TEST_EXTENSION_PATH = extension;
    process.env.RIPR_TEST_PACKAGED_SERVER_PATH = process.env.RIPR_TEST_SERVER_PATH;
    const serverBytes = fs.readFileSync(process.env.RIPR_TEST_SERVER_PATH!);
    process.env.RIPR_TEST_PACKAGED_SERVER_SHA256 = createHash('sha256').update(serverBytes).digest('hex');
    return { fixture, extension };
  }

  function simulatedObservation(run: RepairStartRun) {
    return { nonce: run.nonce, evidence: REPAIR_START_EVIDENCE, package_admission: REPAIR_START_ADMISSION,
      case: run.case, fixture_root: run.workspace, repository_head: run.head, repository_base: run.base,
      extension_path: run.extension, server: run.server, server_sha256: run.serverSha256,
      server_version: 'simulated', extension_version: 'simulated', vscode_version: 'simulated', node_version: 'simulated',
      platform: process.platform, arch: process.arch,
      gap: REPAIR_START_GAP, target: REPAIR_START_TARGET, seam: 'seam-id', target_kind: 'proposed', currentness: 'current',
      enabled_start: 1, copied_start: 'ripr agent repair --root fixture --seam-id seam-id --phase before' };
  }

  test('a bad-digest retry refuses a prior repair observation without deleting it', async () => {
    configureRepairStartRun();
    process.env.RIPR_TEST_PACKAGED_SERVER_SHA256 = '0'.repeat(64);
    fs.mkdirSync(artifactRoot);
    const observation = path.join(artifactRoot, REPAIR_START_OBSERVATION);
    fs.writeFileSync(observation, '{"nonce":"prior success"}');
    await main(runtime);
    assert.deepStrictEqual(events, []);
    assert.strictEqual(fs.readFileSync(observation, 'utf8'), '{"nonce":"prior success"}');
    assertFailure('repair Start artifact root already contains an observation; use a fresh root');
  });

  test('a focused repair Start run refuses a path the resolver would trim', async () => {
    configureRepairStartRun();
    const configured = `${process.env.RIPR_TEST_SERVER_PATH} `;
    if (process.platform !== 'win32') {
      // On POSIX this points to another file with the claimed digest.
      fs.writeFileSync(configured, 'different executable spelling');
      process.env.RIPR_TEST_PACKAGED_SERVER_SHA256 = createHash('sha256').update(fs.readFileSync(configured)).digest('hex');
    }
    process.env.RIPR_TEST_SERVER_PATH = configured;
    process.env.RIPR_TEST_PACKAGED_SERVER_PATH = configured;
    await main(runtime);
    assert.deepStrictEqual(events, []);
    assertFailure('repair Start server path must be unchanged by configured-path normalization');
  });

  test('a focused repair Start run refuses a missing server with input-specific context', async () => {
    configureRepairStartRun();
    const missing = process.env.RIPR_TEST_SERVER_PATH!;
    fs.unlinkSync(missing);
    await main(runtime);
    assert.deepStrictEqual(events, []);
    assertFailure(`repair Start could not read the supplied server executable ${JSON.stringify(missing)}`);
  });

  for (const change of ['stale HEAD', 'dirty fixture']) {
    test(`a focused repair Start run refuses a ${change}`, async () => {
      const { fixture } = configureRepairStartRun();
      if (change === 'stale HEAD') {
        process.env.RIPR_TEST_REPAIR_START_HEAD = runGit(fixture, ['rev-parse', 'HEAD^']);
      } else {
        fs.writeFileSync(path.join(fixture, 'untracked'), 'dirty fixture');
      }
      await main(runtime);
      assert.deepStrictEqual(events, []);
      assertFailure('repair Start fixture must be clean and at the supplied staged HEAD');
    });
  }

  for (const mode of ['missing', 'stale nonce', 'moved fixture', 'missing version', 'unproven admission']) {
    test(`a simulated zero-exit host with ${mode} publishes no repair observation`, async () => {
      const { fixture } = configureRepairStartRun();
      runtime.downloadVSCode = async () => vscodeExecutablePath;
      runtime.runTests = async (options) => {
        recordEditorSuitePhase('suite-passed', options.extensionTestsEnv);
        events.push('host');
        const rawRun = options.extensionTestsEnv?.RIPR_TEST_REPAIR_START_RUN;
        assert.ok(rawRun);
        const run: RepairStartRun = JSON.parse(rawRun);
        if (mode !== 'missing') {
          let observation: Partial<ReturnType<typeof simulatedObservation>> = simulatedObservation(run);
          if (mode === 'stale nonce') {
            observation.nonce = 'old nonce';
          } else if (mode === 'missing version') {
            delete observation.server_version;
          } else if (mode === 'unproven admission') {
            observation = { ...observation, package_admission: 'passed' as typeof REPAIR_START_ADMISSION };
          } else if (mode === 'moved fixture') {
            runGit(fixture, ['commit', '--allow-empty', '-m', 'moved during run']);
          }
          fs.writeFileSync(run.output, JSON.stringify(observation));
        }
        return 0;
      };
      await main(runtime);
      assert.deepStrictEqual(events, ['host']);
      assert.deepStrictEqual(exits, [1]);
      assert.ok(!fs.existsSync(path.join(artifactRoot, REPAIR_START_OBSERVATION)));
    });
  }

  test('the repair Start caller rejects copied cards with an existing target or stale HEAD', async () => {
    const run = { case: 'called', head: 'expected' } as RepairStartRun;
    const copy = (targetKind: string, head: string) => async () => JSON.stringify({
      subject: { canonical_gap_id: REPAIR_START_GAP, seam_id: 'seam' },
      snapshot: { currentness: 'current', repository_head: head },
      selected_target: { kind: targetKind, file: REPAIR_START_TARGET },
      instruction: { state: 'static_limitation' }, next_action: null,
    });
    await assert.rejects(inspectRepairStartCard(run, copy('existing', 'expected')), /must expose a proposed test target/);
    await assert.rejects(inspectRepairStartCard(run, copy('proposed', 'stale')), /must describe the staged fixture HEAD/);
    assert.deepStrictEqual(await inspectRepairStartCard(run, copy('proposed', 'expected')),
      { seam: 'seam', targetKind: 'proposed' });
  });

  test('the repair Start caller rejects a different resolved executable even with matching bytes', async () => {
    configureRepairStartRun();
    const server = fs.realpathSync(process.env.RIPR_TEST_SERVER_PATH!);
    const alternate = path.join(root, 'other.exe');
    fs.copyFileSync(server, alternate);
    const run = { server, serverSha256: process.env.RIPR_TEST_PACKAGED_SERVER_SHA256 } as RepairStartRun;
    await assert.rejects(assertResolvedRepairStartServer(run, { source: 'configured', command: alternate }, true),
      /must resolve to the pinned executable/);
    await assertResolvedRepairStartServer(run, { source: 'configured', command: server }, true);
  });

  test('a focused repair Start run refuses the wrong server digest before launching the host', async () => {
    configureRepairStartRun();
    process.env.RIPR_TEST_PACKAGED_SERVER_SHA256 = '0'.repeat(64);
    const staleSetup = path.join(artifactRoot, 'setup-editor-host.json');
    const staleLog = path.join(artifactRoot, 'vscode-test-user-data', 'logs', 'old-host.log');
    fs.mkdirSync(path.dirname(staleLog), { recursive: true });
    fs.writeFileSync(staleSetup, '{"status":"pass","nonce":"old"}');
    fs.writeFileSync(staleLog, 'old host proof');
    await main(runtime);
    assert.deepStrictEqual(events, []);
    assert.ok(!fs.existsSync(staleSetup));
    assert.ok(!fs.existsSync(staleLog));
    assertFailure('repair Start proof server does not match the supplied SHA-256');
  });

  test('a focused repair Start run uses only the supplied fixture and required suite', async () => {
    const { fixture, extension } = configureRepairStartRun();
    runtime.downloadVSCode = async (_cache, selectedExtension) => {
      assert.strictEqual(selectedExtension, fs.realpathSync(extension));
      return vscodeExecutablePath;
    };
    runtime.runTests = async (options) => {
      recordEditorSuitePhase('suite-passed', options.extensionTestsEnv);
      events.push('host');
      assert.strictEqual(options.extensionDevelopmentPath, fs.realpathSync(extension));
      assert.strictEqual(options.launchArgs?.[1], fs.realpathSync(fixture));
      assert.strictEqual(process.env.RIPR_TEST_GREP, '^Packaged Repair Start ');
      assert.strictEqual(process.env.RIPR_TEST_REQUIRE_RAN,
        'Packaged Repair Start distinguishes inspection from an enabled Start for the current gap');
      const rawRun = options.extensionTestsEnv?.RIPR_TEST_REPAIR_START_RUN;
      assert.ok(rawRun);
      const run: RepairStartRun = JSON.parse(rawRun);
      const settings = JSON.parse(fs.readFileSync(path.join(path.dirname(run.output), 'vscode-test-user-data',
        'User', 'settings.json'), 'utf8'));
      assert.strictEqual(settings['ripr.server.path'], fs.realpathSync(process.env.RIPR_TEST_PACKAGED_SERVER_PATH!));
      assert.strictEqual(settings['ripr.server.autoDownload'], false);
      assert.strictEqual(settings['ripr.baseRef'], 'main');
      assert.strictEqual(settings['ripr.check.mode'], 'deep');
      assert.strictEqual(settings['ripr.diagnosticProfile'], 'full');
      assert.strictEqual(process.env.RIPR_REPO_EXPOSURE_SEAM_LIMIT, '0');
      assert.strictEqual(run.head, runGit(fixture, ['rev-parse', 'HEAD']));
      assert.strictEqual(run.base, runGit(fixture, ['rev-parse', 'main']));
      fs.writeFileSync(run.output, JSON.stringify(simulatedObservation(run)));
      return 0;
    };

    await main(runtime);
    assert.deepStrictEqual(events, ['host']);
    assert.deepStrictEqual(exits, []);
    assert.strictEqual(fs.readFileSync(path.join(fixture, 'sentinel'), 'utf8'), 'pre-staged fixture');
    assert.ok(!fs.existsSync(path.join(artifactRoot, 'workspace')));
    const observation = JSON.parse(fs.readFileSync(path.join(artifactRoot, REPAIR_START_OBSERVATION), 'utf8'));
    assert.strictEqual(observation.evidence, 'source_harness_observation');
    assert.strictEqual(observation.package_admission, 'not_established');
  });

  test('a rejected host download invokes zero producers and retains the original failure', async () => {
    fs.mkdirSync(artifactRoot);
    fs.writeFileSync(path.join(artifactRoot, 'setup-editor-host.json'), '{"status":"pass","nonce":"old"}');
    runtime.downloadVSCode = async () => {
      events.push('download');
      throw new Error('host download blocked by test network policy');
    };

    await main(runtime);

    assert.deepStrictEqual(events, ['download']);
    assert.strictEqual(producerCalls.length, 0);
    assert.strictEqual(hostCalls.length, 0);
    assert.strictEqual(process.env.RIPR_TEST_ACTIONABLE_QUEUE_ROOT, undefined);
    assert.strictEqual(fs.existsSync(path.join(artifactRoot, 'setup-editor-host.json')), false);
    assertFailure('host download blocked by test network policy');
  });

  test('aggregate download errors retain the cause and appropriate proxy help within the report budget', () => {
    const secret = 'https://user:secret@proxy.invalid/';
    const failure = new AggregateError([new Error('private nested address')], 'download failed');
    const hint = editorDownloadFailure(failure, { https_proxy: secret });
    assert.match(hint, /^AggregateError: download failed/);
    assert.strictEqual(editorDownloadFailure(failure), 'AggregateError: download failed');
    assert.ok(!editorDownloadFailure(new Error(secret)).includes('user:secret'));
    assert.ok(hint.includes('npm_config_https_proxy'));
    assert.ok(!hint.includes('proxy.invalid') && !hint.includes('private nested address'));
    for (const env of [{}, { HTTPS_PROXY: secret, npm_config_proxy: secret }]) {
      assert.strictEqual(editorDownloadFailure(failure, env), 'AggregateError: download failed');
    }
    const unrelated = editorDownloadFailure(new Error('bad archive'), { HTTPS_PROXY: secret });
    assert.strictEqual(unrelated, 'Error: bad archive');
    const huge = editorDownloadFailure(new AggregateError([], secret + 'é'.repeat(4096)), { HTTP_PROXY: secret });
    assert.ok(Buffer.byteLength(huge) <= 2048 && huge.includes('npm_config_proxy'));
    assert.ok(!huge.includes('user:secret') && !huge.includes('�'));
  });

  test('verification reports downloader help and rethrows the original acquisition error', async function () {
    this.timeout(30_000);
    // Isolate the proxy settings from the test host. Nothing contacts the network.
    const env = { ...process.env };
    // Windows passes only the first spelling of case-insensitive duplicates.
    for (const key of Object.keys(env)) {
      if (/^(https?_proxy|npm_config_(https_)?proxy)$/i.test(key)) { delete env[key]; }
    }
    const script = [
      "const { verifyEditorSetup } = require(process.argv[1]);",
      "const failure = new AggregateError([new Error('inner address')]);",
      "verifyEditorSetup({",
      "  requireEditorDisplay() {},",
      "  async downloadVSCode() { throw failure; },",
      "  report(record, failed) { console.log(JSON.stringify({record, failed})); }",
      "}).catch(error => { if (error !== failure) throw error; console.log('same failure'); });"
    ].join('\n');
    const output = await runFixtureProducer(process.execPath, ['-e', script, require.resolve('../verifySetup')], {
      cwd: root, timeoutMs: process.platform === 'win32' ? 25_000 : 5_000,
      env: { ...env, ELECTRON_RUN_AS_NODE: '1', RIPR_TEST_ARTIFACT_ROOT: root,
        HTTPS_PROXY: 'https://secret@proxy.invalid/', npm_config_proxy: '', npm_config_https_proxy: '' }
    });
    const [line, cause] = output.trim().split(/\r?\n/);
    assert.strictEqual(cause, 'same failure');
    const { record, failed } = JSON.parse(line);
    assert.strictEqual(failed, true);
    assert.strictEqual(record.phases.acquisition, 'fail');
    assert.strictEqual(record.phases.native_host, 'not_run');
    assert.match(record.error, /^AggregateError\n.*npm_config_https_proxy/);
    assert.ok(!output.includes('inner address') && !output.includes('proxy.invalid'));
    assert.strictEqual(fs.existsSync(path.join(root, 'setup-editor-host.json')), false);
  });

  test('final host logging does not expand nested download errors or proxy credentials', async () => {
    const failure = new AggregateError([new Error('private connection details')],
      'failed via https://user:secret@proxy.invalid');
    runtime.downloadVSCode = async () => { throw failure; };
    const logged: unknown[][] = [];
    const descriptor = Object.getOwnPropertyDescriptor(console, 'error');
    assert.ok(descriptor);
    Object.defineProperty(console, 'error', { configurable: true, value: (...args: unknown[]) => logged.push(args) });
    try { await main(runtime); }
    finally { Object.defineProperty(console, 'error', descriptor); }

    assert.deepStrictEqual(exits, [1]);
    const detail = logged.find(args => args[0] === 'Failed to run tests:')?.[1];
    assert.ok(typeof detail === 'string' && detail.includes('AggregateError'));
    const retained = fs.readFileSync(path.join(artifactRoot, 'vscode-test-host-diagnostics', 'retention.json'), 'utf8');
    for (const text of [detail, retained]) {
      assert.ok(text.includes('proxy.invalid') && text.includes('[redacted-userinfo]'));
      assert.ok(!text.includes('user:secret') && !text.includes('private connection details'));
    }
    assert.deepStrictEqual(producerCalls, []);
    assert.deepStrictEqual(hostCalls, []);
  });

  test('a native host prerequisite failure invokes zero producers and editor suites', async () => {
    Object.assign(runtime, { verifyHostPrerequisites: async () => {
      events.push('native-prerequisite');
      throw new Error('native host could not open the display');
    } });

    await main(runtime);

    assert.deepStrictEqual(events, ['download', 'native-prerequisite']);
    assert.strictEqual(producerCalls.length, 0);
    assert.strictEqual(hostCalls.length, 0);
    assertFailure('native host could not open the display');
  });

  test('an absent display stops before acquisition producer and editor suites', async () => {
    fs.mkdirSync(artifactRoot);
    fs.writeFileSync(path.join(artifactRoot, 'setup-editor-host.json'), '{"status":"pass","nonce":"old"}');
    runtime.requireEditorDisplay = () => {
      events.push('display-check');
      throw new Error('display prerequisite unavailable');
    };
    await main(runtime);
    assert.deepStrictEqual(events, ['display-check']);
    assert.strictEqual(producerCalls.length, 0);
    assert.strictEqual(hostCalls.length, 0);
    assert.strictEqual(fs.existsSync(path.join(artifactRoot, 'setup-editor-host.json')), false);
    assertFailure('display prerequisite unavailable');
  });

  test('awaits the native host prerequisite before invoking the producer', async () => {
    let release!: () => void;
    const pending = new Promise<void>(resolve => { release = resolve; });
    Object.assign(runtime, { verifyHostPrerequisites: async () => {
      events.push('native-prerequisite-start');
      await pending;
      events.push('native-prerequisite-ready');
    } });
    const running = main(runtime);
    try {
      await new Promise(resolve => setImmediate(resolve));
      assert.deepStrictEqual(events, ['download', 'native-prerequisite-start']);
      assert.strictEqual(producerCalls.length, 0);
      assert.strictEqual(hostCalls.length, 0);
    } finally {
      release();
      await running;
    }
    assert.strictEqual(producerCalls.length, 1);
    assert.ok(events.indexOf('native-prerequisite-ready') < events.indexOf('producer'));
  });

  test('awaits host acquisition before exactly one producer and reuses that host for both runs', async () => {
    let releaseHost!: (executable: string) => void;
    const acquiredHost = new Promise<string>((resolve) => { releaseHost = resolve; });
    runtime.downloadVSCode = async () => {
      events.push('download-start');
      const executable = await acquiredHost;
      events.push('download-complete');
      return executable;
    };

    const run = main(runtime);
    const beforeAcquisition = [...events];
    releaseHost(vscodeExecutablePath);
    await run;

    assert.deepStrictEqual(beforeAcquisition, ['download-start']);
    assert.deepStrictEqual(events, ['download-start', 'download-complete', 'producer', 'host', 'host']);
    assert.deepStrictEqual(producerCalls, [{
      repoRoot: path.resolve(__dirname, '../../../../..'),
      exportPrefix: path.join(artifactRoot, `actionable-queue-${process.pid}`),
    }]);
    assert.deepStrictEqual(hostCalls, [
      { executable: vscodeExecutablePath, queue: queueRoot },
      { executable: vscodeExecutablePath, queue: queueRoot },
    ]);
    assert.deepStrictEqual(exits, []);
    assert.ok(!fs.existsSync(path.join(artifactRoot, 'vscode-test-host-diagnostics')));
  });

  test('awaits the producer before exposing its queue or starting either host', async () => {
    let releaseProducer!: (queue: string) => void;
    let producerStarted!: () => void;
    const started = new Promise<void>(resolve => { producerStarted = resolve; });
    const produced = new Promise<string>(resolve => { releaseProducer = resolve; });
    runtime.stageGenuineActionableQueue = async () => {
      events.push('producer-start');
      producerStarted();
      const queue = await produced;
      events.push('producer-complete');
      return queue;
    };

    const run = main(runtime);
    await started;
    const beforeProduction = [...events];
    const unpublishedQueue = process.env.RIPR_TEST_ACTIONABLE_QUEUE_ROOT;
    releaseProducer(queueRoot);
    await run;

    assert.deepStrictEqual(beforeProduction, ['download', 'producer-start']);
    assert.strictEqual(unpublishedQueue, undefined);
    assert.deepStrictEqual(events, ['download', 'producer-start', 'producer-complete', 'host', 'host']);
    assert.deepStrictEqual(hostCalls, [
      { executable: vscodeExecutablePath, queue: queueRoot },
      { executable: vscodeExecutablePath, queue: queueRoot },
    ]);
    assert.deepStrictEqual(exits, []);
  });

  test('a producer failure after acquisition prevents host execution and retains that failure', async () => {
    runtime.stageGenuineActionableQueue = async () => {
      events.push('producer');
      throw new Error('genuine producer failed its receipt validation');
    };

    await main(runtime);

    assert.deepStrictEqual(events, ['download', 'producer']);
    assert.strictEqual(hostCalls.length, 0);
    assert.strictEqual(process.env.RIPR_TEST_ACTIONABLE_QUEUE_ROOT, undefined);
    assertFailure('genuine producer failed its receipt validation');
  });

  test('a trusted launcher exiting zero before the suite runs fails and prevents the matrix launch', async () => {
    const empty = path.join(root, 'early-exit.cjs');
    fs.writeFileSync(empty, 'process.exitCode = 0;');
    runtime.runTests = async options => {
      events.push('empty-host');
      return runTests({ ...options, vscodeExecutablePath: process.execPath,
        launchArgs: [process.platform === 'win32' ? `"${empty}"` : empty],
        extensionTestsEnv: { ...options.extensionTestsEnv, ELECTRON_RUN_AS_NODE: '1' } });
    };
    await main(runtime);
    assert.deepStrictEqual(exits, [1], 'a native zero alone cannot establish that Mocha completed');
    assert.deepStrictEqual(events, ['download', 'producer', 'empty-host']);
    const logDir = path.join(artifactRoot, 'vscode-test-user-data', 'logs');
    const filename = fs.readdirSync(logDir).find(file => file.startsWith('0000-ripr-trusted-'));
    assert.ok(filename);
    const log = fs.readFileSync(path.join(logDir, filename), 'utf8');
    assert.match(log, /launch-requested/);
    assert.match(log, /launcher-exit code=0 signal=null/);
    assert.match(log, /launcher-returned code=0/);
    assert.doesNotMatch(log, /suite-entered|suite-passed/);
  });

  test('the real launcher preserves suite phases and a nonzero child outcome across launches', async function () {
    this.timeout(30_000);
    // Node stands in for the editor executable, while test-electron launches
    // it normally and the copied canonical suite driver runs a real Mocha case.
    const suiteDir = path.join(root, 'suite');
    fs.mkdirSync(suiteDir);
    fs.copyFileSync(require.resolve('./index'), path.join(suiteDir, 'index.js'));
    for (const name of ['hostDiagnostics', 'requiredJourneys']) {
      fs.copyFileSync(require.resolve(`../${name}`), path.join(root, `${name}.js`));
    }
    fs.writeFileSync(path.join(suiteDir, 'witness.test.js'),
      "suite('witness', () => test('observed', () => {}));");
    const driver = path.join(root, 'launcher.cjs');
    fs.writeFileSync(driver, [
      "require('./suite/index').run().then(",
      "  () => { process.exitCode = Number(process.env.CONTROL_EXIT); },",
      "  () => { process.exitCode = 8; });",
    ].join('\n'));
    const profile = path.join(root, 'profile');
    const launch = (exitCode: number, required: string) => observeEditorLaunch(profile, 'trusted', env => runTests({
      vscodeExecutablePath: process.execPath,
      extensionDevelopmentPath: '.', extensionTestsPath: '.', reuseMachineInstall: true,
      launchArgs: [process.platform === 'win32' ? `"${driver}"` : driver],
      extensionTestsEnv: { ...env, ELECTRON_RUN_AS_NODE: '1', CONTROL_EXIT: String(exitCode),
        NODE_PATH: path.resolve(path.dirname(require.resolve('mocha/package.json')), '..'),
        RIPR_TEST_GREP: '', RIPR_TEST_REQUIRE_RAN: required },
    }));
    await launch(0, 'witness observed');
    await assert.rejects(launch(7, 'witness observed'), { code: 7 });
    await assert.rejects(launch(0, 'missing witness'), { code: 8 });

    const logDir = path.join(profile, 'logs');
    const logs = fs.readdirSync(logDir).map(name => fs.readFileSync(path.join(logDir, name), 'utf8'));
    assert.strictEqual(logs.length, 3);
    for (const log of logs) {
      assert.match(log, /launch-requested[\s\S]+launcher-spawned pid=\d+[\s\S]+suite-entered[\s\S]+mocha-started/);
      assert.ok(Buffer.byteLength(log) < 4096);
    }
    assert.ok(logs.some(log => /suite-passed[\s\S]+launcher-exit code=0[\s\S]+launcher-returned code=0/.test(log)));
    assert.ok(logs.some(log => /launcher-close code=0 signal=null/.test(log)));
    assert.ok(logs.some(log => /suite-passed[\s\S]+launcher-exit code=7[\s\S]+launcher-rejected code=7/.test(log)));
    assert.ok(logs.some(log => /suite-failed[\s\S]+launcher-exit code=8[\s\S]+launcher-rejected code=8/.test(log)));
  });

  test('the untrusted path acquires its host without invoking the producer', async () => {
    process.env.RIPR_TEST_WORKSPACE_TRUST = 'untrusted';

    await main(runtime);

    assert.deepStrictEqual(events, ['download', 'untrusted-host']);
    assert.strictEqual(producerCalls.length, 0);
    assert.deepStrictEqual(hostCalls, [{ executable: vscodeExecutablePath, queue: undefined }]);
    assert.deepStrictEqual(exits, []);
  });

  test('the multiroot-only path acquires its host without invoking the producer', async () => {
    process.env.RIPR_TEST_MULTIROOT_ONLY = '1';

    await main(runtime);

    assert.deepStrictEqual(events, ['download', 'host']);
    assert.strictEqual(producerCalls.length, 0);
    assert.deepStrictEqual(hostCalls, [{ executable: vscodeExecutablePath, queue: undefined }]);
    assert.deepStrictEqual(exits, []);
  });

  test('a caller-supplied queue is preserved without invoking another producer', async () => {
    const suppliedQueue = path.join(root, 'supplied-queue');
    fs.mkdirSync(suppliedQueue);
    process.env.RIPR_TEST_ACTIONABLE_QUEUE_ROOT = suppliedQueue;

    await main(runtime);

    assert.deepStrictEqual(events, ['download', 'host', 'host']);
    assert.strictEqual(producerCalls.length, 0);
    assert.deepStrictEqual(hostCalls, [
      { executable: vscodeExecutablePath, queue: suppliedQueue },
      { executable: vscodeExecutablePath, queue: suppliedQueue },
    ]);
    assert.deepStrictEqual(exits, []);
  });
});
