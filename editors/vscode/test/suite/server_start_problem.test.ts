import * as assert from 'assert';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';
import { RiprClientController, RiprClientRuntime } from '../../src/client';
import { RiprConfig } from '../../src/config';
import { PROBE_STDERR_LIMIT } from '../../src/lspCompatibility';
import { probeServerVersion, resolveServer, ResolveFailure } from '../../src/serverResolver';
import { RiprStatusKind, statusText } from '../../src/statusRender';

// A configured server that exists but cannot serve must not read as missing,
// and must say why. Each case runs the real resolver against a fake server.
suite('Server that is present but cannot serve', () => {
  const roots: string[] = [];

  teardown(() => {
    for (const root of roots.splice(0)) {
      fs.rmSync(root, { recursive: true, force: true });
    }
  });

  test('an older server that fails lsp names both versions and keeps its stderr', async function () {
    this.timeout(25_000);
    const command = fakeServer(
      `if (process.argv.includes('--version')) { console.log('ripr 0.2.0'); process.exit(0); }
process.stderr.write('unrecognized subcommand lsp ' + 'x'.repeat(5000), () => process.exit(2));`
    );
    const failure = await resolveFailure(command);
    assert.strictEqual(failure.startProblem, 'exited', JSON.stringify(failure));
    assert.ok(failure.message.includes('exited before it could serve the editor'), failure.message);
    assert.ok(
      failure.message.includes('It reports ripr 0.2.0, but this extension expects ripr 0.10.0.'),
      failure.message
    );
    assert.ok(failure.detail.includes('with code 2'), failure.detail);
    assert.ok(failure.serverStderr?.startsWith('unrecognized subcommand lsp'), failure.serverStderr);
    assert.strictEqual(failure.serverStderr?.length, PROBE_STDERR_LIMIT);

    const shown = await startController(command);
    assert.strictEqual(shown.kind, 'serverFailed');
    assert.strictEqual(statusText(shown.kind), '$(warning) ripr: server failed');
    assert.ok(shown.popup.includes('this extension expects ripr 0.10.0'), shown.popup);
    assert.ok(shown.output.includes('unrecognized subcommand lsp'), shown.output);
    assert.ok(shown.statusReport.includes('ripr server state: ripr_unusable'), shown.statusReport);
    assert.ok(!shown.statusReport.includes('ripr_missing'), shown.statusReport);
  });

  test('a program that is not ripr is named as such', async function () {
    this.timeout(25_000);
    const command = fakeServer(`console.log('hello garbage'); process.exit(0);`);
    const failure = await resolveFailure(command);
    assert.strictEqual(failure.startProblem, 'not_ripr', JSON.stringify(failure));
    assert.ok(failure.message.includes('is not a ripr language server'), failure.message);
    assert.ok(!failure.message.includes('expects ripr'), failure.message);
  });

  test('a server that fails --version or never answers it keeps its class', async function () {
    this.timeout(25_000);
    const exits = fakeServer(`process.stderr.write('boom', () => process.exit(1));`);
    const failure = await resolveFailure(exits);
    assert.strictEqual(failure.startProblem, 'exited', JSON.stringify(failure));
    assert.strictEqual(failure.serverStderr, 'boom', JSON.stringify(failure));

    const hangs = fakeServer(`setInterval(() => {}, 1000);`);
    const result = await probeServerVersion(hangs, 'configured ripr.server.path fixture', useShell(), 1000);
    assert.ok('message' in result, JSON.stringify(result));
    assert.strictEqual(result.startProblem, 'timed_out', JSON.stringify(result));
  });

  test('a file that cannot be executed is not reported as missing', async function () {
    // POSIX permission bits and shebang lines; Windows has neither.
    if (process.platform === 'win32') {
      this.skip();
      return;
    }
    this.timeout(25_000);
    const root = temporaryRoot();
    const notExecutable = path.join(root, 'noexec');
    fs.writeFileSync(notExecutable, 'not a program\n', { mode: 0o644 });
    const failure = await resolveFailure(notExecutable);
    assert.strictEqual(failure.startProblem, 'not_executable', JSON.stringify(failure));
    assert.ok(failure.message.includes('is not executable'), failure.message);

    const badInterpreter = path.join(root, 'ripr');
    fs.writeFileSync(badInterpreter, `#!${path.join(root, 'no-interpreter')}\n`, { mode: 0o755 });
    const orphan = await resolveFailure(badInterpreter);
    assert.strictEqual(orphan.kind, 'other', JSON.stringify(orphan));
    assert.strictEqual(orphan.startProblem, 'could_not_start', JSON.stringify(orphan));
  });

  test('a path that does not exist still reads as a missing server', async function () {
    this.timeout(25_000);
    const missing = path.join(temporaryRoot(), 'no-such-ripr.exe');
    const failure = await resolveFailure(missing);
    assert.strictEqual(failure.startProblem, undefined, JSON.stringify(failure));
    const shown = await startController(missing);
    assert.strictEqual(shown.kind, 'serverUnavailable');
    assert.ok(shown.statusReport.includes('ripr server state: ripr_missing'), shown.statusReport);
  });

  function temporaryRoot(): string {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'ripr-start-problem-'));
    roots.push(root);
    return root;
  }

  function fakeServer(source: string): string {
    const root = temporaryRoot();
    const script = path.join(root, 'server.js');
    fs.writeFileSync(script, source);
    if (process.platform === 'win32') {
      const command = path.join(root, 'ripr.cmd');
      fs.writeFileSync(command, `@echo off\r\n"${process.execPath}" "${script}" %*\r\nexit /b %errorlevel%\r\n`);
      return command;
    }
    const command = path.join(root, 'ripr');
    fs.writeFileSync(command, `#!/bin/sh\nexec "${process.execPath}" "${script}" "$@"\n`, { mode: 0o755 });
    return command;
  }

  async function resolveFailure(serverPath: string): Promise<ResolveFailure> {
    const result = await resolveServer(context(), config(serverPath), {
      appendLine: () => undefined
    } as unknown as vscode.OutputChannel);
    assert.ok('message' in result, JSON.stringify(result));
    return result;
  }

  async function startController(serverPath: string) {
    const lines: string[] = [];
    let popup = '';
    const runtime: RiprClientRuntime = {
      getConfig: () => config(serverPath),
      workspaceRootState: () => ({ kind: 'singleRoot', root: '/workspace', roots: ['/workspace'] }),
      workspaceFolders: () => [],
      showQuickPick: async () => undefined,
      resolveServer,
      createLanguageClient: () => {
        throw new Error('an unusable server must not be launched');
      },
      createFileSystemWatcher: () => ({} as unknown as vscode.FileSystemWatcher),
      readFile: async () => undefined,
      runRipr: async () => '',
      writeClipboard: async () => undefined,
      isWorkspaceTrusted: () => true,
      showInformationMessage: async () => undefined,
      showWarningMessage: async () => undefined,
      showErrorMessage: async (message: string) => {
        popup = message;
        return undefined;
      }
    };
    const output = {
      appendLine: (line: string) => lines.push(line),
      info: (line: string) => lines.push(line),
      show: () => undefined
    } as unknown as vscode.LogOutputChannel;
    const controller = new RiprClientController(context(), output, runtime);
    await controller.start();
    await controller.settleServerMessage();
    const kind = (controller as unknown as { status: { kind: RiprStatusKind } }).status.kind;
    const beforeReport = lines.length;
    await controller.showStatus();
    return {
      kind,
      popup,
      output: lines.slice(0, beforeReport).join('\n'),
      statusReport: lines.slice(beforeReport).join('\n')
    };
  }
});

function useShell(): boolean {
  return process.platform === 'win32';
}

function context(): vscode.ExtensionContext {
  return {
    extensionUri: vscode.Uri.file(path.join(os.tmpdir(), 'ripr-no-extension')),
    globalStorageUri: vscode.Uri.file(path.join(os.tmpdir(), 'ripr-no-storage')),
    extension: { packageJSON: { version: '0.10.0' } }
  } as unknown as vscode.ExtensionContext;
}

function config(serverPath: string): RiprConfig {
  return {
    enabled: true,
    serverPath,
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
}
