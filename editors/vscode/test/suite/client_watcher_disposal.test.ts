import * as assert from 'assert';
import * as vscode from 'vscode';
import { CloseAction, LanguageClientOptions, State } from 'vscode-languageclient/node';
import { RiprClientController, RiprClientRuntime, RiprServerStartFailedError } from '../../src/client';
import { CrashRecoveryController } from '../../src/crashRecovery';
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

type FailureMode = 'initializeError' | 'spawnFailure' | 'exitImmediately';

/**
 * Mirrors vscode-languageclient 10.1.2: after a failed start the client is in
 * `StartFailed` and stop() rejects. `exitImmediately` resolves start() anyway.
 */
function watcherHarness(failures: Array<FailureMode | undefined> = []) {
  // One entry per created watcher or client, counting disposals.
  const disposals: number[] = [];
  const listenerDisposals: number[][] = [];
  const warnings: string[] = [];
  const clients: Array<{ state: State; options: LanguageClientOptions }> = [];
  const pendingRetries: Array<() => void> = [];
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
    createLanguageClient: (_serverOptions, options) => {
      const failure = failures[clients.length];
      const listeners: number[] = [];
      listenerDisposals.push(listeners);
      const listener = (): vscode.Disposable => {
        const index = listeners.push(0) - 1;
        return { dispose: () => { listeners[index] += 1; } } as vscode.Disposable;
      };
      const client = { state: State.Stopped, options };
      clients.push(client);
      return {
        get state() {
          return client.state;
        },
        onNotification: listener,
        onDidChangeState: listener,
        sendRequest: async () => undefined,
        setTrace: () => undefined,
        start: async () => {
          client.state = State.Starting;
          if (failure === undefined) {
            client.state = State.Running;
            return;
          }
          if (failure === 'exitImmediately') {
            options.errorHandler?.closed();
          }
          client.state = State.StartFailed;
          if (failure !== 'exitImmediately') {
            throw new Error(`sentinel ${failure}`);
          }
        },
        stop: async () => {
          if (client.state !== State.Running) {
            throw new Error(`Client is not running and can't be stopped. It's current state is: ${client.state}`);
          }
          client.state = State.Stopped;
        }
      };
    },
    createFileSystemWatcher: () => {
      const index = disposals.push(0) - 1;
      return { dispose: () => { disposals[index] += 1; } } as unknown as vscode.FileSystemWatcher;
    },
    readFile: async () => undefined,
    runRipr: async () => '',
    writeClipboard: async () => undefined,
    isWorkspaceTrusted: () => true,
    showInformationMessage: async () => undefined,
    showWarningMessage: async (message: string) => {
      warnings.push(message);
      return undefined;
    },
    showErrorMessage: async () => undefined
  };
  const controller = new RiprClientController(
    {} as unknown as vscode.ExtensionContext,
    { appendLine: () => undefined, show: () => undefined } as unknown as vscode.LogOutputChannel,
    runtime,
    undefined,
    undefined,
    new CrashRecoveryController((callback) => {
      pendingRetries.push(callback);
      return setTimeout(() => undefined, 0);
    })
  );
  return { controller, runtime, disposals, listenerDisposals, warnings, clients, pendingRetries };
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

  for (const [failure, reason] of [
    ['initializeError', /sentinel initializeError/],
    ['spawnFailure', /sentinel spawnFailure/],
    ['exitImmediately', /connection closed during startup/]
  ] as const) {
    test(`a ${failure} releases the client and a later start() works`, async () => {
      const harness = watcherHarness([failure]);
      const { controller, disposals, listenerDisposals, warnings, pendingRetries } = harness;

      await assert.rejects(controller.start(), (error: unknown) =>
        error instanceof RiprServerStartFailedError && reason.test(error.message));
      await controller.settleStartFailureNotification();
      assert.deepStrictEqual(disposals, [1]);
      assert.deepStrictEqual(listenerDisposals, [[1, 1, 1]]);
      assert.strictEqual(warnings.length, 1);
      assert.deepStrictEqual(await controller.stop(), { kind: 'alreadyStopped' });

      await controller.start();
      assert.strictEqual(controller.isRunning(), true);
      assert.deepStrictEqual(disposals, [1, 0]);
      assert.deepStrictEqual(listenerDisposals, [[1, 1, 1], [0, 0, 0]]);

      // The released client's late close must not be charged to the new one.
      const retries = pendingRetries.length;
      assert.strictEqual(
        (harness.clients[0].options.errorHandler?.closed() as { action: CloseAction }).action,
        CloseAction.DoNotRestart
      );
      assert.strictEqual(pendingRetries.length, retries);

      await controller.stop();
      assert.deepStrictEqual(disposals, [1, 1]);
      assert.deepStrictEqual(listenerDisposals, [[1, 1, 1], [1, 1, 1]]);
    });
  }

  test('stop() releases a client that reports StartFailed', async () => {
    const { controller, disposals, listenerDisposals, clients } = watcherHarness();
    await controller.start();
    clients[0].state = State.StartFailed;

    assert.deepStrictEqual(await controller.stop(), { kind: 'stopped' });

    assert.deepStrictEqual(disposals, [1]);
    assert.deepStrictEqual(listenerDisposals, [[1, 1, 1]]);
  });

  test('stop() keeps a client whose stop fails in any other state', async () => {
    const { controller, disposals, clients } = watcherHarness();
    await controller.start();
    clients[0].state = State.Starting;

    await assert.rejects(controller.stop(), /can't be stopped/);

    assert.deepStrictEqual(disposals, [0]);
  });

  test('a client that cannot be created leaves no watcher behind', async () => {
    const { controller, runtime, disposals } = watcherHarness();
    runtime.createLanguageClient = () => {
      throw new Error('sentinel construction failure');
    };

    await assert.rejects(controller.start(), /sentinel construction failure/);

    assert.deepStrictEqual(disposals, [1]);
  });
});
