import * as assert from 'assert';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';
import { RiprClientController, RiprClientRuntime } from '../../src/client';
import type { RiprConfig } from '../../src/config';
import {
  handleWorkspaceFoldersChanged,
  resetLifecycleCoordinatorForTests,
  restartServerForChangedSettings,
  restartServerOnce,
  startServerOnActivationIfAnalyzable,
  startServerOnce,
} from '../../src/extension';
import { compatibleLspEvidence } from './testCompatibility';

const output = { appendLine: () => undefined, show: () => undefined } as unknown as vscode.LogOutputChannel;

function harness(root: string) {
  const config: RiprConfig = {
    enabled: true,
    serverPath: '',
    serverArgs: ['lsp', '--stdio'],
    autoDownload: true,
    serverVersion: '',
    downloadBaseUrl: '',
    baseRef: 'old-base',
    checkMode: undefined,
    includeUnchangedTests: undefined,
    seamDiagnostics: undefined,
    diagnosticProfile: undefined,
    traceServer: 'off',
  };
  const launchedBases: string[] = [];
  const state = {
    config,
    launchedBases,
    resolves: 0,
    stops: 0,
    // Called while the nth client is starting, after it took its settings.
    onClientStart: async (_launch: number): Promise<void> => undefined,
  };
  const runtime: RiprClientRuntime = {
    getConfig: () => ({ ...config }),
    workspaceRootState: () => ({ kind: 'singleRoot', root, roots: [root] }),
    workspaceFolders: () => [],
    showQuickPick: async () => undefined,
    resolveServer: async () => {
      state.resolves += 1;
      return {
        command: '/sentinel/ripr',
        source: 'configured',
        detail: 'sentinel server',
        installationState: 'unmanaged',
        compatibilityResult: compatibleLspEvidence,
      };
    },
    createLanguageClient: (_server, clientOptions) => {
      launchedBases.push(clientOptions.initializationOptions.baseRef);
      const launch = launchedBases.length;
      return {
        onNotification: () => ({ dispose: () => undefined }),
        sendRequest: async () => undefined,
        setTrace: () => undefined,
        start: async () => state.onClientStart(launch),
        stop: async () => { state.stops += 1; },
      };
    },
    createFileSystemWatcher: () => ({ dispose: () => undefined } as unknown as vscode.FileSystemWatcher),
    readFile: async () => undefined,
    runRipr: async () => '',
    writeClipboard: async () => undefined,
    isWorkspaceTrusted: () => true,
    showInformationMessage: async () => undefined,
    showWarningMessage: async () => undefined,
    showErrorMessage: async () => undefined,
  };
  const controller = new RiprClientController({} as unknown as vscode.ExtensionContext, output, runtime);
  return { controller, state };
}

suite('Settings changes and server restarts', () => {
  let root: string;

  setup(() => {
    resetLifecycleCoordinatorForTests();
    root = fs.mkdtempSync(path.join(os.tmpdir(), 'ripr-settings-restart-'));
  });

  teardown(() => {
    fs.rmSync(root, { force: true, recursive: true });
  });

  const folder = (): vscode.WorkspaceFolder => ({ uri: vscode.Uri.file(root), name: 'bare', index: 0 });

  test('a setting changed while a restart is starting the server is used', async () => {
    const { controller, state } = harness(root);
    await startServerOnce(controller);
    let followUp: Promise<void> | undefined;
    state.onClientStart = async (launch) => {
      if (launch === 2) {
        state.config.baseRef = 'origin/main';
        followUp = restartServerForChangedSettings(controller, output);
        // A further change in the same window shares the queued restart.
        void restartServerForChangedSettings(controller, output);
      }
    };
    state.config.baseRef = 'origin/mai';
    await restartServerForChangedSettings(controller, output);
    await followUp;

    assert.deepStrictEqual(state.launchedBases, ['old-base', 'origin/mai', 'origin/main']);
    assert.strictEqual(state.stops, 2);
    assert.strictEqual(controller.isRunning(), true);
  });

  test('turning ripr off while a restart is starting the server stops it', async () => {
    const { controller, state } = harness(root);
    await startServerOnce(controller);
    let followUp: Promise<void> | undefined;
    state.onClientStart = async (launch) => {
      if (launch === 2) {
        state.config.enabled = false;
        followUp = restartServerForChangedSettings(controller, output);
      }
    };
    await restartServerForChangedSettings(controller, output);
    await followUp;

    assert.strictEqual(controller.isRunning(), false, 'ripr.enabled is false, so no server may stay up');
    assert.strictEqual(state.launchedBases.length, 2);
  });

  test('a repeated Restart Server still shares the restart under way', async () => {
    const { controller, state } = harness(root);
    await startServerOnce(controller);
    let repeated: Promise<void> | undefined;
    state.onClientStart = async (launch) => {
      if (launch === 2) {
        repeated = restartServerOnce(controller);
      }
    };
    await restartServerOnce(controller);
    await repeated;

    assert.strictEqual(state.launchedBases.length, 2);
  });

  test('a settings change leaves a window without a project idle', async () => {
    const { controller, state } = harness(root);
    await startServerOnActivationIfAnalyzable(controller, output, [folder()]);
    await restartServerForChangedSettings(controller, output, [folder()]);
    assert.strictEqual(state.resolves, 0, 'no server may be resolved or downloaded');

    // Turning ripr off and on again does not lose the reason it is idle.
    state.config.enabled = false;
    await restartServerForChangedSettings(controller, output, [folder()]);
    state.config.enabled = true;
    await restartServerForChangedSettings(controller, output, [folder()]);
    assert.strictEqual(state.resolves, 0);

    // The user can still start it here, and settings then restart it.
    await restartServerOnce(controller);
    assert.strictEqual(state.launchedBases.length, 1);
    state.config.baseRef = 'origin/main';
    await restartServerForChangedSettings(controller, output, [folder()]);
    assert.deepStrictEqual(state.launchedBases, ['old-base', 'origin/main']);
  });

  test('a settings change starts the server once the idle window has a project', async () => {
    const { controller, state } = harness(root);
    await startServerOnActivationIfAnalyzable(controller, output, [folder()]);
    fs.writeFileSync(path.join(root, 'Cargo.toml'), '# fixture\n');
    await restartServerForChangedSettings(controller, output, [folder()]);
    assert.strictEqual(state.launchedBases.length, 1);
  });

  test('adding a folder without a project leaves an idle window idle', async () => {
    const { controller, state } = harness(root);
    await startServerOnActivationIfAnalyzable(controller, output, [folder()]);
    await handleWorkspaceFoldersChanged(
      controller, { added: [folder()], removed: [] }, output, [folder()]
    );
    assert.strictEqual(state.resolves, 0);

    fs.writeFileSync(path.join(root, 'Cargo.toml'), '# fixture\n');
    await handleWorkspaceFoldersChanged(
      controller, { added: [folder()], removed: [] }, output, [folder()]
    );
    assert.strictEqual(state.launchedBases.length, 1);
  });
});
