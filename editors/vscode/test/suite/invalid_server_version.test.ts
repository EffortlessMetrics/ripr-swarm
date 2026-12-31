import * as assert from 'assert';
import * as vscode from 'vscode';
import { RiprClientController, RiprClientRuntime } from '../../src/client';
import type { RiprConfig } from '../../src/config';
import { resolveServer } from '../../src/serverResolver';

function config(serverVersion: string): RiprConfig {
  return {
    enabled: true,
    serverPath: '',
    serverArgs: ['lsp', '--stdio'],
    autoDownload: false,
    serverVersion,
    downloadBaseUrl: '',
    baseRef: '',
    checkMode: undefined,
    includeUnchangedTests: undefined,
    seamDiagnostics: undefined,
    diagnosticProfile: undefined,
    traceServer: 'off',
  };
}

const context = {
  extension: { packageJSON: { version: '0.11.0' } },
} as unknown as vscode.ExtensionContext;

suite('An unusable ripr.server.version', () => {
  for (const version of ['latest', '0.11']) {
    test(`"${version}" leaves the extension usable and says how to fix the setting`, async () => {
      const lines: string[] = [];
      const errors: string[] = [];
      const output = {
        appendLine: (line: string) => { lines.push(line); },
        show: () => undefined,
      } as unknown as vscode.LogOutputChannel;
      const statusBar = {
        show: () => undefined, hide: () => undefined, dispose: () => undefined,
      } as unknown as vscode.StatusBarItem;
      const runtime: RiprClientRuntime = {
        getConfig: () => config(version),
        workspaceRootState: () => ({ kind: 'singleRoot', root: '/workspace', roots: ['/workspace'] }),
        workspaceFolders: () => [],
        showQuickPick: async () => undefined,
        resolveServer,
        createLanguageClient: () => { throw new Error('no server may start'); },
        createFileSystemWatcher: () => ({} as unknown as vscode.FileSystemWatcher),
        readFile: async () => undefined,
        runRipr: async () => '',
        writeClipboard: async () => undefined,
        isWorkspaceTrusted: () => true,
        showInformationMessage: async () => undefined,
        showWarningMessage: async () => undefined,
        showErrorMessage: async (message: string) => { errors.push(message); return undefined; },
      };

      // activate() builds the controller before it registers any command, so a
      // throw here left every ripr command unregistered.
      const controller = new RiprClientController(context, output, runtime, statusBar);
      await controller.start();
      await controller.settleServerMessage();

      assert.strictEqual(errors.length, 1);
      assert.match(errors[0], /ripr\.server\.version is invalid/);
      assert.match(errors[0], /Set ripr\.server\.version to a full version such as 1\.2\.3, or clear it/);

      await controller.diagnoseSetup();
      assert.ok(
        lines.join('\n').includes(`Expected ripr server version: unknown (Invalid ripr server version "${version}"`),
        lines.join('\n')
      );
    });
  }
});
