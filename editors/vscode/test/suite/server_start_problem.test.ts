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

  test('a missing Windows shim or extensionless path is missing, not a failed server', async function () {
    this.timeout(60_000);
    await withWindowsHost(async (root, shellRuns) => {
      fs.mkdirSync(path.join(root, 'ripr'));
      for (const name of ['no-such-ripr.cmd', 'no-such-ripr', 'ripr']) {
        const missing = windowsPath(root, name);
        const failure = await resolveFailure(missing);
        assert.strictEqual(failure.kind, 'missing_binary', JSON.stringify(failure));
        assert.strictEqual(failure.startProblem, undefined, JSON.stringify(failure));
        assert.ok(failure.detail.includes(`${missing} does not exist`), failure.detail);
        const shown = await startController(missing);
        assert.strictEqual(shown.kind, 'serverUnavailable', name);
        assert.ok(shown.statusReport.includes('ripr server state: ripr_missing'), shown.statusReport);
      }
      assert.strictEqual(shellRuns(), 0, 'a missing path must not reach the shell probe');
    });
  });

  test('a present Windows shim that exits 1 keeps its failed class, also when named without .cmd', async function () {
    this.timeout(60_000);
    await withWindowsHost(async (root, shellRuns) => {
      fs.writeFileSync(path.join(root, 'ripr.CMD'), '@exit /b 1\r\n');
      for (const name of ['ripr.CMD', 'ripr']) {
        const before = shellRuns();
        const failure = await resolveFailure(windowsPath(root, name));
        assert.strictEqual(failure.startProblem, 'exited', JSON.stringify(failure));
        assert.strictEqual(failure.kind, 'other', JSON.stringify(failure));
        if (!useShell()) {
          assert.strictEqual(shellRuns(), before + 1, 'a present path must reach the shell probe');
        }
      }
    });
  });

  test('a broken server on PATH is the headline', async function () {
    this.timeout(60_000);
    const directory = path.dirname(fakeServer(`process.stderr.write('boom', () => process.exit(1));`));
    await withEnvironment({ PATH: `${directory}${path.delimiter}${process.env.PATH ?? ''}` }, async () => {
      const failure = await resolveFailure('');
      assert.strictEqual(failure.message, 'ripr on PATH failed version check.', JSON.stringify(failure));
      assert.strictEqual(failure.startProblem, 'exited', JSON.stringify(failure));
      const shown = await startController('');
      assert.strictEqual(shown.kind, 'serverFailed');
      assert.ok(shown.popup.includes('ripr on PATH failed version check.'), shown.popup);
      assert.ok(shown.output.includes('boom'), shown.output);
    });
  });

  test('a PATH without a ripr file is missing, not a server that is not executable', async function () {
    // Windows resolves the PATH file itself and never sees EACCES here.
    if (process.platform === 'win32') {
      this.skip();
      return;
    }
    this.timeout(25_000);
    const folderNamedRipr = temporaryRoot();
    fs.mkdirSync(path.join(folderNamedRipr, 'ripr'));
    const unreadable = temporaryRoot();
    fs.chmodSync(unreadable, 0o000);
    for (const directory of [folderNamedRipr, unreadable]) {
      await withEnvironment({ PATH: directory }, async () => {
        for (const serverPath of ['', 'ripr']) {
          const failure = await resolveFailure(serverPath);
          assert.strictEqual(failure.kind, 'missing_binary', JSON.stringify(failure));
          assert.strictEqual(failure.startProblem, undefined, JSON.stringify(failure));
        }
        const shown = await startController('');
        assert.strictEqual(shown.kind, 'serverUnavailable');
        assert.ok(shown.statusReport.includes('ripr server state: ripr_missing'), shown.statusReport);
      });
    }
    // Teardown cannot remove a locked folder unless it runs as root.
    fs.chmodSync(unreadable, 0o700);

    // A ripr file that is there still says why it cannot run.
    const present = temporaryRoot();
    const file = path.join(present, 'ripr');
    fs.writeFileSync(file, 'not a program\n', { mode: 0o644 });
    await withEnvironment({ PATH: [folderNamedRipr, present].join(':') }, async () => {
      const failure = await resolveFailure('');
      assert.strictEqual(failure.startProblem, 'not_executable', JSON.stringify(failure));
      assert.strictEqual(failure.message, 'ripr on PATH is not executable.');
    });
    fs.writeFileSync(file, `#!${path.join(present, 'no-interpreter')}\n`);
    fs.chmodSync(file, 0o755);
    await withEnvironment({ PATH: present }, async () => {
      const failure = await resolveFailure('');
      assert.strictEqual(failure.startProblem, 'could_not_start', JSON.stringify(failure));
    });
  });

  /**
   * Run `body` as a Windows host. Elsewhere the platform is stubbed and a fake
   * `powershell.exe` stands in for cmd.exe: it counts its runs and exits 1, as
   * cmd.exe does for a name it cannot find. Real Windows runs the real probe,
   * where the run count stays 0.
   */
  async function withWindowsHost(body: (root: string, shellRuns: () => number) => Promise<void>): Promise<void> {
    const root = temporaryRoot();
    if (process.platform === 'win32') {
      await body(root, () => 0);
      return;
    }
    const tools = temporaryRoot();
    const runs = path.join(tools, 'runs');
    fs.writeFileSync(runs, '');
    fs.writeFileSync(path.join(tools, 'powershell.exe'), `#!/bin/sh\necho run >> '${runs}'\nexit 1\n`, { mode: 0o755 });
    const original = Object.getOwnPropertyDescriptor(process, 'platform');
    await withEnvironment({ PATH: `${tools}:${process.env.PATH ?? ''}`, PATHEXT: '.COM;.EXE;.BAT;.CMD' }, async () => {
      Object.defineProperty(process, 'platform', { value: 'win32' });
      try {
        await body(root, () => fs.readFileSync(runs, 'utf8').split('\n').length - 1);
      } finally {
        if (original) {
          Object.defineProperty(process, 'platform', original);
        }
      }
    });
  }

  /** A fully qualified Windows path; on POSIX a leading `//` reads as a UNC root and still opens. */
  function windowsPath(root: string, name: string): string {
    const file = path.join(root, name);
    return file.startsWith('/') ? `/${file}` : file;
  }

  async function withEnvironment(values: Record<string, string>, body: () => Promise<void>): Promise<void> {
    const saved = Object.keys(values).map((name) => [name, process.env[name]] as const);
    Object.assign(process.env, values);
    try {
      await body();
    } finally {
      for (const [name, value] of saved) {
        if (value === undefined) {
          delete process.env[name];
        } else {
          process.env[name] = value;
        }
      }
    }
  }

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
