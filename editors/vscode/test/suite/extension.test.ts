import * as assert from 'assert';
import { createHash } from 'crypto';
import { promises as fs } from 'fs';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';
import {
  RiprClientController,
  RiprClientRuntime,
  RiprAgentLoopCommandTarget,
  RiprWorkspaceRootState,
  lspConfigurationForResource,
  readActionableGapQueueStatus,
  readFirstPrPacketStatus,
  validatedAgentLoopCommand
} from '../../src/client';
import { explicitSetting, getConfig } from '../../src/config';
import {
  applyConfigurationChange,
  configurationChangeRequiresRestart,
  resetLifecycleCoordinatorForTests,
  startServerOnActivationIfAnalyzable
} from '../../src/extension';
import {
  SHOW_WITHHELD_FINDINGS_ACTION_TITLE,
  WITHHELD_FINDINGS_DIAGNOSTIC_CODE,
  withheldFindingsCodeActions
} from '../../src/withheldFindingsAction';
import { hasUnsafeShellMetacharacter, redirectStaysInWorkspace, redirectTargetIsRiprArtifact, rootedTestRunnerVerifyCommandIsSafe, serverShellArg } from '../../src/packetJson';
import {
  NO_RUNNING_SERVER_MESSAGE,
  messageClaimsHungServer
} from '../../src/cockpitRequest';
import { compatibleLspEvidence } from './testCompatibility';
import { shouldShowMainStatusBar, type RiprStatusKind } from '../../src/statusRender';

/** Main status text fragment for unsaved-buffer staleness (#5319). */
const UNSAVED_STATUS_FRAGMENT = 'ripr: unsaved changes';

suite('Extension Smoke', () => {
  suiteSetup(async function (this: Mocha.Context) {
    // Activation awaits full server start: candidate compatibility probe
    // (START_TIMEOUT_MS = 10s), client start, and configureTestServer may
    // await five config updates. A single real-server test below needs 11s+
    // on this host, so the hook's share of the global 10s budget cannot hold
    // (#6845); give the hook a generous budget like the real-server tests.
    this.timeout(120000);
    await cleanupEditorGapSmokeFiles();
    await configureTestServer();
    await activateExtension();
  });

  test('extension is present', async () => {
    const ext = vscode.extensions.getExtension('EffortlessMetrics.ripr');
    assert.ok(ext, 'extension should be present');
  });

  test('extension activates in a Rust workspace', async () => {
    const ext = vscode.extensions.getExtension('EffortlessMetrics.ripr')!;
    await ext.activate();
    assert.strictEqual(ext.isActive, true);
  });

  test('commands are registered', async () => {
    const commands = await vscode.commands.getCommands(true);
    assert.ok(commands.includes('ripr.restartServer'));
    assert.ok(commands.includes('ripr.refreshDiagnostics'));
    assert.ok(commands.includes('ripr.selectWorkspaceRoot'));
    assert.ok(commands.includes('ripr.showOutput'));
    assert.ok(commands.includes('ripr.showStatus'));
    assert.ok(commands.includes('ripr.diagnoseSetup'));
    assert.ok(commands.includes('ripr.startCurrentRepair'));
    assert.ok(commands.includes('ripr.startOrContinueRepair'));
    assert.ok(commands.includes('ripr.copyCurrentRepairPacket'));
    assert.ok(commands.includes('ripr.copyRepoGapMap'));
    assert.ok(commands.includes('ripr.openFirstPrPacket'));
    assert.ok(commands.includes('ripr.copyFirstPrSummary'));
    assert.ok(commands.includes('ripr.copyFirstPrRepairPacket'));
    assert.ok(commands.includes('ripr.copyRepairPacketAtCursor'));
    assert.ok(commands.includes('ripr.copyFirstPrVerifyCommand'));
    assert.ok(commands.includes('ripr.copyFirstPrReceiptCommand'));
    assert.ok(commands.includes('ripr.copyFirstPrRegenerationGuidance'));
    assert.ok(commands.includes('ripr.copyContext'));
    assert.ok(commands.includes('ripr.copySuggestedAssertion'));
    assert.ok(commands.includes('ripr.copyTargetedTestBrief'));
    assert.ok(commands.includes('ripr.copyAgentRepairCommand'));
    assert.ok(commands.includes('ripr.copyAgentPacketCommand'));
    assert.ok(commands.includes('ripr.copyAgentBriefCommand'));
    assert.ok(commands.includes('ripr.copyBeforeSnapshotCommand'));
    assert.ok(commands.includes('ripr.copyAfterSnapshotCommand'));
    assert.ok(commands.includes('ripr.copyAgentVerifyCommand'));
    assert.ok(commands.includes('ripr.copyAgentReceiptCommand'));
    assert.ok(commands.includes('ripr.openRelatedTest'));
    assert.ok(commands.includes('ripr.openSettings'));
    // Cockpit inspection commands (#1119/#1134/#1138): the top-finding copy
    // commands, the report opener, and the top-limitation viewer. Asserting
    // registration here proves the package.json contribution is actually wired
    // to a registered handler (it fails closed if a contributed command is not
    // registered) and closes the lsp-cockpit coverage gap.
    assert.ok(commands.includes('ripr.copyTopReceiptCommand'));
    assert.ok(commands.includes('ripr.copyTopRepairPacket'));
    assert.ok(commands.includes('ripr.copyTopVerifyCommand'));
    assert.ok(commands.includes('ripr.openReport'));
    assert.ok(commands.includes('ripr.showTopLimitation'));
    // Repair-attempt status (#5366): attempt_status.test.ts drives the
    // controller method directly, so registration is pinned here.
    assert.ok(commands.includes('ripr.showAttemptStatus'));
  });

  test('trusted-host gate is limited to explicit untrusted harness mode', () => {
    assert.strictEqual(shouldSkipTrustedTestHost('untrusted'), true);
    assert.strictEqual(shouldSkipTrustedTestHost('trusted'), false);
    assert.strictEqual(shouldSkipTrustedTestHost(undefined), false);
  });

  test('real extension first-pr bridge commands use safe packet artifacts', async function (this: Mocha.Context) {
    this.timeout(30000);
    await cleanupFirstPrBridgeSmokeFiles();
    await writeWorkspaceFile('target/ripr/first-pr/start-here.json', firstPrPacket({}));
    await writeWorkspaceFile('target/ripr/first-pr/start-here.md', '# RIPR first-pr packet\n');
    try {
      await vscode.commands.executeCommand('ripr.diagnoseSetup');
      await vscode.commands.executeCommand('ripr.showStatus');

      await vscode.commands.executeCommand('ripr.copyFirstPrSummary');
      const summary = await waitForClipboardText((text) =>
        text.includes('RIPR first-pr summary') &&
        text.includes('gap:rust:pricing:discount:threshold-boundary')
      );
      assert.ok(summary.includes('Does not prove runtime adequacy'), summary);

      await withCurrentFirstPrDiagnostic({
        canonical_gap_id: 'gap:rust:pricing:discount:threshold-boundary',
        gap_id: 'gap:pr:pricing:threshold-boundary'
      }, async () => {
        if (await repairPacketRefusedInUntrustedHost()) {
          return;
        }
        await vscode.commands.executeCommand('ripr.copyFirstPrRepairPacket');
        const repairPacket = await waitForClipboardText((text) =>
          text.includes('RIPR first-pr repair packet') &&
          text.includes('Repair route: AddBoundaryAssertion')
        );
        assert.ok(repairPacket.includes('Do not broaden scope.'), repairPacket);

        await vscode.commands.executeCommand('ripr.copyFirstPrVerifyCommand');
        assert.strictEqual(
          await waitForClipboardText((text) => text === 'cargo xtask fixtures boundary_gap'),
          'cargo xtask fixtures boundary_gap'
        );

        await vscode.commands.executeCommand('ripr.copyFirstPrReceiptCommand');
        assert.strictEqual(
          await waitForClipboardText((text) => text === 'ripr agent receipt --root . --json'),
          'ripr agent receipt --root . --json'
        );
      });

      await vscode.commands.executeCommand('ripr.openFirstPrPacket');
      const activeEditor = vscode.window.activeTextEditor;
      assert.ok(activeEditor, 'expected first-pr packet to open');
      assert.ok(
        activeEditor.document.uri.fsPath.replace(/\\/g, '/').endsWith('/target/ripr/first-pr/start-here.md'),
        activeEditor.document.uri.fsPath
      );
    } finally {
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await cleanupFirstPrBridgeSmokeFiles();
    }
  });

  test('real extension first-pr bridge commands fail closed for unsafe packet states', async function (this: Mocha.Context) {
    this.timeout(30000);
    await cleanupFirstPrBridgeSmokeFiles();
    try {
      await writeWorkspaceFile('target/ripr/reports/start-here.json', '{not-json');
      await writeClipboardText('first-pr-sentinel');
      await vscode.commands.executeCommand('ripr.copyFirstPrSummary');
      assert.strictEqual(await currentClipboardText(), 'first-pr-sentinel');

      await cleanupFirstPrBridgeSmokeFiles();
      await writeWorkspaceFile(
        'target/ripr/reports/start-here.json',
        firstPrPacket({ root: '../other-workspace' })
      );
      await writeClipboardText('first-pr-sentinel');
      await vscode.commands.executeCommand('ripr.copyFirstPrSummary');
      assert.strictEqual(await currentClipboardText(), 'first-pr-sentinel');

      await withCurrentFirstPrDiagnostic({
        canonical_gap_id: 'gap:rust:pricing:discount:threshold-boundary',
        gap_id: 'gap:pr:pricing:threshold-boundary'
      }, async () => {
        await vscode.commands.executeCommand('ripr.copyFirstPrVerifyCommand');
      });
      assert.strictEqual(await currentClipboardText(), 'first-pr-sentinel');
    } finally {
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await cleanupFirstPrBridgeSmokeFiles();
    }
  });

  test('real extension actionable gap queue commands copy bounded packets for safe artifacts', async function (this: Mocha.Context) {
    this.timeout(30000);
    skipUnlessTrustedTestHost(this);
    await cleanupActionableGapQueueSmokeFiles();
    await writeWorkspaceFile('target/ripr/reports/actionable-gaps.json', actionableGapsReport({}));
    await writeWorkspaceFile('target/ripr/agent/agent-receipt.json', agentReceipt({ movement: 'improved' }));
    await writeWorkspaceFile('target/ripr/first-pr/start-here.json', firstPrPacket({}));
    try {
      await vscode.commands.executeCommand('ripr.diagnoseSetup');
      await vscode.commands.executeCommand('ripr.showStatus');

      await writeClipboardText('actionable-gap-queue-repair-sentinel');
      await vscode.commands.executeCommand('ripr.copyCurrentRepairPacket');
      const repairPacket = await waitForClipboardText((text) =>
        text.includes('RIPR current repair packet') &&
        text.includes('gap:rust:pricing:discount:threshold-boundary')
      );
      assert.notStrictEqual(repairPacket, 'actionable-gap-queue-repair-sentinel');
      assert.ok(repairPacket.includes('Changed behavior: amount >= threshold'), repairPacket);
      assert.ok(repairPacket.includes('Missing check: amount == threshold'), repairPacket);
      assert.ok(repairPacket.includes('Focused proof intent: Add exact assertion for amount == threshold.'), repairPacket);
      assert.ok(repairPacket.includes('Repair kind: add_boundary_assertion'), repairPacket);
      assert.ok(repairPacket.includes('Run: ripr agent verify --root . --json'), repairPacket);
      assert.ok(repairPacket.includes('Record: ripr agent receipt --root . --json'), repairPacket);
      assert.ok(repairPacket.includes('Do not broaden scope beyond this one gap.'), repairPacket);
      assert.ok(repairPacket.includes('Do not treat this advisory static packet as a gate decision'), repairPacket);

      await writeClipboardText('actionable-gap-queue-map-sentinel');
      await vscode.commands.executeCommand('ripr.copyRepoGapMap');
      const repoMap = await waitForClipboardText((text) =>
        text.includes('RIPR repo gap map') &&
        text.includes('Queue state: topActionableGap')
      );
      assert.notStrictEqual(repoMap, 'actionable-gap-queue-map-sentinel');
      assert.ok(repoMap.includes('Canonical gap id: gap:rust:pricing:discount:threshold-boundary'), repoMap);
      assert.ok(repoMap.includes('Changed behavior: amount >= threshold'), repoMap);
      assert.ok(repoMap.includes('Missing check: amount == threshold'), repoMap);
      assert.ok(repoMap.includes('Focused proof intent: Add exact assertion for amount == threshold.'), repoMap);
      assert.ok(repoMap.includes('Movement: improved'), repoMap);
      assert.ok(repoMap.includes('First PR packet state'), repoMap);
      assert.ok(repoMap.includes('This map is read-only orientation.'), repoMap);
      assert.ok(repoMap.includes('not a gate decision, merge approval, runtime proof, mutation proof'), repoMap);
    } finally {
      await cleanupActionableGapQueueSmokeFiles();
    }
  });

  test('real extension actionable gap queue commands fail closed for unsafe artifacts', async function (this: Mocha.Context) {
    this.timeout(30000);
    await cleanupActionableGapQueueSmokeFiles();
    try {
      await writeWorkspaceFile('target/ripr/reports/actionable-gaps.json', '{not-json');
      await writeClipboardText('actionable-gap-queue-sentinel');
      await vscode.commands.executeCommand('ripr.copyCurrentRepairPacket');
      await vscode.commands.executeCommand('ripr.copyRepoGapMap');
      assert.strictEqual(await currentClipboardText(), 'actionable-gap-queue-sentinel');

      await cleanupActionableGapQueueSmokeFiles();
      await writeWorkspaceFile(
        'target/ripr/reports/actionable-gaps.json',
        actionableGapsReport({ root: '../other-workspace' })
      );
      await vscode.commands.executeCommand('ripr.copyCurrentRepairPacket');
      await vscode.commands.executeCommand('ripr.copyRepoGapMap');
      assert.strictEqual(await currentClipboardText(), 'actionable-gap-queue-sentinel');

      await cleanupActionableGapQueueSmokeFiles();
      await writeWorkspaceFile(
        'target/ripr/reports/actionable-gaps.json',
        actionableGapsReport({ status: 'stale' })
      );
      await vscode.commands.executeCommand('ripr.copyCurrentRepairPacket');
      await vscode.commands.executeCommand('ripr.copyRepoGapMap');
      assert.strictEqual(await currentClipboardText(), 'actionable-gap-queue-sentinel');
    } finally {
      await cleanupActionableGapQueueSmokeFiles();
    }
  });

  test('real extension adoption assurance smoke keeps setup repair and first-pr actions bounded', async function (this: Mocha.Context) {
    this.timeout(45000);
    await cleanupAdoptionAssuranceSmokeFiles();
    await writeWorkspaceFile('ripr.toml', '[languages]\nenabled = ["rust"]\n');
    await writeWorkspaceFile(
      'target/ripr/reports/first-useful-action.json',
      firstActionReport({})
    );
    await writeWorkspaceFile(
      'target/ripr/agent/agent-receipt.json',
      agentReceipt({ movement: 'improved' })
    );
    await writeWorkspaceFile('target/ripr/first-pr/start-here.json', firstPrPacket({}));
    await writeWorkspaceFile('target/ripr/first-pr/start-here.md', '# RIPR first-pr packet\n');
    try {
      const ext = vscode.extensions.getExtension('EffortlessMetrics.ripr')!;
      await ext.activate();
      assert.strictEqual(ext.isActive, true);

      await vscode.commands.executeCommand('ripr.diagnoseSetup');
      await vscode.commands.executeCommand('ripr.showStatus');

      const summary = await copyWhileAnalysisSettles('ripr.copyFirstPrSummary', (text) =>
        text.includes('RIPR first-pr summary') &&
        text.includes('Gap identity: gap:rust:pricing:discount:threshold-boundary') &&
        text.includes('Does not prove runtime adequacy')
      );
      assert.ok(summary.includes('Verify command: cargo xtask fixtures boundary_gap'), summary);

      await withCurrentFirstPrDiagnostic({
        canonical_gap_id: 'gap:rust:pricing:discount:threshold-boundary',
        gap_id: 'gap:pr:pricing:threshold-boundary'
      }, async () => {
        if (await repairPacketRefusedInUntrustedHost()) {
          return;
        }
        const repairPacket = await copyWhileAnalysisSettles('ripr.copyFirstPrRepairPacket', (text) =>
          text.includes('RIPR first-pr repair packet') &&
          text.includes('Repair route: AddBoundaryAssertion')
        );
        assert.ok(repairPacket.includes('Do not broaden scope.'), repairPacket);

        await copyWhileAnalysisSettles(
          'ripr.copyFirstPrVerifyCommand',
          (text) => text === 'cargo xtask fixtures boundary_gap'
        );

        await copyWhileAnalysisSettles(
          'ripr.copyFirstPrReceiptCommand',
          (text) => text === 'ripr agent receipt --root . --json'
        );
      });

      await cleanupFirstPrBridgeSmokeFiles();
      await writeWorkspaceFile(
        'target/ripr/reports/start-here.json',
        firstPrPacket({ root: '../other-workspace' })
      );
      await writeClipboardText('adoption-assurance-sentinel');
      await vscode.commands.executeCommand('ripr.copyFirstPrSummary');
      assert.strictEqual(await currentClipboardText(), 'adoption-assurance-sentinel');

      await cleanupFirstPrBridgeSmokeFiles();
      await writeWorkspaceFile('target/ripr/reports/start-here.json', '{not-json');
      await vscode.commands.executeCommand('ripr.copyFirstPrSummary');
      assert.strictEqual(await currentClipboardText(), 'adoption-assurance-sentinel');
    } finally {
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await cleanupAdoptionAssuranceSmokeFiles();
    }
  });

  test('ripr.toml-decided settings default to inherit, distinct from every concrete value', async () => {
    // The Settings editor removes a selection equal to the manifest default.
    // A concrete default (draft, true, actionable) therefore could not be
    // held against an opposing ripr.toml value (#15930). The default must be
    // `inherit`, and every concrete value must be a selectable choice.
    const config = vscode.workspace.getConfiguration('ripr');
    const manifest = JSON.parse(
      await fs.readFile(path.join(__dirname, '..', '..', '..', 'package.json'), 'utf8')
    ) as { contributes: { configuration: { properties: Record<string, { default: unknown; enum?: unknown[] }> } } };
    const properties = manifest.contributes.configuration.properties;
    const concrete: Record<string, unknown[]> = {
      'check.mode': ['instant', 'draft', 'fast', 'deep', 'ready'],
      includeUnchangedTests: [true, false],
      seamDiagnostics: [true, false],
      diagnosticProfile: ['actionable', 'full']
    };
    for (const [key, values] of Object.entries(concrete)) {
      assert.strictEqual(config.inspect(key)?.defaultValue, 'inherit', key);
      assert.deepStrictEqual(properties[`ripr.${key}`].enum, ['inherit', ...values], key);
      for (const value of values) {
        assert.notStrictEqual(value, config.inspect(key)?.defaultValue, `${key}=${String(value)}`);
      }
    }
  });

  test('inherit at the most specific layer leaves the key to ripr.toml', () => {
    const layers = (inspected: Record<string, unknown>) =>
      ({ inspect: () => ({ key: 'ripr.check.mode', defaultValue: 'inherit', ...inspected }) }) as unknown as vscode.WorkspaceConfiguration;
    // The manifest default alone is not a user choice.
    assert.strictEqual(explicitSetting<string>(layers({}), 'check.mode'), undefined);
    // A concrete value equal to ripr's built-in default is still forwarded,
    // so it holds against an opposing ripr.toml.
    assert.strictEqual(explicitSetting<string>(layers({ workspaceValue: 'draft' }), 'check.mode'), 'draft');
    assert.strictEqual(explicitSetting<boolean>(layers({ globalValue: true }), 'seamDiagnostics'), true);
    // A folder that chooses inherit uses ripr.toml even under a broader value.
    assert.strictEqual(
      explicitSetting<string>(layers({ globalValue: 'deep', workspaceFolderValue: 'inherit' }), 'check.mode'),
      undefined
    );
    // A broader inherit does not hide a narrower concrete choice.
    assert.strictEqual(
      explicitSetting<boolean>(layers({ globalValue: 'inherit', workspaceValue: false }), 'seamDiagnostics'),
      false
    );
  });

  test('forwards seam diagnostic settings through LSP initialization options', async () => {
    await withControllerTestContext(
      { checkMode: 'fast', includeUnchangedTests: false, seamDiagnostics: false, diagnosticProfile: 'full' },
      async (context) => {
        await context.controller.start();

        const initializationOptions = context.client.receivedInitializationOptions;
        assert.deepStrictEqual(
          {
            checkMode: initializationOptions?.checkMode,
            includeUnchangedTests: initializationOptions?.includeUnchangedTests,
            seamDiagnostics: initializationOptions?.seamDiagnostics,
            diagnosticProfile: initializationOptions?.diagnosticProfile
          },
          {
            checkMode: 'fast',
            includeUnchangedTests: false,
            seamDiagnostics: false,
            diagnosticProfile: 'full'
          }
        );
      }
    );
  });

  test('leaves unset seam diagnostic settings to ripr.toml', async () => {
    await withControllerTestContext({}, async (context) => {
      await context.controller.start();

      // A key the user never set must stay absent so the server applies
      // ripr.toml [lsp] values; forwarding the manifest default overrode
      // `seam_diagnostics = false` for every 0.10 user who upgraded.
      const initializationOptions = context.client.receivedInitializationOptions ?? {};
      assert.strictEqual(JSON.parse(JSON.stringify(initializationOptions)).seamDiagnostics, undefined);
      assert.strictEqual(JSON.parse(JSON.stringify(initializationOptions)).diagnosticProfile, undefined);
      // The same rule for ripr.toml [analysis] (#15897): a forwarded
      // manifest default overrode `mode` and `include_unchanged_tests`.
      assert.strictEqual(JSON.parse(JSON.stringify(initializationOptions)).checkMode, undefined);
      assert.strictEqual(JSON.parse(JSON.stringify(initializationOptions)).includeUnchangedTests, undefined);
    });
  });

  test('reports a setting sent at initialize that was later unset', async () => {
    const options: ControllerTestOptions = { includeUnchangedTests: false, seamDiagnostics: false };
    await withControllerTestContext(options, async (context) => {
      await context.controller.start();
      assert.strictEqual(context.controller.initializedSettingWasUnset(), false);

      // Changing a value keeps the key in the configuration pull, so the
      // server applies it live.
      options.includeUnchangedTests = true;
      assert.strictEqual(context.controller.initializedSettingWasUnset(), false);

      // Removing it leaves the server on the initialize value until a restart.
      options.includeUnchangedTests = undefined;
      assert.strictEqual(context.controller.initializedSettingWasUnset(), true);
    });

    // A key the session never sent has no initialize value to go stale.
    const unset: ControllerTestOptions = {};
    await withControllerTestContext(unset, async (context) => {
      await context.controller.start();
      unset.seamDiagnostics = false;
      unset.seamDiagnostics = undefined;
      assert.strictEqual(context.controller.initializedSettingWasUnset(), false);
    });
  });

  test('a restart setting sends the stopping client no configuration notification', async () => {
    resetLifecycleCoordinatorForTests();
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      // The library's own `ripr` listener races the restart and reports the
      // failed send as an error popup; the controller sends it instead.
      const options = context.clientOptions() as { synchronize?: { configurationSection?: unknown } };
      assert.strictEqual(options.synchronize?.configurationSection, undefined);

      const change = async (changed: string) => {
        context.client.lifecycle.length = 0;
        await applyConfigurationChange(
          (section) => changed === section || changed.startsWith(`${section}.`),
          context.controller,
          { appendLine: (line) => context.outputLines.push(line) }
        );
        return context.client.lifecycle;
      };
      for (const setting of [
        'ripr.enabled',
        'ripr.server.path',
        'ripr.server.args',
        'ripr.check.mode',
        'ripr.baseRef'
      ]) {
        // One restart, and the notification only to the session it started.
        assert.deepStrictEqual(
          await change(setting),
          ['stop', 'start', 'workspace/didChangeConfiguration'],
          setting
        );
      }
      // Live settings reach the running server without a restart.
      for (const setting of ['ripr.diagnosticProfile', 'ripr.trace']) {
        assert.deepStrictEqual(await change(setting), ['workspace/didChangeConfiguration'], setting);
      }
      assert.deepStrictEqual(await change('editor.fontSize'), []);
    } finally {
      await context.dispose();
      resetLifecycleCoordinatorForTests();
    }
  });

  test('restarts for a removed session setting but not for a changed one', () => {
    const affecting = (...sections: string[]) => (section: string) => sections.includes(section);
    const unset = () => true;
    const stillSet = () => false;
    for (const section of ['ripr.includeUnchangedTests', 'ripr.seamDiagnostics', 'ripr.diagnosticProfile']) {
      assert.strictEqual(configurationChangeRequiresRestart(affecting(section), unset), true, section);
      // A changed value reaches the server through the configuration pull.
      assert.strictEqual(configurationChangeRequiresRestart(affecting(section), stillSet), false, section);
    }
    for (const section of ['ripr.enabled', 'ripr.server', 'ripr.check', 'ripr.baseRef']) {
      assert.strictEqual(configurationChangeRequiresRestart(affecting(section), stillSet), true, section);
    }
    // An unrelated change never restarts, whatever the session state.
    assert.strictEqual(configurationChangeRequiresRestart(affecting('ripr.trace'), unset), false);
    assert.strictEqual(configurationChangeRequiresRestart(affecting('editor.fontSize'), unset), false);
  });

  test('reads check mode and unchanged-test settings only from a settings layer', async () => {
    const manifestDefault = (key: string, defaultValue: unknown) =>
      ({ inspect: () => ({ key, defaultValue }) }) as unknown as vscode.WorkspaceConfiguration;
    assert.strictEqual(explicitSetting<string>(manifestDefault('ripr.check.mode', 'draft'), 'check.mode'), undefined);
    assert.strictEqual(
      explicitSetting<boolean>(manifestDefault('ripr.includeUnchangedTests', true), 'includeUnchangedTests'),
      undefined
    );

    // The real settings read: an unset key is undefined, not the manifest
    // default, so ripr.toml [analysis] applies; a workspace value is
    // forwarded (#15897).
    const uri = workspaceFileUri('src/lib.rs');
    const inspect = () =>
      vscode.workspace.getConfiguration('ripr', uri).inspect<boolean>('includeUnchangedTests');
    const previous = inspect()?.workspaceValue;
    const update = (value: unknown) =>
      vscode.workspace
        .getConfiguration('ripr', uri)
        .update('includeUnchangedTests', value, vscode.ConfigurationTarget.Workspace);
    try {
      await update(undefined);
      assert.strictEqual(inspect()?.defaultValue, 'inherit');
      assert.strictEqual(getConfig(uri).includeUnchangedTests, inspect()?.globalValue);
      await update(false);
      assert.strictEqual(getConfig(uri).includeUnchangedTests, false);

      // The configuration pull as the server receives it: a set value is on
      // the wire, and removing it drops the key instead of sending the
      // manifest default.
      const pulled = () =>
        JSON.parse(JSON.stringify(lspConfigurationForResource(uri.toString()))) as Record<string, unknown>;
      assert.strictEqual(pulled().includeUnchangedTests, false);
      await update(true);
      assert.strictEqual(pulled().includeUnchangedTests, true);
      // Choosing inherit in the Settings editor resets the key; written
      // explicitly, it still sends nothing, so ripr.toml decides (#15930).
      await update('inherit');
      assert.strictEqual(getConfig(uri).includeUnchangedTests, undefined);
      assert.strictEqual('includeUnchangedTests' in pulled(), false);
      await update(undefined);
      assert.strictEqual(pulled().includeUnchangedTests, inspect()?.globalValue);
      assert.strictEqual('includeUnchangedTests' in pulled(), inspect()?.globalValue !== undefined);
      const mode = vscode.workspace.getConfiguration('ripr', uri).inspect<string>('check.mode');
      assert.strictEqual(
        pulled().checkMode,
        mode?.workspaceFolderValue ?? mode?.workspaceValue ?? mode?.globalValue
      );
    } finally {
      await update(previous);
    }
  });

  test('explicitSetting ignores manifest defaults and returns user layers', () => {
    const fakeConfig = (inspected: Record<string, unknown>) =>
      ({ inspect: () => ({ key: 'ripr.seamDiagnostics', ...inspected }) }) as unknown as vscode.WorkspaceConfiguration;

    assert.strictEqual(explicitSetting<boolean>(fakeConfig({ defaultValue: true }), 'seamDiagnostics'), undefined);
    assert.strictEqual(
      explicitSetting<boolean>(fakeConfig({ defaultValue: true, globalValue: false }), 'seamDiagnostics'),
      false
    );
    assert.strictEqual(
      explicitSetting<boolean>(
        fakeConfig({ defaultValue: true, globalValue: true, workspaceValue: false }),
        'seamDiagnostics'
      ),
      false
    );
    assert.strictEqual(
      explicitSetting<boolean>(
        fakeConfig({ defaultValue: true, workspaceValue: false, workspaceFolderValue: true }),
        'seamDiagnostics'
      ),
      true
    );
  });

  test('preserves mixed LSP configuration request ordering', async () => {
    await withControllerTestContext({}, async (context) => {
      await context.controller.start();
      const options = context.clientOptions() as {
        middleware?: {
          workspace?: {
            configuration?: (
              params: { items: Array<{ section?: string; scopeUri?: string }> },
              token: unknown,
              next: (
                params: { items: Array<{ section?: string; scopeUri?: string }> },
                token: unknown
              ) => Promise<unknown[]>
            ) => Promise<unknown[]>;
          };
        };
      };
      const configuration = options.middleware?.workspace?.configuration;
      assert.ok(configuration, 'expected configuration middleware');
      const delegatedSections: string[] = [];
      const result = await configuration(
        {
          items: [
            { section: 'ripr', scopeUri: 'file:///workspace/src/lib.rs' },
            { section: 'other.setting', scopeUri: 'file:///workspace/src/lib.rs' },
            { section: 'ripr', scopeUri: 'file:///workspace/src/pricing.ts' }
          ]
        },
        undefined,
        async (params) => {
          delegatedSections.push(...params.items.map((item) => item.section ?? '<missing>'));
          return params.items.map((item) => `delegated:${item.section ?? '<missing>'}`);
        }
      );

      assert.deepStrictEqual(delegatedSections, ['other.setting']);
      assert.strictEqual((result[1] as string), 'delegated:other.setting');
      assert.strictEqual(typeof (result[0] as Record<string, unknown>).diagnosticProfile, 'string');
      assert.strictEqual(typeof (result[2] as Record<string, unknown>).diagnosticProfile, 'string');
    });
  });

  test('reads startup settings against the selected workspace resource', async () => {
    const workspaceRoot = path.join(path.parse(process.cwd()).root, 'ripr-resource-scope-test');
    await withControllerTestContext({ workspaceRoot }, async (context) => {
      await context.controller.start();

      assert.strictEqual(context.configuredWorkspaceRootState.root, workspaceRoot);
      const resource = context.configResource();
      assert.ok(resource, 'startup config lookup must be resource-scoped');
      assertWorkspacePathEqual(resource.fsPath, workspaceRoot);
    });
  });

  test('real server surfaces seam diagnostic, hover provider, and agent actions', async function (this: Mocha.Context) {
    this.timeout(240000);
    skipUnlessTrustedTestHost(this);
    if (!process.env.RIPR_TEST_SERVER_PATH) {
      this.skip();
    }

    const uri = workspaceFileUri('src/lib.rs');
    const selectedRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
    assert.ok(selectedRoot, 'real-server workspace root must be open');
    const displayRoot = selectedRoot.replace(/\\/g, '/');
    const rootArg = serverShellArg(displayRoot);
    const anchored = (artifact: string) => serverShellArg(`${displayRoot}/${artifact}`);
    const config = vscode.workspace.getConfiguration('ripr', uri);
    const previousProfile = config.get<'actionable' | 'full'>('diagnosticProfile', 'actionable');
    try {
      await updateDiagnosticProfile(config, 'full');
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      const document = await vscode.workspace.openTextDocument(uri);
      assert.strictEqual(document.languageId, 'rust');
      await vscode.window.showTextDocument(document);
      // The suite's activation already owns the initial trusted session. Keep
      // this journey on that session; restart behavior is exercised separately
      // by the lifecycle acceptance below.
      await editAndSaveDocumentThenWaitForAnalysis(document, 60000);
      await vscode.commands.executeCommand('ripr.refreshDiagnostics');

    const diagnostic = await waitForDiagnostic(
      uri,
      (entry) => entry.source === 'ripr' && diagnosticCode(entry) === 'ripr-seam-weakly-gripped',
      60000
    );
    assert.ok(diagnostic.message.includes('Tests only loosely check this'));

    const hoverPosition = new vscode.Position(
      diagnostic.range.start.line,
      diagnostic.range.start.character + 1
    );
    // The save and `ripr.refreshDiagnostics` each start saved-workspace
    // analysis, and the retained seam diagnostic is already published while
    // that analysis runs. The server labels retained evidence as not current
    // and withholds repair actions until the analysis for the saved revision
    // commits (#13680), so wait for current hover evidence before asking for
    // actions (#13783). Reaching it also proves the save's revision converges.
    const hoverText = await waitForHoverText(
      uri,
      hoverPosition,
      (text) =>
        text.includes('**ripr** changed behavior') &&
        text.includes('Tests only loosely check this') &&
        text.includes('Weak / missing evidence:') &&
        !text.includes('ripr retained evidence is not current'),
      60000
    );
    assert.ok(hoverText.includes('**ripr** changed behavior'), hoverText);
    assert.ok(hoverText.includes('Tests only loosely check this'), hoverText);
    assert.ok(hoverText.includes('Weak / missing evidence:'), hoverText);
    assert.ok(!hoverText.includes('ripr retained evidence is not current'), hoverText);

    const actions = await waitForCodeActions(
      uri,
      diagnostic.range,
      (action) => action.title === 'Inspect Test Gap - Copy Context' && commandForAction(action) !== undefined,
      60000
    );
    const contextCommand = assertCommandAction(actions, 'Inspect Test Gap - Copy Context', 'ripr.copyContext');
    const packetCommand = assertCommandAction(
      actions,
      'Agent handoff: copy packet command',
      'ripr.copyAgentPacketCommand',
      'ripr agent packet'
    );
    const briefCommand = assertCommandAction(
      actions,
      'Agent handoff: copy brief command',
      'ripr.copyAgentBriefCommand',
      'ripr agent brief'
    );
    assertCommandAction(
      actions,
      'Before adding the test: copy before-snapshot command',
      'ripr.copyBeforeSnapshotCommand',
      'ripr pilot'
    );
    const afterSnapshotCommand = assertCommandAction(
      actions,
      'Verify after test: copy after-snapshot command',
      'ripr.copyAfterSnapshotCommand',
      'ripr check'
    );
    const verifyCommand = assertCommandAction(
      actions,
      'Verify after test: copy verify command',
      'ripr.copyAgentVerifyCommand',
      'ripr agent verify'
    );
    const receiptCommand = assertCommandAction(
      actions,
      'Review result: copy receipt command',
      'ripr.copyAgentReceiptCommand',
      'ripr agent receipt'
    );
    const assertionCommand = assertCommandAction(
      actions,
      'Write targeted test: copy suggested assertion',
      'ripr.copySuggestedAssertion'
    );
    const relatedTestCommand = assertCommandAction(
      actions,
      'Write targeted test: open best related test',
      'ripr.openRelatedTest'
    );

    await vscode.commands.executeCommand(contextCommand.command, ...(contextCommand.arguments ?? []));
    const contextPacket = await waitForClipboardText((text) =>
      text.includes('"schema_version": "0.5"') && text.includes('"seam_id": "67fc764ba37d77bd"')
    );
    const parsedContextPacket = JSON.parse(contextPacket) as {
      schema_version?: string;
      packets?: Array<{ seam_id?: string }>;
    };
    assert.strictEqual(parsedContextPacket.schema_version, '0.5');
    assert.strictEqual(parsedContextPacket.packets?.[0]?.seam_id, '67fc764ba37d77bd');

    await vscode.commands.executeCommand(packetCommand.command, ...(packetCommand.arguments ?? []));
    const packetText = await waitForClipboardText((text) => text.includes('ripr agent packet'));
    assert.ok(packetText.includes(`ripr agent packet --root ${rootArg} --seam-id 67fc764ba37d77bd`), packetText);
    assert.ok(packetText.endsWith(' --json --out target/ripr/agent/agent-packet.json'), packetText);

    await vscode.commands.executeCommand(briefCommand.command, ...(briefCommand.arguments ?? []));
    const briefText = await waitForClipboardText((text) => text.includes('ripr agent brief'));
    assert.ok(briefText.includes(`ripr agent brief --root ${rootArg} --seam-id 67fc764ba37d77bd`), briefText);
    assert.ok(briefText.endsWith(' --json --out target/ripr/agent/agent-brief.json'), briefText);

    await vscode.commands.executeCommand(afterSnapshotCommand.command, ...(afterSnapshotCommand.arguments ?? []));
    const afterSnapshotText = await waitForClipboardText((text) =>
      text.includes('ripr check') && text.includes('target/ripr/pilot/after.repo-exposure.json')
    );
    // #20524: the pilot's before snapshot records no base, so this one names none.
    assert.ok(afterSnapshotText.includes(`ripr check --root ${rootArg} --mode `), afterSnapshotText);
    assert.ok(afterSnapshotText.includes('--format repo-exposure-json'), afterSnapshotText);
    assert.ok(afterSnapshotText.endsWith(` > ${anchored('target/ripr/pilot/after.repo-exposure.json')}`), afterSnapshotText);

    await vscode.commands.executeCommand(verifyCommand.command, ...(verifyCommand.arguments ?? []));
    const verifyText = await waitForClipboardText((text) => text.includes('ripr agent verify'));
    assert.ok(verifyText.includes(`ripr agent verify --root ${rootArg}`), verifyText);
    assert.ok(verifyText.endsWith(' --json --out target/ripr/agent/agent-verify.json'), verifyText);

    await vscode.commands.executeCommand(receiptCommand.command, ...(receiptCommand.arguments ?? []));
    const receiptText = await waitForClipboardText((text) => text.includes('ripr agent receipt'));
    assert.ok(receiptText.includes(`ripr agent receipt --root ${rootArg}`), receiptText);
    assert.ok(receiptText.includes('--seam-id 67fc764ba37d77bd'), receiptText);
    assert.ok(receiptText.includes('target/ripr/agent/agent-receipt.json'), receiptText);

    await vscode.commands.executeCommand(assertionCommand.command, ...(assertionCommand.arguments ?? []));
    const assertionText = await waitForClipboardText((text) => text.includes('assert_eq!(discounted_total('));
    assert.ok(assertionText.includes('assert_eq!(discounted_total('), assertionText);

    await vscode.commands.executeCommand(relatedTestCommand.command, ...(relatedTestCommand.arguments ?? []));
    const activeEditor = vscode.window.activeTextEditor;
    assert.ok(activeEditor, 'expected related test to open an editor');
    assert.ok(
      activeEditor.document.uri.fsPath.replace(/\\/g, '/').endsWith('/tests/pricing.rs'),
      activeEditor.document.uri.fsPath
    );
      assert.strictEqual(activeEditor.selection.active.line, 3);
    } finally {
      await updateDiagnosticProfile(config, previousProfile);
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
    }
  });

  test('real server invalidates a seam action across deferred save and full refresh', async function (this: Mocha.Context) {
    this.timeout(90000);
    skipUnlessTrustedTestHost(this);
    if (!process.env.RIPR_TEST_SERVER_PATH) {
      this.skip();
    }

    const uri = workspaceFileUri('src/lib.rs');
    const config = vscode.workspace.getConfiguration('ripr', uri);
    const previousProfile = config.get<'actionable' | 'full'>('diagnosticProfile', 'actionable');
    try {
      await updateDiagnosticProfile(config, 'full');
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      const document = await vscode.workspace.openTextDocument(uri);
      await vscode.window.showTextDocument(document);

      await editAndSaveDocumentThenWaitForAnalysis(document, 60000);
      await vscode.commands.executeCommand('ripr.refreshDiagnostics');
      const firstDiagnostic = await waitForDiagnostic(
        uri,
        (entry) => entry.source === 'ripr' && diagnosticCode(entry) === 'ripr-seam-weakly-gripped',
        60000
      );
      const firstActions = await waitForCodeActions(uri, firstDiagnostic.range, (action) =>
        action.title === 'Inspect Test Gap - Copy Context'
      );
      const firstContext = assertCommandAction(
        firstActions,
        'Inspect Test Gap - Copy Context',
        'ripr.copyContext'
      );
      const firstTarget = firstContext.arguments?.[0] as { evidence_identity?: unknown } | undefined;
      assert.ok(firstTarget?.evidence_identity, 'first full-seam action must carry evidence identity');

      await editAndSaveDocumentThenWaitForAnalysis(document, 60000, '\n// stale-action-refresh-sentinel\n');
      await vscode.commands.executeCommand('ripr.refreshDiagnostics');
      const secondDiagnostic = await waitForDiagnostic(
        uri,
        (entry) => entry.source === 'ripr' && diagnosticCode(entry) === 'ripr-seam-weakly-gripped',
        60000
      );
      const secondActions = await waitForCodeActions(uri, secondDiagnostic.range, (action) =>
        action.title === 'Inspect Test Gap - Copy Context'
      );
      const secondContext = assertCommandAction(
        secondActions,
        'Inspect Test Gap - Copy Context',
        'ripr.copyContext'
      );
      const secondTarget = secondContext.arguments?.[0] as { evidence_identity?: unknown } | undefined;
      assert.ok(secondTarget?.evidence_identity, 'second full-seam action must carry evidence identity');
      assert.notDeepStrictEqual(
        secondTarget.evidence_identity,
        firstTarget.evidence_identity,
        'a second full refresh must publish a new evidence identity'
      );

      await writeClipboardText('stale-seam-action-sentinel');
      await vscode.commands.executeCommand(firstContext.command, ...(firstContext.arguments ?? []));
      const stalePacketText = await waitForClipboardText((text) => text.includes('"status": "stale"'));
      const stalePacket = JSON.parse(stalePacketText) as {
        status?: string;
        recovery_command?: string;
        recovery_route?: string;
      };
      assert.strictEqual(stalePacket.status, 'stale');
      assert.strictEqual(stalePacket.recovery_command, 'ripr.refresh');
      assert.strictEqual(stalePacket.recovery_route, 'ripr.refresh');

      await vscode.commands.executeCommand(secondContext.command, ...(secondContext.arguments ?? []));
      const currentPacket = JSON.parse(await waitForClipboardText((text) => text.includes('"seam_id"'))) as {
        status?: string;
        packets?: Array<{ seam_id?: string }>;
      };
      assert.notStrictEqual(currentPacket.status, 'stale');
      assert.strictEqual(currentPacket.packets?.[0]?.seam_id, '67fc764ba37d77bd');
    } finally {
      await updateDiagnosticProfile(config, previousProfile);
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
    }
  });

  test('real server reapplies diagnostic profile after runtime configuration changes', async function (this: Mocha.Context) {
    this.timeout(300000);
    skipUnlessTrustedTestHost(this);
    if (!process.env.RIPR_TEST_SERVER_PATH) {
      this.skip();
    }

    const uri = workspaceFileUri('src/lib.rs');
    const config = vscode.workspace.getConfiguration('ripr', uri);
    const transitionTimeoutMs = 120000;
    const previousProfile = config.get<'actionable' | 'full'>('diagnosticProfile', 'actionable');
    try {
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      const document = await vscode.workspace.openTextDocument(uri);
      await vscode.window.showTextDocument(document);
      await editAndSaveDocumentThenWaitForAnalysis(document, 60000);
      await vscode.commands.executeCommand('ripr.refreshDiagnostics');
      await waitForDiagnostic(
        uri,
        (entry) => entry.source === 'ripr' && diagnosticCode(entry) === 'weakly_exposed',
        transitionTimeoutMs
      );

      await updateDiagnosticProfile(config, 'actionable');
      await vscode.commands.executeCommand('ripr.refreshDiagnostics');
      await waitForDiagnostic(
        uri,
        (entry) => entry.source === 'ripr' && diagnosticCode(entry) === 'weakly_exposed',
        transitionTimeoutMs
      );

      await updateDiagnosticProfile(config, 'full');
      await vscode.commands.executeCommand('ripr.refreshDiagnostics');
      await waitForDiagnostic(
        uri,
        (entry) => entry.source === 'ripr' && diagnosticCode(entry) === 'ripr-seam-weakly-gripped',
        transitionTimeoutMs
      );

      await updateDiagnosticProfile(config, 'actionable');
      await vscode.commands.executeCommand('ripr.refreshDiagnostics');
      await waitForDiagnosticAbsence(
        uri,
        (entry) => entry.source === 'ripr' && diagnosticCode(entry) === 'ripr-seam-weakly-gripped',
        transitionTimeoutMs
      );

      await updateDiagnosticProfile(config, 'full');
      await vscode.commands.executeCommand('ripr.refreshDiagnostics');
      await waitForDiagnostic(
        uri,
        (entry) => entry.source === 'ripr' && diagnosticCode(entry) === 'ripr-seam-weakly-gripped',
        transitionTimeoutMs
      );
    } finally {
      await updateDiagnosticProfile(config, previousProfile);
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
    }
  });

  test('real server rejects an invalid setting through the activated client and clears it on correction (#9917)', async function (this: Mocha.Context) {
    this.timeout(180000);
    skipUnlessTrustedTestHost(this);
    if (!process.env.RIPR_TEST_SERVER_PATH) {
      this.skip();
    }

    // Observe the activated controller (real LanguageClient, real server, real
    // status model) without supplying a runtime, client or status producer.
    const extension = vscode.extensions.getExtension('EffortlessMetrics.ripr');
    assert.ok(extension, 'extension should be present');
    await extension.activate();
    const clientModule = requireActivatedExtensionModule(extension.extensionPath, 'out/src/client') as typeof import('../../src/client');
    const prototype = clientModule.RiprClientController.prototype;
    const originalShowStatus = prototype.showStatus;
    let observed: { status: { kind: string; summary?: string; detail?: string; nextStep?: string } } | undefined;
    prototype.showStatus = function (this: unknown) {
      observed = this as typeof observed;
      return Reflect.apply(originalShowStatus, this, []);
    };
    try {
      await vscode.commands.executeCommand('ripr.showStatus');
    } finally {
      prototype.showStatus = originalShowStatus;
    }
    assert.ok(observed && typeof observed.status.kind === 'string', 'failed to observe the activated controller');
    const controller = observed as unknown as {
      status: { kind: string; summary?: string; detail?: string; nextStep?: string };
      client?: { isRunning(): boolean };
      statusBar?: { text: string; tooltip?: unknown; backgroundColor?: unknown; color?: unknown };
      handleAnalysisStatus(params: unknown): void;
    };
    assert.ok(controller.statusBar, 'the activated controller owns the real status item');
    const statusItem = controller.statusBar;
    const startedClient = controller.client;
    if (!startedClient || !startedClient.isRunning()) {
      throw new Error('a real client must be running before the journey');
    }

    // Pass-through observation of the real `ripr/analysisStatus` frames: the
    // wrapper records each frame and then runs the production handler.
    interface PullFrame { state?: string; pull?: string; failureKind?: string }
    const frames: PullFrame[] = [];
    const originalHandle = controller.handleAnalysisStatus;
    controller.handleAnalysisStatus = function (this: unknown, params: unknown) {
      const frame = (params ?? {}) as {
        state?: string;
        input_authority?: { configuration_pull?: { state?: string; failure?: { kind?: string } | null } };
      };
      frames.push({
        state: frame.state,
        pull: frame.input_authority?.configuration_pull?.state,
        failureKind: frame.input_authority?.configuration_pull?.failure?.kind
      });
      return Reflect.apply(originalHandle, this, [params]);
    };

    const isRejection = () => controller.status.kind === 'analysisFailed'
      && (controller.status.summary ?? '').includes('rejected your latest settings');
    const itemText = () => `${statusItem.text}\n${String(statusItem.tooltip ?? '')}`;
    const colorIds = () => `bg=${(statusItem.backgroundColor as { id?: string } | undefined)?.id} fg=${(statusItem.color as { id?: string } | undefined)?.id}`;
    const describe = () => `status=${JSON.stringify(controller.status)} colors=${colorIds()} item=${JSON.stringify(itemText())} frames=${JSON.stringify(frames.slice(-8))}`;
    const waitUntil = async (predicate: () => boolean, label: string, timeoutMs = 60000): Promise<void> => {
      const deadline = Date.now() + timeoutMs;
      while (!predicate()) {
        assert.ok(Date.now() < deadline, `timed out: ${label}; ${describe()}`);
        await sleep(50);
      }
    };
    // A decided pull of the given kind that arrived after `since`.
    const pullAfter = (since: number, pull: string, failureKind?: string) =>
      frames.slice(since).some((frame) => frame.pull === pull
        && (failureKind === undefined || frame.failureKind === failureKind));

    const uri = workspaceFileUri('src/lib.rs');
    const config = vscode.workspace.getConfiguration('ripr', uri);
    const previous = config.inspect<boolean>('includeUnchangedTests')?.workspaceValue;
    const update = (value: unknown) =>
      config.update('includeUnchangedTests', value, vscode.ConfigurationTarget.Workspace);
    // Always a real change from whatever the workspace held, so every update
    // emits a configuration event and a pull.
    const accepted = previous === false ? true : false;
    try {
      // An accepted non-default value, established by a real applied pull, so
      // correction returns to a previously effective value.
      let mark = frames.length;
      await update(accepted);
      await waitUntil(() => pullAfter(mark, 'applied'), 'baseline pull applied');
      assert.ok(!isRejection(), `baseline shows no rejection: ${describe()}`);

      mark = frames.length;
      await update('not-a-boolean');
      await waitUntil(() => pullAfter(mark, 'failed', 'config_pull_invalid') && isRejection(),
        'invalid type is rejected and shown');
      assert.ok(/includeUnchangedTests|include_unchanged_tests/i.test(controller.status.detail ?? ''),
        `rejection names the offending setting: ${describe()}`);
      assert.ok(!/default settings/i.test(controller.status.detail ?? ''), 'no default-settings claim');
      assert.ok((controller.status.nextStep ?? '').includes('Restart Server'), 'names a recovery action');
      assert.ok(statusItem.text.includes('failed'), `the real item shows the failure: ${describe()}`);
      assert.strictEqual((statusItem.backgroundColor as { id?: string } | undefined)?.id, 'statusBarItem.errorBackground', 'the real item carries the error background');
      assert.strictEqual((statusItem.color as { id?: string } | undefined)?.id, 'statusBarItem.errorForeground', 'the real item carries the error foreground');

      // A second, decided rejection stays visible.
      mark = frames.length;
      await update(7);
      await waitUntil(() => pullAfter(mark, 'failed', 'config_pull_invalid'), 'second invalid pull decided');
      assert.ok(isRejection(), `re-rejection stays visible: ${describe()}`);

      // Restoring the previously accepted value is a new applied pull that
      // clears the item with the same client, and no restart, save or refresh.
      mark = frames.length;
      await update(accepted);
      await waitUntil(() => pullAfter(mark, 'applied'), 'correction pull applied');
      await waitUntil(() => !isRejection(), 'rejection cleared after the applied pull');
      assert.strictEqual(controller.client, startedClient, 'correction must not replace the client');
      assert.ok(startedClient.isRunning(), 'the same client keeps running');
      assert.ok(!['serverFailed', 'noWorkspace', 'serverUnavailable', 'analysisFailed'].includes(controller.status.kind),
        `recovery is a healthy status, not an unrelated failure: ${describe()}`);
      assert.ok(!/includeUnchangedTests/i.test(itemText()), `the real item dropped the rejection: ${describe()}`);
      assert.ok(!statusItem.text.includes('failed'), `the real item text is no longer failed: ${describe()}`);
      const recoveredBackground = (statusItem.backgroundColor as { id?: string } | undefined)?.id;
      assert.notStrictEqual(recoveredBackground, 'statusBarItem.errorBackground',
        `the error background is cleared (a legitimate warning state may remain): ${describe()}`);
      const recoveredForeground = (statusItem.color as { id?: string } | undefined)?.id;
      assert.notStrictEqual(recoveredForeground, 'statusBarItem.errorForeground',
        `the error foreground is cleared (a legitimate warning pair may remain): ${describe()}`);
    } finally {
      controller.handleAnalysisStatus = originalHandle;
      await config.update('includeUnchangedTests', previous, vscode.ConfigurationTarget.Workspace);
      await sleep(500);
    }
  });

  test('real server surfaces preview gap diagnostic, hover, status, and bounded actions', async function (this: Mocha.Context) {
    this.timeout(75000);
    skipUnlessTrustedTestHost(this);
    if (!process.env.RIPR_TEST_SERVER_PATH) {
      this.skip();
    }

    const uri = workspaceFileUri('src/pricing.ts');
    const config = vscode.workspace.getConfiguration('ripr', uri);
    const previousProfile = config.get<'actionable' | 'full'>('diagnosticProfile', 'actionable');
    try {
      await cleanupEditorGapSmokeFiles();
      await writeEditorGapSmokeFiles();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      const document = await vscode.workspace.openTextDocument(uri);
      assert.strictEqual(document.languageId, 'typescript');
      await vscode.window.showTextDocument(document);
      // Preview diagnostics are intentionally exposed on the actionable
      // profile. Apply it after the resource is open so the next
      // workspace/configuration pull is scoped to this TypeScript URI.
      await updateDiagnosticProfile(config, 'actionable');
      // Keep the preview journey on the same host/session as the trusted Rust
      // journey so state leakage remains observable across the sequence.
      await editAndSaveDocumentThenWaitForAnalysis(document, 60000);
      // The server withholds a ledger whose source_subject does not match the
      // files on disk (#4544), so stamp it after the save changed pricing.ts.
      await writeEditorGapSmokeLedger();
      await vscode.commands.executeCommand('ripr.refreshDiagnostics');
      await vscode.commands.executeCommand('ripr.showStatus');

      const diagnostic = await waitForDiagnostic(
        uri,
        (entry) => entry.source === 'ripr' && diagnosticCode(entry) === 'ripr-gap-MissingBoundaryAssertion',
        60000
      );
      assert.ok(diagnostic.message.includes('Preview language: advisory'), diagnostic.message);

      const hoverPosition = new vscode.Position(
        diagnostic.range.start.line,
        diagnostic.range.start.character + 1
      );
      const hoverText = await waitForHoverText(uri, hoverPosition, (text) =>
        text.includes('**ripr** test gap') &&
        text.includes('- Language: `typescript`') &&
        text.includes('- Status: `preview`') &&
        text.includes('Static limit: missing_import_graph') &&
        text.includes('Action: advisory only') &&
        text.includes('## Repair route')
      );
      assert.ok(
        hoverText.indexOf('Static limit: missing_import_graph') < hoverText.indexOf('Action: advisory only'),
        hoverText
      );
      assert.ok(
        hoverText.indexOf('Static limit: missing_import_graph') < hoverText.indexOf('## Repair route'),
        hoverText
      );

      const actions = await waitForCodeActions(
        uri,
        diagnostic.range,
        (action) => action.title === 'Inspect gap: copy static-limit note',
        10000
      );
      const staticLimitCommand = assertCommandAction(
        actions,
        'Inspect gap: copy static-limit note',
        'ripr.copyContext'
      );

      await vscode.commands.executeCommand(staticLimitCommand.command, ...(staticLimitCommand.arguments ?? []));
      const staticLimitText = await waitForClipboardText((text) =>
        text.includes('Static limit: missing_import_graph')
      );
      assert.ok(staticLimitText.includes('Static limit: missing_import_graph'), staticLimitText);
    } finally {
      await cleanupEditorGapSmokeFiles();
      await updateDiagnosticProfile(config, previousProfile);
      await vscode.commands.executeCommand('ripr.restartServer');
    }
  });

  test('restartServer command is callable', async () => {
    // The command will fail because no ripr server is available in the
    // test environment, but it should not crash the extension.
    try {
      await vscode.commands.executeCommand('ripr.restartServer');
    } catch {
      // Expected: server resolution fails in test environment.
    }
  });

  test('refreshDiagnostics forwards to the server refresh command', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      await context.controller.refreshDiagnostics();

      assert.deepStrictEqual(context.client.requests, [{
        method: 'workspace/executeCommand',
        params: {
          command: 'ripr.refresh',
          arguments: []
        }
      }]);
    } finally {
      await context.dispose();
    }
  });

  test('refreshDiagnostics reports when no server is running', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.refreshDiagnostics();

      assert.deepStrictEqual(context.client.requests, []);
      assert.ok(context.infoMessages.at(-1)?.includes('requires a running server'));
    } finally {
      await context.dispose();
    }
  });

  test('refreshDiagnostics acknowledges immediately while analysis is running', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        kind: 'analysis_status',
        state: 'running',
        attempt_id: '9'
      });

      await context.controller.refreshDiagnostics();

      assert.ok(
        context.infoMessages.some((message) => message.includes('queued')),
        `expected a queued acknowledgement, got: ${context.infoMessages.join(' | ')}`
      );
      assert.deepStrictEqual(context.client.requests, [{
        method: 'workspace/executeCommand',
        params: {
          command: 'ripr.refresh',
          arguments: []
        }
      }]);
    } finally {
      await context.dispose();
    }
  });

  test('refreshDiagnostics stays quiet when no analysis is in flight', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      await context.controller.refreshDiagnostics();

      assert.deepStrictEqual(context.infoMessages, []);
      assert.deepStrictEqual(context.client.requests, [{
        method: 'workspace/executeCommand',
        params: {
          command: 'ripr.refresh',
          arguments: []
        }
      }]);
    } finally {
      await context.dispose();
    }
  });

  test('copyContext with no active editor completes', async () => {
    await vscode.commands.executeCommand('workbench.action.closeAllEditors');
    // Should resolve without throwing even when no editor is open.
    await vscode.commands.executeCommand('ripr.copyContext');
  });

  test('copyContext accepts target with finding_id', async () => {
    const target = {
      uri: 'file:///workspace/src/lib.rs',
      line: 1,
      finding_id: 'probe:test:1:predicate',
      probe_id: 'probe:test:1:predicate',
    };
    // Should not throw when given a structured target.
    try {
      await vscode.commands.executeCommand('ripr.copyContext', target);
    } catch {
      // Expected: server resolution fails in test environment.
    }
  });

  test('copyContext with seam_id asks LSP before CLI fallback', async () => {
    const context = createControllerTestContext({ lspResult: { seam_packets: [{ seam_id: 'abc123' }] } });
    try {
      await context.controller.start();
      await context.controller.copyContext({
        uri: workspaceFileUri('src/lib.rs').toString(),
        line: 7,
        seam_id: 'abc123',
        seam_kind: 'predicate_boundary'
      });

      assert.strictEqual(context.client.requests.length, 1);
      assert.strictEqual(context.client.requests[0].method, 'workspace/executeCommand');
      assert.deepStrictEqual(context.client.requests[0].params, {
        command: 'ripr.collectContext',
        arguments: [{
          finding_id: undefined,
          probe_id: undefined,
          seam_id: 'abc123',
          seam_kind: 'predicate_boundary',
          uri: workspaceFileUri('src/lib.rs').toString(),
          line: 7,
        }]
      });
      assert.strictEqual(context.runRiprCalls.length, 0);
      assert.deepStrictEqual(JSON.parse(context.clipboardWrites[0]), {
        seam_packets: [{ seam_id: 'abc123' }]
      });
    } finally {
      await context.dispose();
    }
  });

  test('copyContext copies static-limit notes without LSP fallback for active workspace file', async () => {
    const relativePath = 'src/static-limit-note.rs';
    const uri = workspaceFileUri(relativePath);
    const context = createControllerTestContext({});
    try {
      await writeWorkspaceFile(relativePath, 'pub fn static_limit_note_target() {}\n');
      const document = await vscode.workspace.openTextDocument(uri);
      await vscode.window.showTextDocument(document);
      await context.controller.start();
      await context.controller.copyContext({
        label: 'static_limit_note',
        note: 'Static limit: missing_import_graph\nBoundary: static evidence only; advisory action.'
      });

      assert.deepStrictEqual(context.client.requests, []);
      assert.strictEqual(
        context.clipboardWrites[0],
        'Static limit: missing_import_graph\nBoundary: static evidence only; advisory action.'
      );
    } finally {
      await context.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  });

  test('copyContext copies TypeScript repair instructions without LSP fallback', async () => {
    const relativePath = 'src/typescript-repair-instructions.ts';
    const uri = workspaceFileUri(relativePath);
    const context = createControllerTestContext({});
    try {
      await writeWorkspaceFile(relativePath, 'export const repairTarget = 1;\n');
      const document = await vscode.workspace.openTextDocument(uri);
      await vscode.window.showTextDocument(document);
      await context.controller.start();
      await context.controller.copyContext({
        label: 'typescript_repair_packet',
        finding_id: 'probe:src_price.ts:typescript_preview:580eed06',
        packet: '# ripr TypeScript repair instructions (preview, advisory)\nVerify: npx vitest run'
      });

      // The finding id must not send this down the context-packet route.
      assert.deepStrictEqual(context.client.requests, []);
      assert.deepStrictEqual(context.clipboardWrites, [
        '# ripr TypeScript repair instructions (preview, advisory)\nVerify: npx vitest run'
      ]);
    } finally {
      await context.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  });

  test('copyContext copies Python repair instructions without LSP fallback', async () => {
    const relativePath = 'src/python_repair_instructions.py';
    const uri = workspaceFileUri(relativePath);
    const context = createControllerTestContext({});
    try {
      await writeWorkspaceFile(relativePath, 'REPAIR_TARGET = 1\n');
      const document = await vscode.workspace.openTextDocument(uri);
      await vscode.window.showTextDocument(document);
      await context.controller.start();
      await context.controller.copyContext({
        label: 'python_repair_instructions',
        finding_id: 'probe:pricing_core.py:python_preview:6fe72eca',
        packet: '# ripr Python repair instructions (preview, advisory)\nVerify: python -m pytest tests/test_core.py'
      });

      // The finding id must not send this down the context-packet route.
      assert.deepStrictEqual(context.client.requests, []);
      assert.deepStrictEqual(context.clipboardWrites, [
        '# ripr Python repair instructions (preview, advisory)\nVerify: python -m pytest tests/test_core.py'
      ]);
    } finally {
      await context.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  });

  test('copyContext never copies an empty static-limit note and says so', async () => {
    // copyContext refuses with a repair-actions message unless an active
    // workspace file exists, so open one like the neighbouring copy tests do.
    const relativePath = 'src/empty-static-limit-note.rs';
    const uri = workspaceFileUri(relativePath);
    const context = createControllerTestContext({});
    try {
      await writeWorkspaceFile(relativePath, 'pub fn empty_static_limit_note_target() {}\n');
      const document = await vscode.workspace.openTextDocument(uri);
      await vscode.window.showTextDocument(document);
      await context.controller.start();
      await context.controller.copyContext({ label: 'static_limit_note', note: '  \n ' });

      assert.deepStrictEqual(context.clipboardWrites, []);
      assert.deepStrictEqual(context.client.requests, []);
      assert.ok(
        context.infoMessages.at(-1)?.includes('No ripr static-limit note is available'),
        `expected the empty-note message, got: ${context.infoMessages.join(' | ')}`
      );
    } finally {
      await context.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  });

  test('copyContext copies first repair packets without LSP fallback for active workspace file', async () => {
    const relativePath = 'src/first-repair-packet.rs';
    const uri = workspaceFileUri(relativePath);
    const context = createControllerTestContext({});
    const packet = [
      'RIPR first repair packet',
      '',
      'Gap identity: gap:rust:pricing',
      'Language: rust',
      'Suggested action:',
      '- Add one focused assertion.',
      'Verify command:',
      'ripr agent verify --root . --json',
      'Receipt command:',
      'ripr agent receipt --root . --json',
      'Limits and non-claims:',
      '- Static editor evidence only.'
    ].join('\n');
    try {
      await writeWorkspaceFile(relativePath, 'pub fn first_repair_packet_target() {}\n');
      const document = await vscode.workspace.openTextDocument(uri);
      await vscode.window.showTextDocument(document);
      await context.controller.start();
      await context.controller.copyContext({
        label: 'first_repair_packet',
        packet
      });

      assert.deepStrictEqual(context.client.requests, []);
      assert.strictEqual(context.clipboardWrites[0], packet);
      assert.ok(context.infoMessages.at(-1)?.includes('first repair packet'));
    } finally {
      await context.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  });

  test('copyContext copies gap repair packets without LSP fallback for active workspace file', async () => {
    const relativePath = 'src/gap-repair-packet.rs';
    const uri = workspaceFileUri(relativePath);
    const context = createControllerTestContext({});
    const packet = 'RIPR gap repair packet\n\nGap identity: gap:rust:pricing';
    try {
      await writeWorkspaceFile(relativePath, 'pub fn gap_repair_packet_target() {}\n');
      const document = await vscode.workspace.openTextDocument(uri);
      await vscode.window.showTextDocument(document);
      await context.controller.start();
      await context.controller.copyContext({
        label: 'gap_repair_packet',
        packet
      });

      assert.deepStrictEqual(context.client.requests, []);
      assert.strictEqual(context.clipboardWrites[0], packet);
      assert.ok(context.infoMessages.at(-1)?.includes('gap repair packet'));
    } finally {
      await context.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  });

  test('copyContext copies repair cards without LSP fallback for active workspace file', async () => {
    const relativePath = 'src/repair-card.rs';
    const uri = workspaceFileUri(relativePath);
    const context = createControllerTestContext({});
    const packet = JSON.stringify({
      schema_version: 'ripr-repair-card-v1',
      repair_card_id: 'card-digest',
      subject: { seam_id: 'seam:rust:pricing' }
    });
    try {
      await writeWorkspaceFile(relativePath, 'pub fn repair_card_target() {}\n');
      const document = await vscode.workspace.openTextDocument(uri);
      await vscode.window.showTextDocument(document);
      await context.controller.start();
      await context.controller.copyContext({
        label: 'repair_card',
        packet
      });

      assert.deepStrictEqual(context.client.requests, []);
      assert.strictEqual(context.clipboardWrites[0], packet);
      assert.ok(context.infoMessages.at(-1)?.includes('repair card'));
    } finally {
      await context.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  });

  test('direct repair commands fail closed without active file or target URI', async () => {
    const context = createControllerTestContext({});
    try {
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await context.controller.start();

      await context.controller.copyContext({
        label: 'first_repair_packet',
        packet: 'RIPR first repair packet'
      });
      await context.controller.copyContext({
        label: 'static_limit_note',
        note: 'Static limit: missing_import_graph'
      });
      await context.controller.copyAgentLoopCommand(
        agentLoopCommandTarget(
          'gap_verify',
          'ripr agent verify --root . --json'
        )
      );

      assert.deepStrictEqual(context.clipboardWrites, []);
      assert.deepStrictEqual(context.client.requests, []);
      assert.strictEqual(context.runRiprCalls.length, 0);
      assert.strictEqual(context.infoMessages.length, 3);
      for (const message of context.infoMessages) {
        assertRepairTargetBlocker(message);
      }
    } finally {
      await context.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
    }
  });

  test('root-scoped repair commands reject active files outside selected root', async () => {
    const folder = vscode.workspace.workspaceFolders?.[0];
    assert.ok(folder, 'test workspace should be open');
    const selectedRoot = path.resolve('selected workspace root');
    const relativePath = 'src/root-mismatch.rs';
    const uri = workspaceFileUri(relativePath);
    const context = createControllerTestContext({
      workspaceRootState: {
        kind: 'selectedRoot',
        root: selectedRoot,
        roots: [selectedRoot, folder.uri.fsPath],
        detail: 'test selected root'
      }
    });

    try {
      await writeWorkspaceFile(relativePath, 'pub fn root_mismatch() {}\n');
      const document = await vscode.workspace.openTextDocument(uri);
      await vscode.window.showTextDocument(document);
      await context.controller.start();

      await context.controller.copyContext({
        label: 'first_repair_packet',
        packet: 'RIPR first repair packet'
      });
      await context.controller.copyContext({
        label: 'static_limit_note',
        note: 'Static limit: missing_import_graph'
      });
      await context.controller.copyContext({
        uri: uri.toString(),
        line: 1,
        seam_id: 'abc123'
      });
      await context.controller.copyAgentLoopCommand(
        agentLoopCommandTarget(
          'gap_verify',
          'ripr agent verify --root . --json'
        )
      );
      await context.controller.openRelatedTest({
        uri: uri.toString(),
        line: 1,
        test_name: 'root_mismatch'
      });

      assert.deepStrictEqual(context.clipboardWrites, []);
      assert.strictEqual(context.client.requests.length, 0);
      assert.strictEqual(context.runRiprCalls.length, 0);
      assert.ok(context.infoMessages.length >= 5);
      for (const message of context.infoMessages.slice(-5)) {
        assert.ok(message.includes('different workspace root'), message);
      }
    } finally {
      await context.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  });

  test('startCurrentRepair executes the nearest existing repair action', async function (this: Mocha.Context) {
    skipUnlessTrustedTestHost(this);
    const relativePath = 'src/start-current-repair.rs';
    const uri = workspaceFileUri(relativePath);
    const collection = vscode.languages.createDiagnosticCollection('ripr-start-current-repair');
    let provider: vscode.Disposable | undefined;
    try {
      await writeWorkspaceFile(relativePath, [
        'pub fn far() {}',
        '',
        'pub fn filler_one() {}',
        'pub fn filler_two() {}',
        '',
        'pub fn near() {}',
        ''
      ].join('\n'));
      const document = await vscode.workspace.openTextDocument(uri);
      const editor = await vscode.window.showTextDocument(document);
      editor.selection = new vscode.Selection(new vscode.Position(5, 2), new vscode.Position(5, 2));

      const far = new vscode.Diagnostic(
        new vscode.Range(new vscode.Position(0, 0), new vscode.Position(0, 12)),
        'far ripr gap',
        vscode.DiagnosticSeverity.Warning
      );
      far.source = 'ripr';
      far.code = 'ripr-gap-MissingBoundaryAssertion';
      const near = new vscode.Diagnostic(
        new vscode.Range(new vscode.Position(5, 0), new vscode.Position(5, 13)),
        'near ripr gap',
        vscode.DiagnosticSeverity.Warning
      );
      near.source = 'ripr';
      near.code = 'ripr-gap-MissingBoundaryAssertion';
      collection.set(uri, [far, near]);

      provider = vscode.languages.registerCodeActionsProvider(
        { language: 'rust', scheme: 'file' },
        {
          provideCodeActions(_document, range) {
            const packet = range.start.line === 5
              ? 'nearest repair packet'
              : 'far repair packet';
            const action = new vscode.CodeAction('Copy repair instructions for an AI agent', vscode.CodeActionKind.QuickFix);
            action.command = {
              title: 'Copy repair instructions for an AI agent',
              command: 'ripr.copyContext',
              arguments: [{
                label: 'first_repair_packet',
                packet
              }]
            };
            return [action];
          }
        }
      );

      await writeClipboardText('start-current-repair-sentinel');
      await waitForCodeAction(uri, near.range, (action) => action.title === 'Copy repair instructions for an AI agent');
      await vscode.commands.executeCommand('ripr.startCurrentRepair');

      const copied = await waitForClipboardText((text) => text === 'nearest repair packet');
      assert.notStrictEqual(copied, 'start-current-repair-sentinel');
      assert.strictEqual(copied, 'nearest repair packet');
    } finally {
      provider?.dispose();
      collection.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  });

  for (const baselineAmbiguous of [false, true]) {
    test(`startCurrentRepair ${baselineAmbiguous ? 'preserves ambiguous baseline recovery without opening a test (#13131)' : 'runs shared agent repair before for a validated seam handoff'}`, async function (this: Mocha.Context) {
      skipUnlessTrustedTestHost(this);
      const seamId = '67fc764ba37d77bd';
      const attemptId = 'repair-attempt-0123456789abcdef01234567';
      const selectedRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
      assert.ok(selectedRoot, 'test workspace root must be open');
      const rootArg = serverShellArg(selectedRoot.replace(/\\/g, '/'));
      const beforeStdout = JSON.stringify({
        schema_version: '0.5',
        packets: [
          {
            seam_id: seamId,
            allowed_edit_surface: ['tests/pricing.rs'],
            must_not_change: ['Do not edit production code.'],
            missing_discriminators: [{ value: 'discount_threshold (equality boundary)' }],
            nearest_strong_test_to_imitate: {
              file: 'tests/pricing.rs',
              line: 4,
              name: 'below_threshold_has_no_discount',
            },
          },
        ],
        repair_attempt: {
          attempt_id: attemptId,
          manifest_path: `target/ripr/repair-attempts/${attemptId}/attempt.json`,
          next_command: `ripr agent repair --root ${rootArg} --attempt ${attemptId} --phase after`,
          packet_path: 'target/ripr/workflow/agent-packet.json',
          ...(baselineAmbiguous ? { baseline_ambiguous: true } : {}),
        },
      });
      const statusStdout = JSON.stringify({
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'agent_attempt_status',
        root: '.',
        store: {
          locator: 'target/ripr/repair-attempts',
          location_class: 'default_repository',
          currentness: 'present',
        },
        attempt: {
          attempt_id: attemptId,
          seam_id: seamId,
          manifest: `target/ripr/repair-attempts/${attemptId}/attempt.json`,
          state: 'awaiting_edit',
          status_class: 'awaiting_edit',
          head_current: true,
          currentness: 'current',
          evidence_head: '1a2b3c4d5e6f7890abcdef1234567890abcdef12',
          unreadable_reason: null,
          receipt: null,
          last_after_refusal: null,
          diverged_recovery: null,
        },
        next_action: {
          step: 'repair_attempt_after',
          artifact: `target/ripr/repair-attempts/${attemptId}/attempt.json`,
          reason: 'awaiting edit',
          command: `ripr agent repair --root ${rootArg} --attempt ${attemptId} --phase after`,
        },
        test_run: null,
        claim_boundary: [],
        limitations: [],
        non_claims: [],
      });
      const attemptStatus = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 98);
      let previousAttemptHidden = false;
      const hideAttemptStatus = attemptStatus.hide.bind(attemptStatus);
      attemptStatus.hide = () => {
        previousAttemptHidden = true;
        hideAttemptStatus();
      };
      const context = createControllerTestContext({
        attemptStatusBar: attemptStatus,
        runRiprHandler: (args) => {
          if (args[0] === 'agent' && args[1] === 'status' && !args.includes('--attempt')) {
            return JSON.stringify({ schema_version: '0.1', repair_attempts: [] });
          }
          if (args[0] === 'agent' && args[1] === 'repair') {
            return beforeStdout;
          }
          if (args.includes('--attempt')) {
            return statusStdout;
          }
          return '{}';
        },
      });
      const relatedTarget = {
        uri: workspaceFileUri('tests/pricing.rs').toString(),
        line: 4,
        test_name: 'below_threshold_has_no_discount',
      };
      const openedRelatedTests: unknown[] = [];
      context.controller.openRelatedTest = async (target) => {
        openedRelatedTests.push(target);
        return true;
      };
      const relativePath = 'src/start-shared-repair.rs';
      const uri = workspaceFileUri(relativePath);
      const collection = vscode.languages.createDiagnosticCollection('ripr-start-shared-repair');
      let provider: vscode.Disposable | undefined;
      try {
        await writeWorkspaceFile(relativePath, 'pub fn near() {}\n');
        const document = await vscode.workspace.openTextDocument(uri);
        const editor = await vscode.window.showTextDocument(document);
        editor.selection = new vscode.Selection(new vscode.Position(0, 2), new vscode.Position(0, 2));
        const diagnostic = new vscode.Diagnostic(
          new vscode.Range(new vscode.Position(0, 0), new vscode.Position(0, 12)),
          'near ripr gap',
          vscode.DiagnosticSeverity.Warning
        );
        diagnostic.source = 'ripr';
        diagnostic.code = 'ripr-gap-MissingBoundaryAssertion';
        collection.set(uri, [diagnostic]);

        provider = vscode.languages.registerCodeActionsProvider(
          { language: 'rust', scheme: 'file' },
          {
            provideCodeActions(_document, range) {
              const repairCommand = `ripr agent repair --root ${rootArg} --seam-id ${seamId} --phase before`;
              const action = new vscode.CodeAction('Start repair: copy repair command', vscode.CodeActionKind.QuickFix);
              action.command = {
                title: 'Start repair: copy repair command',
                command: 'ripr.copyAgentRepairCommand',
                arguments: [
                  agentLoopCommandTarget('agent_repair', repairCommand, 'target/ripr/repair-attempts', { seamId }),
                ],
              };
              const relatedAction = new vscode.CodeAction('Open related test', vscode.CodeActionKind.QuickFix);
              relatedAction.command = {
                title: 'Open related test',
                command: 'ripr.openRelatedTest',
                arguments: [relatedTarget],
              };
              return [action, relatedAction];
            },
          }
        );

        await context.controller.start();
        attemptStatus.text = '$(edit) ripr: attempt awaiting edit';
        attemptStatus.show();
        previousAttemptHidden = false;
        await waitForCodeAction(uri, diagnostic.range, (action) => action.title === 'Start repair: copy repair command');
        await context.controller.startCurrentRepair();

        assert.ok(
          context.runRiprCalls.some(
            (call) =>
              call.args[0] === 'agent' &&
              call.args[1] === 'repair' &&
              call.args.includes('--json') &&
              call.args.includes(seamId)
          )
        );
        if (baselineAmbiguous) {
          const output = context.outputLines.join('\n');
          assert.match(output, /ambiguous/);
          assert.match(output, /Incomparable/);
          assert.ok(output.includes(`target/ripr/repair-attempts/${attemptId}/attempt.json`));
          assert.ok(output.includes(`ripr agent repair --root ${rootArg} --seam-id ${seamId} --phase before`));
          assert.doesNotMatch(output, /awaiting an external test edit|Next after the edit|--phase after/);
          assert.ok(context.infoMessages.some((message) => message.includes('ambiguous')));
          assert.ok(!context.infoMessages.some((message) => message.includes('awaiting an external test edit')));
          assert.deepStrictEqual(openedRelatedTests, []);
          assert.strictEqual(previousAttemptHidden, true, 'the previous attempt must not remain visible');
          // Keep the recovery visible instead of replacing it with generic awaiting-edit status.
          assert.ok(!context.runRiprCalls.some((call) => call.args.includes('--attempt')));
        } else {
          assert.ok(
            context.infoMessages.some((message) => message.includes('awaiting an external test edit')),
            context.infoMessages.join(' | ')
          );
          assert.deepStrictEqual(openedRelatedTests, [relatedTarget]);
          assert.strictEqual(previousAttemptHidden, false);
        }
      } finally {
        provider?.dispose();
        collection.dispose();
        await context.dispose();
        attemptStatus.dispose();
        await vscode.commands.executeCommand('workbench.action.closeAllEditors');
        await removeWorkspacePath(relativePath);
      }
    });
  }

  test('startCurrentRepair fails closed when repair attempt inventory is unreadable', async function (this: Mocha.Context) {
    skipUnlessTrustedTestHost(this);
    const seamId = '67fc764ba37d77bd';
    const selectedRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
    assert.ok(selectedRoot, 'test workspace root must be open');
    const rootArg = serverShellArg(selectedRoot.replace(/\\/g, '/'));
    const context = createControllerTestContext({
      runRiprHandler: (args) => {
        if (args[0] === 'agent' && args[1] === 'status' && !args.includes('--attempt')) {
          throw new Error('inventory unreadable');
        }
        return '{}';
      },
    });
    const relativePath = 'src/start-shared-repair-unreadable-inventory.rs';
    const uri = workspaceFileUri(relativePath);
    const collection = vscode.languages.createDiagnosticCollection('ripr-start-shared-repair-unreadable');
    let provider: vscode.Disposable | undefined;
    try {
      await writeWorkspaceFile(relativePath, 'pub fn near() {}\n');
      const document = await vscode.workspace.openTextDocument(uri);
      const editor = await vscode.window.showTextDocument(document);
      editor.selection = new vscode.Selection(new vscode.Position(0, 2), new vscode.Position(0, 2));
      const diagnostic = new vscode.Diagnostic(
        new vscode.Range(new vscode.Position(0, 0), new vscode.Position(0, 12)),
        'near ripr gap',
        vscode.DiagnosticSeverity.Warning
      );
      diagnostic.source = 'ripr';
      diagnostic.code = 'ripr-gap-MissingBoundaryAssertion';
      collection.set(uri, [diagnostic]);

      provider = vscode.languages.registerCodeActionsProvider(
        { language: 'rust', scheme: 'file' },
        {
          provideCodeActions(_document, range) {
            const repairCommand = `ripr agent repair --root ${rootArg} --seam-id ${seamId} --phase before`;
            const action = new vscode.CodeAction('Start repair: copy repair command', vscode.CodeActionKind.QuickFix);
            action.command = {
              title: 'Start repair: copy repair command',
              command: 'ripr.copyAgentRepairCommand',
              arguments: [
                agentLoopCommandTarget('agent_repair', repairCommand, 'target/ripr/repair-attempts', { seamId }),
              ],
            };
            return [action];
          },
        }
      );

      await context.controller.start();
      await waitForCodeAction(uri, diagnostic.range, (action) => action.title === 'Start repair: copy repair command');
      await context.controller.startCurrentRepair();

      assert.ok(
        !context.runRiprCalls.some(
          (call) => call.args[0] === 'agent' && call.args[1] === 'repair' && call.args.includes(seamId)
        )
      );
      assert.ok(
        context.infoMessages.some((message) => message.includes('repair attempt inventory')),
        context.infoMessages.join(' | ')
      );
    } finally {
      provider?.dispose();
      collection.dispose();
      await context.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  });

  const blockedFindingStarts = [
    {
      name: 'names the full refresh for a finding whose seams were deferred (#13636)',
      code: 'seam_evidence_deferred',
      reason: 'The last save ran a quick analysis that skips repair spots, so there is no repair start here yet; run "ripr: Refresh Full Analysis", then check this finding again.',
    },
    {
      name: 'names the settings when the profile builds no repair spots (#13636)',
      code: 'seam_inventory_not_enabled',
      reason: 'Your ripr settings skip repair spots, so there is no repair start here; set ripr.diagnosticProfile to "full" and ripr.seamDiagnostics to true in your editor settings (diagnostic_profile and seam_diagnostics under [lsp] in ripr.toml apply only where no editor setting overrides them, and "rust" must be enabled under [languages]), then run "ripr: Refresh Full Analysis".',
    },
    undefined,
  ];
  for (const [index, blockedStart] of blockedFindingStarts.entries()) {
    const blocked = blockedStart !== undefined;
    test(`startCurrentRepair ${blockedStart ? blockedStart.name : 'says the finding has no repair when the server names no blocker (#19689)'}`, async function (this: Mocha.Context) {
      skipUnlessTrustedTestHost(this);
      const reason = blockedStart?.reason ?? '';
      const context = createControllerTestContext({
        lspResult: blockedStart
          ? [{
            title: 'Start repair: copy repair command',
            kind: 'quickfix.ripr.inspect',
            disabled: { reason },
            data: { action_name: 'copy_agent_repair_command', disabled_reason: blockedStart.code },
          }]
          : [],
      });
      const relativePath = `src/start-blocked-finding-${index}.rs`;
      const uri = workspaceFileUri(relativePath);
      const collection = vscode.languages.createDiagnosticCollection('ripr-start-deferred-finding');
      try {
        await writeWorkspaceFile(relativePath, 'pub fn near() {}\n');
        const document = await vscode.workspace.openTextDocument(uri);
        const editor = await vscode.window.showTextDocument(document);
        editor.selection = new vscode.Selection(new vscode.Position(0, 2), new vscode.Position(0, 2));
        // A finding diagnostic alone: no gap record and no seam diagnostic,
        // as after a save that skipped repair spots.
        const diagnostic = new vscode.Diagnostic(
          new vscode.Range(new vscode.Position(0, 0), new vscode.Position(0, 12)),
          'weakly exposed',
          vscode.DiagnosticSeverity.Warning
        );
        diagnostic.source = 'ripr';
        diagnostic.code = 'weakly_exposed';
        (diagnostic as vscode.Diagnostic & { data?: unknown }).data = { finding_id: 'probe:near:1:predicate' };
        // An overlapping exposed finding listed first must neither be chosen
        // nor sent along: the server answers for the first finding it gets.
        const exposed = new vscode.Diagnostic(
          new vscode.Range(new vscode.Position(0, 0), new vscode.Position(0, 12)),
          'exposed',
          vscode.DiagnosticSeverity.Information
        );
        exposed.source = 'ripr';
        exposed.code = 'exposed';
        (exposed as vscode.Diagnostic & { data?: unknown }).data = { finding_id: 'probe:near:1:exposed' };
        collection.set(uri, [exposed, diagnostic]);

        await context.controller.start();
        await context.controller.startCurrentRepair();

        const request = context.client.requests.find((entry) => entry.method === 'textDocument/codeAction');
        assert.ok(request, `the controller must ask the server about the finding: ${JSON.stringify(context.client.requests)}`);
        const sent = request.params as { context: { diagnostics: Array<{ data?: unknown }> } };
        assert.deepStrictEqual(
          sent.context.diagnostics.map((wire) => (wire.data as { finding_id?: string } | undefined)?.finding_id),
          ['probe:near:1:predicate'],
          JSON.stringify(sent.context.diagnostics)
        );
        assert.ok(!context.runRiprCalls.some((call) => call.args[0] === 'agent' && call.args[1] === 'repair'));
        if (blocked) {
          assert.ok(
            context.infoMessages.some((message) => message === `ripr cannot start this repair yet. ${reason}`),
            context.infoMessages.join(' | ')
          );
          assert.ok(!context.infoMessages.some((message) => message.includes('No current ripr repair gap')));
        } else {
          // #19689: the finding is on the selected line, so the message names
          // it and points at its hover instead of saying nothing is here.
          assert.ok(
            context.infoMessages.some((message) => message.startsWith('The ripr finding on this line is not a test gap ripr can turn into a repair, so there is no repair to start.')),
            context.infoMessages.join(' | ')
          );
          assert.ok(!context.infoMessages.some((message) => message.includes('No current ripr repair gap')), context.infoMessages.join(' | '));
        }
      } finally {
        collection.dispose();
        await context.dispose();
        await vscode.commands.executeCommand('workbench.action.closeAllEditors');
        await removeWorkspacePath(relativePath);
      }
    });
  }

  for (const { mode, title } of [
    { mode: 'opens', title: 'opens the fix-site test of the finding and copies its context when the settings offer no guided start (#21633)' },
    { mode: 'refused', title: 'keeps the settings reason when the related test cannot be opened (#21633)' },
    { mode: 'deferred', title: 'does not use the settings fallback for a deferred start (#21633)' },
    { mode: 'far', title: 'does not jump to the test of a finding on another line (#21633)' },
    { mode: 'gap-elsewhere', title: 'prefers the finding on the cursor line over a gap record on another line (#23060)' },
    { mode: 'gap-on-line', title: 'keeps a gap record on the cursor line ahead of the finding (#23060)' },
    { mode: 'gap-elsewhere-deferred', title: 'falls back to the nearest gap record when the cursor-line finding has no start (#23060)' },
    { mode: 'gap-elsewhere-ts', title: 'copies the repair instructions of the cursor-line finding ahead of a gap record on another line (#23060)' },
  ]) {
    test(`startCurrentRepair ${title}`, async function (this: Mocha.Context) {
      skipUnlessTrustedTestHost(this);
      const reason = 'Your ripr settings skip repair spots, so there is no repair start here.';
      const context = createControllerTestContext({
        lspResult: [{
          title: 'Start repair: copy repair command',
          kind: 'quickfix.ripr.inspect',
          disabled: { reason },
          data: {
            action_name: 'copy_agent_repair_command',
            disabled_reason: mode === 'deferred' || mode === 'gap-elsewhere-deferred'
              ? 'seam_evidence_deferred'
              : 'seam_inventory_not_enabled',
          },
        }],
      });
      const relativePath = `src/start-settings-fallback-${mode}.rs`;
      const testPath = `tests/start-settings-fallback-${mode}.rs`;
      const uri = workspaceFileUri(relativePath);
      const testUri = mode === 'refused'
        ? vscode.Uri.file(path.join(os.tmpdir(), 'ripr-outside-workspace', 'settings-fallback.rs'))
        : workspaceFileUri(testPath);
      const collection = vscode.languages.createDiagnosticCollection('ripr-start-settings-fallback');
      const disposables: vscode.Disposable[] = [];
      try {
        await writeWorkspaceFile(relativePath, 'pub fn near() {}\n\npub fn far() {}\n');
        await writeWorkspaceFile(testPath, '#[test]\nfn big_order() {}\n');
        const document = await vscode.workspace.openTextDocument(uri);
        const editor = await vscode.window.showTextDocument(document);
        // 'far': the cursor is two lines below the only finding.
        const cursor = new vscode.Position(mode === 'far' ? 2 : 0, 2);
        editor.selection = new vscode.Selection(cursor, cursor);
        const diagnostic = new vscode.Diagnostic(
          new vscode.Range(new vscode.Position(0, 0), new vscode.Position(0, 12)),
          'weakly exposed',
          vscode.DiagnosticSeverity.Warning
        );
        diagnostic.source = 'ripr';
        diagnostic.code = 'weakly_exposed';
        (diagnostic as vscode.Diagnostic & { data?: unknown }).data = { finding_id: 'probe:near:1:predicate' };
        collection.set(uri, [diagnostic]);
        // The finding names its own fix site; the examined-test row listed
        // first is not one.
        diagnostic.relatedInformation = [
          new vscode.DiagnosticRelatedInformation(
            new vscode.Location(workspaceFileUri(relativePath), new vscode.Position(0, 0)),
            'Related test `other` asserts, but no assertion observes the change'
          ),
          new vscode.DiagnosticRelatedInformation(
            new vscode.Location(testUri, new vscode.Position(1, 0)),
            'Fix site: related test `big_order` has a strong exact value oracle: assert_eq!(near(), 1);'
          ),
        ];
        // #23060: a gap record in the same file, on the cursor line or two
        // lines below it.
        const gapLine = mode === 'gap-on-line' ? 0 : mode.startsWith('gap-elsewhere') ? 2 : undefined;
        if (gapLine !== undefined) {
          const gap = new vscode.Diagnostic(
            new vscode.Range(new vscode.Position(gapLine, 0), new vscode.Position(gapLine, 10)),
            'test gap',
            vscode.DiagnosticSeverity.Warning
          );
          gap.source = 'ripr';
          gap.code = 'ripr-gap-weakly_exposed';
          collection.set(uri, [diagnostic, gap]);
        } else {
          collection.set(uri, [diagnostic]);
        }
        const selector = { language: 'rust', scheme: 'file' };
        // A lens for another finding on the same row must not be followed.
        disposables.push(vscode.languages.registerCodeLensProvider(selector, {
          provideCodeLenses: () => [new vscode.CodeLens(new vscode.Range(0, 0, 0, 0), {
            title: 'ripr: 1 related test',
            command: 'ripr.openRelatedTest',
            arguments: [{ uri: uri.toString(), line: 1, test_name: 'other_finding_test' }],
          })],
        }));
        disposables.push(vscode.languages.registerCodeActionsProvider(selector, {
          provideCodeActions() {
            const inspect = (findingId: string, packet: string) => {
              const action = new vscode.CodeAction('Inspect finding: copy context packet', vscode.CodeActionKind.QuickFix);
              action.command = {
                title: 'Inspect finding: copy context packet',
                command: 'ripr.copyContext',
                arguments: [{ label: 'repair_card', packet, finding_id: findingId }],
              };
              return action;
            };
            // Another finding's copy action is listed first.
            const offered = [
              inspect('probe:other:1:predicate', 'another finding context'),
              inspect('probe:near:1:predicate', 'settings fallback context'),
            ];
            if (mode === 'gap-elsewhere-ts') {
              const instructions = new vscode.CodeAction(
                'Copy TypeScript repair instructions',
                vscode.CodeActionKind.QuickFix
              );
              instructions.command = {
                title: 'Copy TypeScript repair instructions',
                command: 'ripr.copyContext',
                arguments: [{
                  label: 'typescript_repair_packet',
                  finding_id: 'probe:near:1:predicate',
                  packet: 'cursor finding repair instructions',
                }],
              };
              offered.push(instructions);
            }
            return offered;
          },
        }));

        await context.controller.start();
        await writeClipboardText('settings-fallback-sentinel');
        await waitForCodeAction(uri, diagnostic.range, (action) => action.title === 'Inspect finding: copy context packet');
        await context.controller.startCurrentRepair();

        const active = vscode.window.activeTextEditor?.document.uri.toString();
        const refusal = `ripr cannot start this repair yet. ${reason}`;
        assert.ok(!context.runRiprCalls.some((call) => call.args[0] === 'agent' && call.args[1] === 'repair'));
        if (mode === 'opens' || mode === 'gap-elsewhere') {
          assert.strictEqual(active, testUri.toString(), 'the related test opens');
          assert.strictEqual(
            vscode.window.activeTextEditor?.selection.active.line,
            1,
            'the fix-site line of the related test is selected'
          );
          // The finding's own copy action ran after the test opened: the
          // direct packet it carries is on the clipboard.
          assert.strictEqual(
            await waitForClipboardText((text) => text === 'settings fallback context'),
            'settings fallback context'
          );
          assert.ok(
            context.infoMessages.includes(
              'ripr opened the related test, big_order, for this finding. '
                + 'Check what the test asserts, then add the missing check the finding names. '
                + 'A guided repair start needs ripr.diagnosticProfile "full" and ripr.seamDiagnostics on.'
            ),
            context.infoMessages.join(' | ')
          );
          assert.ok(!context.infoMessages.includes(refusal), context.infoMessages.join(' | '));
        } else if (mode === 'gap-elsewhere-ts') {
          // The finding's instructions are its start: nothing is asked of
          // the server about the gap two lines below, and no test opens.
          assert.strictEqual(active, uri.toString(), 'the source editor stays active');
          assert.strictEqual(
            await waitForClipboardText((text) => text === 'cursor finding repair instructions'),
            'cursor finding repair instructions'
          );
          assert.deepStrictEqual(context.client.requests, []);
          assert.ok(!context.infoMessages.includes(refusal), context.infoMessages.join(' | '));
        } else {
          if (mode === 'gap-elsewhere-deferred') {
            // The finding was asked first and had no start; the refusal
            // shown is the one read for the gap record's own range.
            const askedLines = context.client.requests
              .filter((request) => request.method === 'textDocument/codeAction')
              .map((request) => (request.params as { range: { start: { line: number } } }).range.start.line);
            assert.deepStrictEqual(askedLines, [0, 2]);
          }
          assert.strictEqual(active, uri.toString(), 'the source editor stays active');
          assert.ok(context.infoMessages.includes(refusal), context.infoMessages.join(' | '));
          assert.ok(
            !context.infoMessages.some((message) => message.startsWith('ripr opened the related test')),
            context.infoMessages.join(' | ')
          );
          // Nothing is copied unless the test opened.
          assert.strictEqual(await vscode.env.clipboard.readText(), 'settings-fallback-sentinel');
        }
      } finally {
        for (const disposable of disposables) {
          disposable.dispose();
        }
        collection.dispose();
        await context.dispose();
        await vscode.commands.executeCommand('workbench.action.closeAllEditors');
        await removeWorkspacePath(relativePath);
        await removeWorkspacePath(testPath);
      }
    });
  }

  for (const { mode, title } of [
    { mode: 'auto', title: 'says why it opened the related test when nothing can be started (#18817)' },
    { mode: 'packet', title: 'adds no related-test note when it runs a repair packet' },
    { mode: 'refused', title: 'adds no related-test note when the open is refused (#18817)' },
    { mode: 'other-stale', title: 'opens the related test when only the installed extension has stale analysis' },
  ]) {
    test(`startCurrentRepair ${title}`, async function (this: Mocha.Context) {
      skipUnlessTrustedTestHost(this);
      const packetOnly = mode === 'packet';
      const relativePath = `src/start-related-only-${mode}.rs`;
      const testPath = `tests/start-related-only-${mode}.rs`;
      const uri = workspaceFileUri(relativePath);
      // A target outside the workspace is one `ripr.openRelatedTest` refuses.
      const testUri = mode === 'refused'
        ? vscode.Uri.file(path.join(os.tmpdir(), 'ripr-outside-workspace', 'refused.rs'))
        : workspaceFileUri(testPath);
      const context = createControllerTestContext({ lspResult: [] });
      const collection = vscode.languages.createDiagnosticCollection('ripr-start-related-only');
      let provider: vscode.Disposable | undefined;
      const unsavedPath = `src/start-related-only-${mode}-unsaved.rs`;
      let unsaved: vscode.TextDocument | undefined;
      try {
        await writeWorkspaceFile(relativePath, 'pub fn near() {}\n');
        await writeWorkspaceFile(testPath, '#[test]\nfn test_wildcard() {}\n');
        const document = await vscode.workspace.openTextDocument(uri);
        const editor = await vscode.window.showTextDocument(document);
        editor.selection = new vscode.Selection(new vscode.Position(0, 2), new vscode.Position(0, 2));
        const diagnostic = new vscode.Diagnostic(
          new vscode.Range(new vscode.Position(0, 0), new vscode.Position(0, 12)),
          'ripr cannot tell whether a test runs this with a changed value',
          vscode.DiagnosticSeverity.Warning
        );
        diagnostic.source = 'ripr';
        diagnostic.code = 'ripr-seam-activation-unknown';
        (diagnostic as vscode.Diagnostic & { data?: unknown }).data = { seam_id: '3c35d9148e6ed04c' };
        collection.set(uri, [diagnostic]);
        provider = vscode.languages.registerCodeActionsProvider(
          { language: 'rust', scheme: 'file' },
          {
            provideCodeActions() {
              const open = new vscode.CodeAction('Write targeted test: open best related test', vscode.CodeActionKind.QuickFix);
              open.command = {
                title: 'Write targeted test: open best related test',
                command: 'ripr.openRelatedTest',
                arguments: [{ uri: testUri.toString(), line: 2, test_name: 'test_wildcard' }],
              };
              if (!packetOnly) {
                return [open];
              }
              const packet = new vscode.CodeAction('Copy repair instructions for an AI agent', vscode.CodeActionKind.QuickFix);
              packet.command = {
                title: 'Copy repair instructions for an AI agent',
                command: 'ripr.copyContext',
                arguments: [{ label: 'first_repair_packet', packet: 'related-only repair packet' }],
              };
              return [packet];
            },
          }
        );

        await context.controller.start();
        await waitForCodeAction(uri, diagnostic.range, (action) =>
          action.title === (packetOnly ? 'Copy repair instructions for an AI agent' : 'Write targeted test: open best related test'));
        if (mode === 'other-stale') {
          // An unsaved file makes the extension VS Code activated refuse the
          // open. This test's controller has its own status, which allows it.
          await writeWorkspaceFile(unsavedPath, 'pub fn unsaved() {}\n');
          unsaved = await vscode.workspace.openTextDocument(workspaceFileUri(unsavedPath));
          const edit = new vscode.WorkspaceEdit();
          edit.insert(unsaved.uri, new vscode.Position(0, 0), '\n');
          assert.ok(await vscode.workspace.applyEdit(edit));
          assert.strictEqual(
            await vscode.commands.executeCommand('ripr.openRelatedTest', { uri: testUri.toString(), line: 2 }),
            false,
            'control: the installed extension refuses while a file is unsaved'
          );
        }
        await context.controller.startCurrentRepair();

        const explained = context.infoMessages.filter((message) => message.startsWith('ripr has no repair to start for this spot'));
        if (packetOnly) {
          assert.strictEqual(
            await waitForClipboardText((text) => text === 'related-only repair packet'),
            'related-only repair packet'
          );
          assert.deepStrictEqual(explained, [], context.infoMessages.join(' | '));
        } else if (mode === 'refused') {
          const active = vscode.window.activeTextEditor?.document.uri.toString();
          assert.strictEqual(active, uri.toString(), 'a refused open leaves the source editor active');
          assert.deepStrictEqual(explained, [], 'the note must not claim a test was opened');
        } else {
          const active = vscode.window.activeTextEditor?.document.uri.toString();
          assert.strictEqual(active, testUri.toString(), 'the related test is still what opens');
          assert.deepStrictEqual(explained, [
            'ripr has no repair to start for this spot, so it opened the closest related test, test_wildcard. '
              + 'Check whether that test runs the changed code before adding a test.',
          ]);
        }
      } finally {
        provider?.dispose();
        collection.dispose();
        await unsaved?.save();
        await vscode.commands.executeCommand('workbench.action.closeAllEditors');
        await removeWorkspacePath(relativePath);
        await removeWorkspacePath(testPath);
        await removeWorkspacePath(unsavedPath);
      }
    });
  }

  for (const blocked of [true, false]) {
    test(`startCurrentRepair ${blocked ? 'names the server reason for an inert seam start (#13636)' : 'falls back to the related test when the server names no blocker'}`, async function (this: Mocha.Context) {
      skipUnlessTrustedTestHost(this);
      const seamId = '67fc764ba37d77bd';
      const commit = 'git -C /repo --literal-pathspecs commit -m "<message>" -- src/lib.rs';
      const reason = `Commit your uncommitted source files first, then run the repair start again; it refuses to begin while they are uncommitted. Commit command: ${commit}`;
      const context = createControllerTestContext({
        lspResult: blocked
          ? [{
            title: 'Start repair: copy repair command',
            kind: 'quickfix.ripr.inspect',
            disabled: { reason },
            data: { action_name: 'copy_agent_repair_command', disabled_reason: 'uncommitted_production_change' },
          }]
          : [],
      });
      const relativePath = `src/start-blocked-repair-${blocked ? 'named' : 'unnamed'}.rs`;
      const uri = workspaceFileUri(relativePath);
      const collection = vscode.languages.createDiagnosticCollection('ripr-start-blocked-repair');
      let provider: vscode.Disposable | undefined;
      try {
        await writeWorkspaceFile(relativePath, 'pub fn near() {}\n');
        const document = await vscode.workspace.openTextDocument(uri);
        const editor = await vscode.window.showTextDocument(document);
        editor.selection = new vscode.Selection(new vscode.Position(0, 2), new vscode.Position(0, 2));
        // A seam diagnostic alone (no gap record): Start Current Repair must
        // still reach the seam's start or its blocked reason.
        const diagnostic = new vscode.Diagnostic(
          new vscode.Range(new vscode.Position(0, 0), new vscode.Position(0, 12)),
          'weakly gripped seam',
          vscode.DiagnosticSeverity.Information
        );
        diagnostic.source = 'ripr';
        diagnostic.code = 'ripr-seam-weakly-gripped';
        (diagnostic as vscode.Diagnostic & { data?: unknown }).data = { seam_id: seamId };
        collection.set(uri, [diagnostic]);

        // The editor-visible actions carry no enabled start, but a start
        // candidate is still there (a real eligible seam keeps its
        // related-test action); a copy-packet candidate makes its run
        // observable on the clipboard.
        provider = vscode.languages.registerCodeActionsProvider(
          { language: 'rust', scheme: 'file' },
          {
            provideCodeActions() {
              const action = new vscode.CodeAction('Agent handoff: copy packet command', vscode.CodeActionKind.QuickFix);
              action.command = { title: 'Agent handoff: copy packet command', command: 'ripr.copyAgentPacketCommand', arguments: [] };
              const fallback = new vscode.CodeAction('Copy repair instructions for an AI agent', vscode.CodeActionKind.QuickFix);
              fallback.command = {
                title: 'Copy repair instructions for an AI agent',
                command: 'ripr.copyContext',
                arguments: [{ label: 'first_repair_packet', packet: 'fallback repair packet' }],
              };
              return [action, fallback];
            },
          }
        );

        await context.controller.start();
        await writeClipboardText('start-blocked-repair-sentinel');
        await waitForCodeAction(uri, diagnostic.range, (action) => action.title === 'Copy repair instructions for an AI agent');
        await context.controller.startCurrentRepair();

        const request = context.client.requests.find((entry) => entry.method === 'textDocument/codeAction');
        assert.ok(request, `the controller must ask the server directly: ${JSON.stringify(context.client.requests)}`);
        const sent = request.params as { textDocument: { uri: string }; context: { diagnostics: Array<{ code?: unknown; data?: unknown }> } };
        assert.strictEqual(sent.textDocument.uri, uri.toString());
        assert.ok(
          sent.context.diagnostics.some((wire) => wire.code === 'ripr-seam-weakly-gripped' && (wire.data as { seam_id?: string } | undefined)?.seam_id === seamId),
          JSON.stringify(sent.context.diagnostics)
        );
        assert.ok(!context.runRiprCalls.some((call) => call.args[0] === 'agent' && call.args[1] === 'repair'));
        if (blocked) {
          assert.ok(
            context.infoMessages.some((message) => message === `ripr cannot start this repair yet. ${reason}`),
            context.infoMessages.join(' | ')
          );
          assert.ok(!context.infoMessages.some((message) => message.includes('Refresh saved-workspace analysis')));
          // The blocked start wins: the fallback candidate never ran.
          assert.strictEqual(await vscode.env.clipboard.readText(), 'start-blocked-repair-sentinel');
        } else {
          // No server reason: the fallback candidate runs as before.
          assert.strictEqual(
            await waitForClipboardText((text) => text === 'fallback repair packet'),
            'fallback repair packet'
          );
          assert.ok(
            !context.infoMessages.some((message) =>
              message.includes('cannot start this repair') || message.includes('Refresh saved-workspace analysis')
            ),
            context.infoMessages.join(' | ')
          );
        }
      } finally {
        provider?.dispose();
        collection.dispose();
        await context.dispose();
        await vscode.commands.executeCommand('workbench.action.closeAllEditors');
        await removeWorkspacePath(relativePath);
      }
    });
  }

  test('copyRepairPacketAtCursor uses only the packet action for the containing diagnostic', async function (this: Mocha.Context) {
    skipUnlessTrustedTestHost(this);
    const relativePath = 'src/copy-repair-packet-at-cursor.rs';
    const uri = workspaceFileUri(relativePath);
    const collection = vscode.languages.createDiagnosticCollection('ripr-copy-repair-packet-at-cursor');
    let provider: vscode.Disposable | undefined;
    try {
      await writeWorkspaceFile(relativePath, [
        'pub fn far() {}',
        '',
        'pub fn outside() {}',
        '',
        'pub fn near() {}',
        ''
      ].join('\n'));
      const document = await vscode.workspace.openTextDocument(uri);
      const editor = await vscode.window.showTextDocument(document);
      editor.selection = new vscode.Selection(new vscode.Position(4, 2), new vscode.Position(4, 2));

      const far = new vscode.Diagnostic(
        new vscode.Range(new vscode.Position(0, 0), new vscode.Position(0, 12)),
        'far ripr gap',
        vscode.DiagnosticSeverity.Warning
      );
      far.source = 'ripr';
      far.code = 'ripr-gap-MissingBoundaryAssertion';
      const near = new vscode.Diagnostic(
        new vscode.Range(new vscode.Position(4, 0), new vscode.Position(4, 13)),
        'near ripr gap',
        vscode.DiagnosticSeverity.Warning
      );
      near.source = 'ripr';
      near.code = 'ripr-gap-MissingBoundaryAssertion';
      collection.set(uri, [far, near]);

      provider = vscode.languages.registerCodeActionsProvider(
        { language: 'rust', scheme: 'file' },
        {
          provideCodeActions(_document, range) {
            const packet = range.start.line === 4 ? 'near repair packet' : 'far repair packet';
            const action = new vscode.CodeAction('Copy repair packet', vscode.CodeActionKind.QuickFix);
            action.command = {
              title: 'Copy repair packet',
              command: 'ripr.copyContext',
              arguments: [{ label: 'gap_repair_packet', packet }]
            };
            return [action];
          }
        }
      );

      await waitForCodeAction(uri, near.range, (action) => action.title === 'Copy repair packet');
      await vscode.commands.executeCommand('ripr.copyRepairPacketAtCursor');
      assert.strictEqual(await waitForClipboardText((text) => text === 'near repair packet'), 'near repair packet');

      editor.selection = new vscode.Selection(new vscode.Position(2, 2), new vscode.Position(2, 2));
      await writeClipboardText('outside-diagnostic-sentinel');
      await vscode.commands.executeCommand('ripr.copyRepairPacketAtCursor');
      assert.strictEqual(await currentClipboardText(), 'outside-diagnostic-sentinel');
    } finally {
      provider?.dispose();
      collection.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  });

  test('status bar reports server readiness and refresh state', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      assert.ok(context.status.text.includes('ripr: queued'));
      assert.ok(String(context.status.tooltip).includes('saved-workspace analysis is queued'));
      assert.ok(String(context.status.tooltip).includes('Workspace:'));
      assert.ok(String(context.status.tooltip).includes('Workspace root state: workspace_single_root'));
      assert.ok(String(context.status.tooltip).includes('Server command: ripr'));
      assert.ok(String(context.status.tooltip).includes('Extension state: extension_version_ok (0.8.0)'));
      assert.ok(String(context.status.tooltip).includes('ripr server state: ripr_version_ok (ripr 0.8.0+test)'));
      assert.ok(String(context.status.tooltip).includes('Workspace trust state: workspace_trusted'));
      assert.ok(String(context.status.tooltip).includes('Config state: config_missing'));
      assert.ok(String(context.status.tooltip).includes('Artifact directory state: artifact_dir_missing'));
      assert.ok(String(context.status.tooltip).includes('Server version: ripr 0.8.0+test'));
      assert.ok(String(context.status.tooltip).includes('Server started: yes'));
      assert.ok(String(context.status.tooltip).includes('Config: ripr.toml (missing'));
      assert.ok(String(context.status.tooltip).includes('Editor selectors: rust, typescript'));
      assert.ok(String(context.status.tooltip).includes('Enabled languages: not reported yet'));
      assert.ok(String(context.status.tooltip).includes('Available languages: not reported by server'));
      assert.ok(String(context.status.tooltip).includes('Evidence freshness: pending refresh'));
      assert.ok(String(context.status.tooltip).includes('Artifact first useful action report: target/ripr/reports/first-useful-action.json (missing'));
      assert.ok(String(context.status.tooltip).includes('Artifact gap decision ledger: target/ripr/reports/gap-decision-ledger.json (missing'));
      assert.ok(String(context.status.tooltip).includes('Artifact editor agent receipt: target/ripr/agent/agent-receipt.json (missing'));
      assert.ok(String(context.status.tooltip).includes('Next safe action:'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh queued: generation=1'
      });
      assert.ok(context.status.text.includes('ripr: queued'));
      assert.ok(String(context.status.tooltip).includes('generation=1'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh started: generation=1'
      });
      assert.ok(context.status.text.includes('ripr: analyzing'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=1, diagnostics=0, files=0, findings=0, seam_diagnostics=0, enabled_languages=1, enabled_language_names=rust, published_files=0, cleared_files=0'
      });
      assert.ok(context.status.text.includes('ripr: no spots'));
      assert.ok(String(context.status.tooltip).includes('Enabled languages: rust'));
      assert.ok(String(context.status.tooltip).includes('last saved workspace state'));
      assert.ok(String(context.status.tooltip).includes('disabled or unavailable preview languages stay silent'));
      assert.ok(String(context.status.tooltip).includes('enabled and available in this ripr build'));
      assert.ok(String(context.status.tooltip).includes('Evidence freshness: current saved-workspace status reported by server refresh'));
      // The zero-diagnostics branch must name the enablement mechanism for
      // routed-but-disabled preview languages, not just "enabled languages"
      // generically (#6846).
      assert.ok(
        String(context.status.tooltip).includes('routed by the editor but missing from ripr.toml [languages] enabled'),
        String(context.status.tooltip)
      );
      assert.ok(String(context.status.tooltip).includes('typescript and python'), String(context.status.tooltip));
      assert.ok(String(context.status.tooltip).includes('then run ripr: Restart Server'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=1, diagnostics=0, files=0, findings=0, seam_diagnostics=0, enabled_languages=0, enabled_language_names=, published_files=0, cleared_files=0'
      });
      assert.ok(context.status.text.includes('ripr: languages off'));
      assert.ok(String(context.status.tooltip).includes('[languages] enabled = []'));
      assert.ok(String(context.status.tooltip).includes('Enabled languages: none'));
      assert.ok(String(context.status.tooltip).includes('ripr.toml [languages] enabled'));
      await context.controller.showStatus();
      assert.ok(context.outputLines.join('\n').includes('no enabled languages'));
      assert.ok(context.outputLines.join('\n').includes('Enabled languages: none'));
      assert.ok(context.outputLines.join('\n').includes('Next safe action:'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=2, diagnostics=5, files=2, findings=4, seam_diagnostics=0, enabled_languages=1, enabled_language_names=rust, published_files=2, cleared_files=0'
      });
      assert.ok(context.status.text.includes('ripr: no spots'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=2, diagnostics=0, files=1, findings=0, seam_diagnostics=0, enabled_languages=3, enabled_language_names=rust|typescript|python, published_files=0, cleared_files=0'
      });
      assert.ok(context.status.text.includes('ripr: no spots'));
      assert.ok(String(context.status.tooltip).includes('Enabled languages: rust, typescript, python'));
      assert.ok(String(context.status.tooltip).includes('workspace root is correct'));
      assert.ok(String(context.status.tooltip).includes('available in this ripr build'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=3, diagnostics=2, files=1, findings=1, seam_diagnostics=1, enabled_languages=1, enabled_language_names=rust, published_files=1, cleared_files=0'
      });
      assert.ok(context.status.text.includes('ripr: diagnostics'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=4, diagnostics=2, files=1, findings=1, preview_findings=1, static_limits=1, seam_diagnostics=0, enabled_languages=3, enabled_language_names=rust|typescript|python, published_files=1, cleared_files=0'
      });
      assert.ok(context.status.text.includes('ripr: diagnostics'));
      assert.ok(String(context.status.tooltip).includes('1 preview'));
      assert.ok(String(context.status.tooltip).includes('syntax-first and advisory'));
      assert.ok(String(context.status.tooltip).includes('static limit'));
      assert.ok(String(context.status.tooltip).includes('Enabled languages: rust, typescript, python'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=5, diagnostics=2, files=1, findings=1, preview_findings=1, static_limits=1, seam_diagnostics=1, gap_artifacts=1, actionable_gap_artifacts=1, preview_gap_artifacts=1, no_action_gap_artifacts=0, gap_static_limits=1, gap_artifact_rejections=0, gap_artifact_rejection_kinds=, enabled_languages=3, enabled_language_names=rust|typescript|python, published_files=1, cleared_files=0'
      });
      assert.ok(context.status.text.includes('ripr: gap ready'));
      const actionableGapTooltip = String(context.status.tooltip);
      assert.ok(actionableGapTooltip.includes('preview-limited gap projection input'));
      assert.ok(actionableGapTooltip.includes('preview gap artifact input is syntax-first and advisory'));
      assert.ok(actionableGapTooltip.includes('gap static limit entry must be read before action language'));
      assert.ok(actionableGapTooltip.includes('1 actionable gap artifact validated for editor projection'));
      assert.ok(actionableGapTooltip.includes('Next safe action: Read static limits'));
      assert.ok(
        actionableGapTooltip.indexOf('gap static limit entry') <
          actionableGapTooltip.indexOf('1 actionable gap artifact'),
        actionableGapTooltip
      );
      const previewGapStatus = await showStatusReport(context);
      assert.ok(previewGapStatus.includes('ripr validated preview-limited gap projection input.'));
      assert.ok(previewGapStatus.includes('preview gap artifact input is syntax-first and advisory'));
      assert.ok(previewGapStatus.includes('gap static limit entry must be read before action language'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=6, diagnostics=0, files=0, findings=0, preview_findings=0, static_limits=0, seam_diagnostics=0, gap_artifacts=1, actionable_gap_artifacts=0, preview_gap_artifacts=0, no_action_gap_artifacts=1, gap_static_limits=0, gap_artifact_rejections=0, gap_artifact_rejection_kinds=, enabled_languages=1, enabled_language_names=rust, published_files=0, cleared_files=0'
      });
      assert.ok(context.status.text.includes('ripr: gap clear'));
      assert.ok(String(context.status.tooltip).includes('no local repair action'));
      const noActionStatus = await showStatusReport(context);
      assert.ok(noActionStatus.includes('ripr validated gap artifacts with no actionable gap.'));
      assert.ok(noActionStatus.includes('no local repair action'));
      assert.ok(noActionStatus.includes('Next safe action: No local repair action is projected'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=7, diagnostics=0, files=0, findings=0, preview_findings=0, static_limits=0, seam_diagnostics=0, gap_artifacts=0, actionable_gap_artifacts=0, preview_gap_artifacts=0, no_action_gap_artifacts=0, gap_static_limits=0, gap_artifact_rejections=1, gap_artifact_rejection_kinds=wrong_root, enabled_languages=1, enabled_language_names=rust, published_files=0, cleared_files=0'
      });
      assert.ok(context.status.text.includes('ripr: gap blocked'));
      assert.ok(String(context.status.tooltip).includes('wrong_root'));
      assert.ok(String(context.status.tooltip).includes('not projected'));
      assert.ok(String(context.status.tooltip).includes('never create diagnostics'));
      const wrongRootStatus = await showStatusReport(context);
      assert.ok(wrongRootStatus.includes('ripr ignored 1 unsafe gap artifact input.'));
      assert.ok(wrongRootStatus.includes('Rejected kind: wrong_root'));
      assert.ok(wrongRootStatus.includes('not projected'));
      assert.ok(wrongRootStatus.includes('never create diagnostics'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh failed after 3 ms: workspace analysis failed'
      });
      assert.ok(context.status.text.includes('ripr: failed'));
      await context.controller.showStatus();
      assert.ok(context.outputLines.join('\n').includes('analysis refresh failed'));
    } finally {
      await context.dispose();
    }
  });

  test('typed analysis status keeps the enabled languages the refresh log reported', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      const completedLog = 'ripr analysis refresh completed in 42 ms: generation=1, diagnostics=0, files=0, findings=0, seam_diagnostics=0, enabled_languages=2, enabled_language_names=rust|python, published_files=0, cleared_files=0';
      const typed = (state: string, runStatus: string) => ({
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state,
        attempt_id: '1',
        snapshot_id: state === 'succeeded' ? 'snapshot:1' : null,
        run_status: runStatus
      });

      // The typed status owns the visible status and suppresses the refresh
      // log while the attempt runs; the log's language list must survive both
      // orders of arrival.
      context.client.emitNotification('ripr/analysisStatus', typed('running', 'no_snapshot'));
      assert.ok(String(context.status.tooltip).includes('Enabled languages: not reported yet'), String(context.status.tooltip));
      context.client.emitNotification('window/logMessage', { message: completedLog });
      context.client.emitNotification('ripr/analysisStatus', typed('succeeded', 'full'));
      let tooltip = String(context.status.tooltip);
      assert.ok(tooltip.includes('Enabled languages: rust, python'), tooltip);
      assert.ok(!tooltip.includes('Enabled languages: not reported yet'), tooltip);

      // A later refresh that reports a different list replaces it.
      context.client.emitNotification('window/logMessage', {
        message: completedLog.replace('enabled_languages=2, enabled_language_names=rust|python', 'enabled_languages=1, enabled_language_names=rust')
      });
      context.client.emitNotification('ripr/analysisStatus', typed('succeeded', 'full'));
      tooltip = String(context.status.tooltip);
      assert.ok(tooltip.includes('Enabled languages: rust\n'), tooltip);

      // A stopped session forgets the list: it described the old server.
      await context.controller.stop();
      assert.ok(!String(context.status.tooltip).includes('Enabled languages: rust'), String(context.status.tooltip));
    } finally {
      await context.dispose();
    }
  });

  test('profile-filtered status reports a started server and current evidence (#17214 review)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        attempt_id: '9',
        snapshot_id: 'snapshot:9',
        run_status: 'full',
        withheld_findings: { count: 2, preview_count: 0, gap_count: 2, classes: [], recovery_route: null }
      });
      assert.ok(context.status.text.includes('ripr: findings hidden'), context.status.text);
      const tooltip = String(context.status.tooltip);
      assert.ok(tooltip.includes('2 finding(s) are hidden'), tooltip);
      assert.ok(tooltip.includes('Server started: yes'), tooltip);
      assert.ok(!tooltip.includes('server stopped'), tooltip);
      assert.ok(tooltip.includes('Evidence freshness: current saved-workspace status'), tooltip);
      // The editor setting wins over ripr.toml, so the TOML route is
      // qualified, and no hover route is promised.
      assert.ok(tooltip.includes('applies only when the ripr.diagnosticProfile editor setting is inherit or not set'), tooltip);
      assert.ok(!tooltip.includes('hover a changed line'), tooltip);
    } finally {
      await context.dispose();
    }
  });

  test('typed analysis status takes precedence over lifecycle log parsing', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'failed',
        attempt_id: '9',
        snapshot_id: 'snapshot:8',
        run_status: 'stale',
        failure: { kind: 'analysis_error', message: 'temporary timeout' },
        retry_command: 'ripr.refresh'
      });
      assert.ok(context.status.text.includes('ripr: failed'));
      assert.ok(String(context.status.tooltip).includes('last-known-good evidence is retained'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 1 ms: generation=9, diagnostics=0, files=0, findings=0, seam_diagnostics=0, enabled_languages=1, enabled_language_names=rust, published_files=0, cleared_files=0'
      });
      assert.ok(context.status.text.includes('ripr: failed'));
    } finally {
      await context.dispose();
    }
  });

  test('a failed first analysis claims no retained evidence and shows the server next step (#21109)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      const failed = (failure: Record<string, unknown>) => {
        context.client.emitNotification('ripr/analysisStatus', {
          schema_version: '0.1',
          tool: 'ripr',
          kind: 'analysis_status',
          state: 'failed',
          attempt_id: '1',
          snapshot_id: null,
          run_status: 'no_snapshot',
          failure,
          retry_command: 'ripr.refresh'
        });
        return String(context.status.tooltip);
      };

      const base = failed({
        kind: 'base_unresolvable',
        message: 'could not resolve a default base',
        next_step: 'Commit once: this repository has no commits yet, so there is nothing to compare with.'
      });
      assert.ok(base.includes('no analysis of this workspace has completed yet'), base);
      assert.ok(!base.includes('retained'), base);
      assert.ok(base.includes('Commit once: this repository has no commits yet, so there is nothing to compare with. Then run ripr: Refresh Full Analysis.'), base);
      assert.ok(!base.includes('Set ripr.baseRef'), base);

      // Without a server step the client names no branch, which may not exist here.
      const unnamed = failed({ kind: 'base_unresolvable', message: 'x', next_step: null });
      assert.ok(unnamed.includes('Set ripr.baseRef to a ref this repository has'), unnamed);
      assert.ok(!unnamed.includes('for example main'), unnamed);

      const plain = failed({ kind: 'analysis_error', message: 'x', next_step: null });
      assert.ok(plain.includes('Run ripr: Refresh Full Analysis to retry'), plain);
    } finally {
      await context.dispose();
    }
  });

  test('a rejected configuration pull is cleared by an accepted pull while analysis is stopped (#9917)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      const pull = (state: string, extra: Record<string, unknown> = {}) => ({
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'stopped',
        input_authority: { configuration_pull: { state, ...extra } }
      });

      context.client.emitNotification('ripr/analysisStatus', pull('failed', {
        failure: { kind: 'config_pull_invalid', message: 'workspace/configuration value for `gitTimeoutMs` has an invalid type or literal: 2500.5' }
      }));
      assert.ok(context.status.text.includes('ripr: failed'));
      const rejected = String(context.status.tooltip);
      assert.ok(rejected.includes('`gitTimeoutMs`'));
      assert.ok(rejected.includes('last accepted configuration'));
      assert.ok(!rejected.includes('default settings'), 'a rejected pull keeps the last accepted configuration, not defaults');

      // The server publishes `pending` before the corrective response
      // arrives; that must not claim acceptance or drop the rejection.
      context.client.emitNotification('ripr/analysisStatus', pull('pending'));
      assert.ok(context.status.text.includes('ripr: failed'));
      assert.ok(String(context.status.tooltip).includes('`gitTimeoutMs`'));
      assert.ok(!String(context.status.tooltip).includes('accepted the workspace configuration'));

      // Correcting back to the effective value publishes `stopped` with an
      // applied pull and schedules no analysis, so nothing else repaints.
      context.client.emitNotification('ripr/analysisStatus', pull('applied'));
      assert.ok(!context.status.text.includes('ripr: failed'));
      assert.ok(!String(context.status.tooltip).includes('gitTimeoutMs'));
    } finally {
      await context.dispose();
    }
  });

  test('a rejected pull that is retried and rejected again stays visible (#9917)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      const pull = (state: string, extra: Record<string, unknown> = {}) => ({
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'stopped',
        input_authority: { configuration_pull: { state, ...extra } }
      });
      const failure = { failure: { kind: 'config_pull_invalid', message: 'bad key `gitTimeoutMs`' } };
      context.client.emitNotification('ripr/analysisStatus', pull('failed', failure));
      context.client.emitNotification('ripr/analysisStatus', pull('pending'));
      context.client.emitNotification('ripr/analysisStatus', pull('failed', failure));
      assert.ok(context.status.text.includes('ripr: failed'));
      assert.ok(String(context.status.tooltip).includes('`gitTimeoutMs`'));

      // A later accepted pull still clears it.
      context.client.emitNotification('ripr/analysisStatus', pull('applied'));
      assert.ok(!context.status.text.includes('ripr: failed'));
    } finally {
      await context.dispose();
    }
  });

  test('a rejected pull stays visible while its corrective pull is pending after a completed analysis (#9917)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      const succeeded = (state: string, extra: Record<string, unknown> = {}) => ({
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'succeeded',
        run_status: 'completed', attempt_id: 'run-1', snapshot_id: 'snapshot:run-1',
        input_authority: { configuration_pull: { state, ...extra } }
      });
      const failure = { failure: { kind: 'config_pull_invalid', message: 'bad key `includeUnchangedTests`' } };

      context.client.emitNotification('ripr/analysisStatus', succeeded('applied'));
      assert.ok(!context.status.text.includes('ripr: failed'));

      context.client.emitNotification('ripr/analysisStatus', succeeded('failed', failure));
      context.client.emitNotification('ripr/analysisStatus', succeeded('pending'));
      assert.ok(context.status.text.includes('ripr: failed'), 'pending must not repaint the completed analysis over the rejection');
      assert.ok(String(context.status.tooltip).includes('`includeUnchangedTests`'));

      // Re-rejection keeps it visible through the pending interval too.
      context.client.emitNotification('ripr/analysisStatus', succeeded('failed', failure));
      context.client.emitNotification('ripr/analysisStatus', succeeded('pending'));
      assert.ok(context.status.text.includes('ripr: failed'));

      context.client.emitNotification('ripr/analysisStatus', succeeded('applied'));
      assert.ok(!context.status.text.includes('ripr: failed'));
      assert.ok(!String(context.status.tooltip).includes('includeUnchangedTests'));
    } finally {
      await context.dispose();
    }
  });

  test('a rejection received during post-start setup reads survives the startup paint (#9917)', async () => {
    let releaseRead: (() => void) | undefined;
    let sawPostStartRead: (() => void) | undefined;
    const readGate = new Promise<void>((resolve) => {
      releaseRead = resolve;
    });
    const postStartReadStarted = new Promise<void>((resolve) => {
      sawPostStartRead = resolve;
    });
    let holder: { client: { startCalls: number } } | undefined;
    let held = false;
    const context = createControllerTestContext({
      beforeReadFile: async () => {
        if (held || !holder || holder.client.startCalls === 0) {
          return;
        }
        held = true;
        sawPostStartRead?.();
        await readGate;
      }
    });
    holder = context;
    try {
      const starting = context.controller.start();
      await postStartReadStarted;
      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'stopped',
        input_authority: { configuration_pull: { state: 'failed', failure: { kind: 'config_pull_invalid', message: 'bad `gitTimeoutMs`' } } }
      });
      assert.ok(context.status.text.includes('ripr: failed'));
      assert.ok(String(context.status.tooltip).includes('`gitTimeoutMs`'));

      releaseRead?.();
      await starting;
      assert.ok(context.status.text.includes('ripr: failed'), `startup must not hide the rejection: ${context.status.text}`);
      assert.ok(String(context.status.tooltip).includes('`gitTimeoutMs`'));

      // A later applied pull still clears it.
      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'stopped',
        input_authority: { configuration_pull: { state: 'applied' } }
      });
      assert.ok(!context.status.text.includes('ripr: failed'));
      assert.ok(!String(context.status.tooltip).includes('gitTimeoutMs'));
    } finally {
      releaseRead?.();
      await context.dispose();
    }
  });

  test('a rejected configuration pull survives dirty edits, save and close until a pull is applied (#9917)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      const rejected = {
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'stopped',
        input_authority: { configuration_pull: { state: 'failed', failure: { kind: 'config_pull_invalid', message: 'bad `gitTimeoutMs`' } } }
      };
      context.client.emitNotification('ripr/analysisStatus', rejected);
      assert.ok(context.status.text.includes('ripr: failed'));

      const doc = await vscode.workspace.openTextDocument(workspaceFileUri('src/lib.rs'));
      context.controller.markWorkspaceStale(doc);
      assert.ok(context.status.text.includes('ripr: failed'), `dirty edit must not hide the rejection: ${context.status.text}`);
      assert.ok(String(context.status.tooltip).includes('`gitTimeoutMs`'));

      context.controller.markWorkspaceClosed(doc);
      assert.ok(context.status.text.includes('ripr: failed'), `close must not restore ready over the rejection: ${context.status.text}`);

      context.controller.markWorkspaceStale(doc);
      context.client.emitNotification('ripr/analysisStatus', { ...rejected, input_authority: { configuration_pull: { state: 'pending' } } });
      assert.ok(context.status.text.includes('ripr: failed'), 'pending keeps the rejection');
      context.client.emitNotification('ripr/analysisStatus', { ...rejected, input_authority: { configuration_pull: { state: 'applied' } } });
      assert.ok(!String(context.status.tooltip).includes('gitTimeoutMs'), 'an applied pull clears the rejection');
    } finally {
      await context.dispose();
    }
  });

  test('startup without a rejection still paints the queued placeholder (#9917)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      assert.ok(context.status.text.includes('queued'), `no-failure startup is queued: ${context.status.text}`);
      assert.ok(!context.status.text.includes('ripr: failed'));
    } finally {
      await context.dispose();
    }
  });

  test('an accepted pull does not mask a real analysis failure after a rejected pull (#9917)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'stopped',
        input_authority: { configuration_pull: { state: 'failed', failure: { kind: 'config_pull_invalid', message: 'bad key' } } }
      });
      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'failed',
        failure: { kind: 'analysis_error', message: 'temporary timeout' },
        input_authority: { configuration_pull: { state: 'applied' } }
      });
      assert.ok(context.status.text.includes('ripr: failed'));
      assert.ok(String(context.status.tooltip).includes('temporary timeout'));
      assert.ok(!String(context.status.tooltip).includes('bad key'));
    } finally {
      await context.dispose();
    }
  });

  test('refresh failures suggest editor recovery without restarting the server', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      // The free-text log line never selects the baseRef step by wording.
      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh failed: the base `origin/main` does not resolve to a commit'
      });
      assert.ok(!String(context.status.tooltip).includes('Set ripr.baseRef'));
      assert.ok(String(context.status.tooltip).includes('Show Output'));

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'failed',
        failure: { kind: 'analysis_error', message: 'temporary timeout' }
      });
      assert.ok(String(context.status.tooltip).includes('Run ripr: Refresh Full Analysis to retry'));
      assert.ok(!String(context.status.tooltip).includes('Restart Server'));

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'failed',
        retry_command: 'ripr.refresh',
        failure: { kind: 'base_unresolvable', message: 'a reworded server diagnostic that names no ref' }
      });
      assert.ok(String(context.status.tooltip).includes('Set ripr.baseRef to a ref this repository has'));
      assert.ok(String(context.status.tooltip).includes('ripr: Refresh Full Analysis'));

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'failed',
        retry_command: 'ripr.refresh',
        failure: { kind: 'base_unresolvable', message: 'could not resolve a default base (no origin/main, origin/master, or local main/master found). Pass `--base <ref>`.' }
      });
      assert.ok(String(context.status.tooltip).includes('Set ripr.baseRef to a ref this repository has'));

      // Legacy servers send analysis_error for a missing base: only that
      // kind keeps the old wording fallback (documented in client.ts).
      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'failed',
        retry_command: 'ripr.refresh',
        failure: { kind: 'analysis_error', message: 'the base `origin/main` does not resolve to a commit' }
      });
      assert.ok(String(context.status.tooltip).includes('Set ripr.baseRef to a ref this repository has'));

      // Wording under any other kind is never reclassified.
      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'failed',
        retry_command: 'ripr.refresh',
        failure: { kind: 'deadline_exceeded', message: 'the base `origin/main` does not resolve to a commit' }
      });
      assert.ok(!String(context.status.tooltip).includes('Set ripr.baseRef'));
      assert.ok(String(context.status.tooltip).includes('Run ripr: Refresh Full Analysis to retry'));

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'failed',
        retry_command: 'ripr.refresh',
        failure: { kind: 'base_unresolvable', message: 'x' }
      });
      assert.ok(String(context.status.tooltip).includes('Set ripr.baseRef to a ref this repository has'));

      for (const [retryCommand, expectedCommand] of [
        ['ripr.refresh', 'ripr: Refresh Full Analysis'],
        ['ripr.refreshDiagnostics', 'ripr: Refresh Full Analysis'],
        ['   ', 'ripr: Refresh Full Analysis'],
        ['server-owned recovery', 'server-owned recovery']
      ]) {
        context.client.emitNotification('ripr/analysisStatus', {
          schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'failed',
          retry_command: retryCommand,
          failure: { kind: 'analysis_error', message: 'temporary timeout' }
        });
        assert.ok(
          String(context.status.tooltip).includes(`Run ${expectedCommand} to retry`),
          `unexpected editor recovery for ${JSON.stringify(retryCommand)}`
        );
      }

    } finally {
      await context.dispose();
    }
  });

  test('typed analysis status surfaces server-owned ambiguous root state', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'stopped',
        run_status: 'no_snapshot',
        root_state: 'workspace_ambiguous',
        candidate_roots: ['<workspace-one>', '<workspace-two>'],
        root_detail: 'select one workspace folder, then restart or refresh the session',
        root_recovery_route: 'use_single_workspace_root_and_restart'
      });

      assert.ok(context.status.text.includes('ripr: select root'));
      assert.ok(String(context.status.tooltip).includes('workspace_ambiguous'));
      assert.ok(String(context.status.tooltip).includes('<workspace-one>'));
      assert.ok(String(context.status.tooltip).includes('use_single_workspace_root_and_restart'));
    } finally {
      await context.dispose();
    }
  });

  test('typed analysis status surfaces a changed root as stale', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'stopped',
        run_status: 'stale',
        root_state: 'root_changed',
        root_detail: 'workspace root changed; refresh to obtain current evidence',
        root_recovery_route: 'refresh'
      });

      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT));
      assert.ok(String(context.status.tooltip).includes('root_changed'));
      assert.ok(String(context.status.tooltip).includes('new root'));
    } finally {
      await context.dispose();
    }
  });

  test('typed refresh completion preserves stale status for dirty routed files', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      const document = await vscode.workspace.openTextDocument(workspaceFileUri('src/lib.rs'));
      context.controller.markWorkspaceStale(document);

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'completed',
        attempt_id: 'dirty-refresh',
        snapshot_id: 'snapshot:dirty-refresh'
      });

      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT));
      assert.ok(!context.status.text.includes('$(warning)'), context.status.text);
      assert.strictEqual(
        (context.status.backgroundColor as { id?: string } | undefined)?.id,
        undefined,
        'unsaved-buffer stale must not use statusBarItem.warningBackground'
      );
      assert.ok(String(context.status.tooltip).includes('unsaved routed-file changes remain'));
      assert.ok(String(context.status.tooltip).includes('Current diagnostics describe the last saved workspace state.'));
    } finally {
      await context.dispose();
    }
  });

  test('typed succeeded status discloses limited run statuses instead of completed', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      const emitSucceededWithRunStatus = (runStatus: string) => {
        context.client.emitNotification('ripr/analysisStatus', {
          schema_version: '0.1',
          tool: 'ripr',
          kind: 'analysis_status',
          state: 'succeeded',
          run_status: runStatus,
          attempt_id: 'run-1',
          snapshot_id: 'snapshot:run-1'
        });
      };
      const assertDegraded = (expectedLines: string[]) => {
        // Degraded presentations use the dedicated analysisLimited status
        // kind: warning icon and text, never the healthy
        // `$(check) ripr: diagnostics` presentation.
        assert.ok(context.status.text.includes('$(warning) ripr: limited'), context.status.text);
        assert.ok(!context.status.text.includes('ripr: diagnostics'), context.status.text);
        const tooltip = String(context.status.tooltip);
        for (const expected of expectedLines) {
          assert.ok(tooltip.includes(expected), tooltip);
        }
      };

      // Git-timeout shape: a limited snapshot may carry zero findings, so the
      // summary must not read as a healthy completion.
      emitSucceededWithRunStatus('limited');
      assertDegraded([
        'ripr analysis completed with limited evidence.',
        'for example a git invocation timeout',
        'findings may be missing',
        'Next safe action: Run ripr: Refresh Full Analysis'
      ]);

      emitSucceededWithRunStatus('cache_limited');
      assertDegraded([
        'ripr analysis completed with a limited evidence cache.',
        'Gap-artifact cache entries were rejected this refresh',
        'Next safe action: Rerun ripr check to regenerate the rejected gap-artifact reports'
      ]);

      emitSucceededWithRunStatus('limited_partial_scope');
      assertDegraded([
        'ripr analysis completed on a bounded partition of the diff.',
        'the remainder was not evaluated',
        'Next safe action: Run ripr: Show Main Analysis Limit to see which budget stopped the run (RIPR_PARTIAL_DIFF_FILE_BUDGET or RIPR_PARTIAL_DIFF_LINE_BUDGET), raise it or narrow the diff'
      ]);

      emitSucceededWithRunStatus('limited_incomplete_input');
      assertDegraded([
        'ripr analysis completed with incomplete input.',
        'The run input was incomplete',
        'Next safe action: Run ripr: Refresh Full Analysis'
      ]);
    } finally {
      await context.dispose();
    }
  });

  test('typed unavailable_languages status names the language in the status bar, not message text (#8585)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      const emit = (extra: Record<string, unknown>) => {
        context.client.emitNotification('ripr/analysisStatus', {
          schema_version: '0.1',
          tool: 'ripr',
          kind: 'analysis_status',
          state: 'succeeded',
          run_status: 'limited_incomplete_input',
          attempt_id: 'run-lang',
          snapshot_id: 'snapshot:run-lang',
          ...extra
        });
      };

      emit({
        unavailable_languages: [
          {
            language: 'python',
            file_count: 2,
            recovery: 'add "python" to [languages] enabled in ripr.toml, then restart the language server'
          }
        ]
      });
      assert.ok(context.status.text.includes('$(warning) ripr: language off'), context.status.text);
      assert.ok(!context.status.text.includes('ripr: limited'), context.status.text);
      const tooltip = String(context.status.tooltip);
      assert.ok(tooltip.includes('did not analyze changed python (2 files)'), tooltip);
      assert.ok(tooltip.includes('not an all-clear'), tooltip);
      assert.ok(tooltip.includes('Add "python" to [languages] enabled in ripr.toml'), tooltip);

      // Without the typed row the same run status keeps the generic
      // incomplete-input presentation: nothing is parsed out of message text.
      emit({ unavailable_languages: [], limitations: ['python changed 2 file(s), but the preview adapter was not enabled'] });
      assert.ok(context.status.text.includes('$(warning) ripr: limited'), context.status.text);
      assert.ok(!context.status.text.includes('language off'), context.status.text);

      // A malformed row fails closed to the generic presentation.
      emit({ unavailable_languages: [{ language: 7 }] });
      assert.ok(context.status.text.includes('$(warning) ripr: limited'), context.status.text);

      // Stale evidence keeps its own presentation over the language row.
      emit({
        run_status: 'stale',
        unavailable_languages: [{ language: 'python', file_count: 1 }]
      });
      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT), context.status.text);
    } finally {
      await context.dispose();
    }
  });

  test('limited status prefers the degraded component recovery route over the canned refresh step (#5004)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'limited',
        attempt_id: 'run-gap-ledger',
        snapshot_id: 'snapshot:run-gap-ledger',
        components: [
          {
            component: 'diff',
            state: 'complete',
            kind: null,
            message: null,
            findings_trustworthy: true,
            recovery: null,
            snapshot_identity: 'snapshot:run-gap-ledger'
          },
          {
            component: 'gap_ledger',
            state: 'failed',
            kind: 'gap_ledger_parse_failed',
            message: 'gap diagnostics skipped: ledger parse failed',
            findings_trustworthy: true,
            recovery: 'run ripr check to regenerate the gap decision ledger',
            snapshot_identity: 'snapshot:run-gap-ledger'
          }
        ]
      });

      assert.ok(context.status.text.includes('$(warning) ripr: limited'), context.status.text);
      const tooltip = String(context.status.tooltip);
      // The artifact-derived failure can only be repaired outside the editor,
      // so the nextStep must name the server-published recovery route, not
      // the editor refresh that would re-read the same corrupt artifact.
      assert.ok(
        tooltip.includes('Next safe action: Run ripr check to regenerate the gap decision ledger'),
        tooltip
      );
      assert.ok(!tooltip.includes('Next safe action: Run ripr: Refresh Full Analysis'), tooltip);
    } finally {
      await context.dispose();
    }
  });

  test('limited status surfaces findings_trustworthy false as untrustworthy snapshot evidence (#5004)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'limited',
        attempt_id: 'run-git-timeout',
        snapshot_id: 'snapshot:run-git-timeout',
        components: [
          {
            component: 'diff',
            state: 'failed',
            kind: 'git_invocation_timeout',
            message: 'git diff timed out',
            findings_trustworthy: false,
            recovery: 'retry ripr.refreshDiagnostics',
            snapshot_identity: 'snapshot:run-git-timeout'
          }
        ]
      });

      assert.ok(context.status.text.includes('$(warning) ripr: limited'), context.status.text);
      const tooltip = String(context.status.tooltip);
      // The degraded diff published zero findings; "no diagnostics" must not
      // read as "no exposure" for this snapshot.
      assert.ok(
        tooltip.includes(
          'Published findings are not trustworthy evidence for this snapshot (diff failed (git_invocation_timeout)).'
        ),
        tooltip
      );
      assert.ok(tooltip.includes('Next safe action: Retry ripr: Refresh Full Analysis'), tooltip);
    } finally {
      await context.dispose();
    }
  });

  test('limited status keeps the canned refresh step when no degraded component names a recovery (#5004)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'limited',
        attempt_id: 'run-no-recovery',
        snapshot_id: 'snapshot:run-no-recovery',
        components: [
          {
            component: 'seam_inventory',
            state: 'deferred',
            kind: 'interactive_refresh_deferral',
            message: null,
            findings_trustworthy: true,
            recovery: 'run ripr.refreshDiagnostics for the full seam inventory',
            snapshot_identity: 'snapshot:run-no-recovery'
          },
          {
            component: 'diff',
            state: 'limited',
            kind: 'budget_exhausted',
            message: 'static limit reached',
            findings_trustworthy: true,
            recovery: null,
            snapshot_identity: 'snapshot:run-no-recovery'
          }
        ]
      });

      assert.ok(context.status.text.includes('$(warning) ripr: limited'), context.status.text);
      const tooltip = String(context.status.tooltip);
      // No degraded component carries a recovery, and the deferred component's
      // recovery must not be promoted: the canned refresh step is the fallback.
      assert.ok(
        tooltip.includes('Next safe action: Run ripr: Refresh Full Analysis to retry the analysis and restore the missing evidence.'),
        tooltip
      );
      assert.ok(!tooltip.includes('not trustworthy evidence'), tooltip);
    } finally {
      await context.dispose();
    }
  });

  test('activation with no project says the folder is open and how to start (#20402)', async () => {
    const root = await fs.mkdtemp(path.join(os.tmpdir(), 'ripr-idle-no-project-'));
    const folder = { uri: vscode.Uri.file(root), name: 'idle', index: 0 };
    const context = createControllerTestContext({ workspaceRoot: folder.uri.fsPath });
    try {
      await fs.writeFile(path.join(root, 'package.json'), '{}\n');
      await startServerOnActivationIfAnalyzable(context.controller, fakeOutputChannel(), [folder]);

      assert.strictEqual(context.client.startCalls, 0, 'the idle state must not start a server');
      assert.strictEqual(context.status.text, '$(debug-start) ripr: no project found');
      assert.strictEqual(context.status.command, 'ripr.restartServer');
      assert.strictEqual(context.status.backgroundColor, undefined);
      const tooltip = String(context.status.tooltip);
      const reports = [tooltip, await showStatusReport(context), await diagnoseSetupReport(context)];
      for (const report of reports) {
        assertReportIncludes(report, [
          'ripr found no project it recognizes in the open folder, so it has not started analysis.',
          'Looked for Cargo.toml, ripr.toml, pyproject.toml',
          'run ripr: Restart Server to start analysis here anyway',
          `Workspace: ${folder.uri.fsPath}`,
          'ripr server state: ripr_not_started',
          'Server started: no; not started because no project was found'
        ]);
        for (const untrue of ['not open', 'ripr_missing', 'Open a workspace folder', 'server has not started.']) {
          assert.ok(!report.includes(untrue), `idle report must not say ${untrue}\n\n${report}`);
        }
      }
      assert.strictEqual(context.client.startCalls, 0);

      // The named recovery starts the session and clears the idle state.
      await context.controller.restart();
      assert.strictEqual(context.client.startCalls, 1);
      assert.strictEqual(context.status.command, 'ripr.showStatus');
      assert.ok(!context.status.text.includes('no project found'), context.status.text);
    } finally {
      await context.dispose();
      await fs.rm(root, { force: true, recursive: true });
    }
  });

  test('incomplete input names the server recovery instead of a refresh retry (#20402)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'limited_incomplete_input',
        attempt_id: 'run-below-cargo-root',
        snapshot_id: 'snapshot:run-below-cargo-root',
        analysis_outcome: {
          kind: 'partial_with_limitations',
          limitations: [{
            kind: 'producer_failure',
            recovery: {
              kind: 'inspect_failure',
              detail: 'Run ripr from a Cargo workspace root (or restore the missing Cargo.toml), then re-run the analysis.'
            }
          }]
        }
      });

      const tooltip = String(context.status.tooltip);
      assertReportIncludes(tooltip, [
        'Next safe action: Run ripr from a Cargo workspace root (or restore the missing Cargo.toml), then re-run the analysis.',
        'Evidence freshness: limited; evidence is incomplete, see the next safe action'
      ]);
      assert.ok(!tooltip.includes('retry the analysis'), tooltip);
      assert.ok(!tooltip.includes('for full evidence'), tooltip);
    } finally {
      await context.dispose();
    }
  });

  test('the withheld-findings hint offers one quick fix that opens ripr.diagnosticProfile (#17414)', () => {
    const range = new vscode.Range(2, 0, 2, 10);
    const hint = new vscode.Diagnostic(range, 'ripr: 1 finding not shown', vscode.DiagnosticSeverity.Hint);
    hint.source = 'ripr';
    hint.code = WITHHELD_FINDINGS_DIAGNOSTIC_CODE;
    const [action, ...rest] = withheldFindingsCodeActions([hint]);
    assert.ok(action, 'the hint must offer an action');
    assert.strictEqual(rest.length, 0);
    assert.strictEqual(action.title, SHOW_WITHHELD_FINDINGS_ACTION_TITLE);
    assert.ok(action.kind?.contains(vscode.CodeActionKind.QuickFix), String(action.kind?.value));
    assert.deepStrictEqual(action.diagnostics, [hint]);
    assert.strictEqual(action.command?.command, 'workbench.action.openSettings');
    assert.deepStrictEqual(action.command?.arguments, ['ripr.diagnosticProfile']);
    assert.ok(action.title.includes('ripr.diagnosticProfile'), action.title);

    // The code arrives as `{ value, target }` when the server links it.
    const linked = new vscode.Diagnostic(range, 'linked', vscode.DiagnosticSeverity.Hint);
    linked.source = 'ripr';
    linked.code = { value: WITHHELD_FINDINGS_DIAGNOSTIC_CODE, target: vscode.Uri.parse('https://example.invalid/code') };
    assert.strictEqual(withheldFindingsCodeActions([linked]).length, 1);

    // Controls: a ripr finding, a foreign source with the same code, and an
    // empty context offer nothing.
    const finding = new vscode.Diagnostic(range, 'weak', vscode.DiagnosticSeverity.Information);
    finding.source = 'ripr';
    finding.code = 'weakly_exposed';
    const foreign = new vscode.Diagnostic(range, 'other', vscode.DiagnosticSeverity.Hint);
    foreign.source = 'rust-analyzer';
    foreign.code = WITHHELD_FINDINGS_DIAGNOSTIC_CODE;
    assert.deepStrictEqual(withheldFindingsCodeActions([finding, foreign]), []);
    assert.deepStrictEqual(withheldFindingsCodeActions([]), []);
  });

  test('limited status with every component complete names the static limit, not a retry', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      // The payload shape a real server sends when a finding carries a static
      // limit (an integration-test call path ripr cannot trace, observed on
      // the semver crate): no component degraded, the seam inventory only
      // deferred by the interactive refresh.
      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'limited',
        attempt_id: 'run-static-limit',
        snapshot_id: 'snapshot:run-static-limit',
        components: [
          {
            component: 'diff',
            state: 'complete',
            kind: null,
            message: null,
            findings_trustworthy: true,
            recovery: null,
            snapshot_identity: 'snapshot:run-static-limit'
          },
          {
            component: 'cache',
            state: 'complete',
            kind: null,
            message: null,
            findings_trustworthy: true,
            recovery: null,
            snapshot_identity: 'snapshot:run-static-limit'
          },
          {
            component: 'seam_inventory',
            state: 'deferred',
            kind: 'interactive_refresh_deferral',
            message: null,
            findings_trustworthy: true,
            recovery: 'run ripr.refresh (workspace/executeCommand) for the full spot inventory',
            snapshot_identity: 'snapshot:run-static-limit'
          }
        ]
      });

      // #19689: a refresh re-derives the same limit, so it is not a degraded
      // run and does not take the warning presentation.
      assert.ok(context.status.text.includes('$(info) ripr: static limit'), context.status.text);
      assert.ok(!context.status.text.includes('$(warning)'), context.status.text);
      assert.strictEqual(context.status.backgroundColor, undefined);
      const tooltip = String(context.status.tooltip);
      assert.ok(tooltip.includes('beyond what ripr can trace statically'), tooltip);
      assert.ok(tooltip.includes('Running the analysis again gives the same result.'), tooltip);
      assert.ok(tooltip.includes('Next safe action: Run ripr: Show Main Analysis Limit'), tooltip);
      assert.ok(
        tooltip.includes('Evidence freshness: current saved-workspace status reported by server refresh; some findings name a static analysis limit, which a refresh does not change'),
        tooltip
      );
      assert.ok(!tooltip.includes('run ripr: Refresh Full Analysis for full evidence'), tooltip);
      // Retrying re-derives the same finding-level limit; the canned retry
      // text and its "findings may be missing" claim must not appear.
      assert.ok(!tooltip.includes('retry the analysis'), tooltip);
      assert.ok(!tooltip.includes('findings may be missing'), tooltip);
    } finally {
      await context.dispose();
    }
  });

  test('limited partial scope keeps the budget remedy alongside the component recovery (#5004)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'limited_partial_scope',
        attempt_id: 'run-partial-plus-ledger',
        snapshot_id: 'snapshot:run-partial-plus-ledger',
        components: [
          {
            component: 'gap_ledger',
            state: 'failed',
            kind: 'gap_ledger_parse_failed',
            message: 'gap diagnostics skipped: ledger parse failed',
            findings_trustworthy: true,
            recovery: 'run ripr check to regenerate the gap decision ledger',
            snapshot_identity: 'snapshot:run-partial-plus-ledger'
          }
        ]
      });

      assert.ok(context.status.text.includes('$(warning) ripr: limited'), context.status.text);
      const tooltip = String(context.status.tooltip);
      // The artifact recovery does not widen the diff partition, so the canned
      // budget remedy must survive composition with the component recovery.
      assert.ok(
        tooltip.includes('Next safe action: Run ripr: Show Main Analysis Limit to see which budget stopped the run (RIPR_PARTIAL_DIFF_FILE_BUDGET or RIPR_PARTIAL_DIFF_LINE_BUDGET), raise it or narrow the diff, then run ripr: Refresh Full Analysis. Run ripr check to regenerate the gap decision ledger'),
        tooltip
      );
    } finally {
      await context.dispose();
    }
  });

  test('limited partial scope renders the server retry recovery over the canned refresh tail (#5999)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'limited_partial_scope',
        attempt_id: 'run-partial-retry-recovery',
        snapshot_id: 'snapshot:run-partial-retry-recovery',
        // #5999: the server declares this run retry-unlifted, so the client
        // must render the raise + restart route instead of a same-process
        // refresh that provably re-runs the identical partition.
        retry_command: null,
        retry_recovery: {
          kind: 'increase_configured_limit',
          detail: 'ripr.refresh re-runs the identical limited partition and cannot widen it; raise RIPR_PARTIAL_DIFF_FILE_BUDGET to at least 2, then restart the language server so the raised environment is read; raise further if this document is still reported not_analyzed'
        }
      });

      assert.ok(context.status.text.includes('$(warning) ripr: limited'), context.status.text);
      const tooltip = String(context.status.tooltip);
      assert.ok(
        tooltip.includes('Next safe action: ripr.refresh re-runs the identical limited partition and cannot widen it; raise RIPR_PARTIAL_DIFF_FILE_BUDGET to at least 2, then restart the language server'),
        tooltip
      );
      // The canned tail prescribes a refresh after raising the budget; the
      // running sidecar still reads the old environment, so it must be gone.
      assert.ok(
        !tooltip.includes('raise it or narrow the diff, then run ripr: Refresh Full Analysis'),
        tooltip
      );
    } finally {
      await context.dispose();
    }
  });

  test('limited status fails closed to the canned step for a malformed components payload (#5004)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'limited',
        attempt_id: 'run-malformed',
        snapshot_id: 'snapshot:run-malformed',
        // A version-mismatched or corrupted server may send a non-array; the
        // presentation must take the canned fallback instead of throwing.
        components: 'not-an-array'
      });

      assert.ok(context.status.text.includes('$(warning) ripr: limited'), context.status.text);
      const tooltip = String(context.status.tooltip);
      assert.ok(
        tooltip.includes('Next safe action: Run ripr: Refresh Full Analysis to retry the analysis and restore the missing evidence.'),
        tooltip
      );
      assert.ok(!tooltip.includes('not trustworthy evidence'), tooltip);
    } finally {
      await context.dispose();
    }
  });

  test('typed succeeded status discloses deferred seam evidence instead of completed', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'seams_deferred',
        attempt_id: 'save-1',
        snapshot_id: 'snapshot:save-1'
      });

      // Interactive saves always defer the spot inventory, so this is the
      // steady state after a save: disclosed by its own icon and text, but
      // not in warning colours (#17414 finding 7).
      assert.strictEqual(context.status.text, '$(history) ripr: changes checked');
      assert.strictEqual(
        (context.status.backgroundColor as { id?: string } | undefined)?.id,
        undefined,
        'deferred spot inventory must not use statusBarItem.warningBackground'
      );
      assert.ok(!context.status.text.includes('ripr: diagnostics'), context.status.text);
      const tooltip = String(context.status.tooltip);
      assert.ok(tooltip.includes('ripr analysis completed; spot and gap evidence is deferred.'), tooltip);
      assert.ok(tooltip.includes('Interactive saves defer the spot inventory'), tooltip);
      assert.ok(
        tooltip.includes('Next safe action: Run ripr: Refresh Full Analysis to compute the full spot inventory.'),
        tooltip
      );
    } finally {
      await context.dispose();
    }
  });

  test('deferred status after a save still names findings the profile hides (#19689)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      // A save defers spots on every run, so without the count here the
      // hidden findings only showed after a full refresh (#19689 finding 4).
      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'seams_deferred',
        attempt_id: 'save-hidden',
        snapshot_id: 'snapshot:save-hidden',
        withheld_findings: { count: 2, preview_count: 0, gap_count: 2, classes: [], recovery_route: null }
      });

      assert.strictEqual(context.status.text, '$(history) ripr: changes checked');
      assert.strictEqual(
        (context.status.backgroundColor as { id?: string } | undefined)?.id,
        undefined,
        'the after-save state keeps the default colour'
      );
      const tooltip = String(context.status.tooltip);
      assert.ok(
        tooltip.includes('ripr analysis completed; spot and gap evidence is deferred, and 2 finding(s) are hidden by the actionable diagnostic profile.'),
        tooltip
      );
      assert.ok(
        tooltip.includes('Next safe action: Run ripr: Refresh Full Analysis to compute the full spot inventory. To see the hidden findings, set ripr.diagnosticProfile to "full".'),
        tooltip
      );
    } finally {
      await context.dispose();
    }
  });

  test('limited run statuses do not gate repair packet copies as stale', async () => {
    const context = createControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({})
      }
    });
    try {
      await context.controller.start();

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'seams_deferred',
        attempt_id: 'save-1',
        snapshot_id: 'snapshot:save-1'
      });

      // The degraded disclosure must not reuse the stale kind's action gates:
      // the published snapshot is not stale, only seam evidence is deferred.
      await context.controller.copyCurrentRepairPacket();
      const copied = context.clipboardWrites.at(-1) ?? '';
      assert.ok(copied.includes('RIPR current repair packet'), copied);
      assert.ok(copied.includes('gap:rust:pricing:discount:threshold-boundary'), copied);
    } finally {
      await context.dispose();
    }
  });

  test('typed succeeded status keeps healthy presentation for full and unknown run statuses', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      const emitSucceededWithRunStatus = (runStatus: string | undefined) => {
        context.client.emitNotification('ripr/analysisStatus', {
          schema_version: '0.1',
          tool: 'ripr',
          kind: 'analysis_status',
          state: 'succeeded',
          run_status: runStatus,
          attempt_id: 'run-1',
          snapshot_id: 'snapshot:run-1'
        });
      };

      emitSucceededWithRunStatus('full');
      assert.ok(context.status.text.includes('$(check) ripr: diagnostics'), context.status.text);
      assert.ok(String(context.status.tooltip).includes('ripr saved-workspace analysis completed.'));

      // Unknown run_status values keep today's healthy presentation.
      emitSucceededWithRunStatus('not_yet_a_server_status');
      assert.ok(context.status.text.includes('$(check) ripr: diagnostics'), context.status.text);

      emitSucceededWithRunStatus(undefined);
      assert.ok(context.status.text.includes('$(check) ripr: diagnostics'), context.status.text);

      // Server run_status 'stale' uses the same neutral unsaved-buffer presentation (#5319).
      emitSucceededWithRunStatus('stale');
      assert.ok(context.status.text.includes('$(circle-outline)'), context.status.text);
      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT), context.status.text);
      assert.ok(!context.status.text.includes('$(warning)'), context.status.text);
      const staleTooltip = String(context.status.tooltip);
      assert.ok(staleTooltip.includes('ripr analysis completed with stale or limited evidence.'), staleTooltip);
      assert.ok(
        staleTooltip.includes('Next safe action: Run ripr: Restart Server after resolving the reported limitation.'),
        staleTooltip
      );
    } finally {
      await context.dispose();
    }
  });

  test('dirty routed files compose ahead of the deferred seam disclosure', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      const document = await vscode.workspace.openTextDocument(workspaceFileUri('src/lib.rs'));
      context.controller.markWorkspaceStale(document);

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'seams_deferred',
        attempt_id: 'dirty-deferred',
        snapshot_id: 'snapshot:dirty-deferred'
      });

      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT), context.status.text);
      const tooltip = String(context.status.tooltip);
      assert.ok(tooltip.includes('unsaved routed-file changes remain'), tooltip);
      assert.ok(tooltip.includes('Current diagnostics describe the last saved workspace state.'), tooltip);
    } finally {
      await context.dispose();
    }
  });

  test('status bar projects existing first useful action report', async () => {
    const context = createControllerTestContext({
      firstActionJson: JSON.stringify({
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'first_useful_action',
        status: 'actionable',
        audience: 'developer',
        action_kind: 'write_focused_test',
        title: 'Add equality-boundary discriminator test',
        selected: {
          path: 'src/lib.rs',
          line: 2,
          missing_discriminator: 'discount_threshold equality boundary'
        },
        target: {
          file: 'tests/pricing.rs',
          related_test: 'tests/pricing.rs::below_threshold_has_no_discount'
        },
        commands: {
          verify: 'ripr agent verify --root . --json',
          receipt: 'ripr agent receipt --root . --json'
        },
        warnings: []
      })
    });
    try {
      await context.controller.start();

      assert.ok(context.status.text.includes('ripr: first action'));
      assert.ok(String(context.status.tooltip).includes('Add equality-boundary discriminator test'));
      assert.ok(String(context.status.tooltip).includes('src/lib.rs:2'));
      assert.ok(String(context.status.tooltip).includes('discount_threshold equality boundary'));
      assert.ok(String(context.status.tooltip).includes('ripr agent verify --root . --json'));
      assert.strictEqual(context.runRiprCalls.length, 0);

      await context.controller.showStatus();
      assert.ok(context.outputLines.join('\n').includes('First useful action: Add equality-boundary discriminator test'));
      assert.ok(context.outputLines.join('\n').includes('Report: target/ripr/reports/first-useful-action.json'));
    } finally {
      await context.dispose();
    }
  });

  test('status model reports setup files found and missing', async () => {
    const context = createControllerTestContext({
      files: {
        'ripr.toml': '[languages]\nenabled = ["rust"]\n',
        'target/ripr/reports/first-useful-action.json': firstActionReport({}),
        'target/ripr/reports/gap-decision-ledger.json': '{"schema_version":"0.1"}',
        'target/ripr/agent/agent-receipt.json': '{"schema_version":"0.1"}'
      }
    });
    try {
      await context.controller.start();
      await context.controller.showStatus();

      const statusOutput = context.outputLines.join('\n');
      assert.ok(statusOutput.includes('Config: ripr.toml (found; found in current workspace'));
      assert.ok(statusOutput.includes('Artifact first useful action report: target/ripr/reports/first-useful-action.json (found; found in current workspace'));
      assert.ok(statusOutput.includes('Artifact gap decision ledger: target/ripr/reports/gap-decision-ledger.json (found; found in current workspace'));
      assert.ok(statusOutput.includes('Artifact editor agent receipt: target/ripr/agent/agent-receipt.json (found; found in current workspace'));
      assert.ok(statusOutput.includes('First useful action: Add equality-boundary discriminator test'));
      assert.ok(statusOutput.includes('ripr server state: ripr_version_ok (ripr 0.8.0+test)'));
      assert.ok(statusOutput.includes('Config state: config_found'));
      assert.ok(statusOutput.includes('Artifact directory state: artifact_dir_present'));
      assert.ok(statusOutput.includes('Server version: ripr 0.8.0+test'));
    } finally {
      await context.dispose();
    }
  });

  test('status model projects existing receipt state without producing receipts', async () => {
    await withControllerTestContext({
      files: {
        'target/ripr/reports/first-useful-action.json': firstActionReport({}),
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.showStatus();
      const statusOutput = context.outputLines.join('\n');
      assert.ok(statusOutput.includes('Receipt status: missing; no matching receipt was found for spot 67fc764ba37d77bd'));
      assert.ok(statusOutput.includes('Receipt command: ripr agent receipt --root . --json'));
      assert.ok(statusOutput.includes('No receipt movement is claimed.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/first-useful-action.json': firstActionReport({}),
        'target/ripr/agent/agent-receipt.json': agentReceipt({ movement: 'improved' })
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.showStatus();
      const statusOutput = context.outputLines.join('\n');
      assert.ok(statusOutput.includes('Receipt status: movement improved; matching receipt found for spot 67fc764ba37d77bd'));
      assert.ok(statusOutput.includes('does not prove runtime adequacy or gate eligibility'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/first-useful-action.json': firstActionReport({}),
        'target/ripr/agent/agent-receipt.json': agentReceipt({ movement: 'unchanged' })
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.showStatus();
      const statusOutput = context.outputLines.join('\n');
      assert.ok(statusOutput.includes('Receipt status: movement unchanged; matching receipt found for spot 67fc764ba37d77bd'));
      assert.ok(statusOutput.includes('inspect the focused test and missing check'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/first-useful-action.json': firstActionReport({}),
        'target/ripr/agent/agent-receipt.json': agentReceipt({ seamId: 'different-seam' })
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.showStatus();
      const statusOutput = context.outputLines.join('\n');
      assert.ok(statusOutput.includes('Receipt status: gap mismatch; receipt spot different-seam does not match current spot 67fc764ba37d77bd'));
      assert.ok(statusOutput.includes('Receipt movement is not projected.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/first-useful-action.json': firstActionReport({
          generated_at: '2026-05-15T12:00:00Z'
        }),
        'target/ripr/agent/agent-receipt.json': agentReceipt({
          generatedAt: '2026-05-15T11:00:00Z',
          movement: 'improved'
        })
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.showStatus();
      const statusOutput = context.outputLines.join('\n');
      assert.ok(statusOutput.includes('Receipt status: stale; receipt for spot 67fc764ba37d77bd is older than the current first useful action report.'));
      assert.ok(statusOutput.includes('rerun verify/receipt before trusting movement'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/first-useful-action.json': firstActionReport({}),
        'target/ripr/agent/agent-receipt.json': agentReceipt({ repoRoot: '/tmp/not-this-workspace' })
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.showStatus();
      const statusOutput = context.outputLines.join('\n');
      assert.ok(statusOutput.includes('Receipt status: wrong root; receipt root /tmp/not-this-workspace does not match this workspace.'));
      assert.ok(statusOutput.includes('Receipt movement is not projected.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/first-useful-action.json': firstActionReport({}),
        'target/ripr/agent/agent-receipt.json': '{not-json'
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.showStatus();
      const statusOutput = context.outputLines.join('\n');
      assert.ok(statusOutput.includes('Receipt status: malformed; target/ripr/agent/agent-receipt.json could not be parsed as an agent receipt.'));
      assert.ok(statusOutput.includes('Receipt movement is not projected.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });
  });

  test('first-pr packet validation is read-only and fail-closed', async () => {
    const workspaceRoot = path.resolve('first-pr-workspace');

    const missing = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {}));
    assert.strictEqual(missing.state, 'missing');
    assert.strictEqual(missing.relativePath, 'target/ripr/reports/start-here.json');

    const repairable = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/first-pr/start-here.json': firstPrPacket({})
    }));
    assert.strictEqual(repairable.state, 'topRepairableGap');
    assert.strictEqual(repairable.relativePath, 'target/ripr/first-pr/start-here.json');
    assert.strictEqual(repairable.gapId, 'gap:pr:pricing:threshold-boundary');
    assert.strictEqual(repairable.canonicalGapId, 'gap:rust:pricing:discount:threshold-boundary');
    assert.strictEqual(repairable.changedBehavior, 'amount >= threshold');
    assert.strictEqual(
      repairable.currentEvidenceStrength,
      'Static evidence found related Rust test context, but the current proof is weak because the discriminator is missing.'
    );
    assert.strictEqual(repairable.missingDiscriminator, 'Equality-boundary assertion for the changed behavior.');
    assert.strictEqual(
      repairable.focusedProofIntent,
      'Add a focused boundary assertion in tests/pricing.rs: assert_eq!(discount(100, 100), 90).'
    );
    assert.strictEqual(
      repairable.staticEvidenceBoundary,
      'static advisory evidence only; not runtime proof, coverage adequacy, mutation confirmation, gate approval, or merge approval.'
    );
    assert.strictEqual(repairable.verifyCommand, 'cargo xtask fixtures boundary_gap');
    assert.strictEqual(
      repairable.receiptPath,
      'target/ripr/receipts/gap-pr-pricing-threshold-boundary.targeted-test-outcome.json'
    );
    assert.strictEqual(repairable.relatedTest, 'tests/pricing.rs::premium_customer_gets_discount');

    const noAction = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/start-here.json': firstPrPacket({
        status: 'no_action',
        selected: {
          state: 'empty_diff',
          reason: 'The PR diff is empty.'
        },
        commands: {}
      })
    }));
    assert.strictEqual(noAction.state, 'noAction');
    assert.strictEqual(noAction.selectedState, 'empty_diff');

    const blocked = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/start-here.json': firstPrPacket({
        status: 'blocked',
        selected: {
          state: 'blocked_artifact',
          message: 'The gap decision ledger is blocked.',
          next_command: 'ripr reports gap-ledger --repo-exposure target/ripr/reports/repo-exposure.json --out target/ripr/reports/gap-decision-ledger.json'
        },
        commands: {
          next: 'ripr reports gap-ledger --repo-exposure target/ripr/reports/repo-exposure.json --out target/ripr/reports/gap-decision-ledger.json'
        }
      })
    }));
    assert.strictEqual(blocked.state, 'blocked');

    const manualReview = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/start-here.json': firstPrPacket(manualReviewPacket())
    }));
    assert.strictEqual(manualReview.state, 'manualReview');
    assert.strictEqual(manualReview.selectedState, 'manual_review');
    assert.strictEqual(manualReview.nextCommand, 'ripr check --root . --base origin/main --format human-full');

    const mismatchedManualReview = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/start-here.json': firstPrPacket({ ...manualReviewPacket(), selected: { state: 'blocked_artifact' }, commands: {} })
    }));
    assert.strictEqual(mismatchedManualReview.state, 'malformed');

    // `ripr check` is admitted as the next step of a manual-review packet only.
    const reviewCommand = 'ripr check --root . --base origin/main --format human-full';
    const manualSelected = manualReviewPacket().selected as Record<string, unknown>;
    // A blocked packet keeps its state, and the editor offers none of its commands (#22585).
    const blockedWithReview = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/start-here.json': firstPrPacket({
        status: 'blocked',
        selected: { state: 'blocked_artifact', next_command: reviewCommand },
        commands: { next: reviewCommand }
      })
    }));
    assert.strictEqual(blockedWithReview.state, 'blocked');
    for (const command of [
      blockedWithReview.nextCommand,
      blockedWithReview.verifyCommand,
      blockedWithReview.receiptCommand
    ]) {
      assert.strictEqual(command, undefined, JSON.stringify(blockedWithReview));
    }

    const misplacedReviewCommands: Record<string, unknown>[] = [
      {
        ...manualReviewPacket(),
        selected: { ...manualSelected, verify_command: reviewCommand }
      },
      {
        ...manualReviewPacket(),
        commands: { next: reviewCommand, regenerate: 'ripr check --root elsewhere' }
      },
      {
        ...manualReviewPacket(),
        selected: { ...manualSelected, next_command: `${reviewCommand} && rm -rf .` },
        commands: {}
      },
      {
        ...manualReviewPacket(),
        selected: { ...manualSelected, next_command: 'ripr checkout' },
        commands: {}
      }
    ];
    for (const packet of misplacedReviewCommands) {
      const refused = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
        'target/ripr/reports/start-here.json': firstPrPacket(packet)
      }));
      assert.strictEqual(refused.state, 'unsafeCommand', JSON.stringify(packet));
    }

    const malformed = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/start-here.json': '{not-json'
    }));
    assert.strictEqual(malformed.state, 'malformed');

    const unsupported = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/start-here.json': firstPrPacket({ kind: 'first_useful_action' })
    }));
    assert.strictEqual(unsupported.state, 'unsupportedSchema');

    const unsupportedSelectedState = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/start-here.json': firstPrPacket({
        selected: {
          state: 'future_state'
        }
      })
    }));
    assert.strictEqual(unsupportedSelectedState.state, 'unsupportedSchema');

    const wrongRoot = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/start-here.json': firstPrPacket({ root: '../other-workspace' })
    }));
    assert.strictEqual(wrongRoot.state, 'wrongRoot');

    const workspaceWithSpaces = path.resolve('first-pr workspace with spaces');
    const equivalentRoot = await readFirstPrPacketStatus(workspaceWithSpaces, firstPrReadFile(workspaceWithSpaces, {
      'target/ripr/reports/start-here.json': firstPrPacket({ root: path.join(workspaceWithSpaces, '.') })
    }));
    assert.strictEqual(equivalentRoot.state, 'topRepairableGap');

    if (process.platform === 'win32') {
      const windowsRoot = path.resolve('first-pr-windows-root');
      const windowsNormalizedRoot = await readFirstPrPacketStatus(windowsRoot, firstPrReadFile(windowsRoot, {
        'target/ripr/reports/start-here.json': firstPrPacket({ root: windowsRoot.toUpperCase() })
      }));
      assert.strictEqual(windowsNormalizedRoot.state, 'topRepairableGap');
    }

    const unsafeCommand = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/start-here.json': firstPrPacket({
        commands: {
          verify: 'cargo xtask fixtures boundary_gap; rm -rf target'
        }
      })
    }));
    assert.strictEqual(unsafeCommand.state, 'unsafeCommand');

    // Python and TypeScript first-PR packets carry the test runner's own verify
    // command; TypeScript's must run the installed binary, never fetch one.
    const verifyPacketState = async (verify: string) => {
      const packet = JSON.parse(firstPrPacket({ commands: { verify } })) as Record<string, unknown>;
      (packet.selected as Record<string, unknown>).verify_command = verify;
      return (await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
        'target/ripr/reports/start-here.json': JSON.stringify(packet)
      }))).state;
    };
    for (const verify of [
      'python -m pytest tests/test_pricing.py::test_calculate_discount_smoke',
      '.venv/bin/python -m pytest tests/test_pricing.py::test_calculate_discount_smoke',
      'venv/bin/python -m pytest tests/test_pricing.py::test_calculate_discount_smoke',
      'npx --no-install jest tests/discount.test.ts',
      'pnpm exec vitest run src/util.test.ts',
      'yarn ava tests/math.test.ts',
      'npx --no-install mocha test/age.spec.js',
      'bun run jest tests/discount.test.ts',
      'npm test -- tests/math.test.ts',
      // The two options a producer emits (#17346, #20657).
      'npx --no-install jest --coverage=false tests/discount.test.ts',
      'pnpm exec jest --coverage=false tests/token.test.ts',
      "npx --no-install jest --coverage=false --runTestsByPath 'pages/[id]/x.test.ts'"
    ]) {
      assert.strictEqual(await verifyPacketState(verify), 'topRepairableGap', verify);
    }
    for (const verify of [
      'npx jest tests/discount.test.ts',
      'bunx vitest run src/util.test.ts',
      'pnpm dlx jest tests/discount.test.ts',
      'yarn add jest',
      'npx --no-install jest ../outside/discount.test.ts',
      'python -m pytest ../outside/test_pricing.py',
      'npx --no-install jest --config other.config.js tests/discount.test.ts',
      'npx --no-install jest --coverage=false --config other.config.js tests/discount.test.ts',
      'npx --no-install jest tests/discount.test.ts --coverage=false',
      'npx --no-install jest --coverage=false --runTestsByPath --config other.config.js tests/discount.test.ts',
      'npx --no-install jest --coverage=false --runTestsByPath ../outside/discount.test.ts',
      'npx --no-install vitest run --coverage=false tests/discount.test.ts',
      'node --test --import ./setup.mjs tests/math.test.ts',
      'npm test -- --watch tests/math.test.ts',
      'node --test /tmp/outside.test.js',
      'python -m pytest ..',
      '.venv/bin/python -m pip install requests',
      '.venv/bin/python -m pytest -p plugin tests/test_pricing.py',
      '.venv/bin/python -m pytest ../outside/test_pricing.py',
      '/opt/venv/bin/python -m pytest tests/test_pricing.py',
      'venv/bin/python3 -m pytest tests/test_pricing.py',
      // Built at runtime so the local-context policy does not read the
      // fixture as a machine path.
      `npx --no-install jest ${'C'}:/outside/discount.test.ts`
    ]) {
      assert.strictEqual(await verifyPacketState(verify), 'unsafeCommand', verify);
    }

    // The package-local config the package's own script names, once and in the
    // producer's place (#17346).
    for (const verify of [
      'npx --no-install jest --config ./scripts/jest/Jest.config.js --coverage=false tests/a.test.ts',
      "yarn jest --config 'conf/unit jest.js' --coverage=false tests/a.test.ts",
      'pnpm exec vitest run --config vite.test.config.ts src/util.test.ts'
    ]) {
      assert.strictEqual(await verifyPacketState(verify), 'topRepairableGap', verify);
    }
    for (const verify of [
      'npx --no-install jest --config a.js tests/a.test.ts',
      'npx --no-install jest --coverage=false --config a.js tests/a.test.ts',
      'npx --no-install jest --config ../jest.config.js --coverage=false tests/a.test.ts',
      'npx --no-install jest --config .. --coverage=false tests/a.test.ts',
      'npx --no-install jest --config /tmp/jest.config.js --coverage=false tests/a.test.ts',
      'npx --no-install jest --config ~/jest.config.js --coverage=false tests/a.test.ts',
      'npx --no-install jest --config --watch --coverage=false tests/a.test.ts',
      "npx --no-install jest --config '$HOME/jest.js' --coverage=false tests/a.test.ts",
      'npx --no-install jest --config a.js --config b.js --coverage=false tests/a.test.ts',
      'npx --no-install jest --config a.js --coverage=false --config b.js tests/a.test.ts',
      'npx --no-install jest --config=a.js --coverage=false tests/a.test.ts',
      'npx --no-install jest --config a.js --coverage=false --watch tests/a.test.ts',
      'npx --no-install jest --config',
      'npx jest --config a.js --coverage=false tests/a.test.ts',
      'npx --no-install mocha --config a.js tests/a.test.ts',
      'npx --no-install vitest run --config ../vite.config.ts tests/a.test.ts',
      'npx --no-install vitest run --config a.ts --config b.ts tests/a.test.ts'
    ]) {
      assert.strictEqual(await verifyPacketState(verify), 'unsafeCommand', verify);
    }

    // #4265: the CLI anchors the packet redirect at --root; a redirect that
    // leaves the workspace is refused even though no metacharacter is.
    const agentPacketTo = (target: string) => firstPrPacket({
      commands: {
        verify: 'cargo xtask fixtures boundary_gap',
        agent_packet: `ripr agent packet --root . --gap-id ${serverShellArg('gap:pr:amount>=threshold')} --json > ${target}`
      }
    });
    const anchoredPacket = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/start-here.json': agentPacketTo(
        serverShellArg(`${workspaceRoot.replace(/\\/g, '/')}/target/ripr/workflow/agent-packet.json`)
      )
    }));
    assert.strictEqual(anchoredPacket.state, 'topRepairableGap');
    const escapingPacket = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/start-here.json': agentPacketTo(`${path.resolve('/elsewhere').replace(/\\/g, '/')}/.bashrc`)
    }));
    assert.strictEqual(escapingPacket.state, 'unsafeCommand');

    const unsafePathPacket = JSON.parse(firstPrPacket({})) as Record<string, unknown>;
    unsafePathPacket.selected = {
      ...(unsafePathPacket.selected as Record<string, unknown>),
      repair: {
        related_test: '../outside.rs::test_escape',
        route: 'AddBoundaryAssertion',
        target_file: 'tests/pricing.rs'
      }
    };
    const unsafePath = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/start-here.json': JSON.stringify(unsafePathPacket)
    }));
    assert.strictEqual(unsafePath.state, 'unsafePath');

    const unsafeInputPath = await readFirstPrPacketStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/start-here.json': firstPrPacket({
        inputs: {
          gap_ledger: '../gap-decision-ledger.json'
        }
      })
    }));
    assert.strictEqual(unsafeInputPath.state, 'unsafePath');
  });

  test('actionable gap queue validation is read-only and fail-closed', async () => {
    const workspaceRoot = path.resolve('queue-workspace');

    const missing = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {}));
    assert.strictEqual(missing.state, 'missing');

    const ready = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/actionable-gaps.json': actionableGapsReport({})
    }));
    assert.strictEqual(ready.state, 'topActionableGap');
    assert.strictEqual(ready.canonicalGapId, 'gap:rust:pricing:discount:threshold-boundary');
    assert.strictEqual(ready.topRepair, 'add_boundary_assertion');
    assert.strictEqual(ready.relatedTest, 'tests/pricing.rs::premium_customer_gets_discount');
    assert.strictEqual(ready.verifyCommand, 'ripr agent verify --root . --json');

    const missingIdentityPacket = JSON.parse(actionableGapsReport({})) as Record<string, unknown>;
    delete (missingIdentityPacket.packets as Array<Record<string, unknown>>)[0].canonical_gap_id;
    const missingIdentity = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/actionable-gaps.json': JSON.stringify(missingIdentityPacket)
    }));
    assert.strictEqual(missingIdentity.state, 'blocked');

    const noAction = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/actionable-gaps.json': actionableGapsReport({
        summary: {
          actionable_gaps: 0,
          packets_emitted: 0,
          public_projection_eligible_packets: 0,
          public_projection_excluded_packets: 0
        },
        packets: []
      })
    }));
    assert.strictEqual(noAction.state, 'noAction');

    const malformed = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/actionable-gaps.json': '{not-json'
    }));
    assert.strictEqual(malformed.state, 'malformed');

    const unsupportedSchema = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/actionable-gaps.json': actionableGapsReport({ schema_version: '9.9' })
    }));
    assert.strictEqual(unsupportedSchema.state, 'unsupportedSchema');

    const wrongRoot = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/actionable-gaps.json': actionableGapsReport({ root: '../other-workspace' })
    }));
    assert.strictEqual(wrongRoot.state, 'wrongRoot');

    const stale = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/actionable-gaps.json': actionableGapsReport({ status: 'stale' })
    }));
    assert.strictEqual(stale.state, 'stale');

    const limited = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/actionable-gaps.json': actionableGapsReport({
        run_limitations: [
          {
            category: 'lane1_repo_exposure_timeout',
            phase: 'repo_exposure_generation'
          }
        ]
      })
    }));
    assert.strictEqual(limited.state, 'blocked');

    const reportOnly = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/actionable-gaps.json': actionableGapsReport({
        summary: {
          actionable_gaps: 0,
          packets_emitted: 1,
          public_projection_eligible_packets: 0,
          public_projection_excluded_packets: 0
        },
        packets: [
          {
            canonical_gap_id: 'gap:rust:pricing:report-only',
            gap_state: 'report_only',
            actionability: 'report_only',
            source_file: 'src/pricing.rs'
          }
        ]
      })
    }));
    assert.strictEqual(reportOnly.state, 'reportOnly');

    const staticLimitOnly = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/actionable-gaps.json': actionableGapsReport({
        summary: {
          actionable_gaps: 0,
          packets_emitted: 1,
          public_projection_eligible_packets: 0,
          public_projection_excluded_packets: 0
        },
        packets: [
          {
            canonical_gap_id: 'gap:rust:pricing:static-limit',
            gap_state: 'static_limit_only',
            actionability: 'static_limit_only',
            source_file: 'src/pricing.rs',
            static_limit_kind: 'dynamic_dispatch'
          }
        ]
      })
    }));
    assert.strictEqual(staticLimitOnly.state, 'staticLimitOnly');

    const projectionExcludedPacket = JSON.parse(actionableGapsReport({})) as Record<string, unknown>;
    const packets = projectionExcludedPacket.packets as Array<Record<string, unknown>>;
    packets[0].repair_route_source = 'missing';
    packets[0].public_projection_eligible = false;
    packets[0].projection_exclusion_reasons = ['missing_repair_route'];
    const projectionExcluded = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/actionable-gaps.json': JSON.stringify(projectionExcludedPacket)
    }));
    assert.strictEqual(projectionExcluded.state, 'blocked');

    const unsafeCommandPacket = JSON.parse(actionableGapsReport({})) as Record<string, unknown>;
    (unsafeCommandPacket.packets as Array<Record<string, unknown>>)[0].verify_command =
      'ripr agent verify --root . --json; cargo test';
    const unsafeCommand = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/actionable-gaps.json': JSON.stringify(unsafeCommandPacket)
    }));
    assert.strictEqual(unsafeCommand.state, 'unsafeCommand');

    const queueVerifyState = async (verify: string) => {
      const queue = JSON.parse(actionableGapsReport({})) as Record<string, unknown>;
      (queue.packets as Array<Record<string, unknown>>)[0].verify_command = verify;
      return (await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
        'target/ripr/reports/actionable-gaps.json': JSON.stringify(queue)
      }))).state;
    };
    assert.notStrictEqual(await queueVerifyState('npx --no-install jest tests/discount.test.ts'), 'unsafeCommand');
    assert.notStrictEqual(await queueVerifyState('python -m pytest tests/test_pricing.py::test_smoke'), 'unsafeCommand');
    assert.notStrictEqual(await queueVerifyState('.venv/bin/python -m pytest tests/test_pricing.py::test_smoke'), 'unsafeCommand');
    assert.strictEqual(await queueVerifyState('.venv/bin/python -m pip install requests'), 'unsafeCommand');
    assert.strictEqual(await queueVerifyState('.venv/bin/python -m pytest -p plugin tests/test_pricing.py'), 'unsafeCommand');
    assert.strictEqual(await queueVerifyState('npx jest tests/discount.test.ts'), 'unsafeCommand');
    assert.strictEqual(await queueVerifyState('bunx vitest run src/util.test.ts'), 'unsafeCommand');
    assert.strictEqual(await queueVerifyState('npx --no-install jest ../outside/discount.test.ts'), 'unsafeCommand');
    assert.strictEqual(await queueVerifyState('python -m pytest -p plugin tests/test_pricing.py'), 'unsafeCommand');

    // #4265: a queue command may redirect into the workspace, not out of it.
    const queueVerifyTo = async (target: string) => {
      const queue = JSON.parse(actionableGapsReport({})) as Record<string, unknown>;
      (queue.packets as Array<Record<string, unknown>>)[0].verify_command =
        `ripr agent verify --root . --json > ${target}`;
      return (await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
        'target/ripr/reports/actionable-gaps.json': JSON.stringify(queue)
      }))).state;
    };
    assert.notStrictEqual(await queueVerifyTo('target/ripr/agent/agent-verify.json'), 'unsafeCommand');
    assert.strictEqual(await queueVerifyTo('../outside/agent-verify.json'), 'unsafeCommand');

    const unsafePathPacket = JSON.parse(actionableGapsReport({})) as Record<string, unknown>;
    (unsafePathPacket.packets as Array<Record<string, unknown>>)[0].target_test =
      '../outside.rs::test_escape';
    const unsafePath = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/actionable-gaps.json': JSON.stringify(unsafePathPacket)
    }));
    assert.strictEqual(unsafePath.state, 'unsafePath');

    const unsafeReceiptPathPacket = JSON.parse(actionableGapsReport({})) as Record<string, unknown>;
    (unsafeReceiptPathPacket.packets as Array<Record<string, unknown>>)[0].receipt_command_or_path =
      '../outside/agent-receipt.json';
    const unsafeReceiptPath = await readActionableGapQueueStatus(workspaceRoot, firstPrReadFile(workspaceRoot, {
      'target/ripr/reports/actionable-gaps.json': JSON.stringify(unsafeReceiptPathPacket)
    }));
    assert.strictEqual(unsafeReceiptPath.state, 'unsafePath');
  });

  test('status model projects first-pr packet state without producing packets', async () => {
    await withControllerTestContext({}, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('First PR packet: missing (not created yet; optional); target/ripr/reports/start-here.json was not found.'));
      assert.ok(statusOutput.includes('To create one later: after a repair has verify and receipt results, run ripr first-pr --root . for this workspace.'));
      // #17414: with no saved gap report, Show Status leads with the summary
      // and one plain repair-queue line. The repair block has nothing to add
      // without a report, so it is left out (#21100).
      const plainQueueLine = 'Repair queue: no saved gap report yet (target/ripr/reports/actionable-gaps.json).';
      assert.ok(statusOutput.includes(plainQueueLine), statusOutput);
      assert.ok(!/^Repair:$/m.test(statusOutput), statusOutput);
      assert.ok(!/fail_closed|not_available|cockpit/.test(statusOutput), statusOutput);
      assert.ok(statusOutput.indexOf(plainQueueLine) < statusOutput.indexOf('Workspace:'), statusOutput);
      const diagnosis = await diagnoseSetupReport(context);
      assert.ok(diagnosis.includes('First PR packet: missing (not created yet; optional); target/ripr/reports/start-here.json was not found.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/first-pr/start-here.json': firstPrPacket({})
      }
    }, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('First PR packet: top repairable gap available; target/ripr/first-pr/start-here.json is advisory.'));
      assert.ok(statusOutput.includes('Packet: target/ripr/first-pr/start-here.md'));
      assert.ok(statusOutput.includes('Gap identity: gap:rust:pricing:discount:threshold-boundary'));
      assert.ok(statusOutput.includes('Changed behavior: amount >= threshold'));
      assert.ok(statusOutput.includes('Current evidence strength: Static evidence found related Rust test context'));
      assert.ok(statusOutput.includes('Missing check: Equality-boundary assertion for the changed behavior.'));
      assert.ok(statusOutput.includes('Focused proof intent: Add a focused boundary assertion in tests/pricing.rs: assert_eq!(discount(100, 100), 90).'));
      assert.ok(statusOutput.includes('Verify: cargo xtask fixtures boundary_gap'));
      assert.ok(statusOutput.includes('Receipt: ripr agent receipt --root . --json'));
      assert.ok(statusOutput.includes('Receipt path: target/ripr/receipts/gap-pr-pricing-threshold-boundary.targeted-test-outcome.json'));
      assert.ok(statusOutput.includes('Boundary: static advisory evidence only; not runtime proof'));
      assert.ok(statusOutput.includes('does not prove runtime adequacy, mutation coverage, policy eligibility, or gate status'));
      const diagnosis = await diagnoseSetupReport(context);
      assert.ok(diagnosis.includes('First PR packet: top repairable gap available; target/ripr/first-pr/start-here.json is advisory.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/start-here.json': firstPrPacket({
          status: 'no_action',
          selected: {
            state: 'empty_diff',
            reason: 'The PR diff is empty.'
          },
          commands: {}
        })
      }
    }, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('First PR packet: no actionable gap; target/ripr/reports/start-here.json reports empty_diff.'));
      assert.ok(statusOutput.includes('No local first-pr repair action is projected from this packet.'));
      assert.ok(statusOutput.includes('No-action first-pr state does not prove runtime adequacy'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: { 'target/ripr/reports/start-here.json': firstPrPacket(manualReviewPacket()) }
    }, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('First PR packet: manual review needed; the analysis in target/ripr/reports/start-here.json finished.'));
      assert.ok(statusOutput.includes('Reason: src/pricing.rs:88: no test path for discount. Inspect the changed behavior'));
      assert.ok(statusOutput.includes('Next: ripr check --root . --base origin/main --format human-full'));
      assert.ok(!statusOutput.includes('Inspect or regenerate first-pr inputs'));
      assert.ok(!statusOutput.includes('not supported by this editor'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/start-here.json': firstPrPacket({
          status: 'blocked',
          selected: {
            state: 'stale_artifact',
            message: 'The gap decision ledger is stale.',
            next_command: 'cargo xtask first-pr'
          },
          commands: {
            next: 'cargo xtask first-pr'
          }
        })
      }
    }, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('First PR packet: stale; target/ripr/reports/start-here.json reports stale upstream evidence.'));
      assert.ok(statusOutput.includes('First PR packet repair claims are suppressed.'));
      assert.ok(!statusOutput.includes('top repairable gap available'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/start-here.json': firstPrPacket({})
      }
    }, async (context) => {
      await context.controller.start();
      const document = await vscode.workspace.openTextDocument(workspaceFileUri('src/lib.rs'));
      context.controller.markWorkspaceStale(document);
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('First PR packet: stale; target/ripr/reports/start-here.json exists, but editor evidence is stale.'));
      assert.ok(statusOutput.includes('Refresh saved-workspace evidence and rerun ripr first-pr --root . before inspecting or copying first-pr packet content.'));
      assert.ok(!statusOutput.includes('top repairable gap available'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/start-here.json': firstPrPacket({ root: '../other-workspace' })
      }
    }, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('First PR packet: wrong root; packet root ../other-workspace does not match this workspace.'));
      assert.ok(statusOutput.includes('Expected workspace root:'));
      assert.ok(statusOutput.includes('First PR packet repair claims are suppressed.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/start-here.json': '{not-json'
      }
    }, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('First PR packet: malformed; target/ripr/reports/start-here.json could not be parsed as a first-pr packet.'));
      assert.ok(statusOutput.includes('First PR packet repair claims are suppressed.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/start-here.json': firstPrPacket({
          commands: {
            verify: 'powershell -NoProfile -Command Get-ChildItem'
          }
        })
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.copyFirstPrVerifyCommand();
      assert.strictEqual(context.clipboardWrites.length, 0);
      assert.ok(context.infoMessages.at(-1)?.includes('unsafe command'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/start-here.json': firstPrPacket({
          commands: {
            verify: 'cargo xtask fixtures boundary_gap; rm -rf target'
          }
        })
      }
    }, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('First PR packet: unsafe command; target/ripr/reports/start-here.json contains a command payload outside the editor safety contract.'));
      assert.ok(statusOutput.includes('Copy-command first-pr packet actions are suppressed.'));
      assert.ok(!statusOutput.includes('top repairable gap available'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });
  });

  test('status model projects actionable gap queue state without producing packets', async () => {
    const currentFileQueue = JSON.parse(actionableGapsReport({})) as Record<string, unknown>;
    const currentFilePackets = currentFileQueue.packets as Array<Record<string, unknown>>;
    currentFilePackets[0].source_file = 'src/lib.rs';
    (currentFilePackets[0].primary_anchor as Record<string, unknown>).file = 'src/lib.rs';
    ((currentFilePackets[0].raw_findings as Array<Record<string, unknown>>)[0]).file = 'src/lib.rs';
    const document = await vscode.workspace.openTextDocument(workspaceFileUri('src/lib.rs'));
    await vscode.window.showTextDocument(document);
    try {
      await withControllerTestContext({
        files: {
          'target/ripr/reports/actionable-gaps.json': JSON.stringify(currentFileQueue)
        }
      }, async (context) => {
        await context.controller.start();
        const statusOutput = await showStatusReport(context);
        assert.ok(
          statusOutput.search(/^Repair:$/m) < statusOutput.indexOf('Workspace:'),
          statusOutput
        );
        assertReportIncludes(statusOutput, [
          'Saved gap report: 1 gap ready to repair (target/ripr/reports/actionable-gaps.json)',
          'This file: has the gap to repair first (src/lib.rs)',
          'Repair first: add_boundary_assertion',
          'Top repair gap: gap:rust:pricing:discount:threshold-boundary',
          'Related test or target: tests/pricing.rs::premium_customer_gets_discount',
          'Verify command: ripr agent verify --root . --json',
          'Receipt state: missing; command available (ripr agent receipt --root . --json)',
          'Next safe command: run ripr: Start or Continue Repair.'
        ]);
        assertReportIncludes(statusOutput, [
          'Actionable gap queue: top repair ready; target/ripr/reports/actionable-gaps.json is advisory.',
          'Top repair: add_boundary_assertion',
          'Gap identity: gap:rust:pricing:discount:threshold-boundary',
          'Changed behavior: amount >= threshold',
          'Why this matters: A related Rust test reaches this change, but no equality-boundary assertion was found.',
          'Missing check: amount == threshold',
          'Focused proof intent: Add exact assertion for amount == threshold.',
          'Related test: tests/pricing.rs::premium_customer_gets_discount',
          'Verify: ripr agent verify --root . --json',
          'Receipt: ripr agent receipt --root . --json',
          'does not prove runtime adequacy, mutation coverage, policy eligibility, or gate status'
        ]);
        assert.strictEqual(context.runRiprCalls.length, 0);
      });
    } finally {
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
    }

    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({
          summary: {
            actionable_gaps: 0,
            packets_emitted: 0,
            public_projection_eligible_packets: 0,
            public_projection_excluded_packets: 0
          },
          packets: []
        })
      }
    }, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assertReportIncludes(statusOutput, [
        'Saved gap report: the report lists nothing to repair (target/ripr/reports/actionable-gaps.json)',
        'This file: no file that ripr reads in this folder is active',
        'Receipt state: missing',
        'Next safe command: ripr actionable gap queue has no actionable gap; no current repair packet is available.'
      ]);
      assert.ok(statusOutput.includes('Actionable gap queue: no actionable gap; target/ripr/reports/actionable-gaps.json reports zero safe repair packets.'));
      assert.ok(statusOutput.includes('No local queue repair action is projected from this packet.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({
          run_limitations: [
            {
              category: 'lane1_repo_exposure_timeout',
              phase: 'repo_exposure_generation'
            }
          ]
        })
      }
    }, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('Actionable gap queue: blocked; target/ripr/reports/actionable-gaps.json has bounded run limitations or producer exclusion reasons.'));
      assert.ok(statusOutput.includes('Queue repair actions are suppressed.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': '{not-json'
      }
    }, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('Actionable gap queue: malformed; target/ripr/reports/actionable-gaps.json could not be parsed as an actionable-gaps packet.'));
      assert.ok(statusOutput.includes('Queue repair actions are suppressed.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({ root: '../other-workspace' })
      }
    }, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('Actionable gap queue: wrong root; queue root ../other-workspace does not match this workspace.'));
      assert.ok(statusOutput.includes('Queue repair actions are suppressed.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({ status: 'stale' })
      }
    }, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('Actionable gap queue: stale; target/ripr/reports/actionable-gaps.json reports stale upstream evidence.'));
      assert.ok(statusOutput.includes('Queue repair actions are suppressed.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({
          summary: {
            actionable_gaps: 0,
            packets_emitted: 1,
            public_projection_eligible_packets: 0,
            public_projection_excluded_packets: 0
          },
          packets: [
            {
              canonical_gap_id: 'gap:rust:pricing:report-only',
              gap_state: 'report_only',
              actionability: 'report_only',
              source_file: 'src/pricing.rs'
            }
          ]
        })
      }
    }, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('Actionable gap queue: report-only; target/ripr/reports/actionable-gaps.json has no repairable queue item.'));
      assert.ok(statusOutput.includes('No local queue repair action is projected from report-only evidence.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({
          summary: {
            actionable_gaps: 0,
            packets_emitted: 1,
            public_projection_eligible_packets: 0,
            public_projection_excluded_packets: 0
          },
          packets: [
            {
              canonical_gap_id: 'gap:rust:pricing:static-limit',
              gap_state: 'static_limit_only',
              actionability: 'static_limit_only',
              source_file: 'src/pricing.rs',
              static_limit_kind: 'dynamic_dispatch'
            }
          ]
        })
      }
    }, async (context) => {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);
      assert.ok(statusOutput.includes('Actionable gap queue: static-limit-only; target/ripr/reports/actionable-gaps.json has no repairable queue item.'));
      assert.ok(statusOutput.includes('Static-limit-only evidence is advisory and must not become a repair packet without a typed repair route.'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });
  });

  test('copyCurrentRepairPacket copies bounded queue packet for safe actionable state', async () => {
    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({})
      }
    }, async (context) => {
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await context.controller.start();
      await context.controller.copyCurrentRepairPacket();
      const packet = context.clipboardWrites.at(-1) ?? '';
      assert.ok(packet.includes('RIPR current repair packet'), packet);
      assert.ok(packet.includes('Repair this one canonical gap: gap:rust:pricing:discount:threshold-boundary.'), packet);
      assert.ok(packet.includes('Language: rust (stable)'), packet);
      assert.ok(packet.includes('Changed behavior: amount >= threshold'), packet);
      assert.ok(packet.includes('Why this matters: A related Rust test reaches this change, but no equality-boundary assertion was found.'), packet);
      assert.ok(packet.includes('Missing check: amount == threshold'), packet);
      assert.ok(packet.includes('Focused proof intent: Add exact assertion for amount == threshold.'), packet);
      assert.ok(packet.includes('Related test: tests/pricing.rs::premium_customer_gets_discount'), packet);
      assert.ok(packet.includes('Repair kind: add_boundary_assertion'), packet);
      assert.ok(packet.includes('Target assertion or output proof: assert_eq!(discount(100, 100), 90)'), packet);
      assert.ok(packet.includes('Run: ripr agent verify --root . --json'), packet);
      assert.ok(packet.includes('Record: ripr agent receipt --root . --json'), packet);
      assert.ok(packet.includes('Do not broaden scope beyond this one gap.'), packet);
      assert.ok(packet.includes('Do not treat this advisory static packet as a gate decision'), packet);
      assert.strictEqual(context.runRiprCalls.length, 0);
      assert.ok(context.infoMessages.at(-1)?.includes('current repair packet copied'));
    });
  });

  test('copyCurrentRepairPacket fails closed for no-action stale and unsafe queue states', async () => {
    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({
          summary: {
            actionable_gaps: 0,
            packets_emitted: 0,
            public_projection_eligible_packets: 0,
            public_projection_excluded_packets: 0
          },
          packets: []
        })
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.copyCurrentRepairPacket();
      assert.deepStrictEqual(context.clipboardWrites, []);
      assert.ok(context.infoMessages.at(-1)?.includes('no actionable gap'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({})
      }
    }, async (context) => {
      await context.controller.start();
      const document = await vscode.workspace.openTextDocument(workspaceFileUri('src/lib.rs'));
      context.controller.markWorkspaceStale(document);
      await context.controller.copyCurrentRepairPacket();
      assert.deepStrictEqual(context.clipboardWrites, []);
      assert.ok(context.infoMessages.at(-1)?.includes('requires current saved-workspace evidence'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    const unsafeCommandPacket = JSON.parse(actionableGapsReport({})) as Record<string, unknown>;
    (unsafeCommandPacket.packets as Array<Record<string, unknown>>)[0].verify_command =
      'ripr agent verify --root . --json; cargo test';
    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': JSON.stringify(unsafeCommandPacket)
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.copyCurrentRepairPacket();
      assert.deepStrictEqual(context.clipboardWrites, []);
      assert.ok(context.infoMessages.at(-1)?.includes('unsafe command'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    const missingRelatedTestPacket = JSON.parse(actionableGapsReport({})) as Record<string, unknown>;
    const missingRelatedTestPackets = missingRelatedTestPacket.packets as Array<Record<string, unknown>>;
    delete missingRelatedTestPackets[0].target_test;
    delete missingRelatedTestPackets[0].related_test_or_observer;
    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': JSON.stringify(missingRelatedTestPacket)
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.copyCurrentRepairPacket();
      assert.deepStrictEqual(context.clipboardWrites, []);
      assert.ok(context.infoMessages.at(-1)?.includes('missing required repair packet fields'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });
  });

  test('copyRepoGapMap copies read-only orientation for safe queue states', async () => {
    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({}),
        'target/ripr/agent/agent-receipt.json': agentReceipt({ movement: 'improved' }),
        'target/ripr/first-pr/start-here.json': firstPrPacket({})
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.copyRepoGapMap();
      const map = context.clipboardWrites.at(-1) ?? '';
      assert.ok(map.includes('RIPR repo gap map'), map);
      assert.ok(map.includes('Queue state: topActionableGap'), map);
      assert.ok(map.includes('Canonical gap id: gap:rust:pricing:discount:threshold-boundary'), map);
      assert.ok(map.includes('Related test: tests/pricing.rs::premium_customer_gets_discount'), map);
      assert.ok(map.includes('State: found'), map);
      assert.ok(map.includes('Movement: improved'), map);
      assert.ok(map.includes('First PR packet state'), map);
      assert.ok(map.includes('This map is read-only orientation.'), map);
      assert.ok(map.includes('not a gate decision, merge approval, runtime proof, mutation proof'), map);
      assert.strictEqual(context.runRiprCalls.length, 0);
      assert.ok(context.infoMessages.at(-1)?.includes('repo gap map copied'));
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({
          summary: {
            actionable_gaps: 0,
            packets_emitted: 0,
            public_projection_eligible_packets: 0,
            public_projection_excluded_packets: 0
          },
          packets: []
        })
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.copyRepoGapMap();
      const map = context.clipboardWrites.at(-1) ?? '';
      assert.ok(map.includes('RIPR repo gap map'), map);
      assert.ok(map.includes('Queue state: noAction'), map);
      assert.ok(map.includes('No top repair packet is available in state noAction.'), map);
      assert.strictEqual(context.runRiprCalls.length, 0);
    });
  });

  test('copyRepoGapMap suppresses unsafe and mismatched queue artifacts', async () => {
    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({ root: '../other-workspace' })
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.copyRepoGapMap();
      assert.deepStrictEqual(context.clipboardWrites, []);
      assert.ok(context.infoMessages.at(-1)?.includes('another workspace'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({ status: 'stale' })
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.copyRepoGapMap();
      assert.deepStrictEqual(context.clipboardWrites, []);
      assert.ok(context.infoMessages.at(-1)?.includes('stale'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    const unsafeCommandPacket = JSON.parse(actionableGapsReport({})) as Record<string, unknown>;
    (unsafeCommandPacket.packets as Array<Record<string, unknown>>)[0].verify_command =
      'ripr agent verify --root . --json; cargo test';
    await withControllerTestContext({
      files: {
        'target/ripr/reports/actionable-gaps.json': JSON.stringify(unsafeCommandPacket)
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.copyRepoGapMap();
      assert.deepStrictEqual(context.clipboardWrites, []);
      assert.ok(context.infoMessages.at(-1)?.includes('unsafe command'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });
  });

  test('editor adoption baseline keeps setup receipt and first-pr projection read-only', async () => {
    await withControllerTestContext({
      files: {
        'ripr.toml': '[languages]\nenabled = ["rust"]\n',
        'target/ripr/reports/actionable-gaps.json': actionableGapsReport({}),
        'target/ripr/reports/first-useful-action.json': firstActionReport({}),
        'target/ripr/agent/agent-receipt.json': agentReceipt({ movement: 'improved' }),
        'target/ripr/first-pr/start-here.json': firstPrPacket({}),
        'target/ripr/first-pr/start-here.md': '# RIPR first-pr packet\n'
      }
    }, async (context) => {
      await context.controller.start();
      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=8, diagnostics=1, files=1, findings=1, preview_findings=0, static_limits=0, seam_diagnostics=1, gap_artifacts=1, actionable_gap_artifacts=1, preview_gap_artifacts=0, no_action_gap_artifacts=0, gap_static_limits=0, gap_artifact_rejections=0, gap_artifact_rejection_kinds=, enabled_languages=1, enabled_language_names=rust, published_files=1, cleared_files=0'
      });

      const diagnosis = await diagnoseSetupReport(context);
      assertReportIncludes(diagnosis, [
        'ripr setup diagnosis:',
        'Server command: ripr',
        'Server version: ripr 0.8.0+test',
        'Config: ripr.toml (found',
        'Enabled languages: rust',
        'ripr validated 1 actionable gap artifact.',
        'Actionable gap queue: top repair ready; target/ripr/reports/actionable-gaps.json is advisory.',
        'Next safe action: Open the related test or copy a bounded repair packet',
        'Receipt status: movement improved; matching receipt found for spot 67fc764ba37d77bd',
        'First PR packet: top repairable gap available; target/ripr/first-pr/start-here.json is advisory.'
      ]);

      const statusOutput = await showStatusReport(context);
      assertReportIncludes(statusOutput, [
        'ripr validated 1 actionable gap artifact.',
        'Actionable gap queue: top repair ready; target/ripr/reports/actionable-gaps.json is advisory.',
        'Artifact first useful action report: target/ripr/reports/first-useful-action.json (found',
        'Receipt status: movement improved; matching receipt found for spot 67fc764ba37d77bd',
        'First PR packet: top repairable gap available; target/ripr/first-pr/start-here.json is advisory.',
        'Verify: cargo xtask fixtures boundary_gap',
        'Receipt: ripr agent receipt --root . --json',
        'does not prove runtime adequacy, mutation coverage, policy eligibility, or gate status'
      ]);
      assert.strictEqual(context.runRiprCalls.length, 0);
    });
  });

  test('first-pr packet actions copy bounded payloads for matching diagnostics', async () => {
    await withControllerTestContext({
      files: {
        'target/ripr/first-pr/start-here.json': firstPrPacket({}),
        'target/ripr/first-pr/start-here.md': '# RIPR first-pr packet\n'
      }
    }, async (context) => {
      await context.controller.start();

      await context.controller.copyFirstPrSummary();
      assert.ok(context.clipboardWrites.at(-1)?.includes('RIPR first-pr summary'));
      assert.ok(context.clipboardWrites.at(-1)?.includes('Gap identity: gap:rust:pricing:discount:threshold-boundary'));
      assert.ok(context.clipboardWrites.at(-1)?.includes('Changed behavior: amount >= threshold'));
      assert.ok(context.clipboardWrites.at(-1)?.includes('Current evidence strength: Static evidence found related Rust test context'));
      assert.ok(context.clipboardWrites.at(-1)?.includes('Missing check: Equality-boundary assertion for the changed behavior.'));
      assert.ok(context.clipboardWrites.at(-1)?.includes('Focused proof intent: Add a focused boundary assertion in tests/pricing.rs: assert_eq!(discount(100, 100), 90).'));
      assert.ok(context.clipboardWrites.at(-1)?.includes('Receipt path: target/ripr/receipts/gap-pr-pricing-threshold-boundary.targeted-test-outcome.json'));
      assert.ok(context.clipboardWrites.at(-1)?.includes('static advisory evidence only; not runtime proof'));
      assert.ok(context.clipboardWrites.at(-1)?.includes('Does not prove runtime adequacy'));

      await withCurrentFirstPrDiagnostic({
        canonical_gap_id: 'gap:rust:pricing:discount:threshold-boundary',
        gap_id: 'gap:pr:pricing:threshold-boundary'
      }, async () => {
        await context.controller.copyFirstPrRepairPacket();
        const repairPacket = context.clipboardWrites.at(-1) ?? '';
        assert.ok(repairPacket.includes('RIPR first-pr repair packet'), repairPacket);
        assert.ok(repairPacket.includes('Repair route: AddBoundaryAssertion'), repairPacket);
        assert.ok(repairPacket.includes('Changed behavior: amount >= threshold'), repairPacket);
        assert.ok(repairPacket.includes('Current evidence strength: Static evidence found related Rust test context'), repairPacket);
        assert.ok(repairPacket.includes('Missing check: Equality-boundary assertion for the changed behavior.'), repairPacket);
        assert.ok(repairPacket.includes('Focused proof intent: Add a focused boundary assertion in tests/pricing.rs: assert_eq!(discount(100, 100), 90).'), repairPacket);
        assert.ok(repairPacket.includes('Related test: tests/pricing.rs::premium_customer_gets_discount'), repairPacket);
        assert.ok(repairPacket.includes('Receipt path:'), repairPacket);
        assert.ok(repairPacket.includes('target/ripr/receipts/gap-pr-pricing-threshold-boundary.targeted-test-outcome.json'), repairPacket);
        assert.ok(repairPacket.includes('static advisory evidence only; not runtime proof'), repairPacket);
        assert.ok(repairPacket.includes('Do not broaden scope.'), repairPacket);

        await context.controller.copyFirstPrVerifyCommand();
        assert.strictEqual(context.clipboardWrites.at(-1), 'cargo xtask fixtures boundary_gap');

        await context.controller.copyFirstPrReceiptCommand();
        assert.strictEqual(context.clipboardWrites.at(-1), 'ripr agent receipt --root . --json');
      });

      assert.strictEqual(context.runRiprCalls.length, 0);
    });
  });

  test('first-pr packet actions open only safe workspace-local markdown packets', async () => {
    await writeWorkspaceFile('target/ripr/first-pr/start-here.md', '# RIPR first-pr packet\n');
    try {
      await withControllerTestContext({
        files: {
          'target/ripr/first-pr/start-here.json': firstPrPacket({}),
          'target/ripr/first-pr/start-here.md': '# RIPR first-pr packet\n'
        }
      }, async (context) => {
        await context.controller.start();
        await context.controller.openFirstPrPacket();

        const activeEditor = vscode.window.activeTextEditor;
        assert.ok(activeEditor, 'expected first-pr Markdown packet to open');
        assert.ok(
          activeEditor.document.uri.fsPath.replace(/\\/g, '/').endsWith('/target/ripr/first-pr/start-here.md'),
          activeEditor.document.uri.fsPath
        );
        assert.ok(context.infoMessages.at(-1)?.includes('Opened ripr first-pr packet'));
        assert.strictEqual(context.runRiprCalls.length, 0);
      });
    } finally {
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath('target/ripr/first-pr/start-here.md');
    }
  });

  test('first-pr packet diagnostic actions fail closed on mismatched or stale evidence', async () => {
    await withControllerTestContext({
      files: {
        'target/ripr/reports/start-here.json': firstPrPacket({})
      }
    }, async (context) => {
      await context.controller.start();

      await withCurrentFirstPrDiagnostic({
        canonical_gap_id: 'gap:rust:other',
        gap_id: 'gap:pr:other'
      }, async () => {
        await context.controller.copyFirstPrRepairPacket();
      });
      assert.strictEqual(context.clipboardWrites.length, 0);
      assert.ok(context.infoMessages.at(-1)?.includes('does not match the first-pr packet gap identity'));

      const document = await vscode.workspace.openTextDocument(workspaceFileUri('src/lib.rs'));
      await vscode.window.showTextDocument(document);
      context.controller.markWorkspaceStale(document);
      await context.controller.copyFirstPrSummary();
      assert.strictEqual(context.clipboardWrites.length, 0);
      assert.ok(context.infoMessages.at(-1)?.includes('current saved-workspace evidence'));

      await context.controller.copyFirstPrRegenerationGuidance();
      assert.ok(context.clipboardWrites.at(-1)?.includes('ripr first-pr --root .'));
      assert.ok(context.clipboardWrites.at(-1)?.includes('editor does not run the command'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });
  });

  test('first-pr packet actions suppress unsafe, malformed, and missing packet states', async () => {
    await withControllerTestContext({}, async (context) => {
      await context.controller.start();
      await context.controller.copyFirstPrSummary();
      assert.strictEqual(context.clipboardWrites.length, 0);
      assert.ok(context.infoMessages.at(-1)?.includes('first-pr packet is missing'));

      await context.controller.copyFirstPrRegenerationGuidance();
      assert.ok(context.clipboardWrites.at(-1)?.includes('ripr first-pr --root .'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/start-here.json': '{not-json'
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.copyFirstPrSummary();
      assert.strictEqual(context.clipboardWrites.length, 0);
      assert.ok(context.infoMessages.at(-1)?.includes('malformed or unsupported'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/start-here.json': firstPrPacket({ root: '../other-workspace' })
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.openFirstPrPacket();
      assert.strictEqual(context.clipboardWrites.length, 0);
      assert.ok(context.infoMessages.at(-1)?.includes('belongs to another workspace'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      files: {
        'target/ripr/reports/start-here.json': firstPrPacket({
          commands: {
            verify: 'cargo xtask fixtures boundary_gap; rm -rf target'
          }
        })
      }
    }, async (context) => {
      await context.controller.start();
      await context.controller.copyFirstPrVerifyCommand();
      assert.strictEqual(context.clipboardWrites.length, 0);
      assert.ok(context.infoMessages.at(-1)?.includes('unsafe command'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });
  });

  test('diagnoseSetup writes read-only setup report', async () => {
    const context = createControllerTestContext({
      files: {
        'ripr.toml': '[languages]\nenabled = ["rust"]\n',
        'target/ripr/reports/first-useful-action.json': firstActionReport({}),
        'target/ripr/reports/gap-decision-ledger.json': '{"schema_version":"0.1"}',
        'target/ripr/agent/agent-receipt.json': '{"schema_version":"0.1"}'
      }
    });
    try {
      await context.controller.start();
      await context.controller.diagnoseSetup();

      const report = context.outputLines.join('\n');
      assert.ok(report.includes('ripr setup diagnosis:'));
      assert.ok(report.includes('Status: ripr saved-workspace analysis is queued.'));
      assert.ok(report.includes('ripr server state: ripr_version_ok (ripr 0.8.0+test)'));
      assert.ok(report.includes('Workspace trust state: workspace_trusted'));
      assert.ok(report.includes('Config state: config_found'));
      assert.ok(report.includes('Artifact directory state: artifact_dir_present'));
      assert.ok(report.includes('Server version: ripr 0.8.0+test'));
      assert.ok(report.includes('Config: ripr.toml (found; found in current workspace'));
      assert.ok(report.includes('Artifact gap decision ledger: target/ripr/reports/gap-decision-ledger.json (found'));
      assert.ok(report.includes('First useful action: Add equality-boundary discriminator test'));
      assert.ok(report.includes('Limits: read-only setup diagnosis only'));
      assert.ok(context.infoMessages.at(-1)?.includes('setup diagnosis'));
    } finally {
      await context.dispose();
    }
  });

  test('diagnoseSetup distinguishes first-run and no-output states', async () => {
    await withControllerTestContext({ workspaceRoot: null }, async (context) => {
      await context.controller.start();
      const report = await diagnoseSetupReport(context);
      assertReportIncludes(report, [
        'Status: Open a workspace for ripr diagnostics.',
        'Workspace: not open',
        'Server started: no; workspace unavailable',
        'Config: ripr.toml (no workspace',
        'Next safe action: Open a workspace folder'
      ]);
      assert.strictEqual(context.client.startCalls, 0);
    });

    await withControllerTestContext({
      resolveFailure: {
        message: 'Configured ripr.server.path does not exist.',
        detail: 'Missing configured ripr server path for this test.',
        kind: 'other'
      }
    }, async (context) => {
      await context.controller.start();
      const report = await diagnoseSetupReport(context);
      assertReportIncludes(report, [
        'Status: ripr server is not available.',
        'Missing configured ripr server path for this test.',
        'Server: not resolved',
        'Server started: no; server unavailable',
        'Next safe action: Inspect the diagnostic, then retry or set ripr.server.path (ripr.server.downloadBaseUrl for a mirror). Then run ripr: Restart Server.'
      ]);
      assert.strictEqual(context.client.startCalls, 0);
    });

    await withControllerTestContext({}, async (context) => {
      await context.controller.start();
      const report = await diagnoseSetupReport(context);
      assertReportIncludes(report, [
        'Status: ripr saved-workspace analysis is queued.',
        'Server command: ripr',
        'ripr server state: ripr_version_ok (ripr 0.8.0+test)',
        'Server version: ripr 0.8.0+test',
        'Config: ripr.toml (missing',
        'Artifact first useful action report: target/ripr/reports/first-useful-action.json (missing',
        'Evidence freshness: pending refresh'
      ]);
    });

    await withControllerTestContext({
      files: {
        'ripr.toml': '[languages]\nenabled = ["rust"]\n'
      }
    }, async (context) => {
      await context.controller.start();
      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=1, diagnostics=0, files=0, findings=0, seam_diagnostics=0, enabled_languages=1, enabled_language_names=rust, published_files=0, cleared_files=0'
      });
      const report = await diagnoseSetupReport(context);
      assertReportIncludes(report, [
        'Status: ripr analysis completed with no actionable spot diagnostics.',
        'Config: ripr.toml (found',
        'Enabled languages: rust',
        'No ripr spot diagnostics were published',
        'disabled or unavailable preview languages stay silent'
      ]);
    });

    await withControllerTestContext({
      files: {
        'ripr.toml': '[languages]\nenabled = []\n'
      }
    }, async (context) => {
      await context.controller.start();
      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=2, diagnostics=0, files=0, findings=0, seam_diagnostics=0, enabled_languages=0, enabled_language_names=, published_files=0, cleared_files=0'
      });
      const report = await diagnoseSetupReport(context);
      assertReportIncludes(report, [
        'Status: ripr analysis completed with no enabled languages.',
        'Enabled languages: none',
        '[languages] enabled = []',
        'Next safe action: Edit ripr.toml [languages] enabled'
      ]);
    });

    await withControllerTestContext({}, async (context) => {
      await context.controller.start();
      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=3, diagnostics=0, files=0, findings=0, seam_diagnostics=0, gap_artifacts=0, actionable_gap_artifacts=0, preview_gap_artifacts=0, no_action_gap_artifacts=0, gap_static_limits=0, gap_artifact_rejections=1, gap_artifact_rejection_kinds=unavailable_language, enabled_languages=1, enabled_language_names=rust, published_files=0, cleared_files=0'
      });
      const report = await diagnoseSetupReport(context);
      assertReportIncludes(report, [
        'Status: ripr ignored 1 unsafe gap artifact input.',
        'Rejected kind: unavailable_language',
        'not projected',
        'never create diagnostics'
      ]);
    });

    await withControllerTestContext({
      firstActionJson: firstActionReport({})
    }, async (context) => {
      await context.controller.start();
      const document = await vscode.workspace.openTextDocument(workspaceFileUri('src/lib.rs'));
      context.controller.markWorkspaceStale(document);
      const report = await diagnoseSetupReport(context);
      assertReportIncludes(report, [
        'Status: ripr analysis is stale until the file is saved.',
        'Evidence freshness: stale; save or refresh before acting',
        'First useful action report: available, but editor evidence is stale.',
        'Save or refresh the workspace before acting on this report.'
      ]);
    });

    await withControllerTestContext({}, async (context) => {
      await context.controller.start();
      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=4, diagnostics=0, files=0, findings=0, preview_findings=0, static_limits=0, seam_diagnostics=0, gap_artifacts=1, actionable_gap_artifacts=0, preview_gap_artifacts=0, no_action_gap_artifacts=1, gap_static_limits=0, gap_artifact_rejections=0, gap_artifact_rejection_kinds=, enabled_languages=1, enabled_language_names=rust, published_files=0, cleared_files=0'
      });
      const report = await diagnoseSetupReport(context);
      assertReportIncludes(report, [
        'Status: ripr validated gap artifacts with no actionable gap.',
        'no local repair action',
        'Next safe action: No local repair action is projected'
      ]);
    });

    await withControllerTestContext({}, async (context) => {
      await context.controller.start();
      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=5, diagnostics=2, files=1, findings=1, preview_findings=0, static_limits=0, seam_diagnostics=1, gap_artifacts=1, actionable_gap_artifacts=1, preview_gap_artifacts=0, no_action_gap_artifacts=0, gap_static_limits=0, gap_artifact_rejections=0, gap_artifact_rejection_kinds=, enabled_languages=1, enabled_language_names=rust, published_files=1, cleared_files=0'
      });
      const report = await diagnoseSetupReport(context);
      assertReportIncludes(report, [
        'Status: ripr validated 1 actionable gap artifact.',
        '1 actionable gap artifact validated for editor projection.',
        'Next safe action: Open the related test or copy a bounded repair packet'
      ]);
    });
  });

  test('status bar ignores first useful action report for another workspace', async () => {
    const context = createControllerTestContext({
      workspaceRoot: '/tmp/ripr-workspace',
      firstActionJson: JSON.stringify({
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'first_useful_action',
        root: '/tmp/other-workspace',
        status: 'actionable',
        audience: 'developer',
        action_kind: 'write_focused_test',
        title: 'Add equality-boundary discriminator test',
        selected: {
          path: 'src/lib.rs',
          line: 2
        },
        warnings: []
      })
    });
    try {
      await context.controller.start();

      assert.ok(context.status.text.includes('ripr: queued'));
      assert.ok(!String(context.status.tooltip).includes('First useful action'));
      await context.controller.showStatus();
      assert.ok(!context.outputLines.join('\n').includes('First useful action:'));
    } finally {
      await context.dispose();
    }
  });

  test('first useful action report does not hide stale editor status', async () => {
    const context = createControllerTestContext({
      firstActionJson: JSON.stringify({
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'first_useful_action',
        status: 'actionable',
        audience: 'developer',
        action_kind: 'write_focused_test',
        title: 'Add equality-boundary discriminator test',
        selected: {
          path: 'src/lib.rs',
          line: 2
        },
        warnings: []
      })
    });
    try {
      await context.controller.start();
      assert.ok(context.status.text.includes('ripr: first action'));

      const document = await vscode.workspace.openTextDocument(workspaceFileUri('src/lib.rs'));
      context.controller.markWorkspaceStale(document);

      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT));
      assert.ok(String(context.status.tooltip).includes('editor evidence is stale'));
      assert.ok(!context.status.text.includes('first action'));

      await context.controller.showStatus();
      const output = context.outputLines.join('\n');
      assert.ok(output.includes('First useful action report: available, but editor evidence is stale.'));
      assert.ok(output.includes('Save or refresh the workspace before acting on this report.'));
      assert.ok(output.includes('Report: target/ripr/reports/first-useful-action.json'));
      assert.ok(!context.infoMessages.at(-1)?.includes('First useful action:'));
    } finally {
      await context.dispose();
    }
  });

  test('first useful action report fails closed for unsupported or incomplete JSON', async () => {
    const invalidReports: Array<{ name: string; firstActionJson?: string }> = [
      { name: 'missing report' },
      { name: 'invalid JSON', firstActionJson: '{' },
      { name: 'wrong kind', firstActionJson: firstActionReport({ kind: 'pr_review_front_panel' }) },
      { name: 'missing kind', firstActionJson: firstActionReport({ kind: undefined }) },
      { name: 'unsupported schema', firstActionJson: firstActionReport({ schema_version: '9.9' }) },
      { name: 'missing schema', firstActionJson: firstActionReport({ schema_version: undefined }) },
      { name: 'missing status', firstActionJson: firstActionReport({ status: undefined }) },
      { name: 'unknown status', firstActionJson: firstActionReport({ status: 'unknown_status' }) },
      { name: 'missing action kind', firstActionJson: firstActionReport({ action_kind: undefined }) },
      { name: 'unknown action kind', firstActionJson: firstActionReport({ action_kind: 'run_mutation' }) },
      { name: 'missing audience', firstActionJson: firstActionReport({ audience: undefined }) },
      { name: 'unknown audience', firstActionJson: firstActionReport({ audience: 'model' }) },
      { name: 'missing title', firstActionJson: firstActionReport({ title: undefined }) },
    ];

    for (const report of invalidReports) {
      const context = createControllerTestContext({
        firstActionJson: report.firstActionJson
      });
      try {
        await context.controller.start();

        assert.ok(
          context.status.text.includes('ripr: queued'),
          `${report.name} should keep the normal queued status`
        );
        assert.ok(
          !String(context.status.tooltip).includes('First useful action'),
          `${report.name} should not project first useful action details`
        );
        await context.controller.showStatus();
        assert.ok(
          !context.infoMessages.at(-1)?.includes('First useful action:'),
          `${report.name} should not include first useful action in Show Status`
        );
        assert.ok(
          !context.outputLines.join('\n').includes('First useful action:'),
          `${report.name} should not write first useful action detail to Show Status output`
        );
      } finally {
        await context.dispose();
      }
    }
  });

  test('first useful action status projection covers fallback statuses', async () => {
    const cases = [
      {
        status: 'stale',
        actionKind: 'refresh_evidence',
        icon: '$(warning)',
        words: 'ripr: first action needs attention',
        title: 'Refresh stale evidence before acting'
      },
      {
        status: 'missing_required_artifact',
        actionKind: 'generate_missing_artifact',
        icon: '$(warning)',
        words: 'ripr: first action needs attention',
        title: 'Generate the missing first-action input'
      },
      {
        status: 'unchanged_after_attempt',
        actionKind: 'revise_focused_test',
        icon: '$(warning)',
        words: 'ripr: first action needs attention',
        title: 'Revise the focused test'
      },
      {
        status: 'baseline_only',
        actionKind: 'acknowledge_baseline',
        icon: '$(pass)',
        words: 'ripr: no repair needed',
        title: 'Acknowledge baseline debt'
      },
      {
        status: 'already_improved',
        actionKind: 'no_action',
        icon: '$(pass)',
        words: 'ripr: no repair needed',
        title: 'Static evidence already improved'
      },
      {
        status: 'no_actionable_seam',
        actionKind: 'no_action',
        icon: '$(pass)',
        words: 'ripr: no repair needed',
        title: 'No actionable seam'
      },
      {
        status: 'waived',
        actionKind: 'no_action',
        icon: '$(pass)',
        words: 'ripr: no repair needed',
        title: 'Waived by existing review state'
      },
      {
        status: 'suppressed',
        actionKind: 'no_action',
        icon: '$(pass)',
        words: 'ripr: no repair needed',
        title: 'Suppressed by repo policy'
      },
      {
        status: 'acknowledged',
        actionKind: 'acknowledge_baseline',
        icon: '$(pass)',
        words: 'ripr: no repair needed',
        title: 'Acknowledged for this review'
      },
    ];

    for (const entry of cases) {
      const context = createControllerTestContext({
        firstActionJson: firstActionReport({
          status: entry.status,
          action_kind: entry.actionKind,
          title: entry.title
        })
      });
      try {
        await context.controller.start();

        assert.ok(context.status.text.includes(entry.icon), `${entry.status} should use ${entry.icon}`);
        assert.ok(context.status.text.endsWith(entry.words), `${entry.status} should read ${entry.words}`);
        assert.ok(String(context.status.tooltip).includes(`Status: ${entry.status}`));
        assert.ok(String(context.status.tooltip).includes(`Action: ${entry.actionKind}`));
        assert.ok(String(context.status.tooltip).includes(entry.title));
      } finally {
        await context.dispose();
      }
    }
  });

  test('status bar reports disabled configuration without starting server', async () => {
    const context = createControllerTestContext({ enabled: false });
    try {
      await context.controller.start();

      assert.ok(context.status.text.includes('ripr: disabled'));
      assert.strictEqual(
        context.statusVisible(),
        false,
        'disabled configuration must hide the main status-bar item'
      );
      assert.ok(String(context.status.tooltip).includes('Set ripr.enabled to true'));
      assert.ok(String(context.status.tooltip).includes('Workspace:'));
      assert.ok(String(context.status.tooltip).includes('Server: not resolved'));
      assert.ok(String(context.status.tooltip).includes('Server started: no; extension disabled'));
      assert.ok(String(context.status.tooltip).includes('Config: ripr.toml'));
      assert.ok(String(context.status.tooltip).includes('Next safe action: Set ripr.enabled to true'));
      assert.strictEqual(context.client.startCalls, 0);
    } finally {
      await context.dispose();
    }
  });

  test('disable restart hides the status item before server stop finishes', async () => {
    let releaseStop: (() => void) | undefined;
    let sawStop: (() => void) | undefined;
    const stopGate = new Promise<void>((resolve) => {
      releaseStop = resolve;
    });
    const stopStarted = new Promise<void>((resolve) => {
      sawStop = resolve;
    });
    const context = createControllerTestContext({
      beforeClientStop: async () => {
        sawStop?.();
        await stopGate;
      }
    });
    let restarting: Promise<void> | undefined;
    try {
      await context.controller.start();
      assert.strictEqual(context.statusVisible(), true);

      context.setEnabled(false);
      restarting = context.controller.restart();
      await stopStarted;
      assert.strictEqual(
        context.statusVisible(),
        false,
        'disable must hide the main item before client.stop() finishes'
      );
      assert.ok(context.status.text.includes('ripr: disabled'));
      releaseStop?.();
      await restarting;
      assert.strictEqual(context.statusVisible(), false);
    } finally {
      releaseStop?.();
      await restarting?.catch(() => undefined);
      await context.dispose();
    }
  });

  test('disable restart keeps the status item hidden if analysis status arrives during stop', async () => {
    let releaseStop: (() => void) | undefined;
    let sawStop: (() => void) | undefined;
    const stopGate = new Promise<void>((resolve) => {
      releaseStop = resolve;
    });
    const stopStarted = new Promise<void>((resolve) => {
      sawStop = resolve;
    });
    const context = createControllerTestContext({
      beforeClientStop: async () => {
        sawStop?.();
        await stopGate;
      }
    });
    let restarting: Promise<void> | undefined;
    try {
      await context.controller.start();
      assert.strictEqual(context.statusVisible(), true);

      context.setEnabled(false);
      restarting = context.controller.restart();
      await stopStarted;
      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'running',
        attempt_id: '1',
        run_status: 'in_progress'
      });
      assert.strictEqual(
        context.statusVisible(),
        false,
        'analysis status during disabled stop must not unhide the main item'
      );
      assert.ok(context.status.text.includes('ripr: disabled'));
      releaseStop?.();
      await restarting;
      assert.strictEqual(context.statusVisible(), false);
      assert.ok(context.status.text.includes('ripr: disabled'));
    } finally {
      releaseStop?.();
      await restarting?.catch(() => undefined);
      await context.dispose();
    }
  });

  test('disable restart hides the status item before setup-file reads finish', async () => {
    let releaseRead: (() => void) | undefined;
    let sawDisabledRead: (() => void) | undefined;
    const readGate = new Promise<void>((resolve) => {
      releaseRead = resolve;
    });
    const disabledReadStarted = new Promise<void>((resolve) => {
      sawDisabledRead = resolve;
    });
    let holdReads = false;
    const context = createControllerTestContext({
      beforeReadFile: async () => {
        if (!holdReads) {
          return;
        }
        sawDisabledRead?.();
        await readGate;
      }
    });
    try {
      await context.controller.start();
      assert.strictEqual(context.statusVisible(), true);

      holdReads = true;
      context.setEnabled(false);
      const restarting = context.controller.restart();
      await disabledReadStarted;
      assert.strictEqual(
        context.statusVisible(),
        false,
        'disable must hide the main item before setup-file reads finish'
      );
      assert.ok(context.status.text.includes('ripr: disabled'));
      releaseRead?.();
      await restarting;
      assert.strictEqual(context.statusVisible(), false);
    } finally {
      releaseRead?.();
      await context.dispose();
    }
  });

  test('status bar hides when disabled and reappears after re-enable', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      assert.strictEqual(context.statusVisible(), true, 'enabled start keeps the main item visible');
      assert.ok(!context.status.text.includes('ripr: disabled'));
      assert.strictEqual(context.client.startCalls, 1);

      context.setEnabled(false);
      await context.controller.restart();
      assert.strictEqual(
        context.statusVisible(),
        false,
        'setting ripr.enabled to false must hide the main item'
      );
      assert.ok(context.status.text.includes('ripr: disabled'));
      assert.strictEqual(context.client.startCalls, 1, 'disabled restart must not start a second server');

      context.setEnabled(true);
      await context.controller.restart();
      assert.strictEqual(
        context.statusVisible(),
        true,
        're-enabling ripr.enabled must show the main item again'
      );
      assert.ok(!context.status.text.includes('ripr: disabled'));
      assert.strictEqual(context.client.startCalls, 2, 're-enable restart must start the server again');
    } finally {
      await context.dispose();
    }
  });

  test('status bar reports missing workspace without starting server', async () => {
    const context = createControllerTestContext({ workspaceRoot: null });
    try {
      await context.controller.start();

      assert.ok(context.status.text.includes('ripr: open workspace'));
      assert.strictEqual(
        context.statusVisible(),
        true,
        'noWorkspace stays visible as an actionable next-step cue'
      );
      assert.ok(String(context.status.tooltip).includes('needs a workspace folder'));
      assert.ok(String(context.status.tooltip).includes('Workspace: not open'));
      assert.ok(String(context.status.tooltip).includes('Config: ripr.toml (no workspace'));
      assert.ok(String(context.status.tooltip).includes('Server started: no; workspace unavailable'));
      assert.ok(String(context.status.tooltip).includes('Next safe action: Open a workspace folder'));
      assert.strictEqual(context.client.startCalls, 0);
    } finally {
      await context.dispose();
    }
  });

  test('main status bar visibility hides disabled and keeps serverUnavailable and noWorkspace', () => {
    const expectedVisible: Record<RiprStatusKind, boolean> = {
      disabled: false,
      noWorkspace: true,
      noProject: true,
      workspaceUntrusted: true,
      workspaceAmbiguous: true,
      resolvingServer: true,
      serverUnavailable: true,
      serverFailed: true,
      circuitOpen: true,
      starting: true,
      analysisQueued: true,
      ready: true,
      analysisRunning: true,
      analysisReady: true,
      analysisNothingToCheck: true,
      analysisFiltered: true,
      analysisLimited: true,
      analysisDeferred: true,
      analysisStaticLimit: true,
      languageNotEnabled: true,
      gapActionable: true,
      gapNoAction: true,
      gapArtifactWarning: true,
      noActionableSeams: true,
      noEnabledLanguages: true,
      stale: true,
      analysisFailed: true,
      stopped: true
    };
    for (const [kind, visible] of Object.entries(expectedVisible) as Array<[RiprStatusKind, boolean]>) {
      assert.strictEqual(
        shouldShowMainStatusBar(kind),
        visible,
        `${kind} should ${visible ? 'show' : 'hide'} the main status-bar item`
      );
    }
  });

  test('status bar reports ambiguous multi-root without starting server', async () => {
    const roots = [path.resolve('multi-root-a'), path.resolve('multi-root-b')];
    const context = createControllerTestContext({
      workspaceRootState: {
        kind: 'ambiguousMultiRoot',
        roots,
        detail: 'test multi-root ambiguity'
      }
    });
    try {
      await context.controller.start();

      assert.ok(context.status.text.includes('ripr: select root'));
      assert.ok(String(context.status.tooltip).includes('workspace_multi_root_ambiguous'));
      assert.ok(String(context.status.tooltip).includes('Root-scoped repair actions are suppressed'));
      assert.ok(String(context.status.tooltip).includes('Server started: no; workspace root is ambiguous'));
      assert.strictEqual(context.client.startCalls, 0);

      const report = await diagnoseSetupReport(context);
      assertReportIncludes(report, [
        'Status: Select one workspace folder before using ripr repair actions.',
        'Workspace root state: workspace_multi_root_ambiguous',
        'Root-scoped repair actions are suppressed until one workspace folder is selected.',
        'Next safe action: Run ripr: Select Workspace Root, or open a file from one workspace folder.'
      ]);
    } finally {
      await context.dispose();
    }
  });

  test('status model reports explicit multi-root selection', async () => {
    const selectedRoot = path.resolve('selected workspace root');
    const otherRoot = path.resolve('other workspace root');
    const context = createControllerTestContext({
      workspaceRootState: {
        kind: 'selectedRoot',
        root: selectedRoot,
        roots: [selectedRoot, otherRoot],
        detail: 'selected from active editor workspace folder'
      },
      files: {
        'target/ripr/first-pr/start-here.json': firstPrPacket({})
      }
    });
    try {
      await context.controller.start();
      const statusOutput = await showStatusReport(context);

      assert.ok(statusOutput.includes('Workspace root state: workspace_multi_root_selected'));
      assert.ok(statusOutput.includes(selectedRoot));
      assert.ok(statusOutput.includes(otherRoot));
      assert.ok(statusOutput.includes('First PR packet: top repairable gap available; target/ripr/first-pr/start-here.json is advisory.'));
      assert.strictEqual(context.client.startCalls, 1);
      assertRiprDocumentSelectorsScopedToWorkspace(context.clientOptions(), selectedRoot);
      assertCargoTomlWatcherScopedToWorkspace(context.watcherPatterns, selectedRoot);
      assert.strictEqual(context.runRiprCalls.length, 0);
    } finally {
      await context.dispose();
    }
  });

  test('initialize advertises the RIPR experimental capability block', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      const advertised = context.experimentalCapabilities() as
        | { riprEditor?: { version?: string; commands?: string[]; guardedTestEdit?: boolean } }
        | undefined;
      assert.ok(advertised?.riprEditor, 'expected the riprEditor experimental block');
      assert.ok(
        typeof advertised.riprEditor.version === 'string' && advertised.riprEditor.version !== '',
        'expected a non-empty extension version in the riprEditor block'
      );
      assert.ok(advertised.riprEditor.commands?.includes('ripr.showStatus'));
      assert.ok(advertised.riprEditor.commands?.includes('ripr.refreshDiagnostics'));
      // Guarded test edits are not implemented by this extension; the opt-in
      // must stay explicitly false rather than absent-truthy.
      assert.strictEqual(advertised.riprEditor.guardedTestEdit, false);
    } finally {
      await context.dispose();
    }
  });

  test('a stale unmanaged server warns once per session and still starts (#13638)', async () => {
    const warning = 'ripr on PATH reports ripr 0.1.0, older than the expected ripr 0.10.0; some editor features may not work. Update it with cargo install ripr --locked, or set ripr.server.path to a current ripr.';
    const context = createControllerTestContext({ serverVersionWarning: warning });
    try {
      await context.controller.start();
      assert.strictEqual(context.client.startCalls, 1, 'a stale server is still used, not refused');
      assert.deepStrictEqual(context.warningMessages, [warning]);
      await context.controller.restart();
      assert.deepStrictEqual(
        context.warningMessages,
        [warning],
        'a restart must not repeat the same stale-server warning'
      );
    } finally {
      await context.dispose();
    }
  });

  test('status bar reports unavailable server without hanging on modal UI', async () => {
    const context = createControllerTestContext({
      resolveFailure: {
        message: 'Configured ripr.server.path does not exist.',
        detail: 'Missing configured ripr server path for this test.',
        kind: 'other'
      }
    });
    try {
      await context.controller.start();

      assert.ok(context.status.text.includes('ripr: server missing'));
      assert.strictEqual(
        context.statusVisible(),
        true,
        'serverUnavailable must keep the main status-bar item visible after the toast (#13638)'
      );
      assert.strictEqual(context.status.command, 'ripr.showStatus');
      assert.ok(String(context.status.tooltip).includes('Missing configured ripr server path'));
      assert.ok(String(context.status.tooltip).includes('Workspace:'));
      assert.ok(String(context.status.tooltip).includes('Server: not resolved'));
      assert.ok(String(context.status.tooltip).includes('Server started: no; server unavailable'));
      assert.ok(String(context.status.tooltip).includes('Config: ripr.toml'));
      assert.ok(String(context.status.tooltip).includes('Next safe action: Inspect the diagnostic, then retry or set ripr.server.path (ripr.server.downloadBaseUrl for a mirror). Then run ripr: Restart Server.'));
      assert.strictEqual(context.errorMessages.length, 1);
      assert.strictEqual(context.client.startCalls, 0);
    } finally {
      await context.dispose();
    }
  });

  test('setup diagnosis reports compatibility states and blocks unsafe repair start', async () => {
    await withControllerTestContext({
      serverVersion: 'ripr 0.5.0-test'
    }, async (context) => {
      await context.controller.start();
      const report = await diagnoseSetupReport(context);
      assertReportIncludes(report, [
        'Extension state: extension_version_ok (0.8.0)',
        'Expected ripr server version: 0.8.0',
        'ripr server state: ripr_version_too_old (reported ripr 0.5.0-test; expected 0.8.0)',
        'Workspace trust state: workspace_trusted',
        'Config state: config_missing',
        'Artifact directory state: artifact_dir_missing'
      ]);

      await withCurrentFirstPrDiagnostic({
        gap_id: 'gap:pr:pricing:threshold-boundary',
        canonical_gap_id: 'gap:rust:pricing:discount:threshold-boundary'
      }, async () => {
        await context.controller.startCurrentRepair();
      });
      assert.ok(context.infoMessages.at(-1)?.includes('ripr_version_too_old'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });

    await withControllerTestContext({
      workspaceTrusted: false
    }, async (context) => {
      await context.controller.start();
      const report = await diagnoseSetupReport(context);
      assertReportIncludes(report, [
        'Status: ripr requires a trusted workspace to start the server.',
        'Workspace trust state: workspace_untrusted',
        'ripr server state: ripr_missing',
        'Server: not resolved',
        'Server started: no; server stopped'
      ]);

      await withCurrentFirstPrDiagnostic({
        gap_id: 'gap:pr:pricing:threshold-boundary',
        canonical_gap_id: 'gap:rust:pricing:discount:threshold-boundary'
      }, async () => {
        await context.controller.startCurrentRepair();
      });
      assert.ok(context.infoMessages.at(-1)?.includes('workspace_untrusted'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });
  });

  test('language client registers workspace-scoped Rust default and preview document selectors', async () => {
    const workspaceRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
    assert.ok(workspaceRoot, 'test workspace should be open');
    const context = createControllerTestContext({});
    try {
      await context.controller.start();

      assertRiprDocumentSelectorsScopedToWorkspace(context.clientOptions(), workspaceRoot);
      assertCargoTomlWatcherScopedToWorkspace(context.watcherPatterns, workspaceRoot);
    } finally {
      await context.dispose();
    }
  });

  test('first-pr diagnostic commands fail closed when active file is outside selected root', async () => {
    const selectedRoot = path.resolve('selected workspace root');
    const otherRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
    assert.ok(otherRoot, 'test workspace should be open');
    await withControllerTestContext({
      workspaceRootState: {
        kind: 'selectedRoot',
        root: selectedRoot,
        roots: [selectedRoot, otherRoot],
        detail: 'selected from active editor workspace folder'
      },
      files: {
        'target/ripr/first-pr/start-here.json': firstPrPacket({ root: selectedRoot })
      }
    }, async (context) => {
      await context.controller.start();

      await withCurrentFirstPrDiagnostic({
        canonical_gap_id: 'gap:rust:pricing:discount:threshold-boundary',
        gap_id: 'gap:pr:pricing:threshold-boundary'
      }, async () => {
        await context.controller.copyFirstPrRepairPacket();
        await context.controller.copyFirstPrVerifyCommand();
        await context.controller.copyFirstPrReceiptCommand();
      });

      assert.strictEqual(context.clipboardWrites.length, 0);
      assert.ok(context.infoMessages.every((message) =>
        message.includes('different workspace root')
      ), context.infoMessages.join('\n'));
      assert.strictEqual(context.runRiprCalls.length, 0);
    });
  });

  test('status bar reports stale saved-workspace analysis after routed file edits', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      const document = await vscode.workspace.openTextDocument(workspaceFileUri('src/lib.rs'));

      context.controller.markWorkspaceStale(document);

      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT));
      assert.ok(String(context.status.tooltip).includes(document.uri.fsPath));
      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=4, diagnostics=2, files=1, findings=1, seam_diagnostics=1, published_files=1, cleared_files=0'
      });
      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT));
      assert.ok(String(context.status.tooltip).includes('last saved workspace state'));

      context.controller.markWorkspaceSaved(document);
      assert.ok(context.status.text.includes('ripr: queued'));
      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=5, diagnostics=2, files=1, findings=1, seam_diagnostics=1, published_files=1, cleared_files=0'
      });
      assert.ok(context.status.text.includes('ripr: diagnostics'));

      context.controller.markWorkspaceStale(document);
      context.controller.markWorkspaceClosed(document);
      // #7340: for a no-save close the on-disk file is unchanged, so the
      // status restores the last completed state (diagnostics describe the
      // saved workspace) and names the close instead of claiming a queued
      // analysis.
      assert.ok(context.status.text.includes('ripr: diagnostics'));
      assert.ok(String(context.status.tooltip).includes(document.uri.fsPath));
      // The dirty-buffer overlay must not survive into the restored status:
      // the buffer is closed, so no unsaved-changes wording may remain.
      assert.ok(!String(context.status.tooltip).includes('Unsaved routed files'));
      await context.controller.showStatus();
      assert.ok(context.outputLines.join('\n').includes('ripr analysis completed'));
    } finally {
      await context.dispose();
    }
  });

  test('undoing an edit restores the completed status without a save', async () => {
    const context = createControllerTestContext({});
    const succeeded = (attempt: string): void => context.client.emitNotification('ripr/analysisStatus', {
      schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'succeeded',
      run_status: 'seams_deferred', attempt_id: attempt, snapshot_id: `snapshot:${attempt}`
    });
    try {
      await context.controller.start();
      const document = await vscode.workspace.openTextDocument(workspaceFileUri('src/lib.rs'));
      const other = await vscode.workspace.openTextDocument(workspaceFileUri('tests/pricing.rs'));
      succeeded('undo-1');
      const completed = context.status.text;

      context.controller.markWorkspaceStale(document);
      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT), context.status.text);
      context.controller.markWorkspaceClean(document);
      assert.strictEqual(context.status.text, completed);
      // The document no longer counts as unsaved for later analyses either.
      succeeded('undo-2');
      assert.strictEqual(context.status.text, completed);

      // Another unsaved file keeps the unsaved state.
      context.controller.markWorkspaceStale(document);
      context.controller.markWorkspaceStale(other);
      context.controller.markWorkspaceClean(document);
      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT), context.status.text);

      // A save reports the buffer clean first; it still ends queued.
      context.controller.markWorkspaceClean(other);
      context.controller.markWorkspaceSaved(other);
      assert.ok(context.status.text.includes('ripr: queued'), context.status.text);
      // A save of a file that was never dirty queues nothing.
      succeeded('undo-3');
      context.controller.markWorkspaceClean(document);
      context.controller.markWorkspaceSaved(document);
      assert.strictEqual(context.status.text, completed);
    } finally {
      await context.dispose();
    }
  });

  test('closing an unsaved buffer restores the typed language-not-enabled status (#8585)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      const document = await vscode.workspace.openTextDocument(workspaceFileUri('src/lib.rs'));

      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'succeeded',
        run_status: 'limited_incomplete_input',
        attempt_id: 'run-lang-close', snapshot_id: 'snapshot:run-lang-close',
        unavailable_languages: [{ language: 'python', file_count: 1 }]
      });
      assert.ok(context.status.text.includes('ripr: language off'), context.status.text);

      context.controller.markWorkspaceStale(document);
      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT), context.status.text);
      context.controller.markWorkspaceClosed(document);
      // The restored status is the typed one, not a log-derived form that
      // carries no unavailable-language rows.
      assert.ok(context.status.text.includes('ripr: language off'), context.status.text);
      assert.ok(String(context.status.tooltip).includes('did not analyze changed python'));
      assert.ok(String(context.status.tooltip).includes('without saving'));
    } finally {
      await context.dispose();
    }
  });

  test('language-not-enabled status keeps degraded component recovery and trust warning (#8585)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'succeeded',
        run_status: 'limited_incomplete_input',
        attempt_id: 'run-mixed', snapshot_id: 'snapshot:run-mixed',
        unavailable_languages: [{ language: 'python', file_count: 1, recovery: 'enable python in ripr.toml' }],
        components: [
          {
            component: 'gap_ledger',
            state: 'failed',
            kind: 'artifact_derived',
            message: 'gap ledger unreadable',
            findings_trustworthy: false,
            recovery: 'run ripr check to regenerate the gap decision ledger',
            snapshot_identity: 'snapshot:run-mixed'
          }
        ]
      });
      assert.ok(context.status.text.includes('ripr: language off'), context.status.text);
      const tooltip = String(context.status.tooltip);
      assert.ok(tooltip.includes('did not analyze changed python'), tooltip);
      assert.ok(tooltip.includes('Enable python in ripr.toml'), tooltip);
      assert.ok(tooltip.includes('Run ripr check to regenerate the gap decision ledger'), tooltip);
      assert.ok(tooltip.includes('not trustworthy evidence'), tooltip);
    } finally {
      await context.dispose();
    }
  });

  test('unavailable_languages remediation backs setup recovery when recovery is absent (#2962)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'limited_incomplete_input',
        attempt_id: 'run-lang-remediation',
        snapshot_id: 'snapshot:run-lang-remediation',
        unavailable_languages: [{
          language: 'python',
          file_count: 1,
          availability_state: 'detected_compiled_disabled',
          remediation: ['enable `python` under `[languages]` in ripr.toml (`enabled = [..., "python"]`)']
        }]
      });
      assert.ok(context.status.text.includes('ripr: language off'), context.status.text);
      const tooltip = String(context.status.tooltip);
      assert.ok(tooltip.includes('Enable `python` under `[languages]`'), tooltip);
      const diagnosis = await diagnoseSetupReport(context);
      assert.ok(diagnosis.includes('Language availability (python): detected_compiled_disabled'), diagnosis);
      assert.ok(diagnosis.includes('enable `python` under `[languages]`'), diagnosis);
    } finally {
      await context.dispose();
    }
  });

  test('unavailable_languages rows survive a mixed limited run status for setup diagnosis (#2962)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1',
        tool: 'ripr',
        kind: 'analysis_status',
        state: 'succeeded',
        run_status: 'limited',
        attempt_id: 'run-lang-mixed',
        snapshot_id: 'snapshot:run-lang-mixed',
        unavailable_languages: [{
          language: 'python',
          file_count: 1,
          availability_state: 'detected_compiled_disabled',
          remediation: ['enable `python` under `[languages]` in ripr.toml (`enabled = [..., "python"]`)']
        }]
      });
      // The limited run keeps its own presentation and primary next step.
      assert.ok(context.status.text.includes('$(warning) ripr: limited'), context.status.text);
      assert.ok(!context.status.text.includes('language off'), context.status.text);
      const diagnosis = await diagnoseSetupReport(context);
      assert.ok(diagnosis.includes('Language availability (python): detected_compiled_disabled'), diagnosis);
      assert.ok(diagnosis.includes('enable `python` under `[languages]`'), diagnosis);
    } finally {
      await context.dispose();
    }
  });

  test('closing an unsaved buffer before any completed refresh reports paused analysis, not queued', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      const document = await vscode.workspace.openTextDocument(workspaceFileUri('src/lib.rs'));

      context.controller.markWorkspaceStale(document);
      context.controller.markWorkspaceClosed(document);
      // No refresh has completed yet, so there is no completed state to
      // restore; the status must still not claim a queued analysis that a
      // debounced did_close refresh may silently never resolve.
      assert.ok(context.status.text.includes('ripr: ready'));
      assert.ok(String(context.status.tooltip).includes(document.uri.fsPath));
      assert.ok(String(context.status.tooltip).includes('without saving'));
      await context.controller.showStatus();
      assert.ok(context.outputLines.join('\n').includes('saved workspace'));
    } finally {
      await context.dispose();
    }
  });

  test('closing a clean buffer leaves a stale status from a cancelled refresh unchanged', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      const document = await vscode.workspace.openTextDocument(workspaceFileUri('src/lib.rs'));

      // A typed cancelled refresh sets 'stale' without any dirty buffer; the
      // close path must not overwrite that failure state with a completed or
      // ready status, because the closed document was never dirty.
      context.client.emitNotification('ripr/analysisStatus', {
        schema_version: '0.1', tool: 'ripr', kind: 'analysis_status', state: 'cancelled',
        retry_command: 'ripr.refresh'
      });
      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT));

      context.controller.markWorkspaceClosed(document);
      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT));
      assert.ok(String(context.status.tooltip).includes('retained evidence is stale'));
    } finally {
      await context.dispose();
    }
  });

  test('preview-language edits mark stale status while unsupported files are ignored', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      const pythonDocument = textDocument('python', workspaceFileUri('src/preview.py'));

      context.controller.markWorkspaceStale(pythonDocument);

      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT));
      assert.ok(String(context.status.tooltip).includes('src'));
      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=6, diagnostics=2, files=1, findings=1, seam_diagnostics=1, published_files=1, cleared_files=0'
      });
      assert.ok(context.status.text.includes(UNSAVED_STATUS_FRAGMENT));
      assert.ok(String(context.status.tooltip).includes('Unsaved routed files'));

      context.controller.markWorkspaceSaved(pythonDocument);
      assert.ok(context.status.text.includes('ripr: queued'));

      const markdownDocument = textDocument('markdown', workspaceFileUri('README.md'));
      context.controller.markWorkspaceStale(markdownDocument);
      assert.ok(context.status.text.includes('ripr: queued'));
    } finally {
      await context.dispose();
    }
  });

  // The Command Palette runs Copy Context with no target. A changed comparison
  // is usually two findings on one line (predicate and return_value), and the
  // `file:line` selector the palette fell back to is refused for such a line,
  // so the copy failed with "ripr context failed" exactly where a user points.
  async function withCursorFindings(
    relativePath: string,
    cursor: vscode.Position,
    findings: Array<{ id: string; family: string; range: vscode.Range }>,
    body: () => Promise<void>
  ): Promise<void> {
    const uri = workspaceFileUri(relativePath);
    const collection = vscode.languages.createDiagnosticCollection('ripr-palette-copy-context');
    try {
      await writeWorkspaceFile(relativePath, 'pub fn gate(a: u8, b: u8) -> bool {\n    return a >= b;\n}\n');
      const document = await vscode.workspace.openTextDocument(uri);
      const editor = await vscode.window.showTextDocument(document);
      editor.selection = new vscode.Selection(cursor, cursor);
      collection.set(uri, findings.map((finding) => {
        const diagnostic = new vscode.Diagnostic(finding.range, `no static path (${finding.family})`, vscode.DiagnosticSeverity.Warning);
        diagnostic.source = 'ripr';
        diagnostic.code = 'no_static_path';
        (diagnostic as vscode.Diagnostic & { data?: unknown }).data = {
          finding_id: finding.id,
          probe_id: finding.id,
          probe_family: finding.family,
        };
        return diagnostic;
      }));
      await body();
    } finally {
      collection.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  }

  const predicateId = 'probe:src_palette.rs:predicate:a3120ca3';
  const returnId = 'probe:src_palette.rs:return_value:12c954c4';
  const twoFindings = [
    { id: predicateId, family: 'predicate', range: new vscode.Range(1, 11, 1, 17) },
    { id: returnId, family: 'return_value', range: new vscode.Range(1, 4, 1, 18) },
  ];

  test('copyContext from the palette lets the user pick between two findings on the cursor line', async function (this: Mocha.Context) {
    skipUnlessTrustedTestHost(this);
    const context = createControllerTestContext({
      lspResult: { finding: 'return_value packet' },
      quickPick: (items) => items.find((item) => item.description === returnId),
    });
    try {
      await withCursorFindings('src/palette-two.rs', new vscode.Position(1, 0), twoFindings, async () => {
        await context.controller.start();
        await context.controller.copyContext();

        assert.strictEqual(context.quickPickItems.length, 1, 'two findings on the line must be offered as a choice');
        assert.deepStrictEqual(
          context.quickPickItems[0].map((item) => item.description).sort(),
          [predicateId, returnId].sort()
        );
        const request = context.client.requests.find((entry) => entry.method === 'workspace/executeCommand');
        assert.ok(request, JSON.stringify(context.client.requests));
        const sent = (request.params as { arguments: Array<{ finding_id?: string; line?: number }> }).arguments[0];
        assert.strictEqual(sent.finding_id, returnId);
        assert.strictEqual(sent.line, 2);
        assert.strictEqual(context.runRiprCalls.length, 0);
        assert.deepStrictEqual(JSON.parse(context.clipboardWrites[0]), { finding: 'return_value packet' });
        assert.deepStrictEqual(context.warningMessages, []);
      });
    } finally {
      await context.dispose();
    }
  });

  test('copyContext from the palette copies the finding under the cursor without asking', async function (this: Mocha.Context) {
    skipUnlessTrustedTestHost(this);
    const context = createControllerTestContext({ lspResult: { finding: 'predicate packet' } });
    try {
      // Column 12 is inside the predicate range only.
      await withCursorFindings('src/palette-under.rs', new vscode.Position(1, 12), [
        { id: predicateId, family: 'predicate', range: new vscode.Range(1, 11, 1, 17) },
        { id: returnId, family: 'return_value', range: new vscode.Range(1, 4, 1, 10) },
      ], async () => {
        await context.controller.start();
        await context.controller.copyContext();

        assert.strictEqual(context.quickPickItems.length, 0);
        const request = context.client.requests.find((entry) => entry.method === 'workspace/executeCommand');
        const sent = (request?.params as { arguments: Array<{ finding_id?: string }> } | undefined)?.arguments[0];
        assert.strictEqual(sent?.finding_id, predicateId);
        assert.deepStrictEqual(JSON.parse(context.clipboardWrites[0]), { finding: 'predicate packet' });
      });
    } finally {
      await context.dispose();
    }
  });

  test('copyContext from the palette copies nothing when the finding choice is dismissed', async function (this: Mocha.Context) {
    skipUnlessTrustedTestHost(this);
    const context = createControllerTestContext({ lspResult: { finding: 'unused' }, cliResult: '{"unused":true}' });
    try {
      await withCursorFindings('src/palette-dismiss.rs', new vscode.Position(1, 0), twoFindings, async () => {
        await context.controller.start();
        await context.controller.copyContext();

        assert.strictEqual(context.quickPickItems.length, 1);
        assert.ok(!context.client.requests.some((entry) => entry.method === 'workspace/executeCommand'));
        assert.strictEqual(context.runRiprCalls.length, 0);
        assert.deepStrictEqual(context.clipboardWrites, []);
      });
    } finally {
      await context.dispose();
    }
  });

  test('copyContext CLI fallback selects a known finding by id, not by its line', async function (this: Mocha.Context) {
    skipUnlessTrustedTestHost(this);
    const context = createControllerTestContext({
      lspResult: null,
      cliResult: '{"fallback":"by-id"}\n',
      quickPick: (items) => items.find((item) => item.description === predicateId),
    });
    try {
      await withCursorFindings('src/palette-cli.rs', new vscode.Position(1, 0), twoFindings, async () => {
        await context.controller.start();
        await context.controller.copyContext();

        assert.strictEqual(context.runRiprCalls.length, 1);
        const args = context.runRiprCalls[0].args;
        assert.strictEqual(args[args.indexOf('--at') + 1], predicateId);
        assert.deepStrictEqual(JSON.parse(context.clipboardWrites[0]), { fallback: 'by-id' });
      });
    } finally {
      await context.dispose();
    }
  });

  for (const profile of ['actionable', 'full'] as const) {
    test(`copyContext names a line with several hidden findings instead of a bare failure (${profile})`, async function (this: Mocha.Context) {
      skipUnlessTrustedTestHost(this);
      const relativePath = `src/palette-hidden-${profile}.rs`;
      const refusal = `ripr: selector "${relativePath}:2" matched 2 findings; select one explicitly: ${predicateId}, ${returnId}; run \`ripr check --json\` to list available finding ids`;
      const context = createControllerTestContext({
        diagnosticProfile: profile,
        runRiprHandler: () => { throw new Error(refusal); },
      });
      try {
        // No diagnostics: the actionable profile withheld both findings.
        await withCursorFindings(relativePath, new vscode.Position(1, 0), [], async () => {
          await context.controller.start();
          await context.controller.copyContext();

          assert.strictEqual(context.runRiprCalls.length, 1);
          const args = context.runRiprCalls[0].args;
          assert.strictEqual(args[args.indexOf('--at') + 1], `${relativePath}:2`);
          assert.deepStrictEqual(context.clipboardWrites, []);
          assert.strictEqual(context.warningMessages.length, 1, context.warningMessages.join(' | '));
          const warning = context.warningMessages[0];
          assert.ok(warning.startsWith(`${relativePath}:2 has 2 ripr findings`), warning);
          assert.ok(!warning.includes('ripr context failed'), warning);
          assert.strictEqual(warning.includes('ripr.diagnosticProfile'), profile === 'actionable', warning);
          assert.ok(context.outputLines.some((line) => line.includes('matched 2 findings')), context.outputLines.join('\n'));
        });
      } finally {
        await context.dispose();
      }
    });
  }

  test('copyContext keeps the generic failure for a refusal that is not a several-findings line', async function (this: Mocha.Context) {
    skipUnlessTrustedTestHost(this);
    const relativePath = 'src/palette-miss.rs';
    const context = createControllerTestContext({
      runRiprHandler: () => { throw new Error(`ripr: selector "${relativePath}:2" matched no finding`); },
    });
    try {
      await withCursorFindings(relativePath, new vscode.Position(1, 0), [], async () => {
        await context.controller.start();
        await context.controller.copyContext();

        assert.deepStrictEqual(context.warningMessages, [`ripr context failed for ${relativePath}:2.`]);
      });
    } finally {
      await context.dispose();
    }
  });

  test('copyContext says which line has a finding when the cursor line has none', async function (this: Mocha.Context) {
    skipUnlessTrustedTestHost(this);
    const relativePath = 'src/palette-nofinding.rs';
    const context = createControllerTestContext({
      runRiprHandler: () => {
        throw new Error(`ripr: no finding matched "${relativePath}:1"; run \`ripr check --json\` to list available finding ids. `
          + `No finding is at line 1, but this run has a finding at another line of that file: it is at ${relativePath}:2. Retry with one of those locations`);
      },
    });
    try {
      await withCursorFindings(relativePath, new vscode.Position(0, 0), [], async () => {
        await context.controller.start();
        await context.controller.copyContext();

        assert.deepStrictEqual(context.warningMessages, []);
        assert.deepStrictEqual(context.infoMessages, [
          `No ripr finding on line 1 of ${relativePath}. This file has a finding on line 2.`
        ]);
        assert.deepStrictEqual(context.clipboardWrites, []);
      });
    } finally {
      await context.dispose();
    }
  });

  // A palette run of a diagnostic-scoped command takes what the cursor line's
  // Quick Fix or CodeLens carries.
  async function withCursorLine(
    relativePath: string,
    code: string,
    offers: { actions?: vscode.CodeAction[]; lenses?: vscode.Command[] },
    body: () => Promise<void>
  ): Promise<void> {
    const uri = workspaceFileUri(relativePath);
    const collection = vscode.languages.createDiagnosticCollection('ripr-cursor-line');
    const disposables: vscode.Disposable[] = [collection];
    const selector = { scheme: 'file', pattern: `**/${path.basename(relativePath)}` };
    try {
      await writeWorkspaceFile(relativePath, 'pub fn gate(a: u8) -> bool {\n    a >= 1\n}\n');
      const editor = await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(uri));
      editor.selection = new vscode.Selection(1, 4, 1, 4);
      const diagnostic = new vscode.Diagnostic(new vscode.Range(1, 4, 1, 10), 'gap', vscode.DiagnosticSeverity.Warning);
      diagnostic.source = 'ripr';
      diagnostic.code = code;
      collection.set(uri, [diagnostic]);
      disposables.push(vscode.languages.registerCodeActionsProvider(selector, {
        provideCodeActions: () => offers.actions ?? []
      }));
      disposables.push(vscode.languages.registerCodeLensProvider(selector, {
        provideCodeLenses: () => (offers.lenses ?? []).map((command) =>
          new vscode.CodeLens(new vscode.Range(1, 0, 1, 0), command))
      }));
      await body();
    } finally {
      for (const disposable of disposables) {
        disposable.dispose();
      }
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  }

  function quickFix(title: string, command: string, argument: unknown): vscode.CodeAction {
    const action = new vscode.CodeAction(title, vscode.CodeActionKind.QuickFix);
    action.command = { title, command, arguments: [argument] };
    return action;
  }

  test('palette targeted-test commands run what the cursor line offers', async function (this: Mocha.Context) {
    skipUnlessTrustedTestHost(this);
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      await withCursorLine('src/cursor-offers.rs', 'ripr-seam-weakly-gripped', {
        actions: [
          quickFix('assertion', 'ripr.copySuggestedAssertion', { assertion: 'assert!(gate(1));' }),
          quickFix('brief', 'ripr.copyTargetedTestBrief', { brief: 'the brief' }),
        ]
      }, async () => {
        await context.controller.copySuggestedAssertion();
        await context.controller.copyTargetedTestBrief();
        assert.deepStrictEqual(context.clipboardWrites, ['assert!(gate(1));', 'the brief']);
      });
    } finally {
      await context.dispose();
    }
  });

  test('palette Open Best Related Test opens the test the CodeLens names', async function (this: Mocha.Context) {
    skipUnlessTrustedTestHost(this);
    const context = createControllerTestContext({});
    const related = 'tests/cursor-related.rs';
    try {
      await writeWorkspaceFile(related, '#[test]\nfn gate_opens() {}\n');
      await context.controller.start();
      await withCursorLine('src/cursor-lens.rs', 'weakly_exposed', {
        lenses: [{
          title: 'open gate_opens',
          command: 'ripr.openRelatedTest',
          arguments: [{ uri: workspaceFileUri(related).toString(), line: 2, test_name: 'gate_opens' }]
        }]
      }, async () => {
        assert.strictEqual(await context.controller.openRelatedTest(), true, context.infoMessages.join(' | '));
        assert.ok(vscode.window.activeTextEditor?.document.uri.fsPath.endsWith('cursor-related.rs'));
      });
    } finally {
      await context.dispose();
      await removeWorkspacePath(related);
    }
  });

  test('a cursor line that does not offer an action says so instead of pointing at Quick Fix entries', async function (this: Mocha.Context) {
    skipUnlessTrustedTestHost(this);
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      for (const [code, expected] of [
        ['weakly_exposed', 'for the finding on this line'],
        ['ripr-diagnostic-preview-withheld', 'The default actionable profile hides the ripr findings on this line'],
      ]) {
        context.infoMessages.length = 0;
        await withCursorLine('src/cursor-absent.rs', code, {}, async () => {
          await context.controller.copySuggestedAssertion();
          await context.controller.copyAgentLoopCommand(undefined, 'ripr.copyAgentVerifyCommand');
          await context.controller.openRelatedTest();
          assert.strictEqual(context.infoMessages.length, 3);
          for (const message of context.infoMessages) {
            assert.ok(message.includes(expected), message);
            assert.ok(!message.includes('pick the'), message);
          }
        });
      }
    } finally {
      await context.dispose();
    }
  });

  test('copyRepairPacketAtCursor names the repair start the cursor line offers', async function (this: Mocha.Context) {
    skipUnlessTrustedTestHost(this);
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      await withCursorLine('src/cursor-packet.rs', 'weakly_exposed', {
        actions: [quickFix('Start repair: copy repair command', 'ripr.copyAgentRepairCommand', { label: 'agent_repair' })]
      }, async () => {
        await context.controller.copyRepairPacketAtCursor();
        assert.deepStrictEqual(context.infoMessages, [
          'There is no repair packet to copy for this line. Its Quick Fix (Ctrl+. or Cmd+.) offers "Start repair: copy repair command" instead.'
        ]);
      });
    } finally {
      await context.dispose();
    }
  });

  test('copyContext falls back to CLI when seam LSP returns null', async () => {
    const context = createControllerTestContext({
      lspResult: null,
      cliResult: '{"fallback":true}\n'
    });
    try {
      await context.controller.start();
      await context.controller.copyContext({
        uri: workspaceFileUri('src/lib.rs').toString(),
        line: 9,
        seam_id: 'abc123'
      });

      assert.strictEqual(context.client.requests.length, 1);
      assert.strictEqual(context.runRiprCalls.length, 1);
      const args = context.runRiprCalls[0].args;
      assert.strictEqual(args[args.indexOf('--base') + 1], 'origin/main');
      assert.deepStrictEqual(JSON.parse(context.clipboardWrites[0]), {
        fallback: true
      });
    } finally {
      await context.dispose();
    }
  });

  test('copyContext CLI fallback omits --base when ripr.baseRef is blank', async () => {
    for (const baseRef of ['', '   ']) {
      const context = createControllerTestContext({
        baseRef,
        lspResult: null,
        cliResult: '{"fallback":true}\n'
      });
      try {
        await context.controller.start();
        await context.controller.copyContext({
          uri: workspaceFileUri('src/lib.rs').toString(),
          line: 9,
          seam_id: 'abc123'
        });

        assert.strictEqual(context.runRiprCalls.length, 1);
        const args = context.runRiprCalls[0].args;
        assert.ok(!args.includes('--base'), `baseRef ${JSON.stringify(baseRef)} sent ${args.join(' ')}`);
        assert.strictEqual(args[0], 'context');
      } finally {
        await context.dispose();
      }
    }
  });

  test('copyContext falls back to CLI when seam LSP request fails', async () => {
    const context = createControllerTestContext({
      lspError: new Error('collectContext failed'),
      cliResult: '{"fallback":"after-error"}'
    });
    try {
      await context.controller.start();
      await context.controller.copyContext({
        uri: workspaceFileUri('src/lib.rs').toString(),
        line: 11,
        seam_id: 'abc123'
      });

      assert.strictEqual(context.client.requests.length, 1);
      assert.strictEqual(context.runRiprCalls.length, 1);
      assert.deepStrictEqual(JSON.parse(context.clipboardWrites[0]), {
        fallback: 'after-error'
      });
    } finally {
      await context.dispose();
    }
  });

  test('copyContext keeps the CLI fallback after a failed server start', async () => {
    // A rejected client.start() clears the live client but keeps the selected
    // root and resolved binary; the context copy must still reach its
    // root-validated CLI path instead of the session blocker (#7408 review).
    const context = createControllerTestContext({
      startupError: new Error('server exited during initialize'),
      cliResult: '{"fallback":"after-failed-start"}'
    });
    try {
      await assert.rejects(context.controller.start(), /server exited during initialize/);
      await context.controller.copyContext({
        uri: workspaceFileUri('src/lib.rs').toString(),
        line: 9,
        seam_id: 'abc123'
      });

      assert.strictEqual(context.client.requests.length, 0);
      assert.strictEqual(context.runRiprCalls.length, 1);
      assert.strictEqual(context.runRiprCalls[0].args[0], 'context');
      assert.deepStrictEqual(JSON.parse(context.clipboardWrites[0]), {
        fallback: 'after-failed-start'
      });
    } finally {
      await context.dispose();
    }
  });

  test('copyContext still fails closed during root removal quarantine', async () => {
    const context = createControllerTestContext({
      cliResult: '{"fallback":"must-not-run"}'
    });
    try {
      await context.controller.start();
      context.controller.quarantineRemovedWorkspaceRoot();
      await context.controller.copyContext({
        uri: workspaceFileUri('src/lib.rs').toString(),
        line: 9,
        seam_id: 'abc123'
      });

      assert.strictEqual(context.client.requests.length, 0);
      assert.strictEqual(context.runRiprCalls.length, 0);
      assert.strictEqual(context.clipboardWrites.length, 0);
      assert.strictEqual(
        context.infoMessages[0],
        'ripr action requires a running server with a selected workspace root.'
      );
    } finally {
      await context.dispose();
    }
  });

  test('copyAgentLoopCommand keeps the clipboard path after a failed server start', async () => {
    const relativePath = 'src/agent-loop-failed-start.rs';
    const uri = workspaceFileUri(relativePath);
    const context = createControllerTestContext({
      startupError: new Error('server exited during initialize')
    });
    try {
      await writeWorkspaceFile(relativePath, 'pub fn agent_loop_failed_start_target() {}\n');
      await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(uri));
      await assert.rejects(context.controller.start(), /server exited during initialize/);
      const selectedRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
      assert.ok(selectedRoot, 'test workspace root must be open');
      const rootArg = serverShellArg(selectedRoot.replace(/\\/g, '/'));
      const target = agentLoopCommandTarget('gap_verify', `ripr agent verify --root ${rootArg} --json`);
      await context.controller.copyAgentLoopCommand(target);

      assert.deepStrictEqual(context.clipboardWrites, [target.command]);
    } finally {
      await context.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  });

  test('copySuggestedAssertion copies assertion text', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.copySuggestedAssertion({
        assertion: 'assert_eq!(quote.discount_applied, true);'
      });

      assert.strictEqual(
        context.clipboardWrites[0],
        'assert_eq!(quote.discount_applied, true);'
      );
    } finally {
      await context.dispose();
    }
  });

  test('copySuggestedAssertion ignores malformed args without throwing', async () => {
    await vscode.commands.executeCommand('ripr.copySuggestedAssertion', {
      assertion: ''
    });
    await vscode.commands.executeCommand('ripr.copySuggestedAssertion', {
      assertion: 42
    });
    await vscode.commands.executeCommand('ripr.copySuggestedAssertion');
  });

  test('copyTargetedTestBrief copies brief text', async () => {
    const brief = [
      'Target seam:',
      '- src/pricing.rs:88',
      '',
      'Add a targeted test:',
      '- Suggested name: discounted_total_boundary_test'
    ].join('\n');

    const context = createControllerTestContext({});
    try {
      await context.controller.copyTargetedTestBrief({ brief });

      assert.strictEqual(context.clipboardWrites[0], brief);
    } finally {
      await context.dispose();
    }
  });

  test('copyTargetedTestBrief ignores malformed args without throwing', async () => {
    await vscode.commands.executeCommand('ripr.copyTargetedTestBrief', {
      brief: ''
    });
    await vscode.commands.executeCommand('ripr.copyTargetedTestBrief', {
      brief: 42
    });
    await vscode.commands.executeCommand('ripr.copyTargetedTestBrief');
  });

  test('diagnostic-scoped copy commands guide palette invocations instead of claiming missing evidence (#7341)', async () => {
    const context = createControllerTestContext({});
    try {
      await context.controller.copySuggestedAssertion();
      await context.controller.copyTargetedTestBrief();
      await context.controller.openRelatedTest();

      assert.strictEqual(context.infoMessages.length, 3);
      for (const message of context.infoMessages) {
        assert.ok(
          message.includes('use Quick Fix (Ctrl+. or Cmd+.)'),
          `palette invocation should point at Quick Fix, got: ${message}`
        );
        assert.ok(
          !message.includes('No ripr'),
          `palette invocation must not claim missing evidence: ${message}`
        );
      }

      context.infoMessages.length = 0;
      // A supplied-but-empty target is a real evaluated miss and keeps the
      // original missing-evidence message (#7341).
      await context.controller.copySuggestedAssertion({ assertion: '' });
      assert.strictEqual(
        context.infoMessages[0],
        'No ripr suggested assertion is available for this diagnostic.'
      );
    } finally {
      await context.dispose();
    }
  });

  test('copyAgentLoopCommand copies command text', async () => {
    const relativePath = 'src/agent-loop-command.rs';
    const uri = workspaceFileUri(relativePath);
    const context = createControllerTestContext({});
    try {
      await writeWorkspaceFile(relativePath, 'pub fn agent_loop_command_target() {}\n');
      const document = await vscode.workspace.openTextDocument(uri);
      await vscode.window.showTextDocument(document);
      await context.controller.start();
      const seamId = '67fc764ba37d77bd';
      const selectedRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
      assert.ok(selectedRoot, 'test workspace root must be open');
      const rootArg = serverShellArg(selectedRoot.replace(/\\/g, '/'));
      const anchored = (artifact: string) => serverShellArg(`${selectedRoot.replace(/\\/g, '/')}/${artifact}`);
      const targets = [
        agentLoopCommandTarget(
          'agent_repair',
          `ripr agent repair --root ${rootArg} --seam-id ${seamId} --phase before`,
          'target/ripr/repair-attempts',
          { seamId }
        ),
        agentLoopCommandTarget(
          'agent_packet',
          `ripr agent packet --root ${rootArg} --seam-id ${seamId} --json --out target/ripr/agent/agent-packet.json`,
          'target/ripr/agent/agent-packet.json',
          { seamId }
        ),
        agentLoopCommandTarget(
          'agent_brief',
          `ripr agent brief --root ${rootArg} --seam-id ${seamId} --json --out target/ripr/agent/agent-brief.json`,
          'target/ripr/agent/agent-brief.json',
          { seamId }
        ),
        agentLoopCommandTarget(
          'before_snapshot',
          `ripr pilot --root ${rootArg} --mode ready`,
          'target/ripr/pilot/repo-exposure.json',
          { mode: 'ready' }
        ),
        agentLoopCommandTarget(
          'after_snapshot',
          `ripr check --root ${rootArg} --mode ready --format repo-exposure-json > ${anchored('target/ripr/pilot/after.repo-exposure.json')}`,
          'target/ripr/pilot/after.repo-exposure.json',
          { base: 'origin/main with space', mode: 'ready' }
        ),
        agentLoopCommandTarget(
          'agent_verify',
          `ripr agent verify --root ${rootArg} --before target/ripr/pilot/repo-exposure.json --after target/ripr/pilot/after.repo-exposure.json --json --out target/ripr/agent/agent-verify.json`,
          'target/ripr/agent/agent-verify.json'
        ),
        agentLoopCommandTarget(
          'agent_receipt',
          `ripr agent receipt --root ${rootArg} --verify-json target/ripr/agent/agent-verify.json --seam-id ${seamId} --json --out target/ripr/agent/agent-receipt.json`,
          'target/ripr/agent/agent-receipt.json',
          { seamId }
        ),
        agentLoopCommandTarget(
          'gap_verify',
          'ripr agent verify --root . --json'
        ),
        agentLoopCommandTarget(
          'gap_receipt',
          'ripr agent receipt --root . --json'
        ),
        // #4001: the server binds gap routes to the selected workspace.
        agentLoopCommandTarget(
          'gap_verify',
          `ripr agent verify --root ${rootArg} --json`
        ),
        agentLoopCommandTarget(
          'gap_receipt',
          `ripr agent receipt --root ${rootArg} --json`
        ),
        agentLoopCommandTarget(
          'gap_verify',
          `ripr agent verify --root ${rootArg} --json > ${anchored('target/ripr/agent/agent-verify.json')}`
        )
      ];

      for (const target of targets) {
        await context.controller.copyAgentLoopCommand(target);
      }

      assert.deepStrictEqual(
        context.clipboardWrites,
        targets.map((target) => target.command)
      );
    } finally {
      await context.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  });

  test('copyAgentLoopCommand accepts redirects anchored at the session root (#4220)', async () => {
    // A server older than #20525 redirects the documents, and binds both the
    // root argument and the redirect to the selected session workspace root.
    const relativePath = 'src/agent-loop-anchored.rs';
    const uri = workspaceFileUri(relativePath);
    const context = createControllerTestContext({});
    try {
      await writeWorkspaceFile(relativePath, 'pub fn agent_loop_anchored_target() {}\n');
      await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(uri));
      await context.controller.start();
      const root = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
      assert.ok(root, 'test workspace root must be open');
      const anchored = (artifact: string) => serverShellArg(`${root.replace(/\\/g, '/')}/${artifact}`);
      const rootArg = serverShellArg(root.replace(/\\/g, '/'));
      const seamId = '67fc764ba37d77bd';
      const packetTo = (redirect: string) => agentLoopCommandTarget(
        'agent_packet',
        `ripr agent packet --root ${rootArg} --seam-id ${seamId} --json > ${redirect}`,
        'target/ripr/agent/agent-packet.json',
        { seamId }
      );
      const accepted = [
        packetTo(anchored('target/ripr/agent/agent-packet.json')),
        agentLoopCommandTarget(
          'agent_brief',
          `ripr agent brief --root ${rootArg} --seam-id ${seamId} --json > ${anchored('target/ripr/agent/agent-brief.json')}`,
          'target/ripr/agent/agent-brief.json',
          { seamId }
        ),
        agentLoopCommandTarget(
          'after_snapshot',
          `ripr check --root ${rootArg} --base origin/main --mode fast --format repo-exposure-json > ${anchored('target/ripr/pilot/after.repo-exposure.json')}`,
          'target/ripr/pilot/after.repo-exposure.json',
          { mode: 'fast' }
        ),
        agentLoopCommandTarget(
          'agent_verify',
          `ripr agent verify --root ${rootArg} --before target/ripr/pilot/repo-exposure.json --after target/ripr/pilot/after.repo-exposure.json --json > ${anchored('target/ripr/agent/agent-verify.json')}`,
          'target/ripr/agent/agent-verify.json'
        )
      ];
      // Another root, another file, a `..` hop, a trailing token, or a
      // second redirect ahead of the anchored one.
      const rejected = [
        packetTo('/elsewhere/target/ripr/agent/agent-packet.json'),
        packetTo(`/elsewhere/.bashrc > ${anchored('target/ripr/agent/agent-packet.json')}`),
        packetTo(anchored('target/ripr/agent/other.json')),
        packetTo(anchored(`../${path.basename(root)}/target/ripr/agent/agent-packet.json`)),
        packetTo(`${anchored('target/ripr/agent/agent-packet.json')} extra`)
      ];

      for (const target of [...accepted, ...rejected]) {
        await context.controller.copyAgentLoopCommand(target);
      }

      assert.deepStrictEqual(
        context.clipboardWrites,
        accepted.map((target) => target.command)
      );
    } finally {
      await context.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await removeWorkspacePath(relativePath);
    }
  });

  test('serverShellArg and the metacharacter check mirror the Windows console quoting (#2769)', () => {
    // crates/ripr/src/agent/loop_commands.rs: shell_arg_for(value, windows = true).
    assert.strictEqual(serverShellArg('origin/main', true), 'origin/main');
    assert.strictEqual(serverShellArg('HEAD~1', true), '"HEAD~1"');
    assert.strictEqual(serverShellArg('a"b', true), '"a""b"');
    assert.strictEqual(serverShellArg('sub\\dir\\', true), '"sub\\dir\\\\"');
    // `$` and backtick are expanded inside double quotes by PowerShell and Git
    // Bash, so the server keeps the single-quote form for them.
    assert.strictEqual(serverShellArg('a$b', true), "'a$b'");
    assert.strictEqual(serverShellArg('a`b', true), "'a`b'");
    assert.strictEqual(serverShellArg('HEAD~1', false), "'HEAD~1'");

    const body = (arg: string) => `ripr check --root . --base ${arg} --mode draft --format repo-exposure-json`;
    assert.ok(!hasUnsafeShellMetacharacter(body('"HEAD~1"'), true));
    assert.ok(!hasUnsafeShellMetacharacter(body('"origin/main with space"'), true));
    assert.ok(!hasUnsafeShellMetacharacter(body('"a""b"'), true));
    assert.ok(!hasUnsafeShellMetacharacter(body('"it\'s"'), true));
    assert.ok(!hasUnsafeShellMetacharacter(body('""'), true));
    assert.ok(!hasUnsafeShellMetacharacter(body('"sub\\dir\\\\"'), true));
    // `%` and `!` are literal in PowerShell, Git Bash and native argv; cmd.exe
    // expansion is the console form's documented limit, the same decision the
    // CLI makes (#9659). A `^` inside a span is literal too.
    assert.ok(!hasUnsafeShellMetacharacter(body('"100% done!"'), true));
    assert.ok(!hasUnsafeShellMetacharacter(body('"HEAD^"'), true));
    assert.ok(!hasUnsafeShellMetacharacter(body('"%PATH%"'), true));
    // A redirect between two single-quote spans is outside both (#9738).
    assert.ok(!hasUnsafeShellMetacharacter(`${body("'a$b'")} > 'out$.json'`, true));
    // An even run then `""`, and adjacent spans, stay one quoted word.
    assert.ok(!hasUnsafeShellMetacharacter(body('"a\\\\""b"'), true));
    assert.ok(!hasUnsafeShellMetacharacter(body(`"a"'b'`), true));
    // A backslash run not followed by a quote is literal mid-span.
    assert.ok(!hasUnsafeShellMetacharacter(body('"a\\\\\\b\\\\"'), true));
    // Not Windows: a double quote is refused, as before.
    assert.ok(hasUnsafeShellMetacharacter(body('"HEAD~1"')));
    assert.ok(hasUnsafeShellMetacharacter(body('"HEAD~1"'), false));
    // Not Windows: `>` inside single quotes stays literal, as before.
    assert.ok(!hasUnsafeShellMetacharacter(body("'gap:a>b'")));
    // Windows: only a complete console-quoted span passes.
    for (const bad of [
      body('"HEAD~1'),
      body('"a"b"'),
      body('"$(calc)"'),
      body('"`calc`"'),
      // cmd.exe's escape character outside every span.
      body('HEAD^'),
      `${body('"HEAD~1"')} ^& calc`,
      body('"a\u201db"'),
      body('"a\nb"'),
      `${body('"HEAD~1"')} ; calc`,
      `${body('"HEAD~1"')} & calc`,
      `${body('"HEAD~1"')} | calc`,
      body('"a" ; "b"') + ' --x "c',
      body('abc\\def'),
      // A `"` inside a single-quoted span cannot pair with a later `"`.
      body(`'a" & calc & "b$'`),
      // An odd backslash run escapes the quote for native argv and Git Bash,
      // so the "span" would end elsewhere and `; calc ;` runs unquoted.
      body('"\\" x " ; calc ; \\"'),
      body('"a\\"'),
      body('"a\\\\\\"'),
      body('"a\\""b"'),
      // cmd.exe does not quote with `'`, so `>`/`<` in the single-quote form
      // redirect there (#9738).
      body("'$x > /srv/evil/y'"),
      body("'$x < in'"),
      body("'a$' --x 'b > c'")
    ]) {
      assert.ok(hasUnsafeShellMetacharacter(bad, true), JSON.stringify(bad));
    }
  });

  test('a rooted test-runner verify command is accepted only as the server writes it', () => {
    const drive = process.platform === 'win32' ? 'C:' : '';
    const root = `${drive}/work/repo`;
    const spaced = `${root} & co`;
    const wrap = (dir: string, inner: string) => `(cd -P -- ${dir} && ${inner})`;
    const accepts = (command: string) => rootedTestRunnerVerifyCommandIsSafe(command, [root, spaced]);

    assert.ok(accepts(wrap(root, 'python -m pytest tests/test_a.py::test_b')));
    assert.ok(accepts(wrap(serverShellArg(spaced), "npx --no-install vitest run 'src/a b.test.ts'")));

    const runner = 'python -m pytest tests/test_a.py';
    for (const command of [
      wrap(`${root}x`, runner),
      wrap(`${root}; touch pwned`, runner),
      wrap(`${root} && touch pwned`, runner),
      wrap(root, `${runner} && touch pwned`),
      wrap(root, `${runner}; touch pwned`),
      wrap(root, `${runner} | tee log`),
      wrap(root, `${runner} $(touch pwned)`),
      wrap(root, `${runner} > target/ripr/out.txt`),
      wrap(root, `${runner} < tests/input`),
      wrap(root, `${runner}) && (touch pwned`),
      wrap(root, 'python -m pytest ../other/test_a.py'),
      wrap(root, 'touch pwned'),
      `${wrap(root, runner)} && touch pwned`,
      `${wrap(root, runner)}\ntouch pwned`
    ]) {
      assert.ok(!accepts(command), command);
    }
  });

  test('redirectTargetIsRiprArtifact mirrors the server redirect quoting (#4220, #4001)', () => {
    const artifact = 'target/ripr/agent/agent-packet.json';
    const root = '/work/repo';
    const spaced = '/work/my repo';

    assert.ok(redirectTargetIsRiprArtifact(`${root}/${artifact}`, root));
    assert.ok(redirectTargetIsRiprArtifact(`'${spaced}/${artifact}'`, spaced));

    for (const [tail, displayRoot] of [
      // A relative target follows the terminal's directory.
      [artifact, root],
      [`/work/other/${artifact}`, root],
      [`/work/repo-other/${artifact}`, root],
      [`${root}/src/lib.rs`, root],
      [`${root}/target/riprx/out.json`, root],
      [`${root}/target/ripr`, root],
      [`${root}/target/ripr/`, root],
      [`${root}/target/ripr/../../src/lib.rs`, root],
      [`${root}/sub/../${artifact}`, root],
      [`${root}/target/ripr/./out.json`, root],
      [`${root}/target/ripr//out.json`, root],
      [`${root}/target/ripr/out.json:stream`, root],
      [`'${root}/target/ripr/.. /out.json'`, root],
      [`${root}/${artifact} extra`, root],
      // Quoting other than the server's own rendering of the path.
      [`${spaced}/${artifact}`, spaced],
      [`'${root}/${artifact}'`, root],
      [`'${root}/${artifact}`, root]
    ]) {
      assert.ok(!redirectTargetIsRiprArtifact(tail, displayRoot), tail);
    }

    // The server's console double-quoted tail on Windows (#9659), only when
    // the caller says the server quotes for Windows.
    const drive = 'C:';
    const consoleRoot = `${drive}/work/my repo`;
    const consoleTail = `"${consoleRoot}/${artifact}"`;
    assert.ok(redirectTargetIsRiprArtifact(consoleTail, consoleRoot, true));
    assert.ok(!redirectTargetIsRiprArtifact(consoleTail, consoleRoot));
    assert.ok(!redirectTargetIsRiprArtifact(`"${consoleRoot}/target/ripr/$x/out.json"`, consoleRoot, true));
    assert.ok(!redirectTargetIsRiprArtifact(`"${consoleRoot}/${artifact}`, consoleRoot, true));
    // cmd.exe expands `%NAME%` and `!NAME!` inside quotes.
    assert.ok(!redirectTargetIsRiprArtifact(`"${consoleRoot}/target/ripr/%x%/out.json"`, consoleRoot, true));
    assert.ok(!redirectTargetIsRiprArtifact(`"${consoleRoot}/target/ripr/!x!/out.json"`, consoleRoot, true));
  });

  test('gap commands accept one redirect under the target/ripr of the root they name (#4001)', () => {
    const slash = (value: string) => path.resolve(value).replace(/\\/g, '/');
    const roots = ['/work/repo', '/work/my repo', '/work/R&D/$repo', '/work/a;b'].map(slash);
    if (process.platform !== 'win32') {
      roots.push('/work/a > b');
    }
    const gap = (label: string, command: string, selected: string[]) =>
      validatedAgentLoopCommand(agentLoopCommandTarget(label, command), selected);

    for (const root of roots) {
      const rootArg = serverShellArg(root);
      const to = (file: string) => serverShellArg(`${root}/${file}`);
      for (const [label, body] of [
        ['gap_verify', `ripr agent verify --root ${rootArg} --json`],
        ['gap_receipt', `ripr agent receipt --root ${rootArg} --json`]
      ]) {
        const target = to('target/ripr/agent/agent-verify.json');
        const accepted = `${body} > ${target}`;
        // Accepted exactly as written: the client rewrites neither root.
        assert.strictEqual(gap(label, accepted, [root]), accepted);
        assert.strictEqual(gap(label, body, [root]), body);
        // A quoted `>` is part of a gap id, not a redirect. cmd.exe does not
        // read single quotes, so Windows keeps refusing it.
        const compared = `${body} --gap-id 'gap:src/lib.rs:amount>=threshold'`;
        for (const command of [compared, `${compared} > ${target}`]) {
          const expected = process.platform === 'win32' ? undefined : command;
          assert.strictEqual(gap(label, command, [root]), expected, command);
        }
        assert.strictEqual(gap(label, compared.replace(/'/g, ''), [root]), undefined);

        for (const refused of [
          `${body} > ${target} > ${target}`,
          `${body} > ${to('target/ripr/a.json')} > ${to('target/ripr/b.json')}`,
          `${body} >> ${target}`,
          `${body} 2> ${target}`,
          `${body} >${target}`,
          `${body} >| ${target}`,
          `${body} > `,
          `${body} < ${target}`,
          `${body} > ${target} extra`,
          `${body} > ${target}; touch pwned`,
          `${body} > ${target} && touch pwned`,
          `${body} $(touch pwned) > ${target}`,
          `${body} > ${to('target/ripr/../../src/lib.rs')}`,
          `${body} > ${to('src/lib.rs')}`,
          `${body} > ${to('target/other/out.json')}`,
          `${body} > ${to('target/ripr')}`,
          `${body} > target/ripr/agent/agent-verify.json`,
          `${body} > ${serverShellArg(`${slash('/work/elsewhere')}/target/ripr/out.json`)}`,
          `${body} --root ${serverShellArg(slash('/work/elsewhere'))} > ${target}`,
          // The portable root names no directory the redirect could share.
          `${body.replace(`--root ${rootArg}`, () => '--root .')} > ${target}`,
          `${body.replace(`--root ${rootArg}`, () => '--root .')} > target/ripr/out.json`,
          // The redirect does not stand in for the required `--json`.
          `${body.replace(' --json', '')} > ${to('target/ripr/--json')}`
        ]) {
          assert.strictEqual(gap(label, refused, [root]), undefined, refused);
        }
      }
    }

    // Both spellings may be selected (symlink and realpath); the command and
    // its redirect must use the same one.
    const [link, real] = [slash('/link/repo'), slash('/real/repo')];
    const mixed = (commandRoot: string, redirectRoot: string) =>
      `ripr agent verify --root ${serverShellArg(commandRoot)} --json > ${serverShellArg(`${redirectRoot}/target/ripr/out.json`)}`;
    assert.strictEqual(gap('gap_verify', mixed(real, real), [link, real]), mixed(real, real));
    assert.strictEqual(gap('gap_verify', mixed(link, real), [link, real]), undefined);
    assert.strictEqual(gap('gap_verify', mixed(real, real), [link]), undefined);
  });

  test('redirectStaysInWorkspace keeps every redirect inside the workspace (#4265)', () => {
    const root = path.resolve('/work/repo');
    const inRoot = `${root.replace(/\\/g, '/')}/target/ripr/out.json`;
    const accepts = (command: string) => redirectStaysInWorkspace(command, [root]);

    assert.ok(accepts('ripr first-pr --json'));
    assert.ok(accepts('ripr agent verify --root . --json > target/ripr/out.json'));
    assert.ok(accepts(`ripr agent verify --root . --json > ${serverShellArg(inRoot)}`));
    // A quoted `>` is an argument, not a redirect.
    assert.ok(accepts("ripr receipt write --gap 'gap:amount>=threshold' --verify-command 'cargo test > log' --status not_run"));
    assert.ok(accepts("ripr agent packet --gap-id 'gap:a>b' --json > target/ripr/agent-packet.json"));

    for (const command of [
      'ripr first-pr --json > /etc/profile',
      `ripr first-pr --json > '${path.resolve('/work/repo-other').replace(/\\/g, '/')}/out.json'`,
      'ripr first-pr --json > ../outside.json',
      'ripr first-pr --json > target/../../outside.json',
      'ripr first-pr --json > C:outside.json',
      'ripr first-pr --json >> target/ripr/out.json',
      'ripr first-pr --json >/etc/passwd',
      'ripr first-pr --json 2> target/ripr/out.json',
      'ripr first-pr --json > target/ripr/out.json extra',
      'ripr first-pr --json > target/a.json > target/b.json',
      'ripr first-pr --json > ',
      'ripr first-pr --json < target/ripr/in.json',
      "ripr first-pr --json > 'target/ripr/a\u2019b.json'"
    ]) {
      assert.ok(!accepts(command), command);
    }

    // Windows console quoting (#9659): a double-quoted span is literal, so its
    // `>` is an argument and a double-quoted in-root tail is accepted; the
    // POSIX reading still refuses the double-quoted tail.
    const acceptsWindows = (command: string) => redirectStaysInWorkspace(command, [root], true);
    assert.ok(acceptsWindows(`ripr agent verify --root . --json > "${inRoot}"`));
    assert.ok(acceptsWindows('ripr agent packet --gap-id "gap:a>b" --json > target/ripr/agent-packet.json'));
    assert.ok(!accepts(`ripr agent verify --root . --json > "${inRoot}"`));
    assert.ok(!acceptsWindows(`ripr first-pr --json > "${path.resolve('/work/repo-other').replace(/\\/g, '/')}/out.json"`));
    assert.ok(!acceptsWindows('ripr first-pr --json > "target/../../outside.json"'));
    assert.ok(!acceptsWindows('ripr first-pr --json > "%TEMP%/out.json"'));
    assert.ok(!acceptsWindows('ripr first-pr --json > "!TEMP!/out.json"'));
    assert.ok(!acceptsWindows("ripr first-pr --json > '%TEMP%/out.json'"));
    assert.ok(!acceptsWindows('ripr first-pr --json > "target/ripr/out.json'));
  });

  test('agent loop commands must equal the body the server renders from the payload (#4225)', () => {
    const seamId = '67fc764ba37d77bd';
    const root = path.resolve('/work/R&D/$repo');
    const rootDisplay = root.replace(/\\/g, '/');
    const anchored = (artifact: string) => `'${rootDisplay}/${artifact}'`;
    const accepts = (target: RiprAgentLoopCommandTarget) =>
      validatedAgentLoopCommand(target, [root]) === target.command;
    const packet = (body: string, redirect = anchored('target/ripr/agent/agent-packet.json')) =>
      agentLoopCommandTarget('agent_packet', `${body} > ${redirect}`, 'target/ripr/agent/agent-packet.json', { seamId });
    const snapshot = (commandBase: string, payloadBase: string | null): RiprAgentLoopCommandTarget => ({
      ...agentLoopCommandTarget(
        'after_snapshot',
        `ripr check --root ${commandRoot}${commandBase} --mode fast --format repo-exposure-json > ${anchored('target/ripr/pilot/after.repo-exposure.json')}`,
        'target/ripr/pilot/after.repo-exposure.json',
        { mode: 'fast' }
      ),
      base: payloadBase
    });

    // The real server binds the selected root in the command while the payload
    // retains its portable `root: "."` role. This must fail on the old client.
    const commandRoot = process.platform === 'win32' ? `'${rootDisplay}'` : "'/work/R&D/$repo'";
    assert.ok(accepts(packet(`ripr agent packet --root ${commandRoot} --seam-id ${seamId} --json`)));
    const before = (command: string, mode = 'fast', artifact = 'target/ripr/pilot/repo-exposure.json') =>
      agentLoopCommandTarget('before_snapshot', command, artifact, { mode });
    assert.ok(accepts(before(`ripr pilot --root ${commandRoot} --mode fast`)));
    assert.ok(!accepts(before(`ripr pilot --root ${commandRoot} --mode ready`)));
    assert.ok(!accepts(before(`ripr pilot --root ${commandRoot} --mode later`, 'later')));
    assert.ok(!accepts(before(`ripr pilot --root /elsewhere --mode fast`)));
    assert.ok(!accepts(before(`ripr pilot --root ${commandRoot} --mode fast > /work/out.json`)));
    assert.ok(!accepts(before(`ripr pilot --root ${commandRoot} --mode fast`, 'fast', 'src/lib.rs')));
    assert.ok(!accepts(packet(`ripr agent packet --root . --seam-id ${seamId} --json`)));
    const otherRoot = path.resolve('/work/other').replace(/\\/g, '/');
    assert.ok(!accepts(packet(`ripr agent packet --root ${otherRoot} --seam-id ${seamId} --json`)));
    assert.ok(!accepts(packet(
      `ripr agent packet --root ${commandRoot} --seam-id ${seamId} --json`,
      `${otherRoot}/target/ripr/agent/agent-packet.json`
    )));
    // Both spellings may be selected (symlink and realpath), but the command
    // and redirect must use the SAME one. A relative tail is not a bound tail.
    const otherPacket = packet(
      `ripr agent packet --root ${otherRoot} --seam-id ${seamId} --json`,
      `${otherRoot}/target/ripr/agent/agent-packet.json`
    );
    assert.strictEqual(validatedAgentLoopCommand(otherPacket, [root, otherRoot]), otherPacket.command);
    assert.strictEqual(validatedAgentLoopCommand(packet(
      `ripr agent packet --root ${commandRoot} --seam-id ${seamId} --json`,
      `${otherRoot}/target/ripr/agent/agent-packet.json`
    ), [root, otherRoot]), undefined);
    assert.ok(!accepts(packet(`ripr agent packet --root ${commandRoot} --seam-id ${seamId} --json`,
      'target/ripr/agent/agent-packet.json')));
    assert.ok(!accepts(packet(`ripr agent packet --root ${commandRoot} --seam-id ${seamId} --json`,
      serverShellArg(`${root.replace(/\\/g, '/')}/../other/target/ripr/agent/agent-packet.json`))));
    // #20525: the documents go through `--out`, relative to `--root`. Only the
    // payload's own artifact is accepted, once, as the last argument.
    const packetBody = `ripr agent packet --root ${commandRoot} --seam-id ${seamId} --json`;
    const packetOut = (tail: string) =>
      agentLoopCommandTarget('agent_packet', `${packetBody}${tail}`, 'target/ripr/agent/agent-packet.json', { seamId });
    assert.ok(accepts(packetOut(' --out target/ripr/agent/agent-packet.json')));
    for (const tail of [
      '',
      ' --out target/ripr/agent/other.json',
      ' --out ../target/ripr/agent/agent-packet.json',
      ' --out /etc/passwd --out target/ripr/agent/agent-packet.json',
      ' --out target/ripr/agent/agent-packet.json extra',
      ' > /etc/passwd --out target/ripr/agent/agent-packet.json'
    ]) {
      assert.ok(!accepts(packetOut(tail)), tail);
    }
    // #20524: the after snapshot names no base, whatever the payload carries.
    // The bases an older server adds, single-quoted, are still accepted.
    assert.ok(accepts(snapshot('', 'origin/main')));
    for (const base of ['HEAD~1', 'HEAD^', '@{u}', 'origin/main with space']) {
      assert.ok(accepts(snapshot(` --base ${serverShellArg(base)}`, base)), base);
    }
    assert.ok(accepts(snapshot('', null)));

    // Extra tokens before the redirect, including command substitution.
    assert.ok(!accepts(packet(`ripr agent packet --root ${commandRoot} --seam-id ${seamId} $(touch pwned) --json`)));
    assert.ok(!accepts(packet(`ripr agent packet --root ${commandRoot} --seam-id ${seamId} --json --extra`)));
    assert.ok(!accepts(agentLoopCommandTarget(
      'agent_verify',
      'ripr agent verify --root . --before target/ripr/pilot/repo-exposure.json --after target/ripr/pilot/after.repo-exposure.json --json $(touch pwned) > target/ripr/agent/agent-verify.json',
      'target/ripr/agent/agent-verify.json'
    )));
    assert.ok(!accepts(agentLoopCommandTarget('gap_verify', 'ripr agent verify --root . --json $(touch pwned)')));
    assert.ok(!accepts(agentLoopCommandTarget('gap_verify', 'ripr agent verify --root . --json <(touch pwned)')));
    // #4001: a gap route bound to the selected workspace is accepted, even
    // with the workspace path's quoted `&` and `$`; another root, or an
    // operator after the bound root, is not.
    assert.ok(accepts(agentLoopCommandTarget('gap_verify', `ripr agent verify --root ${commandRoot} --json`)));
    assert.ok(accepts(agentLoopCommandTarget('gap_receipt', `ripr agent receipt --root ${commandRoot} --json`)));
    assert.ok(!accepts(agentLoopCommandTarget('gap_verify', `ripr agent verify --root ${otherRoot} --json`)));
    assert.ok(!accepts(agentLoopCommandTarget('gap_verify', `ripr agent verify --root ${commandRoot} --json; touch pwned`)));
    assert.ok(!accepts(agentLoopCommandTarget('gap_verify', `ripr agent verify --root ${commandRoot}x --json`)));
    // The Windows console spelling of the base is the server's form on Windows
    // only; elsewhere a double quote stays refused. And a base the payload does
    // not carry.
    assert.strictEqual(accepts(snapshot(' --base "HEAD~1"', 'HEAD~1')), process.platform === 'win32');
    assert.ok(!accepts(snapshot(' --base origin/main', null)));
    assert.ok(!accepts(snapshot(' --base other', 'origin/main')));
    // `'\\''` needs a backslash, which fish reads differently: still refused.
    // On Windows the server writes `"it's"` instead, which has none.
    assert.strictEqual(accepts(snapshot(` --base ${serverShellArg("it's")}`, "it's")), process.platform === 'win32');
    // The quoted redirect span may not carry a line break, a backslash, or a
    // typographic quote that PowerShell reads as the end of the span.
    for (const bad of ['\n', '\\', '\u2019']) {
      assert.ok(!redirectTargetIsRiprArtifact(
        `'/work/a${bad}b/target/ripr/agent/agent-packet.json'`,
        `/work/a${bad}b`
      ), JSON.stringify(bad));
    }
    assert.ok(hasUnsafeShellMetacharacter('ripr check $(id)'));
    assert.ok(hasUnsafeShellMetacharacter('ripr check >(id)'));
    assert.ok(hasUnsafeShellMetacharacter('ripr check "$(id)"'));
    assert.ok(hasUnsafeShellMetacharacter(`ripr check "it's $(id) it's"`));
    assert.ok(hasUnsafeShellMetacharacter("ripr check 'unterminated $(id)"));
    assert.ok(hasUnsafeShellMetacharacter("ripr check 'a\u2019 $(id) \u2019b'"));
    // The server single-quotes a gap id built from an expression; it stays inert.
    assert.ok(!hasUnsafeShellMetacharacter("ripr agent packet --gap-id 'gap:len(x)>0' --json > out.json"));
  });

  test('agent loop command handlers ignore malformed args without throwing', async () => {
    await vscode.commands.executeCommand('ripr.copyAgentPacketCommand', {
      command: ''
    });
    await vscode.commands.executeCommand('ripr.copyAgentBriefCommand', {
      command: 42
    });
    await vscode.commands.executeCommand('ripr.copyBeforeSnapshotCommand');
    await vscode.commands.executeCommand('ripr.copyAfterSnapshotCommand');
    await vscode.commands.executeCommand('ripr.copyAgentVerifyCommand', {
      command: ''
    });
    await vscode.commands.executeCommand('ripr.copyAgentReceiptCommand');
  });

  test('agent loop command handler rejects unsupported or unsafe payloads', async () => {
    const context = createControllerTestContext({});
    try {
      const valid = agentLoopCommandTarget(
        'agent_verify',
        'ripr agent verify --root . --before target/ripr/pilot/repo-exposure.json --after target/ripr/pilot/after.repo-exposure.json --json > target/ripr/agent/agent-verify.json',
        'target/ripr/agent/agent-verify.json'
      );

      await context.controller.copyAgentLoopCommand({
        ...valid,
        label: 'unknown'
      });
      await context.controller.copyAgentLoopCommand({
        ...valid,
        root: vscode.workspace.workspaceFolders?.[0]?.uri.fsPath
      });
      await context.controller.copyAgentLoopCommand({
        ...valid,
        target_artifact: 'target/ripr/other.json'
      });
      await context.controller.copyAgentLoopCommand({
        ...valid,
        command: `${valid.command}; rm -rf target`
      });
      await context.controller.copyAgentLoopCommand(
        agentLoopCommandTarget(
          'agent_packet',
          'ripr agent packet --root . --seam-id other-seam --json > target/ripr/agent/agent-packet.json',
          'target/ripr/agent/agent-packet.json',
          { seamId: '67fc764ba37d77bd' }
        )
      );
      await context.controller.copyAgentLoopCommand(
        agentLoopCommandTarget(
          'agent_receipt',
          'ripr agent receipt --root . --verify-json target/ripr/agent/agent-verify.json --seam-id 67fc764ba37d77bd --json --out target/ripr/agent/agent-receipt.json',
          'target/ripr/agent/agent-receipt.json'
        )
      );
      // The repair start must name the before phase and the payload's seam.
      await context.controller.copyAgentLoopCommand(
        agentLoopCommandTarget(
          'agent_repair',
          'ripr agent repair --root . --seam-id 67fc764ba37d77bd --phase after',
          'target/ripr/repair-attempts',
          { seamId: '67fc764ba37d77bd' }
        )
      );
      await context.controller.copyAgentLoopCommand(
        agentLoopCommandTarget(
          'agent_repair',
          'ripr agent repair --root . --seam-id other-seam --phase before',
          'target/ripr/repair-attempts',
          { seamId: '67fc764ba37d77bd' }
        )
      );
      await context.controller.copyAgentLoopCommand(
        agentLoopCommandTarget(
          'after_snapshot',
          'ripr check --root . --mode ready --format repo-exposure-json > target/ripr/pilot/after.repo-exposure.json',
          'target/ripr/pilot/after.repo-exposure.json',
          { base: 'origin/main with space', mode: 'ready' }
        )
      );

      assert.deepStrictEqual(context.clipboardWrites, []);
    } finally {
      await context.dispose();
    }
  });

  test('openRelatedTest opens the target uri and line', async () => {
    const context = createControllerTestContext({});
    const uri = workspaceFileUri('tests/pricing.rs');
    try {
      await context.controller.start();
      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=7, diagnostics=1, files=1, findings=1, seam_diagnostics=1, enabled_languages=1, enabled_language_names=rust'
      });
      assert.strictEqual(await context.controller.openRelatedTest({
        uri: uri.toString(),
        line: 4,
        test_name: 'below_threshold_has_no_discount'
      }), true);

      assert.strictEqual(vscode.window.activeTextEditor?.document.uri.toString(), uri.toString());
      assert.strictEqual(vscode.window.activeTextEditor?.selection.active.line, 3);
    } finally {
      await context.dispose();
    }
  });

  test('openRelatedTest accepts module test files only when TypeScript is enabled', async function () {
    this.timeout(30000);
    const directory = await fs.mkdtemp(workspaceFilePath('ripr-module-navigation-'));
    const files = ['mts', 'cts', 'mjs', 'cjs'].map(ext => vscode.Uri.file(path.join(directory, `pricing.test.${ext}`)));
    const context = createControllerTestContext({});
    try {
      await context.controller.start();
      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=7, diagnostics=1, files=1, findings=1, seam_diagnostics=0, enabled_languages=1, enabled_language_names=typescript'
      });
      for (const file of files) {
        await fs.writeFile(file.fsPath, '// related test\ntest("boundary", () => {});\n');
        const uri = file.toString();
        await context.controller.openRelatedTest({ uri, line: 2, test_name: 'boundary' });
        assert.strictEqual(vscode.window.activeTextEditor?.document.uri.toString(), uri, file.fsPath);
        assert.strictEqual(vscode.window.activeTextEditor?.selection.active.line, 1, file.fsPath);
      }
      await context.controller.openRelatedTest({ uri: workspaceFileUri('tests/other.test.mjsx').toString(), line: 1 });
      assert.ok(context.infoMessages.at(-1)?.includes('Rust, TypeScript/JavaScript, or Python file'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=8, diagnostics=1, files=1, findings=1, seam_diagnostics=0, enabled_languages=1, enabled_language_names=rust'
      });
      for (const file of files) {
        const before = context.infoMessages.length;
        await context.controller.openRelatedTest({ uri: file.toString(), line: 2 });
        assert.ok(context.infoMessages[before]?.includes('language is disabled by current analysis status: typescript'), file.fsPath);
      }
    } finally {
      await context.dispose();
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await fs.rm(directory, { recursive: true, force: true });
    }
  });

  test('openRelatedTest rejects stale, disabled, non-workspace, and unsupported targets', async () => {
    const context = createControllerTestContext({});
    const folder = vscode.workspace.workspaceFolders?.[0];
    assert.ok(folder, 'test workspace should be open');
    try {
      await context.controller.start();
      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=8, diagnostics=0, files=1, findings=0, seam_diagnostics=0, enabled_languages=0, enabled_language_names='
      });
      assert.strictEqual(await context.controller.openRelatedTest({
        uri: workspaceFileUri('tests/pricing.rs').toString(),
        line: 4,
        test_name: 'below_threshold_has_no_discount'
      }), false);
      assert.ok(context.infoMessages.at(-1)?.includes('language is disabled'));

      context.client.emitNotification('window/logMessage', {
        message: 'ripr analysis refresh completed in 42 ms: generation=9, diagnostics=1, files=1, findings=1, seam_diagnostics=1, enabled_languages=1, enabled_language_names=rust'
      });
      assert.strictEqual(await context.controller.openRelatedTest({
        uri: workspaceFileUri('Cargo.toml').toString(),
        line: 1,
        test_name: 'manifest'
      }), false);
      assert.ok(context.infoMessages.at(-1)?.includes('Rust, TypeScript/JavaScript, or Python file'));

      const outsideUri = vscode.Uri.file(path.join(folder.uri.fsPath, '..', 'outside.rs'));
      assert.strictEqual(await context.controller.openRelatedTest({
        uri: outsideUri.toString(),
        line: 1,
        test_name: 'outside'
      }), false);
      assert.ok(context.infoMessages.at(-1)?.includes('inside the current workspace'));

      assert.strictEqual(await context.controller.openRelatedTest({
        uri: 'untitled:preview.py',
        line: 1,
        test_name: 'scratch'
      }), false);
      assert.ok(context.infoMessages.at(-1)?.includes('requires a file URI'));

      const routedDocument = textDocument('rust', workspaceFileUri('tests/pricing.rs'));
      context.controller.markWorkspaceStale(routedDocument);
      assert.strictEqual(await context.controller.openRelatedTest({
        uri: routedDocument.uri.toString(),
        line: 4,
        test_name: 'below_threshold_has_no_discount'
      }), false);
      assert.ok(context.infoMessages.at(-1)?.includes('current saved-workspace analysis'));
    } finally {
      await context.dispose();
    }
  });

  test('openRelatedTest ignores malformed args without throwing', async () => {
    await vscode.commands.executeCommand('ripr.openRelatedTest', {
      uri: 'not a uri',
      line: 1
    });
    await vscode.commands.executeCommand('ripr.openRelatedTest', {
      line: -4
    });
    await vscode.commands.executeCommand('ripr.openRelatedTest');
  });

  // ---- Receipt status / route-quality inspection command tests ----

  test('showReceiptStatus shows real receipt_status when LSP returns live fields', async () => {
    const context = createControllerTestContext({
      lspResult: {
        kind: 'receipt_status',
        receipt_status: 'improved',
        latest_attempt_outcome: 'pass',
        missing_receipt_reason: 'not_available'
      }
    });
    try {
      await context.controller.start();
      await context.controller.showReceiptStatus();

      assert.strictEqual(context.client.requests.length, 1);
      assert.strictEqual(context.client.requests[0].method, 'workspace/executeCommand');
      assert.deepStrictEqual((context.client.requests[0].params as Record<string, unknown>)['command'], 'ripr.collectReceiptStatus');
      assert.ok(context.infoMessages.length > 0, 'expected an info message');
      assert.ok(context.infoMessages.at(-1)?.includes('improved'), context.infoMessages.at(-1));
      assert.deepStrictEqual(context.clipboardWrites, [], 'showReceiptStatus must not write to clipboard');
    } finally {
      await context.dispose();
    }
  });

  test('showReceiptStatus says it has no receipt to show when LSP returns not_available fields', async () => {
    const context = createControllerTestContext({
      lspResult: {
        kind: 'receipt_status',
        receipt_status: 'not_available',
        latest_attempt_outcome: 'not_available',
        missing_receipt_reason: 'not_available'
      }
    });
    try {
      await context.controller.start();
      await context.controller.showReceiptStatus();

      assert.ok(context.infoMessages.length > 0, 'expected an info message');
      assert.strictEqual(
        context.infoMessages.at(-1),
        'ripr receipt status: ripr has no receipt to show for the top gap.'
      );
      assert.deepStrictEqual(context.clipboardWrites, [], 'showReceiptStatus must not write to clipboard');
    } finally {
      await context.dispose();
    }
  });

  test('copyReceiptCommand writes real command to clipboard when LSP returns a real value', async () => {
    const context = createControllerTestContext({
      lspResult: {
        kind: 'receipt_status',
        copy_receipt_command: 'ripr agent receipt --root . --json'
      }
    });
    try {
      await context.controller.start();
      await context.controller.copyReceiptCommand();

      assert.strictEqual(context.client.requests.length, 1);
      assert.strictEqual(context.client.requests[0].method, 'workspace/executeCommand');
      assert.strictEqual(context.clipboardWrites.length, 1, 'expected clipboard write');
      assert.strictEqual(context.clipboardWrites[0], 'ripr agent receipt --root . --json');
      assert.ok(context.infoMessages.at(-1)?.includes('Copied receipt command to clipboard'), context.infoMessages.at(-1));
    } finally {
      await context.dispose();
    }
  });

  test('copyReceiptCommand shows info message and does NOT write to clipboard when LSP returns not_available', async () => {
    const context = createControllerTestContext({
      lspResult: {
        kind: 'receipt_status',
        copy_receipt_command: 'not_available'
      }
    });
    try {
      await context.controller.start();
      await context.controller.copyReceiptCommand();

      assert.deepStrictEqual(context.clipboardWrites, [], 'HONESTY: must not write "not_available" to clipboard');
      assert.ok(context.infoMessages.length > 0, 'expected an info message');
      assert.ok(context.infoMessages.at(-1)?.includes('No receipt command is available'), context.infoMessages.at(-1));
    } finally {
      await context.dispose();
    }
  });

  test('copyReceiptCommand shows info message and does NOT write to clipboard when field is missing', async () => {
    const context = createControllerTestContext({
      lspResult: {
        kind: 'receipt_status'
        // copy_receipt_command field deliberately absent
      }
    });
    try {
      await context.controller.start();
      await context.controller.copyReceiptCommand();

      assert.deepStrictEqual(context.clipboardWrites, [], 'HONESTY: missing field must not produce clipboard write');
      assert.ok(context.infoMessages.length > 0, 'expected an info message');
      assert.ok(context.infoMessages.at(-1)?.includes('No receipt command is available'), context.infoMessages.at(-1));
    } finally {
      await context.dispose();
    }
  });

  test('openAttemptLedger shows info message when LSP returns not_available', async () => {
    const context = createControllerTestContext({
      lspResult: {
        kind: 'receipt_status',
        open_attempt_ledger: 'not_available'
      }
    });
    try {
      await context.controller.start();
      await context.controller.openAttemptLedger();

      assert.deepStrictEqual(context.clipboardWrites, [], 'openAttemptLedger must not write to clipboard');
      assert.ok(context.infoMessages.length > 0, 'expected an info message');
      assert.ok(context.infoMessages.at(-1)?.includes('No attempt ledger is available'), context.infoMessages.at(-1));
    } finally {
      await context.dispose();
    }
  });

  test('showRouteQuality shows real summary when LSP returns a real value', async () => {
    const context = createControllerTestContext({
      lspResult: {
        kind: 'receipt_status',
        route_quality_summary: {
          report: 'route-quality',
          status: 'advisory',
          top_repair_kind_rows: [
            { repair_kind: 'AddBoundaryAssertion', attempted: 2, success_rate: 0.5 }
          ]
        }
      }
    });
    try {
      await context.controller.start();
      await context.controller.showRouteQuality();

      assert.strictEqual(context.client.requests.length, 1);
      assert.strictEqual(context.client.requests[0].method, 'workspace/executeCommand');
      assert.ok(context.infoMessages.length > 0, 'expected an info message');
      assert.ok(context.infoMessages.at(-1)?.includes('status=advisory'), context.infoMessages.at(-1));
      assert.ok(context.infoMessages.at(-1)?.includes('AddBoundaryAssertion'), context.infoMessages.at(-1));
      assert.ok(context.infoMessages.at(-1)?.includes('attempted=2'), context.infoMessages.at(-1));
      assert.ok(context.infoMessages.at(-1)?.includes('success_rate=0.5'), context.infoMessages.at(-1));
      assert.ok(context.outputLines.join('\n').includes('status=advisory'));
      assert.deepStrictEqual(context.clipboardWrites, [], 'showRouteQuality must not write to clipboard');
    } finally {
      await context.dispose();
    }
  });

  test('showRouteQuality says it has no report to show when LSP returns not_available', async () => {
    const context = createControllerTestContext({
      lspResult: {
        kind: 'receipt_status',
        route_quality_summary: 'not_available'
      }
    });
    try {
      await context.controller.start();
      await context.controller.showRouteQuality();

      assert.ok(context.infoMessages.length > 0, 'expected an info message');
      assert.strictEqual(
        context.infoMessages.at(-1),
        'ripr route quality: ripr has no route quality report to show.'
      );
      assert.deepStrictEqual(context.clipboardWrites, [], 'showRouteQuality must not write to clipboard');
    } finally {
      await context.dispose();
    }
  });

  test('showRouteQuality fails closed for malformed structured summaries', async () => {
    const context = createControllerTestContext({
      lspResult: {
        kind: 'receipt_status',
        route_quality_summary: {
          report: 'route-quality',
          status: 'advisory',
          top_repair_kind_rows: [{ repair_kind: 'AddBoundaryAssertion' }]
        }
      }
    });
    try {
      await context.controller.start();
      await context.controller.showRouteQuality();

      assert.strictEqual(
        context.infoMessages.at(-1),
        'ripr route quality: ripr has no route quality report to show.'
      );
      assert.deepStrictEqual(context.clipboardWrites, [], 'showRouteQuality must not write to clipboard');
    } finally {
      await context.dispose();
    }
  });

  test('receipt inspection commands are registered', async () => {
    const commands = await vscode.commands.getCommands(true);
    assert.ok(commands.includes('ripr.showReceiptStatus'));
    assert.ok(commands.includes('ripr.copyReceiptCommand'));
    assert.ok(commands.includes('ripr.openAttemptLedger'));
    assert.ok(commands.includes('ripr.showRouteQuality'));
  });

  test('workspace cockpit commands honor controller removal quarantine (#13133)', async () => {
    const context = createControllerTestContext({
      lspResult: { kind: 'repair_packet', verify_command: 'ripr --root . verify' }
    });
    try {
      await context.controller.start();
      context.controller.quarantineRemovedWorkspaceRoot();

      await context.controller.copyTopVerifyCommand();

      assert.deepStrictEqual(context.client.requests, []);
      assert.deepStrictEqual(context.clipboardWrites, []);
      assert.strictEqual(context.infoMessages.at(-1),
        'The ripr workspace session changed or is switching. Run the command again when the current workspace is ready.');
    } finally {
      await context.dispose();
    }
  });

  // Replaces the four no-client tests that previously asserted hung-server
  // wording (`not responding`) for showReceiptStatus, copyReceiptCommand,
  // openAttemptLedger, and showRouteQuality. Those assertions encoded #5099.
  const cockpitAbsenceCommands: Array<{
    name: string;
    run: (controller: RiprClientController) => Promise<void>;
    unavailableIncludes: string;
  }> = [
    {
      name: 'copyTopRepairPacket',
      run: (controller) => controller.copyTopRepairPacket(),
      unavailableIncludes: 'did not respond'
    },
    {
      name: 'copyTopVerifyCommand',
      run: (controller) => controller.copyTopVerifyCommand(),
      unavailableIncludes: 'No verify command available'
    },
    {
      name: 'copyTopReceiptCommand',
      run: (controller) => controller.copyTopReceiptCommand(),
      unavailableIncludes: 'No receipt command available'
    },
    {
      name: 'showReceiptStatus',
      run: (controller) => controller.showReceiptStatus(),
      unavailableIncludes: 'not responding'
    },
    {
      name: 'copyReceiptCommand',
      run: (controller) => controller.copyReceiptCommand(),
      unavailableIncludes: 'not responding'
    },
    {
      name: 'openAttemptLedger',
      run: (controller) => controller.openAttemptLedger(),
      unavailableIncludes: 'not responding'
    },
    {
      name: 'showRouteQuality',
      run: (controller) => controller.showRouteQuality(),
      unavailableIncludes: 'not responding'
    }
  ];

  for (const command of cockpitAbsenceCommands) {
    test(`${command.name} does not claim a hung server when no client was started`, async () => {
      const context = createControllerTestContext({});
      try {
        await command.run(context.controller);

        assert.strictEqual(context.infoMessages.at(-1), NO_RUNNING_SERVER_MESSAGE);
        assert.strictEqual(messageClaimsHungServer(context.infoMessages.at(-1) ?? ''), false);
        assert.ok(
          !context.infoMessages.at(-1)?.includes(command.unavailableIncludes),
          context.infoMessages.at(-1)
        );
        assert.deepStrictEqual(context.client.requests, []);
        assert.deepStrictEqual(context.clipboardWrites, []);
      } finally {
        await context.dispose();
      }
    });

    test(`${command.name} keeps the request-failed wording when a live client returns null`, async () => {
      const context = createControllerTestContext({ lspResult: null });
      try {
        await context.controller.start();
        await command.run(context.controller);

        const message = context.infoMessages.at(-1) ?? '';
        assert.ok(message.includes(command.unavailableIncludes), message);
        assert.notStrictEqual(message, NO_RUNNING_SERVER_MESSAGE);
        assert.strictEqual(context.client.requests.length, 1);
        assert.deepStrictEqual(context.clipboardWrites, []);
      } finally {
        await context.dispose();
      }
    });

    test(`${command.name} keeps the request-failed wording when a live client throws`, async () => {
      const context = createControllerTestContext({
        lspError: new Error(`${command.name} request failed`)
      });
      try {
        await context.controller.start();
        await command.run(context.controller);

        const message = context.infoMessages.at(-1) ?? '';
        assert.ok(message.includes(command.unavailableIncludes), message);
        assert.notStrictEqual(message, NO_RUNNING_SERVER_MESSAGE);
        assert.strictEqual(context.client.requests.length, 1);
        assert.ok(
          context.outputLines.some((line) => line.includes('failed')),
          context.outputLines.join('\n')
        );
        assert.deepStrictEqual(context.clipboardWrites, []);
      } finally {
        await context.dispose();
      }
    });
  }

  test('an array LSP response still shows a user-visible toast and does not crash', async () => {
    const cases: Array<{
      name: string;
      run: (controller: RiprClientController) => Promise<void>;
      includes: string;
    }> = [
      {
        name: 'copyTopRepairPacket',
        run: (controller) => controller.copyTopRepairPacket(),
        includes: 'No complete repair packet available'
      },
      {
        name: 'showReceiptStatus',
        run: (controller) => controller.showReceiptStatus(),
        includes: 'ripr has no receipt to show'
      }
    ];
    for (const command of cases) {
      const context = createControllerTestContext({ lspResult: ['not', 'a', 'packet'] });
      try {
        await context.controller.start();
        await command.run(context.controller);

        const message = context.infoMessages.at(-1) ?? '';
        assert.ok(message.includes(command.includes), `${command.name}: ${message}`);
        assert.notStrictEqual(message, NO_RUNNING_SERVER_MESSAGE, command.name);
        assert.strictEqual(messageClaimsHungServer(message), false, command.name);
        assert.deepStrictEqual(context.clipboardWrites, [], command.name);
      } finally {
        await context.dispose();
      }
    }
  });
});

suite('Start or Continue Repair shell (#2928 / #4647)', () => {
  test('startOrContinueRepair runs the shared after phase for one live attempt', async () => {
    const fixtureDir = path.resolve(__dirname, '../../../test-fixtures/attempt-status');
    const awaiting = await fs.readFile(path.join(fixtureDir, 'status-awaiting_edit.json'), 'utf8');
    const inventory = JSON.stringify({
      schema_version: '0.1',
      tool: 'ripr',
      repair_attempts: [
        {
          attempt_id: 'repair-attempt-0123456789abcdef01234567',
          seam_id: '67fc764ba37d77bd',
          state: 'awaiting_edit',
          disposition: 'resumable',
          command:
            'ripr agent repair --root . --attempt repair-attempt-0123456789abcdef01234567 --phase after',
        },
      ],
    });
    const afterEnvelope = JSON.stringify({
      schema_version: '0.1',
      kind: 'repair_after_result',
      verify: {
        schema_version: '0.3',
        tool: 'ripr',
        movement: { summary: 'Result for seam demo: weak -> exposed (improved).' },
      },
      agent_status: JSON.parse(awaiting),
    });
    const context = createControllerTestContext({
      cliResult: inventory,
      afterPhaseResult: afterEnvelope,
      statusAttemptResult: awaiting,
    });
    try {
      await context.controller.startOrContinueRepair();
      const afterCall = context.runRiprCalls.find((call) =>
        call.args.includes('--phase') && call.args[call.args.indexOf('--phase') + 1] === 'after'
      );
      assert.ok(afterCall, 'expected shared after-phase CLI invocation');
      assert.ok(
        context.infoMessages.some((message) => message.includes('improved')),
        `expected movement summary in UI: ${context.infoMessages.join(' | ')}`
      );
    } finally {
      await context.dispose();
    }
  });
});

interface ControllerTestOptions {
  enabled?: boolean;
  serverVersionWarning?: string;
  checkMode?: 'instant' | 'draft' | 'fast' | 'deep' | 'ready';
  includeUnchangedTests?: boolean;
  seamDiagnostics?: boolean;
  diagnosticProfile?: 'actionable' | 'full';
  baseRef?: string;
  lspResult?: unknown;
  lspError?: Error;
  startupError?: Error;
  cliResult?: string;
  runRiprHandler?: (args: string[]) => string | Promise<string>;
  quickPick?: (items: readonly vscode.QuickPickItem[]) => vscode.QuickPickItem | undefined;
  warningChoice?: string;
  afterPhaseResult?: string;
  statusAttemptResult?: string;
  attemptStatusBar?: vscode.StatusBarItem;
  firstActionJson?: string | null;
  files?: Record<string, string | null>;
  workspaceRoot?: string | null;
  workspaceRootState?: RiprWorkspaceRootState;
  resolveFailure?: { message: string; detail: string; kind: 'missing_binary' | 'download' | 'network' | 'http' | 'checksum' | 'manifest' | 'other' };
  serverVersion?: string;
  workspaceTrusted?: boolean;
  beforeReadFile?: () => Promise<void>;
  beforeClientStop?: () => Promise<void>;
}

// Mirror of the server's `shell_arg` (crates/ripr/src/agent/loop_commands.rs).
function agentLoopCommandTarget(
  label: string,
  command: string,
  targetArtifact?: string,
  options: { seamId?: string; base?: string; mode?: string } = {}
): RiprAgentLoopCommandTarget {
  return {
    label,
    command,
    root: '.',
    base: options.base ?? 'origin/main',
    mode: options.mode ?? 'draft',
    seam_id: options.seamId,
    target_artifact: targetArtifact
  };
}

function firstActionReport(overrides: Record<string, unknown>): string {
  const report: Record<string, unknown> = {
    schema_version: '0.1',
    tool: 'ripr',
    kind: 'first_useful_action',
    root: '.',
    generated_at: '2026-05-15T12:00:00Z',
    status: 'actionable',
    audience: 'developer',
    action_kind: 'write_focused_test',
    title: 'Add equality-boundary discriminator test',
    selected: {
      seam_id: '67fc764ba37d77bd',
      path: 'src/lib.rs',
      line: 2,
      missing_discriminator: 'discount_threshold equality boundary'
    },
    target: {
      file: 'tests/pricing.rs',
      related_test: 'tests/pricing.rs::below_threshold_has_no_discount'
    },
    commands: {
      verify: 'ripr agent verify --root . --json',
      receipt: 'ripr agent receipt --root . --json'
    },
    warnings: []
  };
  for (const [key, value] of Object.entries(overrides)) {
    if (value === undefined) {
      delete report[key];
    } else {
      report[key] = value;
    }
  }
  return JSON.stringify(report);
}

// What `ripr first-pr` writes when a finished run names a finding that has no
// machine repair start (#21854).
function manualReviewPacket(): Record<string, unknown> {
  const command = 'ripr check --root . --base origin/main --format human-full';
  return {
    status: 'manual_review',
    selected: {
      state: 'manual_review',
      output_state: 'manual_review_needed',
      reason_code: 'changed_gaps_without_repair_start',
      message: 'src/pricing.rs:88: no test path for discount. Inspect the changed behavior and its tests before selecting a repair.',
      next_command: command
    },
    commands: { next: command }
  };
}

function firstPrPacket(overrides: Record<string, unknown>): string {
  const packet: Record<string, unknown> = {
    schema_version: '0.1',
    tool: 'ripr',
    kind: 'first_pr_start_here',
    root: '.',
    status: 'actionable',
    posture: 'advisory',
    selected: {
      state: 'top_gap',
      gap_id: 'gap:pr:pricing:threshold-boundary',
      canonical_gap_id: 'gap:rust:pricing:discount:threshold-boundary',
      kind: 'MissingBoundaryAssertion',
      changed_behavior: 'amount >= threshold',
      current_evidence_strength: 'Static evidence found related Rust test context, but the current proof is weak because the discriminator is missing.',
      missing_discriminator: 'Equality-boundary assertion for the changed behavior.',
      focused_proof_intent: 'Add a focused boundary assertion in tests/pricing.rs: assert_eq!(discount(100, 100), 90).',
      static_evidence_boundary: 'static advisory evidence only; not runtime proof, coverage adequacy, mutation confirmation, gate approval, or merge approval.',
      why: 'A related Rust test reaches this change, but no equality-boundary assertion was found.',
      verify_command: 'cargo xtask fixtures boundary_gap',
      receipt_command: 'ripr agent receipt --root . --json',
      receipt_path: 'target/ripr/receipts/gap-pr-pricing-threshold-boundary.targeted-test-outcome.json',
      repair: {
        related_test: 'tests/pricing.rs::premium_customer_gets_discount',
        route: 'AddBoundaryAssertion',
        target_file: 'tests/pricing.rs',
        suggested_assertion: 'assert_eq!(discount(100, 100), 90)'
      }
    },
    commands: {
      verify: 'cargo xtask fixtures boundary_gap',
      receipt: 'ripr agent receipt --root . --json'
    },
    limits: [
      'Composes explicit RIPR artifacts only.',
      'Does not edit source or generate tests.'
    ],
    warnings: []
  };
  for (const [key, value] of Object.entries(overrides)) {
    if (value === undefined) {
      delete packet[key];
    } else {
      packet[key] = value;
    }
  }
  return JSON.stringify(packet);
}

function actionableGapsReport(overrides: Record<string, unknown>): string {
  const report: Record<string, unknown> = {
    schema_version: '0.1',
    tool: 'ripr',
    report: 'actionable-gaps',
    root: '.',
    scope: 'repo',
    status: 'advisory',
    summary: {
      actionable_gaps: 1,
      packets_emitted: 1,
      public_projection_eligible_packets: 1,
      public_projection_excluded_packets: 0
    },
    run_limitations: [],
    packets: [
      {
        canonical_gap_id: 'gap:rust:pricing:discount:threshold-boundary',
        evidence_class: 'predicate_boundary',
        gap_state: 'actionable',
        actionability: 'extend_related_test',
        source_file: 'src/pricing.rs',
        changed_behavior: 'amount >= threshold',
        why: 'A related Rust test reaches this change, but no equality-boundary assertion was found.',
        primary_anchor: {
          file: 'src/pricing.rs',
          line: 42
        },
        repair_kind: 'add_boundary_assertion',
        target_test_type: 'boundary_discriminator',
        target_test: 'tests/pricing.rs::premium_customer_gets_discount',
        assertion_shape: 'assert_eq!(discount(100, 100), 90)',
        missing_discriminators: [
          {
            value: 'amount == threshold',
            reason: 'observed values do not include the equality-boundary case'
          }
        ],
        recommended_repair: 'Add exact assertion for amount == threshold.',
        related_test_or_observer: {
          file: 'tests/pricing.rs',
          name: 'premium_customer_gets_discount',
          line: 12
        },
        verify_command: 'ripr agent verify --root . --json',
        repair_route_source: 'canonical_item.repair_route',
        verify_command_source: 'canonical_item.verify_command',
        receipt_command_or_path: 'ripr agent receipt --root . --json',
        receipt_source: 'canonical_item.receipt_command',
        public_projection_eligible: true,
        projection_exclusion_reasons: [],
        raw_findings: [
          {
            file: 'src/pricing.rs',
            line: 42,
            kind: 'weakly_exposed',
            language: 'rust',
            language_status: 'stable'
          }
        ],
        confidence_basis: 'static_only'
      }
    ]
  };
  for (const [key, value] of Object.entries(overrides)) {
    if (value === undefined) {
      delete report[key];
    } else {
      report[key] = value;
    }
  }
  return JSON.stringify(report);
}

function firstPrReadFile(
  workspaceRoot: string,
  files: Record<string, string | null>
): RiprClientRuntime['readFile'] {
  return async (filePath: string) => {
    const relativePath = path.relative(workspaceRoot, filePath).replace(/\\/g, '/');
    const value = files[relativePath];
    if (value === null) {
      throw new Error(`cannot read ${relativePath}`);
    }
    return value;
  };
}

/**
 * In the untrusted host the repair actions must stay refused: the clipboard keeps
 * its previous text for each diagnostic-scoped copy. Returns true when that was asserted, so the caller skips the
 * copy expectations that only hold for a trusted workspace (#2769).
 */
async function repairPacketRefusedInUntrustedHost(): Promise<boolean> {
  if (!shouldSkipTrustedTestHost(process.env.RIPR_TEST_WORKSPACE_TRUST)) {
    return false;
  }
  await writeClipboardText('untrusted-repair-sentinel');
  for (const command of ['ripr.copyFirstPrRepairPacket', 'ripr.copyFirstPrVerifyCommand', 'ripr.copyFirstPrReceiptCommand']) {
    await vscode.commands.executeCommand(command);
    assert.strictEqual(await currentClipboardText(), 'untrusted-repair-sentinel', command);
  }
  return true;
}

async function withCurrentFirstPrDiagnostic(
  data: Record<string, string>,
  run: () => Promise<void>
): Promise<void> {
  const relativePath = 'src/first-pr-actions.rs';
  const uri = workspaceFileUri(relativePath);
  const collection = vscode.languages.createDiagnosticCollection('ripr-first-pr-actions');
  try {
    await writeWorkspaceFile(relativePath, [
      'pub fn discounted_total(amount: u32, threshold: u32) -> u32 {',
      '    if amount >= threshold {',
      '        amount - 10',
      '    } else {',
      '        amount',
      '    }',
      '}',
      ''
    ].join('\n'));
    const document = await vscode.workspace.openTextDocument(uri);
    const editor = await vscode.window.showTextDocument(document);
    editor.selection = new vscode.Selection(new vscode.Position(1, 7), new vscode.Position(1, 7));
    const diagnostic = new vscode.Diagnostic(
      new vscode.Range(new vscode.Position(1, 4), new vscode.Position(1, 24)),
      'ripr first-pr bridge test diagnostic',
      vscode.DiagnosticSeverity.Warning
    );
    diagnostic.source = 'ripr';
    diagnostic.code = 'ripr-gap-MissingBoundaryAssertion';
    (diagnostic as unknown as { data?: unknown }).data = data;
    collection.set(uri, [diagnostic]);
    await run();
  } finally {
    collection.dispose();
    await vscode.commands.executeCommand('workbench.action.closeAllEditors');
    await removeWorkspacePath(relativePath);
  }
}

function agentReceipt(overrides: {
  seamId?: string;
  movement?: string;
  repoRoot?: string;
  generatedAt?: string;
}): string {
  const seamId = overrides.seamId ?? '67fc764ba37d77bd';
  const movement = overrides.movement ?? 'unchanged';
  return JSON.stringify({
    schema_version: '0.3',
    tool: 'ripr',
    status: 'advisory',
    inputs: {
      agent_verify_json: 'target/ripr/agent/agent-verify.json',
      before: 'target/ripr/pilot/repo-exposure.json',
      after: 'target/ripr/pilot/after.repo-exposure.json'
    },
    provenance: {
      repo_root: overrides.repoRoot ?? '.',
      generated_at: overrides.generatedAt ?? '2026-05-15T12:00:00Z',
      seam_id: seamId,
      movement,
      limits: {
        runtime_adequacy_claim: false,
        runtime_mutation_execution: false,
        static_artifact_relationship: true
      }
    },
    seam: {
      seam_id: seamId,
      seam_kind: 'predicate_boundary',
      file: 'src/lib.rs',
      line: 2,
      change: movement
    },
    summary: {
      next_action: {
        kind: movement,
        summary: 'Static receipt movement for test.',
        recommended_action: 'Inspect the focused test.',
        safe_to_merge: false
      }
    }
  });
}

async function withControllerTestContext(
  options: ControllerTestOptions,
  run: (context: ReturnType<typeof createControllerTestContext>) => Promise<void>
): Promise<void> {
  const context = createControllerTestContext(options);
  try {
    await run(context);
  } finally {
    await context.dispose();
  }
}

async function diagnoseSetupReport(context: ReturnType<typeof createControllerTestContext>): Promise<string> {
  context.outputLines.length = 0;
  await context.controller.diagnoseSetup();
  return context.outputLines.join('\n');
}

async function showStatusReport(context: ReturnType<typeof createControllerTestContext>): Promise<string> {
  context.outputLines.length = 0;
  await context.controller.showStatus();
  return context.outputLines.join('\n');
}

function assertReportIncludes(report: string, expectedLines: string[]): void {
  for (const expected of expectedLines) {
    assert.ok(report.includes(expected), `expected setup report to include ${expected}\n\n${report}`);
  }
}

class FakeLanguageClient {
  readonly requests: Array<{ method: string; params: unknown }> = [];
  receivedInitializationOptions?: Record<string, unknown>;
  startCalls = 0;
  /** Stop, start and outbound notification calls, in order. */
  readonly lifecycle: string[] = [];
  private readonly notificationHandlers = new Map<string, Array<(params: unknown) => void>>();

  constructor(private readonly options: ControllerTestOptions) {}

  async sendRequest(method: string, params: unknown): Promise<unknown> {
    this.requests.push({ method, params });
    if (this.options.lspError) {
      throw this.options.lspError;
    }
    return this.options.lspResult;
  }

  onNotification(method: string, handler: (params: unknown) => void): vscode.Disposable {
    const handlers = this.notificationHandlers.get(method) ?? [];
    handlers.push(handler);
    this.notificationHandlers.set(method, handlers);
    return new vscode.Disposable(() => {
      const current = this.notificationHandlers.get(method) ?? [];
      this.notificationHandlers.set(method, current.filter((entry) => entry !== handler));
    });
  }

  emitNotification(method: string, params: unknown): void {
    for (const handler of this.notificationHandlers.get(method) ?? []) {
      handler(params);
    }
  }

  async sendNotification(method: string): Promise<void> {
    this.lifecycle.push(method);
  }

  setTrace(): void {}

  async start(): Promise<void> {
    this.lifecycle.push('start');
    this.startCalls += 1;
    if (this.options.startupError) {
      throw this.options.startupError;
    }
  }

  async stop(): Promise<void> {
    this.lifecycle.push('stop');
    if (this.options.beforeClientStop) {
      await this.options.beforeClientStop();
    }
  }

  captureClientOptions(options: unknown): void {
    this.receivedInitializationOptions = (options as {
      initializationOptions?: Record<string, unknown>;
    }).initializationOptions;
  }
}

function controllerWorkspaceRootState(options: ControllerTestOptions): RiprWorkspaceRootState {
  if (options.workspaceRootState) {
    return options.workspaceRootState;
  }
  const workspaceRoot = options.workspaceRoot === null
    ? undefined
    : options.workspaceRoot ?? vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
  if (!workspaceRoot) {
    return {
      kind: 'noWorkspace',
      roots: [],
      detail: 'test workspace not open'
    };
  }
  return {
    kind: 'singleRoot',
    root: workspaceRoot,
    roots: [workspaceRoot],
    detail: 'single test workspace folder is active'
  };
}

function createControllerTestContext(options: ControllerTestOptions) {
  const client = new FakeLanguageClient(options);
  const outputLines: string[] = [];
  const output = fakeOutputChannel(outputLines);
  const status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 99);
  let statusVisible = false;
  const nativeShow = status.show.bind(status);
  const nativeHide = status.hide.bind(status);
  status.show = () => {
    statusVisible = true;
    nativeShow();
  };
  status.hide = () => {
    statusVisible = false;
    nativeHide();
  };
  let enabled = options.enabled ?? true;
  const runRiprCalls: Array<{ command: string; args: string[]; cwd: string }> = [];
  const watcherPatterns: vscode.GlobPattern[] = [];
  const clipboardWrites: string[] = [];
  const infoMessages: string[] = [];
  const warningMessages: string[] = [];
  const errorMessages: string[] = [];
  const quickPickItems: Array<readonly vscode.QuickPickItem[]> = [];
  let clientOptions: unknown;
  let experimentalCapabilities: unknown;
  const configResources: Array<vscode.Uri | undefined> = [];
  const configuredWorkspaceRootState = controllerWorkspaceRootState(options);
  const runtime: RiprClientRuntime = {
    getConfig: (resource) => {
      configResources.push(resource);
      return {
        enabled,
        serverPath: '',
        serverArgs: ['lsp', '--stdio'],
        autoDownload: false,
        serverVersion: '',
        downloadBaseUrl: '',
        checkMode: options.checkMode,
        baseRef: options.baseRef ?? 'origin/main',
        includeUnchangedTests: options.includeUnchangedTests,
        seamDiagnostics: options.seamDiagnostics,
        diagnosticProfile: options.diagnosticProfile,
        traceServer: 'off'
      };
    },
    workspaceRootState: () => configuredWorkspaceRootState,
    workspaceFolders: () => [],
    showQuickPick: async (items) => {
      const listed = await items;
      quickPickItems.push(listed);
      return options.quickPick?.(listed) as never;
    },
    resolveServer: async () => options.resolveFailure ?? ({
      command: 'ripr',
      source: 'path',
      detail: 'test ripr on PATH',
      binaryVersion: options.serverVersion ?? 'ripr 0.8.0+test',
      installationState: 'unmanaged',
      compatibilityResult: compatibleLspEvidence,
      ...(options.serverVersionWarning ? { versionWarning: options.serverVersionWarning } : {})
    }),
    createLanguageClient: (_serverOptions, options, experimental) => {
      clientOptions = options;
      client.captureClientOptions(options);
      experimentalCapabilities = experimental;
      return client;
    },
    createFileSystemWatcher: (pattern) => {
      watcherPatterns.push(pattern);
      return fakeFileSystemWatcher();
    },
    readFile: async (filePath) => {
      if (options.beforeReadFile) {
        await options.beforeReadFile();
      }
      return testFileContents(filePath, options);
    },
    runRipr: async (command, args, cwd) => {
      runRiprCalls.push({ command, args, cwd });
      if (options.runRiprHandler) {
        return options.runRiprHandler(args);
      }
      if (args.includes('--attempt') && options.statusAttemptResult) {
        return options.statusAttemptResult;
      }
      return options.cliResult ?? '{}';
    },
    runRiprProcess: async (command, args, cwd) => {
      runRiprCalls.push({ command, args, cwd });
      const phaseIndex = args.indexOf('--phase');
      const phase = phaseIndex >= 0 ? args[phaseIndex + 1] : undefined;
      if (phase === 'after') {
        return {
          exitCode: 0,
          stdout: options.afterPhaseResult ?? '{}',
          stderr: '',
        };
      }
      return {
        exitCode: 0,
        stdout: options.cliResult ?? '{}',
        stderr: '',
      };
    },
    writeClipboard: async (text) => {
      clipboardWrites.push(text);
    },
    isWorkspaceTrusted: () => options.workspaceTrusted ?? true,
    showInformationMessage: async (message) => {
      infoMessages.push(message);
      return undefined;
    },
    showWarningMessage: async (message, ...items) => {
      warningMessages.push(message);
      return options.warningChoice !== undefined && items.includes(options.warningChoice)
        ? options.warningChoice
        : undefined;
    },
    showErrorMessage: async (message) => {
      errorMessages.push(message);
      return undefined;
    },
  };
  // The fixture's server reports `ripr 0.8.0+test`, so the context names the
  // matching extension version instead of inheriting the shipped one (#14647).
  const extensionContext = { extension: { packageJSON: { version: '0.8.0' } } } as unknown as vscode.ExtensionContext;
  const controller = new RiprClientController(extensionContext, output, runtime, status, options.attemptStatusBar);
  return {
    client,
    controller,
    status,
    statusVisible: () => statusVisible,
    setEnabled: (value: boolean) => {
      enabled = value;
    },
    runRiprCalls,
    clipboardWrites,
    watcherPatterns,
    infoMessages,
    warningMessages,
    errorMessages,
    quickPickItems,
    outputLines,
    clientOptions: () => clientOptions,
    experimentalCapabilities: () => experimentalCapabilities,
    configResource: () => configResources.find((resource) => resource !== undefined),
    configuredWorkspaceRootState,
    dispose: async () => {
      await controller.stop();
      output.dispose();
      status.dispose();
    }
  };
}

function testFileContents(filePath: string, options: ControllerTestOptions): string | undefined {
  const normalizedPath = normalizeTestPath(filePath);
  for (const [candidate, contents] of Object.entries(options.files ?? {})) {
    const normalizedCandidate = normalizeTestPath(candidate);
    if (normalizedPath === normalizedCandidate || normalizedPath.endsWith(`/${normalizedCandidate}`)) {
      return contents ?? undefined;
    }
  }
  if (normalizedPath.endsWith('target/ripr/reports/first-useful-action.json')) {
    return options.firstActionJson ?? undefined;
  }
  return undefined;
}

function normalizeTestPath(filePath: string): string {
  return filePath.replace(/\\/g, '/');
}

function assertRiprDocumentSelectorsScopedToWorkspace(
  clientOptionsValue: unknown,
  workspaceRoot: string
): void {
  const clientOptions = clientOptionsValue as { documentSelector?: unknown };
  const selectors = clientOptions.documentSelector as Array<{
    language?: string;
    scheme?: string;
    pattern?: string;
  }> | undefined;
  assert.ok(Array.isArray(selectors), 'expected language client document selectors');
  assert.deepStrictEqual(selectors.map((selector) => ({
    language: selector.language,
    scheme: selector.scheme
  })), [
    { language: 'rust', scheme: 'file' },
    { language: 'typescript', scheme: 'file' },
    { language: 'typescriptreact', scheme: 'file' },
    { language: 'javascript', scheme: 'file' },
    { language: 'javascriptreact', scheme: 'file' },
    { language: 'python', scheme: 'file' }
  ]);

  for (const selector of selectors) {
    assert.ok(selector.pattern, `expected ${selector.language} selector to be workspace scoped`);
    assert.strictEqual(selector.pattern, `${normalizeTestPath(workspaceRoot)}/**/*`);
  }
}

function assertCargoTomlWatcherScopedToWorkspace(
  watcherPatterns: vscode.GlobPattern[],
  workspaceRoot: string
): void {
  assert.strictEqual(watcherPatterns.length, 1, 'expected one repository manifest/config watcher');
  const pattern = watcherPatterns[0] as {
    base?: string;
    baseUri?: vscode.Uri;
    pattern?: string;
  };
  assert.strictEqual(pattern.pattern, '**/{Cargo.toml,ripr.toml}');
  const basePath = pattern.baseUri?.fsPath ?? pattern.base;
  assertWorkspacePathEqual(basePath ?? '', workspaceRoot);
}

function assertWorkspacePathEqual(actual: string, expected: string): void {
  const normalizedActual = normalizeTestPath(actual);
  const normalizedExpected = normalizeTestPath(expected);
  if (process.platform === 'win32') {
    assert.strictEqual(normalizedActual.toLowerCase(), normalizedExpected.toLowerCase());
    return;
  }
  assert.strictEqual(normalizedActual, normalizedExpected);
}

function fakeOutputChannel(lines: string[] = []): vscode.LogOutputChannel {
  return {
    name: 'ripr test',
    append: (value: string) => {
      lines.push(value);
    },
    appendLine: (value: string) => {
      lines.push(value);
    },
    clear: () => {
      lines.length = 0;
    },
    show: () => {},
    hide: () => {},
    dispose: () => {},
    replace: (value: string) => {
      lines.length = 0;
      lines.push(value);
    }
  } as vscode.LogOutputChannel;
}

function fakeFileSystemWatcher(): vscode.FileSystemWatcher {
  const event = (() => ({ dispose: () => {} })) as vscode.Event<vscode.Uri>;
  return {
    ignoreCreateEvents: false,
    ignoreChangeEvents: false,
    ignoreDeleteEvents: false,
    onDidCreate: event,
    onDidChange: event,
    onDidDelete: event,
    dispose: () => {}
  };
}

async function activateExtension(): Promise<void> {
  const ext = vscode.extensions.getExtension('EffortlessMetrics.ripr');
  assert.ok(ext, 'extension should be present');
  await ext.activate();
}

async function configureTestServer(): Promise<void> {
  const testServerPath = process.env.RIPR_TEST_SERVER_PATH;
  if (!testServerPath) {
    return;
  }

  const workspaceFolder = vscode.workspace.workspaceFolders?.[0];
  assert.ok(workspaceFolder, 'packaged integration tests require a workspace folder');
  const config = vscode.workspace.getConfiguration('ripr', workspaceFolder.uri);
  const desired = {
    serverPath: testServerPath,
    baseRef: process.env.RIPR_TEST_BASE_REF ?? 'HEAD',
    checkMode: 'draft' as const,
    autoDownload: false,
    seamDiagnostics: true,
    diagnosticProfile: 'full' as const
  };
  if (
    config.get<string>('server.path') === desired.serverPath &&
    config.get<string>('baseRef') === desired.baseRef &&
    config.get<string>('check.mode') === desired.checkMode &&
    config.get<boolean>('server.autoDownload') === desired.autoDownload &&
    config.get<boolean>('seamDiagnostics') === desired.seamDiagnostics &&
    config.get<string>('diagnosticProfile') === desired.diagnosticProfile
  ) {
    return;
  }
  await config.update('server.path', testServerPath, vscode.ConfigurationTarget.Global);
  await config.update('server.autoDownload', desired.autoDownload, vscode.ConfigurationTarget.Global);
  await config.update(
    'baseRef',
    desired.baseRef,
    vscode.ConfigurationTarget.Global
  );
  await config.update('check.mode', 'draft', vscode.ConfigurationTarget.Global);
  await config.update('seamDiagnostics', true, vscode.ConfigurationTarget.Workspace);
  await config.update('diagnosticProfile', 'full', vscode.ConfigurationTarget.Workspace);
}

async function updateDiagnosticProfile(
  config: vscode.WorkspaceConfiguration,
  profile: 'actionable' | 'full'
): Promise<void> {
  await config.update('diagnosticProfile', profile, vscode.ConfigurationTarget.Workspace);
  // Let the language client deliver workspace/didChangeConfiguration before
  // the explicit refresh asks the server to publish the new projection.
  await sleep(500);
}

function workspaceFileUri(relativePath: string): vscode.Uri {
  const folder = vscode.workspace.workspaceFolders?.[0];
  assert.ok(folder, 'test workspace should be open');
  return vscode.Uri.joinPath(folder.uri, ...relativePath.split('/'));
}

function workspaceFilePath(relativePath: string): string {
  return workspaceFileUri(relativePath).fsPath;
}

async function editAndSaveDocument(document: vscode.TextDocument, insertedText = '\n'): Promise<boolean> {
  const end = document.positionAt(document.getText().length);
  const editor = await vscode.window.showTextDocument(document);
  const edited = await editor.edit((builder) => builder.insert(end, insertedText));
  assert.ok(edited, `expected ${document.uri.fsPath} edit to apply before save`);
  assert.strictEqual(document.isDirty, true, `expected ${document.uri.fsPath} to become dirty before save`);
  return document.save();
}

async function writeWorkspaceFile(relativePath: string, contents: string): Promise<void> {
  const filePath = workspaceFilePath(relativePath);
  await fs.mkdir(path.dirname(filePath), { recursive: true });
  await fs.writeFile(filePath, contents, 'utf8');
}

async function removeWorkspacePath(relativePath: string): Promise<void> {
  await fs.rm(workspaceFilePath(relativePath), { force: true, recursive: true });
}

async function cleanupEditorGapSmokeFiles(): Promise<void> {
  await removeWorkspacePath('target/ripr/reports/gap-decision-ledger.json');
}

async function cleanupFirstPrBridgeSmokeFiles(): Promise<void> {
  await Promise.all([
    removeWorkspacePath('target/ripr/first-pr/start-here.json'),
    removeWorkspacePath('target/ripr/first-pr/start-here.md'),
    removeWorkspacePath('target/ripr/reports/start-here.json'),
    removeWorkspacePath('target/ripr/reports/start-here.md')
  ]);
}

async function cleanupActionableGapQueueSmokeFiles(): Promise<void> {
  await Promise.all([
    removeWorkspacePath('target/ripr/reports/actionable-gaps.json'),
    removeWorkspacePath('target/ripr/agent/agent-receipt.json'),
    removeWorkspacePath('target/ripr/first-pr/start-here.json'),
    removeWorkspacePath('target/ripr/first-pr/start-here.md'),
    removeWorkspacePath('target/ripr/reports/start-here.json'),
    removeWorkspacePath('target/ripr/reports/start-here.md')
  ]);
}

async function cleanupAdoptionAssuranceSmokeFiles(): Promise<void> {
  await Promise.all([
    removeWorkspacePath('ripr.toml'),
    removeWorkspacePath('target/ripr/reports/actionable-gaps.json'),
    removeWorkspacePath('target/ripr/reports/first-useful-action.json'),
    removeWorkspacePath('target/ripr/agent/agent-receipt.json'),
    removeWorkspacePath('target/ripr/first-pr/start-here.json'),
    removeWorkspacePath('target/ripr/first-pr/start-here.md'),
    removeWorkspacePath('target/ripr/reports/start-here.json'),
    removeWorkspacePath('target/ripr/reports/start-here.md')
  ]);
}

async function writeEditorGapSmokeFiles(): Promise<void> {
  await writeWorkspaceFile(
    'ripr.toml',
    [
      '[languages]',
      'enabled = ["rust", "typescript"]',
      ''
    ].join('\n')
  );
  await writeWorkspaceFile(
    'src/pricing.ts',
    [
      'export function discountedTotal(amount: number, threshold: number): number {',
      '  if (amount >= threshold) {',
      '    return amount - 10;',
      '  }',
      '  return amount;',
      '}',
      ''
    ].join('\n')
  );
  await writeWorkspaceFile(
    'tests/pricing.test.ts',
    [
      "import { discountedTotal } from '../src/pricing';",
      '',
      "test('discount threshold boundary', () => {",
      '  expect(discountedTotal(50, 100)).toBe(50);',
      '});',
      ''
    ].join('\n')
  );
}

// Stamp every file the ledger records name (anchor, repair target, related
// test) with its current digest, the way a real producer stamps the files its
// analysis read. Deriving the set from the records keeps the stamp complete
// when the fixture ledger changes.
async function writeEditorGapSmokeLedger(): Promise<void> {
  const ledger = editorGapSmokeLedger();
  const files = await Promise.all(
    gapLedgerSubjectPaths(ledger).map(async (relativePath) => ({
      path: relativePath,
      digest: `sha256:${createHash('sha256').update(await fs.readFile(workspaceFilePath(relativePath))).digest('hex')}`
    }))
  );
  await writeWorkspaceFile(
    'target/ripr/reports/gap-decision-ledger.json',
    JSON.stringify({ ...ledger, source_subject: { digest_algorithm: 'sha256', files } }, null, 2)
  );
}

function gapLedgerSubjectPaths(ledger: Record<string, unknown>): string[] {
  type SubjectRecord = {
    anchor?: { file?: string };
    repair_route?: { target_file?: string; related_test?: string };
  };
  const records = (ledger.records ?? []) as SubjectRecord[];
  const paths = records.flatMap((record) => [
    record.anchor?.file,
    record.repair_route?.target_file,
    record.repair_route?.related_test?.split('::')[0]
  ]);
  return [...new Set(paths.filter((path): path is string => Boolean(path)))].sort();
}

function editorGapSmokeLedger(): Record<string, unknown> {
  return {
    schema_version: '0.1',
    tool: 'ripr',
    kind: 'gap_decision_ledger',
    status: 'advisory',
    root: '.',
    generated_at: '2026-05-14T00:00:00Z',
    inputs: { records: 'inline' },
    summary: { records_total: 1 },
    records: [
      {
        gap_id: 'gap:typescript:pricing:threshold-boundary',
        canonical_gap_id: 'gap:typescript:pricing:threshold-boundary',
        kind: 'MissingBoundaryAssertion',
        language: 'typescript',
        language_status: 'preview',
        scope: 'workspace',
        evidence_class: 'syntax_first_preview',
        gap_state: 'actionable',
        policy_state: 'advisory',
        repairability: 'repairable',
        source_currentness: 'candidate_current',
        static_limit_kind: 'missing_import_graph',
        static_limit_detail: 'TypeScript preview smoke uses syntax-first evidence.',
        static_limits: [
          {
            static_limit_kind: 'missing_import_graph',
            detail: 'TypeScript preview smoke uses syntax-first evidence without an import graph.'
          }
        ],
        repair_route: {
          route_kind: 'AddBoundaryAssertion',
          target_file: 'tests/pricing.test.ts',
          target_line: 4,
          related_test: 'tests/pricing.test.ts::discount threshold boundary',
          assertion_shape: 'expect(discountedTotal(100, 100)).toBe(90)',
          changed_behavior: 'amount >= threshold',
          stop_conditions: ['Stop if the related test no longer reaches discountedTotal.']
        },
        anchor: {
          file: 'src/pricing.ts',
          line: 2,
          owner: 'discountedTotal',
          dedupe_fingerprint: 'src/pricing.ts:discountedTotal:threshold'
        },
        evidence_ids: ['finding:typescript:pricing:threshold'],
        projection_eligibility: {
          lsp_diagnostic: { eligible: true, reason: 'editor gap cockpit smoke' },
          agent_packet: { eligible: true, reason: 'editor gap cockpit smoke' }
        },
        verification_commands: ['ripr agent verify --root . --json'],
        receipt_command: 'ripr agent receipt --root . --json',
        authority_boundary: 'advisory static preview evidence only'
      }
    ],
    warnings: [],
    limits: ['Preview static evidence only.']
  };
}

function textDocument(languageId: string, uri: vscode.Uri): vscode.TextDocument {
  return {
    languageId,
    uri
  } as vscode.TextDocument;
}

async function waitForDiagnostic(
  uri: vscode.Uri,
  predicate: (diagnostic: vscode.Diagnostic) => boolean,
  timeoutMs = 15000
): Promise<vscode.Diagnostic> {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    const diagnostic = vscode.languages.getDiagnostics(uri).find(predicate);
    if (diagnostic) {
      return diagnostic;
    }
    await sleep(150);
  }
  const currentUriDiagnostics = vscode.languages
    .getDiagnostics(uri)
    .map((entry) => `${entry.source ?? '<no source>'}:${diagnosticCode(entry)}:${entry.message}`)
    .join('\n');
  const allDiagnostics = vscode.languages
    .getDiagnostics()
    .map(([diagnosticUri, entries]) =>
      [
        diagnosticUri.toString(),
        ...entries.map((entry) => `  ${entry.source ?? '<no source>'}:${diagnosticCode(entry)}:${entry.message}`),
      ].join('\n')
    )
    .join('\n');
  const workspaceFolders = vscode.workspace.workspaceFolders
    ?.map((folder) => folder.uri.fsPath)
    .join(', ') ?? '<none>';
  throw new Error([
    'timed out waiting for ripr seam diagnostic.',
    `Workspace folders: ${workspaceFolders}`,
    `Target URI: ${uri.toString()}`,
    `Current URI diagnostics:\n${currentUriDiagnostics}`,
    `All diagnostics:\n${allDiagnostics}`,
  ].join('\n'));
}

async function waitForDiagnosticAbsence(
  uri: vscode.Uri,
  predicate: (diagnostic: vscode.Diagnostic) => boolean,
  timeoutMs = 15000
): Promise<void> {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    if (!vscode.languages.getDiagnostics(uri).some(predicate)) {
      return;
    }
    await sleep(150);
  }
  const current = vscode.languages
    .getDiagnostics(uri)
    .map((entry) => `${entry.source ?? '<no source>'}:${diagnosticCode(entry)}:${entry.message}`)
    .join('\n');
  throw new Error(`timed out waiting for diagnostic to disappear at ${uri}:\n${current}`);
}

async function editAndSaveDocumentThenWaitForAnalysis(
  document: vscode.TextDocument,
  timeoutMs = 15000,
  insertedText = '\n'
): Promise<void> {
  const targetUri = document.uri.toString();
  let saved = false;
  let resolveSaved: () => void = () => {};
  let resolveDiagnostics: () => void = () => {};
  const savedEvent = new Promise<void>((resolve) => {
    resolveSaved = resolve;
  });
  const diagnosticsEvent = new Promise<void>((resolve) => {
    resolveDiagnostics = resolve;
  });
  const savedSubscription = vscode.workspace.onDidSaveTextDocument((savedDocument) => {
    if (savedDocument.uri.toString() === targetUri) {
      saved = true;
      resolveSaved();
    }
  });
  const diagnosticsSubscription = vscode.languages.onDidChangeDiagnostics((event) => {
    if (saved && event.uris.some((uri) => uri.toString() === targetUri)) {
      resolveDiagnostics();
    }
  });
  let timeoutHandle: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timeoutHandle = setTimeout(
      () => reject(new Error(`timed out waiting for saved-workspace diagnostics at ${targetUri}`)),
      timeoutMs
    );
  });
  try {
    assert.ok(
      await editAndSaveDocument(document, insertedText),
      `expected ${targetUri} to become dirty before save`
    );
    await Promise.race([savedEvent, timeout]);
    await Promise.race([diagnosticsEvent, timeout]);
  } finally {
    savedSubscription.dispose();
    diagnosticsSubscription.dispose();
    if (timeoutHandle) {
      clearTimeout(timeoutHandle);
    }
  }
}

async function waitForHoverText(
  uri: vscode.Uri,
  position: vscode.Position,
  predicate: (text: string) => boolean,
  timeoutMs = 15000
): Promise<string> {
  const started = Date.now();
  let lastHoverText = '';
  while (Date.now() - started < timeoutMs) {
    const hovers = await vscode.commands.executeCommand<vscode.Hover[]>(
      'vscode.executeHoverProvider',
      uri,
      position
    );
    lastHoverText = hovers.map(hoverMarkdown).join('\n');
    if (predicate(lastHoverText)) {
      return lastHoverText;
    }
    await sleep(150);
  }
  throw new Error(`timed out waiting for ripr seam hover. Last hover:\n${lastHoverText}`);
}

function requireActivatedExtensionModule(extensionPath: string, relative: string): unknown {
  // The instance must be the one the running controller was constructed from;
  // a Windows host can spell the path with another drive-letter case.
  const resolved = require.resolve(path.join(extensionPath, relative));
  const cached = Object.keys(require.cache).find((key) => key.toLowerCase() === resolved.toLowerCase());
  return (cached ? require.cache[cached]?.exports : undefined) ?? require(resolved);
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function waitForClipboardText(
  predicate: (text: string) => boolean,
  timeoutMs = 5000
): Promise<string> {
  const started = Date.now();
  let lastText = '';
  while (Date.now() - started < timeoutMs) {
    lastText = await currentClipboardText();
    if (predicate(lastText)) {
      return lastText;
    }
    await sleep(50);
  }
  throw new Error(`timed out waiting for clipboard text. Last clipboard:\n${lastText}`);
}

/**
 * Runs a copy command until the clipboard holds the expected text.
 *
 * The files a test has just written can supersede the first analysis. The
 * status is then `stale` until the next one starts, and a copy command rightly
 * refuses, so one attempt fails on a busy machine (#23258).
 */
async function copyWhileAnalysisSettles(
  command: string,
  predicate: (text: string) => boolean,
  timeoutMs = 20000
): Promise<string> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    await vscode.commands.executeCommand(command);
    try {
      return await waitForClipboardText(predicate, 1000);
    } catch (error) {
      if (Date.now() >= deadline) {
        throw error;
      }
    }
  }
}

async function waitForCodeAction(
  uri: vscode.Uri,
  range: vscode.Range,
  predicate: (action: vscode.CodeAction | vscode.Command) => boolean,
  timeoutMs = 5000
): Promise<vscode.CodeAction | vscode.Command> {
  const started = Date.now();
  let lastTitles: string[] = [];
  while (Date.now() - started < timeoutMs) {
    const actions = await vscode.commands.executeCommand<Array<vscode.CodeAction | vscode.Command>>(
      'vscode.executeCodeActionProvider',
      uri,
      range
    );
    lastTitles = (actions ?? []).map((action) => action.title);
    const match = (actions ?? []).find(predicate);
    if (match) {
      return match;
    }
    await sleep(50);
  }
  throw new Error(`timed out waiting for code action. Last actions:\n${lastTitles.join('\n')}`);
}

async function waitForCodeActions(
  uri: vscode.Uri,
  range: vscode.Range,
  predicate: (action: vscode.CodeAction | vscode.Command) => boolean,
  timeoutMs = 5000
): Promise<Array<vscode.CodeAction | vscode.Command>> {
  const started = Date.now();
  let lastTitles: string[] = [];
  while (Date.now() - started < timeoutMs) {
    const actions = await vscode.commands.executeCommand<Array<vscode.CodeAction | vscode.Command>>(
      'vscode.executeCodeActionProvider',
      uri,
      range
    );
    lastTitles = (actions ?? []).map((action) => action.title);
    if ((actions ?? []).some(predicate)) {
      return actions ?? [];
    }
    await sleep(50);
  }
  throw new Error(`timed out waiting for code actions. Last actions:\n${lastTitles.join('\n')}`);
}

async function currentClipboardText(): Promise<string> {
  const capturePath = process.env.RIPR_TEST_CLIPBOARD_CAPTURE_PATH;
  if (capturePath) {
    try {
      return await fs.readFile(capturePath, 'utf8');
    } catch (error) {
      if (isNodeError(error) && error.code === 'ENOENT') {
        return '';
      }
      throw error;
    }
  }
  return vscode.env.clipboard.readText();
}

async function writeClipboardText(text: string): Promise<void> {
  await vscode.env.clipboard.writeText(text);
  const capturePath = process.env.RIPR_TEST_CLIPBOARD_CAPTURE_PATH;
  if (capturePath) {
    await fs.writeFile(capturePath, text, 'utf8');
  }
}

function isNodeError(error: unknown): error is NodeJS.ErrnoException {
  return error instanceof Error && 'code' in error;
}

function shouldSkipTrustedTestHost(workspaceTrustMode: string | undefined): boolean {
  return workspaceTrustMode === 'untrusted';
}

function skipUnlessTrustedTestHost(testContext: Mocha.Context): void {
  if (shouldSkipTrustedTestHost(process.env.RIPR_TEST_WORKSPACE_TRUST)) {
    testContext.skip();
  }
}

function assertRepairTargetBlocker(message: string): void {
  assert.ok(
    message.includes('active file or target URI') ||
      message.includes('file URI in the current workspace'),
    message
  );
}

function diagnosticCode(diagnostic: vscode.Diagnostic): string {
  const code = diagnostic.code;
  if (!code) {
    return '';
  }
  if (typeof code === 'string' || typeof code === 'number') {
    return String(code);
  }
  return String(code.value);
}

function hoverMarkdown(hover: vscode.Hover): string {
  return hover.contents
    .map((entry) => {
      if (typeof entry === 'string') {
        return entry;
      }
      if (entry instanceof vscode.MarkdownString) {
        return entry.value;
      }
      return entry.value;
    })
    .join('\n');
}

function assertCommandAction(
  actions: Array<vscode.CodeAction | vscode.Command>,
  title: string,
  command: string,
  commandText?: string
): vscode.Command {
  const action = actions.find((entry) => entry.title === title);
  assert.ok(action, `expected code action ${title}`);
  const actionCommand = commandForAction(action);
  assert.strictEqual(actionCommand?.command, command);
  if (commandText) {
    const firstArg = actionCommand?.arguments?.[0] as { command?: unknown } | undefined;
    if (typeof firstArg?.command !== 'string') {
      assert.fail(`expected ${title} to include a string command payload`);
    }
    const payload = firstArg.command;
    assert.ok(
      payload.includes(commandText),
      `expected ${title} command payload to include ${commandText}, got ${payload}`
    );
  }
  assert.ok(actionCommand, `expected ${title} to carry a command`);
  return actionCommand;
}

function commandForAction(action: vscode.CodeAction | vscode.Command): vscode.Command | undefined {
  const maybeCodeActionCommand = (action as vscode.CodeAction).command;
  if (maybeCodeActionCommand && typeof maybeCodeActionCommand === 'object') {
    return maybeCodeActionCommand;
  }
  const maybeCommand = action as vscode.Command;
  return typeof maybeCommand.command === 'string' ? maybeCommand : undefined;
}
