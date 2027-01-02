//
// What one server reports about its analysis and settings belongs to that
// server: the one an automatic restart puts in its place starts clean (#23472).
//

import * as assert from 'assert';
import * as vscode from 'vscode';
import { LanguageClientOptions, State } from 'vscode-languageclient/node';
import { RiprClientController, RiprClientRuntime } from '../../src/client';
import { RiprConfig } from '../../src/config';
import { CrashRecoveryController } from '../../src/crashRecovery';
import { compatibleLspEvidence } from './testCompatibility';

const enabledConfig: RiprConfig = {
  enabled: true,
  serverPath: '',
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

const REFRESH_BUSY = 'ripr refresh queued: analysis is in progress.';

interface Server {
  state: State;
  options: LanguageClientOptions;
  handlers: Map<string, (params: unknown) => void>;
}

function sessions() {
  const servers: Server[] = [];
  const retries: Array<() => void> = [];
  const messages: string[] = [];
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
      const server: Server = { state: State.Stopped, options, handlers: new Map() };
      servers.push(server);
      return {
        get state() {
          return server.state;
        },
        // A disposed registration still delivers here: the message was already
        // on its way.
        onNotification: (method, handler) => {
          server.handlers.set(method, handler);
          return { dispose: () => undefined } as vscode.Disposable;
        },
        sendRequest: async () => undefined,
        setTrace: () => undefined,
        start: async () => {
          server.state = State.Running;
        },
        stop: async () => {
          server.state = State.Stopped;
        }
      };
    },
    createFileSystemWatcher: () => ({ dispose: () => undefined } as unknown as vscode.FileSystemWatcher),
    readFile: async () => undefined,
    runRipr: async () => '',
    writeClipboard: async () => undefined,
    isWorkspaceTrusted: () => true,
    showInformationMessage: async (message: string) => {
      messages.push(message);
      return undefined;
    },
    showWarningMessage: async () => undefined,
    showErrorMessage: async () => undefined
  };
  const controller = new RiprClientController(
    {} as unknown as vscode.ExtensionContext,
    { appendLine: () => undefined, show: () => undefined } as unknown as vscode.LogOutputChannel,
    runtime,
    undefined,
    undefined,
    new CrashRecoveryController((callback) => {
      retries.push(callback);
      return setTimeout(() => undefined, 0);
    })
  );
  return {
    controller,
    servers,
    messages,
    summary: () => (controller as unknown as { status: { summary: string } }).status.summary,
    send: (server: number, state: string, extra: object = {}) =>
      servers[server].handlers.get('ripr/analysisStatus')?.({
        schema_version: '0.1', kind: 'analysis_status', state, ...extra
      }),
    log: (server: number, message: string) =>
      servers[server].handlers.get('window/logMessage')?.({ type: 3, message }),
    crash: () => {
      const server = servers[servers.length - 1];
      server.options.errorHandler?.closed();
      server.state = State.Stopped;
    },
    restartAfterCrash: async () => {
      const started = servers.length;
      const retry = retries.shift();
      assert.ok(retry, 'the crash must schedule a restart');
      retry();
      for (let turn = 0; turn < 50 && !(servers.length > started && controller.isRunning()); turn += 1) {
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
      await new Promise((resolve) => setTimeout(resolve, 10));
      assert.strictEqual(servers.length, started + 1, 'the restart must create one new client');
    }
  };
}

const REJECTED = {
  input_authority: {
    configuration_pull: { state: 'failed', failure: { kind: 'config_pull_invalid', message: 'sentinel setting' } }
  }
};

suite('Server status across an automatic restart (#23472)', () => {
  test('a restarted server is not read as still analysing', async () => {
    const s = sessions();
    await s.controller.start();
    s.send(0, 'running');
    await s.controller.refreshDiagnostics();
    assert.deepStrictEqual(s.messages, [REFRESH_BUSY], 'control: the first server is busy');

    s.crash();
    await s.restartAfterCrash();
    await s.controller.refreshDiagnostics();
    assert.deepStrictEqual(s.messages, [REFRESH_BUSY], 'the new server has reported nothing yet');

    s.send(1, 'running');
    await s.controller.refreshDiagnostics();
    assert.deepStrictEqual(s.messages, [REFRESH_BUSY, REFRESH_BUSY]);
    await s.controller.stop();
  });

  test('a restarted server does not inherit the rejected settings', async () => {
    const s = sessions();
    await s.controller.start();
    s.send(0, 'queued', REJECTED);
    assert.match(s.summary(), /rejected your latest settings/);

    s.crash();
    await s.restartAfterCrash();
    assert.strictEqual(s.summary(), 'ripr saved-workspace analysis is queued.');

    s.send(1, 'queued', REJECTED);
    assert.match(s.summary(), /rejected your latest settings/, 'its own rejection still shows');
    await s.controller.stop();
  });

  test('a late message of the replaced server changes nothing', async () => {
    const s = sessions();
    await s.controller.start();
    s.crash();
    await s.restartAfterCrash();
    const before = s.summary();

    s.send(0, 'running');
    s.send(0, 'queued', REJECTED);
    s.log(0, 'ripr analysis refresh failed: sentinel');
    assert.strictEqual(s.summary(), before);

    s.log(1, 'ripr analysis refresh failed: sentinel');
    assert.notStrictEqual(s.summary(), before, 'control: the same log line of the live server is read');
    await s.controller.stop();
  });
});
