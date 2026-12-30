import * as cp from 'child_process';
import * as crypto from 'crypto';
import { hasUnsafeShellMetacharacter } from './packetJson.js';

const DEFAULT_PROBE_TIMEOUT_MS = 5000;
// The Windows probe timed out at 10s on a cold runner and failed activation in
// #9526. Where that time goes (PowerShell start, the Add-Type compile, or the
// server itself) is not measured yet; #9631 tracks it. The install probe takes
// the same limit: it is the first launch of a new binary, which the platform's
// malware scan can hold up (#20660).
export const SERVER_START_TIMEOUT_MS = process.platform === 'win32' ? 30_000 : 10_000;
const MAX_MESSAGE_BYTES = 1024 * 1024;
const PROBE_EXIT_CODE_MARKER = '__RIPR_PROBE_EXIT_CODE__';
const PROBE_START_FAILURE_MARKER = '__RIPR_PROBE_ERROR__';
const probeExitCodes = new WeakMap<cp.ChildProcess, number>();
const probeStartFailures = new WeakMap<cp.ChildProcess, string>();

export type RequiredLspCapability =
  | 'textDocumentSync'
  | 'hover'
  | 'codeAction'
  | 'pullDiagnostics'
  | 'executeCommand'
  | 'workspaceFolders'
  | 'positionEncoding';
export type OptionalLspCapability = 'codeActionResolve' | 'workDoneProgress';

export const REQUIRED_SERVER_COMMANDS = [
  'ripr.refresh',
  'ripr.collectContext',
  'ripr.collectEvidenceContext',
  'ripr.collectWorkspaceStatus',
  'ripr.collectRepairPacket',
  'ripr.collectTopLimitation',
  'ripr.collectReceiptStatus'
] as const;

export interface LspCompatibilityEvidence {
  readonly status: 'compatible';
  readonly serverName?: string;
  readonly serverVersion?: string;
  readonly positionEncoding: 'utf-16';
  readonly required: Readonly<Record<RequiredLspCapability, true>>;
  readonly optional: Readonly<Record<OptionalLspCapability, boolean>>;
  readonly processResult: 'clean_exit';
}

export type LspProbeFailureKind =
  | 'spawn_failure'
  | 'framing_failure'
  | 'protocol_failure'
  | 'initialize_error'
  | 'initialize_timeout'
  | 'server_identity_mismatch'
  | 'missing_required_capability'
  | 'position_encoding_mismatch'
  | 'shutdown_failure'
  | 'process_failure';

export interface LspCompatibilityFailure {
  readonly status: 'incompatible';
  readonly kind: LspProbeFailureKind;
  readonly detail: string;
  /** What the server printed to stderr, bounded; absent when it printed nothing. */
  readonly stderr?: string;
}

/** The most server stderr a failed probe keeps for the output channel. */
export const PROBE_STDERR_LIMIT = 2000;

// Time for a server that closed its stdin to exit, so the failure names the
// exit code and keeps its stderr rather than a bare write EPIPE.
const PROBE_STDIN_ERROR_GRACE_MS = 1000;

/**
 * The first `PROBE_STDERR_LIMIT` characters of what the probed server wrote to
 * stderr. The Windows job wrapper's own marker and CLIXML lines share that
 * stream and are dropped.
 */
export function captureProbeStderr(child: cp.ChildProcess): () => string | undefined {
  let captured = '';
  child.stderr?.on('data', (chunk: Buffer) => {
    if (captured.length < PROBE_STDERR_LIMIT * 2) {
      captured += chunk.toString('utf8');
    }
  });
  return () => {
    const text = captured
      .split(/\r?\n/)
      .filter((line) => !/^(__RIPR_PROBE_|#< CLIXML|<Objs )/.test(line))
      .join('\n')
      .trim()
      .slice(0, PROBE_STDERR_LIMIT);
    return text.length > 0 ? text : undefined;
  };
}

export type LspCompatibilityResult = LspCompatibilityEvidence | LspCompatibilityFailure;

interface JsonRpcMessage {
  readonly jsonrpc?: string;
  readonly id?: number | string | null;
  readonly method?: string;
  readonly result?: unknown;
  readonly error?: unknown;
}

interface JsonRpcError {
  readonly code: number;
  readonly message: string;
}

const WINDOWS_PROBE_JOB_WRAPPER = String.raw`
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;

public static class RiprProbeJob {
    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_BASIC_LIMIT_INFORMATION {
        public long PerProcessUserTimeLimit;
        public long PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize;
        public UIntPtr MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass;
        public uint SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct IO_COUNTERS {
        public ulong ReadOperationCount;
        public ulong WriteOperationCount;
        public ulong OtherOperationCount;
        public ulong ReadTransferCount;
        public ulong WriteTransferCount;
        public ulong OtherTransferCount;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
        public IO_COUNTERS IoInfo;
        public UIntPtr ProcessMemoryLimit;
        public UIntPtr JobMemoryLimit;
        public UIntPtr PeakProcessMemoryUsed;
        public UIntPtr PeakJobMemoryUsed;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    private static extern IntPtr CreateJobObject(IntPtr attributes, string name);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetInformationJobObject(
        IntPtr job,
        int informationClass,
        ref JOBOBJECT_EXTENDED_LIMIT_INFORMATION information,
        uint informationLength);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);

    [DllImport("kernel32.dll")]
    private static extern bool CloseHandle(IntPtr handle);

    public static IntPtr CreateAndAssignCurrentProcess() {
        IntPtr job = CreateJobObject(IntPtr.Zero, null);
        if (job == IntPtr.Zero) {
            throw new Win32Exception(Marshal.GetLastWin32Error(), "CreateJobObject failed");
        }
        var information = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
        information.BasicLimitInformation.LimitFlags = 0x00002000;
        if (!SetInformationJobObject(job, 9, ref information, (uint)Marshal.SizeOf(information))) {
            int error = Marshal.GetLastWin32Error();
            CloseHandle(job);
            throw new Win32Exception(error, "SetInformationJobObject failed");
        }
        if (!AssignProcessToJobObject(job, Process.GetCurrentProcess().Handle)) {
            int error = Marshal.GetLastWin32Error();
            CloseHandle(job);
            throw new Win32Exception(error, "AssignProcessToJobObject failed");
        }
        return job;
    }

    public static void Close(IntPtr job) {
        if (job != IntPtr.Zero) {
            CloseHandle(job);
        }
    }

    public static int Run(string command, string arguments, bool useShell) {
        IntPtr job = CreateAndAssignCurrentProcess();
        try {
            var start = new ProcessStartInfo {
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardInput = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true
            };
            if (useShell) {
                start.FileName = Environment.GetEnvironmentVariable("ComSpec") ?? "cmd.exe";
                start.Arguments = "/d /s /c \"\"" + command.Replace("\"", "\"\"") + "\" " + arguments + "\"";
            } else {
                start.FileName = command;
                start.Arguments = arguments;
            }
            string exitNonce = Environment.GetEnvironmentVariable("RIPR_PROBE_EXIT_NONCE") ?? "";
            bool drainOutput = Environment.GetEnvironmentVariable("RIPR_PROBE_DRAIN_OUTPUT") == "1";
            start.EnvironmentVariables.Remove("RIPR_PROBE_EXIT_NONCE");
            start.EnvironmentVariables.Remove("RIPR_PROBE_DRAIN_OUTPUT");
            Process process = null;
            try {
                process = new Process { StartInfo = start };
                if (!process.Start()) {
                    throw new InvalidOperationException("Probe process did not start.");
                }
            } catch (Exception startFailure) {
                if (process != null) {
                    try { process.Dispose(); } catch {}
                }
                // A missing or unstartable target throws here; without a typed
                // marker the wrapper used to exit 0 silently and the resolver
                // misread the candidate as LSP-incompatible (#5891).
                ReportProbeStartFailure(exitNonce, startFailure);
                return 3;
            }
            using (process) {
                var input = StartPump(Console.OpenStandardInput(), process.StandardInput.BaseStream, true);
                var output = StartPump(process.StandardOutput.BaseStream, Console.OpenStandardOutput(), false);
                var error = StartPump(process.StandardError.BaseStream, Console.OpenStandardError(), false);
                process.WaitForExit();
                int exitCode = process.ExitCode;
                if (drainOutput) {
                    // Closing this Job Object also terminates its wrapper.
                    // The caller's deadline stays armed until wrapper close,
                    // including descendants that keep either pipe open.
                    output.Join();
                    error.Join();
                }
                Console.Error.WriteLine("__RIPR_PROBE_EXIT_CODE__" + exitNonce + "=" + exitCode);
                Console.Error.Flush();
                Close(job);
                job = IntPtr.Zero;
                try { process.StandardInput.Close(); } catch {}
                output.Join(1000);
                error.Join(1000);
                return exitCode;
            }
        } finally {
            Close(job);
        }
    }

    private static void ReportProbeStartFailure(string exitNonce, Exception startFailure) {
        string message = startFailure != null && !string.IsNullOrEmpty(startFailure.Message)
            ? startFailure.Message
            : "the probe process did not start";
        Console.Error.WriteLine("__RIPR_PROBE_ERROR__" + exitNonce + "=start_failed: " + message);
        Console.Error.WriteLine("__RIPR_PROBE_EXIT_CODE__" + exitNonce + "=3");
        Console.Error.Flush();
    }

    private static Thread StartPump(System.IO.Stream source, System.IO.Stream destination, bool closeDestination) {
        var thread = new Thread(() => {
            try {
                var buffer = new byte[8192];
                int count;
                while ((count = source.Read(buffer, 0, buffer.Length)) > 0) {
                    destination.Write(buffer, 0, count);
                    destination.Flush();
                }
            } catch (IOException) {
                // The owner closes pipes during bounded process-tree cleanup.
            } catch (ObjectDisposedException) {
                // The owner closes pipes during bounded process-tree cleanup.
            } finally {
                if (closeDestination) {
                    try { destination.Close(); } catch {}
                }
            }
        });
        thread.IsBackground = true;
        thread.Start();
        return thread;
    }
}
'@ | Out-Null

[Environment]::Exit([RiprProbeJob]::Run(
    $env:RIPR_PROBE_COMMAND,
    $env:RIPR_PROBE_ARGUMENTS,
    $env:RIPR_PROBE_USE_SHELL -eq '1'))
`;

export async function probeStandardLspCompatibility(
  command: string,
  useShell = false,
  timeoutMs = DEFAULT_PROBE_TIMEOUT_MS,
  onInitializeCapabilities?: (capabilities: Readonly<Record<string, unknown>>) => void,
  serverArgs: readonly string[] = ['lsp', '--stdio']
): Promise<LspCompatibilityResult> {
  return new Promise((resolve) => {
    let settled = false;
    let phase: 'initialize' | 'shutdown' | 'exit' = 'initialize';
    let evidence: Omit<LspCompatibilityEvidence, 'processResult'> | undefined;
    let stdout: Buffer<ArrayBufferLike> = Buffer.alloc(0);
    const child = spawnProbeProcess(command, serverArgs, useShell);
    const stderrText = captureProbeStderr(child);
    let stdinFailureTimer: NodeJS.Timeout | undefined;

    const finish = (result: LspCompatibilityResult): void => {
      if (settled) {
        return;
      }
      settled = true;
      clearTimeout(timer);
      clearTimeout(stdinFailureTimer);
      terminateProbeProcessTree(child);
      resolve(result);
    };

    const fail = (kind: LspProbeFailureKind, detail: string): void => {
      const stderr = stderrText();
      finish({ status: 'incompatible', kind, detail, ...(stderr ? { stderr } : {}) });
    };

    const timer = setTimeout(() => {
      const kind = phase === 'initialize' ? 'initialize_timeout' : 'shutdown_failure';
      fail(kind, `Timed out after ${timeoutMs}ms during the LSP ${phase} phase.`);
    }, timeoutMs);

    child.once('error', (error) => fail('spawn_failure', error.message));
    // A server that exits at once breaks this pipe before its exit is seen;
    // 'close' then says more than the write error does.
    child.stdin?.once('error', (error) => {
      stdinFailureTimer = setTimeout(
        () => fail('process_failure', `LSP probe stdin failed: ${error.message}`),
        PROBE_STDIN_ERROR_GRACE_MS
      );
    });
    // Classify on 'close', not 'exit': the wrapper's exit-code and
    // start-failure markers ride stderr, and node can deliver 'exit' before
    // the last stderr chunks. 'close' fires only after stdio has drained, so
    // the marker maps below always observe what the wrapper printed (#5891).
    child.once('close', (wrapperCode, signal) => {
      const code = probeProcessExitCode(child, wrapperCode);
      if (settled) {
        return;
      }
      // On win32 a target that cannot start never produces a child 'error'
      // event: the wrapper itself reports the failure through its typed
      // marker, so surface the real cause under the same spawn_failure kind
      // the POSIX error path uses (#5891).
      const startFailure = probeProcessStartFailure(child);
      if (startFailure) {
        fail('spawn_failure', startFailure);
        return;
      }
      if (phase === 'exit' && code === 0 && evidence) {
        finish({ ...evidence, processResult: 'clean_exit' });
        return;
      }
      fail(
        'process_failure',
        `LSP probe process exited during ${phase} with code ${String(code)} and signal ${String(signal)}.`
      );
    });

    child.stdout.on('data', (chunk: Buffer) => {
      if (settled) {
        return;
      }
      stdout = Buffer.concat([stdout, chunk]);
      try {
        stdout = consumeMessages(stdout, onMessage);
      } catch (error) {
        fail('framing_failure', error instanceof Error ? error.message : String(error));
      }
    });

    const onMessage = (message: JsonRpcMessage): void => {
      if (message.jsonrpc !== '2.0') {
        fail('protocol_failure', 'LSP response omitted the required JSON-RPC 2.0 envelope.');
        return;
      }
      if (message.method && message.id !== undefined) {
        writeMessage(child, { jsonrpc: '2.0', id: message.id, result: null });
        return;
      }
      const expectedResponseId = phase === 'initialize' ? 1 : phase === 'shutdown' ? 2 : undefined;
      if (hasResponseMember(message) && message.id !== expectedResponseId) {
        fail('protocol_failure', `LSP response used unexpected id ${String(message.id)} during ${phase}.`);
        return;
      }
      if (phase === 'initialize' && message.id === 1) {
        const response = validateJsonRpcResponse(message);
        if (response.status === 'invalid') {
          fail('protocol_failure', `Initialize response ${response.detail}`);
          return;
        }
        if (response.status === 'error') {
          fail('initialize_error', response.error.message || `Initialize failed with code ${String(response.error.code)}.`);
          return;
        }
        const checked = validateInitializeResult(response.result);
        if (checked.status === 'incompatible') {
          fail(checked.kind, checked.detail);
          return;
        }
        // The editor e2e fixture observes the real server advertisement here,
        // after validation, instead of maintaining a second capability literal.
        if (onInitializeCapabilities && isObject(response.result) && isObject(response.result.capabilities)) {
          try {
            onInitializeCapabilities(response.result.capabilities);
          } catch (error) {
            fail('process_failure', `LSP initialize capability observer failed: ${String(error)}`);
            return;
          }
        }
        evidence = checked;
        phase = 'shutdown';
        writeMessage(child, { jsonrpc: '2.0', method: 'initialized', params: {} });
        writeMessage(child, { jsonrpc: '2.0', id: 2, method: 'shutdown', params: null });
        return;
      }
      if (phase === 'shutdown' && message.id === 2) {
        const response = validateJsonRpcResponse(message);
        if (response.status === 'invalid') {
          fail('protocol_failure', `Shutdown response ${response.detail}`);
          return;
        }
        if (response.status === 'error') {
          fail('shutdown_failure', response.error.message || 'The server rejected shutdown.');
          return;
        }
        if (response.result !== null) {
          fail('protocol_failure', 'Shutdown response result must be null.');
          return;
        }
        phase = 'exit';
        writeMessage(child, { jsonrpc: '2.0', method: 'exit', params: null });
      }
    };

    writeMessage(child, {
      jsonrpc: '2.0',
      id: 1,
      method: 'initialize',
      params: {
        processId: process.pid,
        clientInfo: { name: 'ripr-vscode-compatibility-probe' },
        rootUri: null,
        capabilities: {
          general: { positionEncodings: ['utf-16'] },
          workspace: { configuration: true, workspaceFolders: true },
          textDocument: {
            hover: { contentFormat: ['markdown', 'plaintext'] },
            codeAction: { resolveSupport: { properties: ['edit', 'command'] } },
            diagnostic: {},
            publishDiagnostics: {}
          },
          window: { workDoneProgress: true }
        },
        workspaceFolders: null
      }
    });
  });
}

function consumeMessages(buffer: Buffer, consume: (message: JsonRpcMessage) => void): Buffer {
  let remaining = buffer;
  while (remaining.length > 0) {
    const headerEnd = remaining.indexOf('\r\n\r\n');
    if (headerEnd < 0) {
      if (remaining.length > 8192) {
        throw new Error('LSP response headers exceeded 8192 bytes or were not CRLF framed.');
      }
      return remaining;
    }
    const header = remaining.subarray(0, headerEnd).toString('ascii');
    const lengthMatch = /^content-length:\s*(\d+)\s*$/im.exec(header);
    if (!lengthMatch) {
      throw new Error('LSP response omitted a valid Content-Length header.');
    }
    const length = Number(lengthMatch[1]);
    if (!Number.isSafeInteger(length) || length > MAX_MESSAGE_BYTES) {
      throw new Error(`LSP response declared an invalid Content-Length of ${lengthMatch[1]}.`);
    }
    const bodyStart = headerEnd + 4;
    if (remaining.length < bodyStart + length) {
      return remaining;
    }
    const body = remaining.subarray(bodyStart, bodyStart + length).toString('utf8');
    let parsed: unknown;
    try {
      parsed = JSON.parse(body);
    } catch {
      throw new Error('LSP response body was not valid JSON.');
    }
    if (!isObject(parsed)) {
      throw new Error('LSP response body was not a JSON-RPC object.');
    }
    consume(parsed as JsonRpcMessage);
    remaining = remaining.subarray(bodyStart + length);
  }
  return remaining;
}

function validateInitializeResult(result: unknown): Omit<LspCompatibilityEvidence, 'processResult'> | LspCompatibilityFailure {
  if (!isObject(result) || !isObject(result.capabilities)) {
    return { status: 'incompatible', kind: 'initialize_error', detail: 'Initialize result omitted server capabilities.' };
  }
  const capabilities = result.capabilities;
  const missing: string[] = [];
  const syncFailure = textDocumentSyncAdmissionFailureReason(capabilities.textDocumentSync);
  if (syncFailure) missing.push(`textDocumentSync (${syncFailure})`);
  if (!providerEnabled(capabilities.hoverProvider)) missing.push('hoverProvider');
  if (!providerEnabled(capabilities.codeActionProvider)) missing.push('codeActionProvider');
  if (!providerEnabled(capabilities.diagnosticProvider)) missing.push('diagnosticProvider');
  const executeCommand = isObject(capabilities.executeCommandProvider)
    ? capabilities.executeCommandProvider
    : undefined;
  const commands = Array.isArray(executeCommand?.commands)
    ? executeCommand.commands.filter((command): command is string => typeof command === 'string')
    : [];
  const missingCommands = REQUIRED_SERVER_COMMANDS.filter((command) => !commands.includes(command));
  if (missingCommands.length > 0) missing.push(`executeCommandProvider.commands (${missingCommands.join(', ')})`);
  const workspace = isObject(capabilities.workspace) ? capabilities.workspace : undefined;
  const workspaceFolders = workspace && isObject(workspace.workspaceFolders) ? workspace.workspaceFolders : undefined;
  if (workspaceFolders?.supported !== true) missing.push('workspace.workspaceFolders.supported');
  if (missing.length > 0) {
    return {
      status: 'incompatible',
      kind: 'missing_required_capability',
      detail: `Initialize result omitted required capabilities: ${missing.join(', ')}.`
    };
  }
  const positionEncoding = capabilities.positionEncoding ?? 'utf-16';
  if (positionEncoding !== 'utf-16') {
    return {
      status: 'incompatible',
      kind: 'position_encoding_mismatch',
      detail: `Server selected ${String(positionEncoding)}; the extension requires utf-16.`
    };
  }
  const serverInfo = isObject(result.serverInfo) ? result.serverInfo : undefined;
  if (serverInfo?.name !== 'ripr' || typeof serverInfo.version !== 'string' || serverInfo.version.length === 0) {
    return {
      status: 'incompatible',
      kind: 'server_identity_mismatch',
      detail: 'Initialize result did not identify a versioned ripr server.'
    };
  }
  const codeAction = capabilities.codeActionProvider;
  return {
    status: 'compatible',
    serverName: serverInfo.name,
    serverVersion: serverInfo.version,
    positionEncoding: 'utf-16',
    required: {
      textDocumentSync: true,
      hover: true,
      codeAction: true,
      pullDiagnostics: true,
      executeCommand: true,
      workspaceFolders: true,
      positionEncoding: true
    },
    optional: {
      codeActionResolve: isObject(codeAction) && codeAction.resolveProvider === true,
      workDoneProgress:
        (isObject(capabilities.hoverProvider) && capabilities.hoverProvider.workDoneProgress === true) ||
        (isObject(codeAction) && codeAction.workDoneProgress === true)
    }
  };
}

export function textDocumentSyncAdmissionFailureReason(value: unknown): string | undefined {
  if (value === 1) {
    return undefined;
  }
  if (value === 2) {
    return 'incremental sync requires options advertising openClose and save';
  }
  if (!isObject(value)) {
    return 'requires full or incremental change notifications';
  }
  if (value.openClose !== true) {
    return 'openClose must be true';
  }
  if (value.change !== 1 && value.change !== 2) {
    return 'requires full or incremental change notifications';
  }
  if (value.willSave === true) {
    return 'willSave is unsupported';
  }
  if (value.willSaveWaitUntil === true) {
    return 'willSaveWaitUntil is unsupported';
  }
  // `save: { includeText: false }` keeps didSave opted in without the client
  // resending the whole document; the server compares its retained buffer.
  // Only an explicit `save: false` (or an omitted save) stays unsupported,
  // because saved content is what ripr analyzes.
  if (value.save !== true && !isObject(value.save)) {
    return 'save must be enabled';
  }
  if (isObject(value.save) && value.save.includeText === true) {
    return 'save.includeText is unsupported';
  }
  return undefined;
}

type CheckedJsonRpcResponse =
  | { readonly status: 'result'; readonly result: unknown }
  | { readonly status: 'error'; readonly error: JsonRpcError }
  | { readonly status: 'invalid'; readonly detail: string };

function validateJsonRpcResponse(message: JsonRpcMessage): CheckedJsonRpcResponse {
  if (message.method !== undefined) {
    return { status: 'invalid', detail: 'must not include a method member.' };
  }
  const hasResult = Object.prototype.hasOwnProperty.call(message, 'result');
  const hasError = Object.prototype.hasOwnProperty.call(message, 'error');
  if (hasResult === hasError) {
    return { status: 'invalid', detail: 'must include exactly one of result or error.' };
  }
  if (hasResult) {
    return { status: 'result', result: message.result };
  }
  if (!isObject(message.error) || !Number.isInteger(message.error.code) || typeof message.error.message !== 'string') {
    return { status: 'invalid', detail: 'included a malformed error object.' };
  }
  return {
    status: 'error',
    error: { code: message.error.code as number, message: message.error.message }
  };
}

function hasResponseMember(message: JsonRpcMessage): boolean {
  return (
    Object.prototype.hasOwnProperty.call(message, 'result') ||
    Object.prototype.hasOwnProperty.call(message, 'error')
  );
}

function providerEnabled(value: unknown): boolean {
  return value === true || isObject(value);
}

function writeMessage(child: cp.ChildProcess, message: object): void {
  const body = Buffer.from(JSON.stringify(message), 'utf8');
  child.stdin?.write(`Content-Length: ${body.length}\r\n\r\n`);
  child.stdin?.write(body);
}

export function terminateProbeProcessTree(child: cp.ChildProcess): void {
  child.stdin?.destroy();
  if (child.pid && process.platform === 'win32') {
    // The wrapper's kill-on-close Job Object already owns descendants after
    // wrapper exit. Address taskkill only to a still-current wrapper PID;
    // using an exited PID would introduce a replacement-process deletion race.
    if (child.exitCode === null && child.signalCode === null) {
      cp.spawnSync('taskkill', ['/pid', String(child.pid), '/T', '/F'], {
        stdio: 'ignore',
        windowsHide: true
      });
    }
    return;
  }
  if (child.pid) {
    try {
      process.kill(-child.pid, 'SIGKILL');
      return;
    } catch {
      // Fall through when the process exited between the currentness check and termination.
    }
  }
  child.kill('SIGKILL');
}

function windowsDoubleQuoted(argument: string): string {
  // Native Windows argv uses a backslash to escape an embedded quote.
  return '"' + argument.replace(/(\\*)"/g, '$1$1\\"').replace(/(\\+)$/, '$1$1') + '"';
}

function windowsCmdDoubleQuoted(argument: string): string {
  // cmd.exe instead doubles embedded quotes; a backslash-quote pair closes its
  // quoted span and exposes following metacharacters as command syntax.
  return '"' + argument.replace(/(\\*)"/g, '$1$1""').replace(/(\\+)$/, '$1$1') + '"';
}

/** Preserve configured argument boundaries in the shell probe and client launch. */
export function windowsShellArguments(args: readonly string[]): string[] {
  return args.map(argument => {
    const needsQuoting = argument.length === 0
      || /\s/.test(argument)
      || hasUnsafeShellMetacharacter(argument, true)
      || /[<>]/.test(argument);
    return needsQuoting ? windowsCmdDoubleQuoted(argument) : argument;
  });
}

// ProcessStartInfo.Arguments uses native Windows argv quoting when no shell
// participates. Preserve every token, including empty strings and a trailing
// backslash before the closing quote. Shell command strings keep their
// separate existing path and are never encoded with this rule.
export function windowsNativeArguments(args: readonly string[]): string {
  return args.map(windowsDoubleQuoted).join(' ');
}

export function spawnProbeProcess(
  command: string,
  args: readonly string[],
  useShell: boolean,
  context: Pick<cp.SpawnOptionsWithoutStdio, 'cwd' | 'env'> & {
    // A caller requesting full output must retain its deadline until close.
    drainOutput?: boolean;
  } = {}
): cp.ChildProcessWithoutNullStreams {
  if (process.platform === 'win32') {
    const encodedWrapper = Buffer.from(WINDOWS_PROBE_JOB_WRAPPER, 'utf16le').toString('base64');
    const exitNonce = crypto.randomBytes(16).toString('hex');
    const child = cp.spawn(
      'powershell.exe',
      [
        '-NoProfile',
        '-NonInteractive',
        '-InputFormat',
        'Text',
        '-OutputFormat',
        'Text',
        '-ExecutionPolicy',
        'Bypass',
        '-EncodedCommand',
        encodedWrapper
      ],
      {
        cwd: context.cwd,
        shell: false,
        windowsHide: true,
        stdio: ['pipe', 'pipe', 'pipe'],
        env: {
          ...(context.env ?? process.env),
          RIPR_PROBE_COMMAND: command,
          RIPR_PROBE_ARGUMENTS: useShell ? windowsShellArguments(args).join(' ') : windowsNativeArguments(args),
          RIPR_PROBE_EXIT_NONCE: exitNonce,
          RIPR_PROBE_DRAIN_OUTPUT: context.drainOutput ? '1' : '0',
          RIPR_PROBE_USE_SHELL: useShell ? '1' : '0'
        }
      }
    );
    let stderr = '';
    child.stderr.on('data', (chunk: Buffer) => {
      stderr += chunk.toString('utf8');
      const match = new RegExp(`${PROBE_EXIT_CODE_MARKER}${exitNonce}=(-?\\d+)`).exec(stderr);
      if (match) {
        probeExitCodes.set(child, Number(match[1]));
      }
      const failure = new RegExp(`${PROBE_START_FAILURE_MARKER}${exitNonce}=start_failed: (.*)`).exec(stderr);
      if (failure) {
        probeStartFailures.set(child, failure[1].trim());
      }
      if (stderr.length > 4096) {
        stderr = stderr.slice(-4096);
      }
    });
    return child;
  }
  return cp.spawn(command, args, {
    cwd: context.cwd,
    env: context.env,
    shell: useShell,
    detached: true,
    stdio: ['pipe', 'pipe', 'pipe']
  });
}

export function probeProcessExitCode(child: cp.ChildProcess, wrapperCode: number | null): number | null {
  return probeExitCodes.get(child) ?? wrapperCode;
}

/**
 * The exit code the Windows wrapper itself reported through its exit-code
 * marker, or undefined when no marker was seen. On win32 a completed probe
 * run always prints the marker, so a wrapper exit of 0 with no marker means
 * the probe never ran to completion and its code is untrustworthy (#5891).
 */
export function probeWrapperReportedExitCode(child: cp.ChildProcess): number | undefined {
  return probeExitCodes.get(child);
}

/**
 * The start-failure cause the Windows wrapper reported for this probe, if
 * any. On win32 a missing or unstartable target throws inside the wrapper
 * before any child process exists, so this typed marker is the only channel
 * that names the real cause (#5891).
 */
export function probeProcessStartFailure(child: cp.ChildProcess): string | undefined {
  return probeStartFailures.get(child);
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

// Shared bounded command owner. Fixture entrypoints retain their existing aliases.
const MAX_PRODUCER_OUTPUT_BYTES = 16 * 1024 * 1024;

export interface FixtureProducerOptions {
  cwd: string;
  env: NodeJS.ProcessEnv;
  timeoutMs: number;
  signal?: AbortSignal;
  onProgress?: (message: string) => void;
  maxOutputBytes?: number;
  progressIntervalMs?: number;
}

export class FixtureProducerError extends Error {
  readonly kind: string;
  readonly stdout: string;
  readonly stderr: string;
  readonly status: number | null;
  readonly signal: NodeJS.Signals | null;

  constructor(kind: string, message: string, stdout = '', stderr = '',
    status: number | null = null, signal: NodeJS.Signals | null = null) {
    super(message);
    this.name = 'FixtureProducerError';
    this.kind = kind;
    this.stdout = stdout;
    this.stderr = stderr;
    this.status = status;
    this.signal = signal;
  }
}

// Keep the deadline active until pipes close: an exited primary can leave a
// descendant holding stdout. The existing process owner contains both platforms.
export async function runFixtureProducer(
  command: string, args: readonly string[], options: FixtureProducerOptions
): Promise<string> {
  const maxBytes = options.maxOutputBytes ?? MAX_PRODUCER_OUTPUT_BYTES;
  const progressMs = options.progressIntervalMs ?? 15_000;
  for (const [name, value] of [['timeoutMs', options.timeoutMs], ['maxOutputBytes', maxBytes],
    ['progressIntervalMs', progressMs]] as const) {
    if (!Number.isSafeInteger(value) || value <= 0 || value > 2_147_483_647) {
      throw new Error(`fixture producer ${name} must be a positive bounded integer`);
    }
  }
  if (options.signal?.aborted) {
    throw new FixtureProducerError('cancelled', `fixture producer cancelled: ${String(options.signal.reason)}`);
  }
  return new Promise<string>((resolve, reject) => {
    const started = Date.now();
    const stdout: Buffer[] = [], stderr: Buffer[] = [];
    let retainedBytes = 0;
    let failure: { kind: string; message: string } | undefined;
    let child: ReturnType<typeof spawnProbeProcess>;
    try {
      child = spawnProbeProcess(command, args, false, {
        cwd: options.cwd, env: options.env, drainOutput: true
      });
    } catch (error) {
      reject(new FixtureProducerError('spawn_failure', `fixture producer could not start: ${String(error)}`));
      return;
    }
    const stop = (kind: string, message: string): void => {
      if (!failure) {
        failure = { kind, message };
        terminateProbeProcessTree(child);
      }
    };
    const onAbort = (): void => stop('cancelled', `fixture producer cancelled: ${String(options.signal?.reason)}`);
    const progress = (): void => {
      try {
        options.onProgress?.(`fixture producer running (${Math.floor((Date.now() - started) / 1000)}s; deadline ${options.timeoutMs}ms)`);
      } catch (error) {
        stop('progress_failure', `fixture producer progress failed: ${String(error)}`);
      }
    };
    const timer = setTimeout(() => stop('timeout', `fixture producer timed out after ${options.timeoutMs}ms`), options.timeoutMs);
    const heartbeat = setInterval(progress, progressMs);
    options.signal?.addEventListener('abort', onAbort, { once: true });
    const collect = (destination: Buffer[], chunk: Buffer): void => {
      const available = maxBytes - retainedBytes;
      const count = Math.min(available, chunk.length);
      if (count > 0) {
        destination.push(chunk.subarray(0, count));
        retainedBytes += count;
      }
      if (count < chunk.length) {
        stop('output_limit', `fixture producer output exceeded ${maxBytes} bytes`);
      }
    };
    child.stdout.on('data', (chunk: Buffer) => collect(stdout, chunk));
    child.stderr.on('data', (chunk: Buffer) => collect(stderr, chunk));
    child.once('error', error => stop('spawn_failure', `fixture producer could not start: ${error.message}`));
    child.stdin.on('error', error => stop('process_failure', `fixture producer stdin failed: ${error.message}`));
    child.once('close', (wrapperCode, signal) => {
      clearTimeout(timer);
      clearInterval(heartbeat);
      options.signal?.removeEventListener('abort', onAbort);
      const code = probeProcessExitCode(child, wrapperCode);
      const startFailure = probeProcessStartFailure(child);
      if (!failure && startFailure) {
        failure = { kind: 'spawn_failure', message: `fixture producer could not start: ${startFailure}` };
      }
      if (!failure && process.platform === 'win32' && probeWrapperReportedExitCode(child) === undefined) {
        failure = { kind: 'process_failure', message: 'fixture producer wrapper did not report the native exit code' };
      }
      if (!failure && code !== 0) {
        failure = { kind: 'process_failure', message: `fixture producer exited with status=${code}; signal=${signal}` };
      }
      terminateProbeProcessTree(child);
      const out = Buffer.concat(stdout).toString('utf8');
      if (failure) {
        reject(new FixtureProducerError(failure.kind, failure.message, out,
          Buffer.concat(stderr).toString('utf8'), code, signal));
      } else {
        resolve(out);
      }
    });
    child.stdin.end();
    progress();
  });
}
