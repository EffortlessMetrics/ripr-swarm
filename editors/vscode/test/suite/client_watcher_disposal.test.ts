import * as assert from 'assert';
import * as vscode from 'vscode';
import { RiprClientController, RiprClientRuntime } from '../../src/client';
import { RiprConfig } from '../../src/config';
import { compatibleLspEvidence } from './testCompatibility';

const enabledConfig: RiprConfig = {
  enabled: true,
  serverPath: 'ripr',
  serverArgs: ['lsp', '--stdio'],
  autoDownload: false,
  serverVersion: '',
  downloadBaseUrl: '',
  checkMode: 'draft',
  baseRef: 'origin/main',
  includeUnchangedTests: true,
  seamDiagnostics: true,
  diagnosticProfile: 'actionable',
  traceServer: 'off'
};

function watcherHarness(start: () => Promise<void> = async () => undefined) {
  // One entry per created watcher, counting how often it was disposed.
  const disposals: number[] = [];
  const runtime: RiprClientRuntime = {
    getConfig: () => enabledConfig,
    workspaceRootState: () => ({ kind: 'singleRoot', root: '/workspace', roots: ['/workspace'] }),
    workspaceFolders: () => [],
    showQuickPick: async () => undefined,
    resolveServer: async () => ({
      command: 'ripr',
      source: 'path',
      detail: 'test ripr on PATH',
      installationState: 'unmanaged',
      compatibilityResult: compatibleLspEvidence
    }),
    createLanguageClient: () => ({
      onNotification: () => ({ dispose: () => undefined }),
      sendRequest: async () => undefined,
      setTrace: () => undefined,
      start,
      stop: async () => undefined
    }),
    createFileSystemWatcher: () => {
      const index = disposals.push(0) - 1;
      return { dispose: () => { disposals[index] += 1; } } as unknown as vscode.FileSystemWatcher;
    },
    readFile: async () => undefined,
    runRipr: async () => '',
    writeClipboard: async () => undefined,
    isWorkspaceTrusted: () => true,
    showInformationMessage: async () => undefined,
    showWarningMessage: async () => undefined,
    showErrorMessage: async () => undefined
  };
  const controller = new RiprClientController(
    {} as unknown as vscode.ExtensionContext,
    { appendLine: () => undefined, show: () => undefined } as unknown as vscode.LogOutputChannel,
    runtime
  );
  return { controller, disposals };
}

suite('language client file watcher ownership (#2977)', () => {
  test('restart and stop dispose the watcher of the client they release', async () => {
    const { controller, disposals } = watcherHarness();

    await controller.start();
    assert.deepStrictEqual(disposals, [0], 'a running session keeps its watcher');

    await controller.restart();
    assert.deepStrictEqual(disposals, [1, 0], 'restart releases only the previous watcher');

    await controller.stop();
    assert.deepStrictEqual(disposals, [1, 1]);
  });

  test('a failed handshake disposes its watcher', async () => {
    const { controller, disposals } = watcherHarness(async () => {
      throw new Error('sentinel handshake failure');
    });

    await assert.rejects(controller.start(), /sentinel handshake failure/);

    assert.deepStrictEqual(disposals, [1]);
  });
});
