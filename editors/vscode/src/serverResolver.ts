import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';
import { RiprConfig } from './config';
import { cachedServerInstallation, downloadServer } from './downloader';
import { knownExtensionVersion } from './extensionVersion';
import { hasUnsafeShellMetacharacter } from './packetJson';
import {
  parseDistributionDescriptor,
  resolveDistributionRequest,
  ResolvedDistributionRequest
} from './distributionDescriptor';
import {
  combineActiveManagedServerIdentity,
  ManagedServerInstallation,
  validateManagedServerVersion
} from './managedServerInstall';
import { currentRiprPlatform, RiprPlatform } from './platform';
import {
  LspCompatibilityEvidence,
  LspCompatibilityFailure,
  probeProcessExitCode,
  probeProcessStartFailure,
  probeStandardLspCompatibility,
  probeWrapperReportedExitCode,
  spawnProbeProcess,
  terminateProbeProcessTree,
  windowsShellArguments
} from './lspCompatibility';

// The Windows probe timed out at 10s on a cold runner and failed activation in
// #9526. Where that time goes (PowerShell start, the Add-Type compile, or the
// server itself) is not measured yet; #9631 tracks it.
const START_TIMEOUT_MS = process.platform === 'win32' ? 30_000 : 10_000;

/**
 * Guidance for a failed configured-path candidate. The generic remedy tells
 * the user to set ripr.server.path, which is circular exactly when that
 * setting is already present but its target does not resolve (#5891).
 */
const CONFIGURED_PATH_REMEDY =
  'Fix or clear ripr.server.path so it points at an existing ripr server executable.';

const OLD_CONFIGURED_SERVER_REMEDY =
  'Update that binary with cargo install ripr --locked, or clear ripr.server.path.';

const OLD_PINNED_SERVER_REMEDY =
  'Clear ripr.server.version to use the server that matches the extension.';

function oldPathServerRemedy(autoDownload: boolean): string {
  const update = 'Update it with cargo install ripr --locked';
  return autoDownload ? `${update}.` : `${update}, or enable ripr.server.autoDownload.`;
}

/**
 * Why a non-empty `ripr.server.downloadBaseUrl` cannot serve a download, or
 * undefined when it can. The downloader appends the manifest file name to
 * this value, so it must be the https address of the folder holding the
 * release files. Checking it here names the setting and the mistake instead
 * of surfacing "Invalid URL" or a non-HTTPS refusal for a composed manifest
 * URL, with advice to set the very setting that is wrong (#15163).
 */
export function downloadBaseUrlProblem(value: string): string | undefined {
  const base = value.trim();
  if (base.length === 0) {
    return undefined;
  }
  let parsed: URL;
  try {
    parsed = new URL(base);
  } catch {
    return 'is not a full URL; it needs to start with https://';
  }
  if (parsed.protocol !== 'https:') {
    return `uses ${parsed.protocol.replace(/:$/, '')}; only https:// downloads are allowed`;
  }
  // A bare trailing `?` or `#` leaves `search`/`hash` empty but still turns
  // the appended manifest name into a query or fragment, so check the text.
  if (/[?#]/.test(base)) {
    return 'carries a query or fragment; ripr appends the manifest file name, so it needs a plain folder address';
  }
  if (/\.json$/i.test(parsed.pathname)) {
    return 'names a file; it needs the folder that holds the manifest, without the file name';
  }
  return undefined;
}

export const DOWNLOAD_BASE_URL_REMEDY =
  'Set ripr.server.downloadBaseUrl to the https:// address of the folder that holds the ripr release files, ' +
  'or clear it to download from GitHub Releases.';

/**
 * `ripr.server.path` as the process launcher will see it. Settings are not
 * shell input, so a leading `~` is not expanded for us: `~/.cargo/bin/ripr`
 * (where `cargo install ripr` puts the binary) would be looked up as a
 * literal directory named `~`. Only a leading `~` followed by a separator,
 * or `~` alone, means the home directory; `~user` and a `~` elsewhere in
 * the path are left as written.
 */
export function expandConfiguredServerPath(
  configured: string,
  homeDirectory: string = os.homedir(),
  platform: NodeJS.Platform = process.platform
): string {
  const trimmed = configured.trim();
  if (homeDirectory.length === 0) {
    return trimmed;
  }
  if (trimmed === '~') {
    return homeDirectory;
  }
  // A backslash is a separator only on Windows; elsewhere it is a file-name
  // character, so `~\ripr` there is a bare name, not a home-relative path.
  if (trimmed.startsWith('~/') || (platform === 'win32' && trimmed.startsWith('~\\'))) {
    const pathApi = platform === 'win32' ? path.win32 : path.posix;
    return pathApi.join(homeDirectory, trimmed.slice(2));
  }
  return trimmed;
}

/**
 * A relative `ripr.server.path` with a directory part (`./target/debug/ripr`,
 * `bin\ripr.exe`) would be resolved against the extension host's working
 * directory, which is not the workspace and differs between launches. Refuse
 * it by name instead of reporting a confusing "could not start". A bare
 * command name stays allowed: it is a PATH lookup, not a relative path.
 */
export function relativeConfiguredPathFailure(
  configuredPath: string,
  platform: NodeJS.Platform = process.platform
): ResolveFailure | undefined {
  if (platform === 'win32') {
    // Fully qualified means a drive letter, colon and separator, or a UNC root
    // (`\\server\share\x`). `C:ripr.exe` depends on the drive's current
    // directory and `\tools\ripr.exe` on the current drive, so neither names
    // one stable file even though the second is "absolute" to path.win32.
    const fullyQualified = /^[A-Za-z]:[\\/]/.test(configuredPath) || /^[\\/]{2}[^\\/]/.test(configuredPath);
    const bareCommand = !/[\\/:]/.test(configuredPath);
    if (fullyQualified || bareCommand) {
      return undefined;
    }
  } else if (path.posix.isAbsolute(configuredPath) || !configuredPath.includes('/')) {
    return undefined;
  }
  return {
    message: `configured ripr.server.path ${configuredPath} is not an absolute path.`,
    detail:
      `ripr.server.path is ${JSON.stringify(configuredPath)}, which depends on the current directory or drive. ` +
      'It is not resolved against the workspace folder, so it cannot name one stable file.',
    kind: 'other',
    remedy: 'Set ripr.server.path to the full path of the ripr executable (a leading ~ means your home directory), or clear it.'
  };
}

export type ServerSource = 'configured' | 'bundled' | 'managed_cache' | 'managed_download' | 'path';

export interface ResolvedServer {
  readonly command: string;
  readonly source: ServerSource;
  readonly detail: string;
  readonly binaryVersion?: string;
  readonly protocolVersion?: string;
  readonly assetDigest?: string;
  readonly installationState: 'unmanaged' | 'bundled' | 'complete';
  readonly compatibilityResult: LspCompatibilityEvidence;
  /**
   * True when this server must be spawned through the shell (#2079): a
   * Windows `.cmd`/`.bat` PATH shim resolves via the shell probe, and the
   * client spawn must use the same launch semantics or startup fails the
   * same way the probe used to.
   */
  readonly needsShell?: boolean;
  /**
   * Set when an unmanaged server (ripr.server.path or PATH) reports a version
   * older than the extension expects and was still selected, because it was
   * configured explicitly or no managed server could be obtained (#13638).
   * The client shows it once; resolution never blocks on it.
   */
  readonly versionWarning?: string;
}

/**
 * Why resolution produced no usable server. `showMissingServerMessage` offers
 * "Copy Install Command" only for `missing_binary`; download, HTTP, checksum
 * and manifest failures are not repaired by `cargo install ripr` (#8588).
 * `network` is a download that never got an answer from its host (no DNS,
 * refused or dropped connection, fetch timeout), so the recovery names the
 * connection and the offline route (#13638).
 */
export type ResolveFailureKind =
  | 'missing_binary'
  | 'download'
  | 'network'
  | 'http'
  | 'checksum'
  | 'manifest'
  | 'other';

export interface ResolveFailure {
  readonly message: string;
  readonly detail: string;
  readonly kind: ResolveFailureKind;
  /**
   * Replacement guidance for the generic missing-server remedy. Set when the
   * generic "set ripr.server.path" advice would be circular: the setting is
   * present but its target failed resolution (#5891).
   */
  readonly remedy?: string;
  /**
   * The version a server reported before it was refused for lacking a
   * capability this extension needs. `explainOldServer` uses it to say the
   * server is too old instead of naming protocol fields.
   */
  readonly refusedVersion?: string;
}

export interface ServerResolverRuntime {
  readonly probeCandidate: (
    command: string,
    source: ServerSource,
    detail: string,
    useShell?: boolean,
    installationState?: ResolvedServer['installationState'],
    serverArgs?: readonly string[]
  ) => Promise<ResolvedServer | ResolveFailure>;
  /**
   * Resolve the bare `ripr` command to the file that will run. On Windows
   * this is an absolute path, so the launch with `cwd: workspaceRoot` cannot
   * pick a workspace `ripr.bat`/`ripr.exe` ahead of PATH (#17823); undefined
   * means no PATH directory holds one. Runtimes that leave it out probe the
   * bare command, which only test stubs do.
   */
  readonly resolvePathCommand?: (command: string) => string | undefined;
}

const defaultResolverRuntime: ServerResolverRuntime = {
  probeCandidate,
  resolvePathCommand: (command) =>
    process.platform === 'win32'
      ? resolveWindowsPathExecutable(command, process.env.PATH, process.env.PATHEXT, isRegularFile)
      : command
};

// The launchable extensions cmd.exe and CreateProcess honor for a server
// shim. PATHEXT entries outside this set (.vbs, .js, .ps1 ...) would run
// through another host, so they are never selected (#17823).
const WINDOWS_LAUNCHABLE_EXTENSIONS = ['.com', '.exe', '.bat', '.cmd'];
const WINDOWS_DEFAULT_PATHEXT = '.COM;.EXE;.BAT;.CMD';

/**
 * Resolve a bare command name the way cmd.exe would search PATH, minus the
 * current-directory step: each absolute PATH directory in order, each
 * launchable PATHEXT extension in PATHEXT order. Empty, `.` and relative
 * entries are skipped because they resolve against the launch cwd, which is
 * the workspace root (#17823). Returns undefined when nothing matches.
 */
export function resolveWindowsPathExecutable(
  command: string,
  pathValue: string | undefined,
  pathExt: string | undefined,
  isFile: (candidate: string) => boolean
): string | undefined {
  const pathExtValue = pathExt && pathExt.trim().length > 0 ? pathExt : WINDOWS_DEFAULT_PATHEXT;
  const extensions = pathExtValue
    .split(';')
    .map((extension) => extension.trim().toLowerCase())
    .filter((extension, index, all) => WINDOWS_LAUNCHABLE_EXTENSIONS.includes(extension) && all.indexOf(extension) === index);
  const ownExtension = path.win32.extname(command).toLowerCase();
  const names = WINDOWS_LAUNCHABLE_EXTENSIONS.includes(ownExtension)
    ? [command]
    : extensions.map((extension) => `${command}${extension}`);
  for (const rawEntry of (pathValue ?? '').split(';')) {
    const entry = rawEntry.trim().replace(/^"(.*)"$/, '$1');
    if (!isAbsoluteWindowsDirectory(entry)) {
      continue;
    }
    for (const name of names) {
      const candidate = path.win32.join(entry, name);
      if (isFile(candidate)) {
        return candidate;
      }
    }
  }
  return undefined;
}

// A drive-qualified (drive letter, colon, separator) or UNC (`\\host\share`)
// directory. A root-relative `\bin` or drive-relative `C:bin` depends on the current drive
// or directory, so it does not count as absolute here.
function isAbsoluteWindowsDirectory(entry: string): boolean {
  return /^[A-Za-z]:[\\/]/.test(entry) || /^[\\/]{2}[^\\/]/.test(entry);
}

function isRegularFile(candidate: string): boolean {
  try {
    return fs.statSync(candidate).isFile();
  } catch {
    return false;
  }
}

export async function resolveServer(
  context: vscode.ExtensionContext,
  config: RiprConfig,
  output: vscode.OutputChannel,
  runtime: ServerResolverRuntime = defaultResolverRuntime
): Promise<ResolvedServer | ResolveFailure> {
  const configuredPath = expandConfiguredServerPath(config.serverPath);
  if (configuredPath.length > 0) {
    const relativeFailure = relativeConfiguredPathFailure(configuredPath);
    if (relativeFailure) {
      return relativeFailure;
    }
    // A bare configured command (`ripr`, `ripr.cmd`) on Windows resolves
    // through PATH like the PATH fallback, so the probe, the launch and the
    // repair/status actions all run one absolute file, and the actions can see
    // that it is a .cmd/.bat shim (#17823).
    const configuredCommand = configuredWindowsBareCommand(configuredPath, runtime);
    if (configuredCommand === undefined) {
      return {
        message: `configured ripr.server.path ${configuredPath} was not found on PATH.`,
        detail: `No ${configuredPath} (.com, .exe, .bat or .cmd) is in an absolute PATH directory.`,
        kind: 'missing_binary',
        remedy: CONFIGURED_PATH_REMEDY
      };
    }
    // On Windows, explicit paths may point to .cmd/.bat shims (e.g. npm global
    // or Scoop wrappers), which require cmd.exe shell resolution (#14647).
    // Direct .exe paths do not need a shell and retain native spawn errors.
    const probeWithShell = process.platform === 'win32' && !/\.(exe|com)$/i.test(configuredCommand);
    const configuredResult = await runtime.probeCandidate(
      configuredCommand,
      'configured',
      `configured ripr.server.path ${configuredPath}`,
      probeWithShell,
      'unmanaged',
      config.serverArgs
    );
    if (isResolved(configuredResult)) {
      const resolved = probeWithShell ? { ...configuredResult, needsShell: true } : configuredResult;
      // An explicit path is honored as-is; an old binary only earns a warning.
      let expected: string | undefined;
      try {
        expected = requestedServerVersion(context, config);
      } catch {
        expected = undefined;
      }
      return expected ? withStaleVersionWarning(resolved, expected, output) : resolved;
    }
    return explainOldServer(
      context,
      { ...configuredResult, remedy: CONFIGURED_PATH_REMEDY },
      `the server at ripr.server.path (${configuredPath}) is`,
      OLD_CONFIGURED_SERVER_REMEDY
    );
  }

  const platform = currentRiprPlatform();
  // The distribution is resolved once and shared by version binding, cache
  // lookup, and download: a descriptor that is present but unreadable fails
  // closed here instead of downgrading the download to the legacy
  // version-only flow. An explicit ripr.server.version bypasses the
  // descriptor entirely as a legacy transport override.
  let version: string;
  let distribution: ResolvedDistributionRequest | undefined;
  try {
    const override = serverVersionOverride(config);
    if (override !== undefined) {
      version = override;
    } else {
      distribution = requestedServerDistribution(context);
      version = distribution?.productVersion ?? packageServerVersion(context);
    }
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    const message =
      config.serverVersion.trim().length > 0
        ? 'ripr.server.version is invalid.'
        : 'The matching ripr server version is unknown.';
    return { message, detail, kind: 'other' };
  }
  let downloadFailure: string | undefined;
  let downloadRemedy: string | undefined;
  let earlyPathResult: ResolvedServer | ResolveFailure | undefined;
  const probePath = async (): Promise<ResolvedServer | ResolveFailure> => {
    const result = await probePathServer(runtime, config.serverArgs);
    if (isResolved(result)) {
      return result;
    }
    const explained = explainOldServer(context, result, 'ripr on PATH is', oldPathServerRemedy(config.autoDownload));
    // Only the detail of a PATH failure is shown, so put the reason there.
    return explained === result ? result : { ...explained, detail: `${explained.message}\n${explained.detail}` };
  };
  const explainPinnedServer = (failure: ResolveFailure): ResolveFailure =>
    config.serverVersion.trim().length > 0
      ? explainOldServer(
        context,
        failure,
        'ripr.server.version pins',
        OLD_PINNED_SERVER_REMEDY
      )
      : failure;

  if (platform) {
    const bundled = bundledServerPath(context, platform);
    const bundledResult = await probeExistingCandidate(
      bundled,
      'bundled',
      `bundled server for ${platform.target}`,
      runtime,
      config.serverArgs
    );
    if (isResolved(bundledResult)) {
      return bundledResult;
    }
    if (fs.existsSync(bundled)) {
      output.appendLine(`Skipping bundled server: ${bundledResult.detail}`);
    }

    let cached: ManagedServerInstallation | undefined;
    try {
      cached = await cachedServerInstallation(context, version, platform, distribution);
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      return { kind: 'other', message: 'Managed server resolution failed.', detail };
    }
    if (cached) {
      const cachedResult = await runtime.probeCandidate(
        cached.executablePath,
        'managed_cache',
        `completed cached server ${version} for ${platform.target}`,
        false,
        'complete',
        config.serverArgs
      );
      if (isResolved(cachedResult)) {
        return withManagedIdentity(cachedResult, cached);
      }
      const explained = explainPinnedServer(cachedResult);
      output.appendLine(`Skipping completed cached server: ${explained.remedy ? explained.message : explained.detail}`);
      if (explained.remedy) {
        downloadFailure = explained.message;
        downloadRemedy = explained.remedy;
      }
    }

    // An unpinned configuration prefers a compatible `ripr` already on PATH
    // (cargo install, binstall, a package manager) over a first-run download
    // (#5314). Pinning `ripr.server.version` asks for that exact managed
    // release, so the download keeps its place there.
    if (config.autoDownload && config.serverVersion.trim().length === 0) {
      earlyPathResult = await probePath();
      if (isResolved(earlyPathResult)) {
        // A PATH binary older than the requested release must not silently
        // win over the download that would replace it (#13638). It stays the
        // fallback if the download cannot produce a server.
        if (!serverVersionOlderThan(earlyPathResult.binaryVersion, version)) {
          output.appendLine('Using ripr on PATH; skipping the managed server download.');
          return earlyPathResult;
        }
        output.appendLine(
          `ripr on PATH reports ${earlyPathResult.binaryVersion}, older than the expected ${version}; trying the managed download.`
        );
      } else {
        output.appendLine(`ripr on PATH is not usable (${earlyPathResult.detail}); trying the managed download.`);
      }
    }

    const mirrorProblem = config.autoDownload ? downloadBaseUrlProblem(config.downloadBaseUrl) : undefined;
    if (mirrorProblem) {
      downloadFailure =
        `ripr.server.downloadBaseUrl ${JSON.stringify(config.downloadBaseUrl.trim())} ${mirrorProblem}.`;
      downloadRemedy = DOWNLOAD_BASE_URL_REMEDY;
      output.appendLine(`Skipping the managed server download: ${downloadFailure}`);
    } else if (config.autoDownload) {
      try {
        const downloaded = await downloadServer(context, config, platform, version, output, distribution);
        const downloadedResult = await runtime.probeCandidate(
          downloaded.executablePath,
          'managed_download',
          `atomically installed server ${version} for ${platform.target}`,
          false,
          'complete',
          config.serverArgs
        );
        if (isResolved(downloadedResult)) {
          return withManagedIdentity(downloadedResult, downloaded);
        }
        const explained = explainPinnedServer(downloadedResult);
        downloadFailure = explained.remedy ? explained.message : explained.detail;
        downloadRemedy = explained.remedy;
        output.appendLine(`Skipping downloaded server: ${downloadFailure}`);
      } catch (error) {
        downloadFailure = error instanceof Error ? error.message : String(error);
        output.appendLine(`ripr server download failed: ${downloadFailure}`);
      }
    }
  } else {
    downloadFailure = `No prebuilt ripr server target is known for ${process.platform}/${process.arch}.`;
  }

  const pathResult = earlyPathResult ?? (await probePath());
  if (isResolved(pathResult)) {
    if (downloadFailure) {
      output.appendLine(`Using PATH fallback after managed server resolution failed: ${downloadFailure}`);
    }
    return withStaleVersionWarning(pathResult, version, output);
  }

  const autoDownloadHint = config.autoDownload
    ? 'Automatic download was enabled but did not produce a usable server.'
    : 'Automatic download is disabled.';
  // A PATH probe of an installed-but-unusable binary is `other`, not a
  // missing executable. Copy Install Command is only honest for a binary
  // that was not found (#8588 CodeRabbit).
  const remedy = downloadRemedy ?? (downloadFailure ? undefined : pathResult.remedy);
  const kind = remedy
    ? 'other'
    : downloadFailure
      ? classifyDownloadFailureKind(downloadFailure)
      : pathResult.kind;
  return {
    message: 'ripr server is not available.',
    detail: [
      downloadFailure,
      pathResult.detail,
      `${autoDownloadHint} ${resolutionFailureRecovery(kind, config.autoDownload, remedy)}`
    ]
      .filter((line): line is string => Boolean(line))
      .join('\n'),
    kind,
    ...(remedy ? { remedy } : {})
  };
}

function withStaleVersionWarning(
  resolved: ResolvedServer,
  expectedVersion: string,
  output: vscode.OutputChannel
): ResolvedServer {
  const versionWarning = staleServerVersionWarning(resolved, expectedVersion);
  if (!versionWarning) {
    return resolved;
  }
  output.appendLine(versionWarning);
  return { ...resolved, versionWarning };
}

export function configuredWindowsBareCommand(
  configuredPath: string,
  runtime: ServerResolverRuntime,
  platform: NodeJS.Platform = process.platform
): string | undefined {
  if (platform !== 'win32' || /[\\/:]/.test(configuredPath) || !runtime.resolvePathCommand) {
    return configuredPath;
  }
  return runtime.resolvePathCommand(configuredPath);
}

async function probePathServer(
  runtime: ServerResolverRuntime,
  serverArgs?: readonly string[]
): Promise<ResolvedServer | ResolveFailure> {
  // The probe and the launch must run the same file. The launch uses
  // `cwd: workspaceRoot`, and on Windows both cmd.exe and a shell-less spawn
  // look in that directory before PATH, so a bare `ripr` there could start a
  // workspace `ripr.bat` the probe never checked (#17823). Probe and launch
  // the resolved absolute path instead.
  const command = runtime.resolvePathCommand ? runtime.resolvePathCommand('ripr') : 'ripr';
  if (command === undefined) {
    return {
      message: 'ripr on PATH was not found.',
      detail: 'No ripr.com, ripr.exe, ripr.bat or ripr.cmd is in an absolute PATH directory.',
      kind: 'missing_binary'
    };
  }
  // A shell-less spawn runs no .bat/.cmd shim (Scoop, Chocolatey, npm), so
  // those keep shell semantics (#2079); an .exe/.com starts directly. The
  // shell never sees user input: the command is a resolved path quoted by
  // serverLaunchCommand.
  const probeWithShell = process.platform === 'win32' && !/\.(exe|com)$/i.test(command);
  const pathResult = await runtime.probeCandidate(command, 'path', 'ripr on PATH', probeWithShell, 'unmanaged', serverArgs);
  return isResolved(pathResult) && probeWithShell ? { ...pathResult, needsShell: true } : pathResult;
}

/**
 * Quote a server command containing whitespace or cmd.exe metacharacters when
 * spawning through `shell: true`, so the path cannot split into another command.
 */
export function serverLaunchCommand(command: string, needsShell?: boolean): string {
  const needsQuoting = needsShell
    && !/^".*"$/.test(command)
    && (/\s/.test(command) || hasUnsafeShellMetacharacter(command, true) || /[<>]/.test(command));
  return needsQuoting ? `"${command}"` : command;
}

/**
 * A Windows `.bat`/`.cmd` server shim (Scoop, Chocolatey, npm) cannot run
 * without cmd.exe: Node refuses to spawn one shell-less. cmd.exe expands
 * `%VAR%` and, with delayed expansion, `!VAR!` even inside double quotes, and
 * the shim re-parses its arguments when it forwards them, so an argument
 * holding `%`, `!`, `"`, `^` or a line break cannot pass through intact. Such
 * a call is refused with the setting that avoids the shim instead of letting
 * cmd.exe rewrite it.
 */
export function windowsBatchShimCommandLine(
  command: string,
  args: readonly string[]
): { readonly commandLine: string } | { readonly refusal: string } {
  // The shim path is read by cmd.exe too, so it gets the same check.
  const rewritten = (value: string) => /[%!"^\r\n\0]/.test(value);
  if (rewritten(command)) {
    return {
      refusal:
        `ripr at ${JSON.stringify(command)} is a batch-file shim whose path cmd.exe would rewrite. ` +
        'Set ripr.server.path to the ripr.exe the shim starts.'
    };
  }
  const unsafe = args.find(rewritten);
  if (unsafe !== undefined) {
    return {
      refusal:
        `ripr at ${command} is a batch-file shim, and cmd.exe would rewrite the argument ${JSON.stringify(unsafe)}. ` +
        'Set ripr.server.path to the ripr.exe the shim starts.'
    };
  }
  return { commandLine: [serverLaunchCommand(command, true), ...windowsShellArguments(args)].join(' ') };
}

/** True for a server command that only runs through cmd.exe on Windows. */
export function isWindowsBatchShim(command: string, platform: NodeJS.Platform = process.platform): boolean {
  return platform === 'win32' && /\.(bat|cmd)$/i.test(command);
}

/**
 * The recovery sentence for an unavailable server. It only suggests enabling
 * automatic download when that setting is off; telling a user to enable a
 * setting that is already on sends them in a circle.
 */
export function missingServerRemedy(autoDownload: boolean): string {
  return autoDownload
    ? 'Install with cargo install ripr or set ripr.server.path (ripr.server.downloadBaseUrl for a mirror).'
    : 'Enable ripr.server.autoDownload, install with cargo install ripr, or set ripr.server.path.';
}

/**
 * Recovery for a download that could not reach its host. "Retry" alone is a
 * dead end without a connection, so it names the offline route: a local
 * binary through `ripr.server.path`, or a reachable mirror (#13638).
 */
export const NETWORK_FAILURE_REMEDY =
  'The download host could not be reached; check the network connection, then retry. ' +
  'Behind a proxy, set VS Code http.proxy and keep http.proxySupport on. ' +
  'To work offline, set ripr.server.path to a ripr binary already on this machine ' +
  '(ripr.server.downloadBaseUrl for a mirror).';

// Node socket and resolver error codes for a request that got no HTTP
// answer, plus this extension's own fetch-timeout and dropped-body messages.
const NETWORK_FAILURE_PATTERN =
  /\b(?:ENOTFOUND|EAI_AGAIN|ECONNREFUSED|ECONNRESET|ECONNABORTED|ETIMEDOUT|ENETUNREACH|EHOSTUNREACH|ENETDOWN)\b|socket hang up|Timed out while fetching|closed before completion/i;

/**
 * Recovery sentence for a resolution failure. Cargo install is only honest
 * for `missing_binary`; other kinds point at the diagnostic and path/mirror
 * settings (#8588).
 */
export function resolutionFailureRecovery(
  kind: ResolveFailureKind,
  autoDownload: boolean,
  remedy?: string
): string {
  if (remedy) {
    return remedy;
  }
  if (kind === 'missing_binary') {
    return missingServerRemedy(autoDownload);
  }
  if (kind === 'network') {
    return NETWORK_FAILURE_REMEDY;
  }
  return 'Inspect the diagnostic, then retry or set ripr.server.path (ripr.server.downloadBaseUrl for a mirror).';
}

/**
 * Map a managed-download error string onto a resolution-failure kind.
 * A request that never got an HTTP answer is `network`. Unknown download
 * errors stay `download` (no install command) rather than `missing_binary`.
 * A missing prebuilt target, or a version whose release publishes no server
 * manifest, are the download-adjacent cases where `cargo install ripr` is
 * the documented recovery.
 */
export function classifyDownloadFailureKind(message: string): ResolveFailureKind {
  if (/checksum mismatch/i.test(message) || /admitted manifest SHA-256/i.test(message)) {
    return 'checksum';
  }
  if (/failed with HTTP \d+/i.test(message)) {
    return 'http';
  }
  // Before the manifest check: a dropped manifest response is a connection
  // problem, not a malformed manifest.
  if (NETWORK_FAILURE_PATTERN.test(message)) {
    return 'network';
  }
  // The release host answered that this version publishes no server manifest
  // at all (authoritative 404, no admitted RC fallback): no prebuilt server
  // exists to download, for example before a release's assets are uploaded.
  // That is a missing binary, and installing ripr is the recovery (#17414).
  // A manifest that exists but is malformed stays `manifest`.
  if (/Stable server manifest is absent/i.test(message)) {
    return 'missing_binary';
  }
  if (/manifest/i.test(message)) {
    return 'manifest';
  }
  if (/No prebuilt ripr server target is known/i.test(message)) {
    return 'missing_binary';
  }
  return 'download';
}

export function requestedServerVersion(context: vscode.ExtensionContext, config: RiprConfig): string {
  const override = serverVersionOverride(config);
  if (override !== undefined) {
    return override;
  }
  return requestedServerDistribution(context)?.productVersion ?? packageServerVersion(context);
}

/**
 * Parses an explicit ripr.server.version into a legacy transport override.
 * Returns undefined when no override is configured; the descriptor governs
 * managed resolution in that case.
 */
function serverVersionOverride(config: RiprConfig): string | undefined {
  const configured = config.serverVersion.trim();
  if (configured.length === 0) {
    return undefined;
  }
  return validateManagedServerVersion(configured.replace(/^v/, ''));
}

/**
 * Resolves the embedded distribution descriptor to the server generation
 * the managed cache/download flow must install. Returns undefined when the
 * asset is absent or names a development channel (source checkouts and unit
 * harnesses keep the legacy package-version path); a releasable descriptor
 * must agree with the package version or resolution fails. An explicit
 * ripr.server.version bypasses the descriptor entirely as a legacy
 * transport override.
 */
export function requestedServerDistribution(
  context: vscode.ExtensionContext
): ResolvedDistributionRequest | undefined {
  const extensionRoot = context.extensionUri?.fsPath;
  if (!extensionRoot) {
    return undefined;
  }
  const descriptorPath = path.join(extensionRoot, 'distribution.json');
  if (!fs.existsSync(descriptorPath)) {
    return undefined;
  }
  const descriptor = parseDistributionDescriptor(fs.readFileSync(descriptorPath, 'utf8'));
  if (descriptor.channel === 'development') {
    return undefined;
  }
  return resolveDistributionRequest(packageServerVersion(context), descriptor, 'embedded_descriptor');
}

function packageServerVersion(context: vscode.ExtensionContext): string {
  const version = knownExtensionVersion(context);
  if (version === undefined) {
    throw new Error(
      "The extension's own version could not be read, so the matching server version is unknown. " +
        'Set ripr.server.version to the ripr release to use, or reinstall the extension.'
    );
  }
  return validateManagedServerVersion(version);
}

function bundledServerPath(context: vscode.ExtensionContext, platform: RiprPlatform): string {
  // Dormant by design (#2085): no platform VSIX ships a bundled server
  // today, so this candidate never exists on disk and resolution falls
  // through to the cache/download path. Kept as the documented first
  // preference for when #1443 / #1624 ship platform VSIXs.
  return path.join(context.extensionUri.fsPath, 'server', platform.target, platform.executableName);
}

async function probeExistingCandidate(
  command: string,
  source: ServerSource,
  detail: string,
  runtime: ServerResolverRuntime,
  serverArgs?: readonly string[]
): Promise<ResolvedServer | ResolveFailure> {
  if (!fs.existsSync(command)) {
    return { message: `${detail} was not found.`, detail: `${command} does not exist.`, kind: 'missing_binary' };
  }
  return runtime.probeCandidate(command, source, detail, false, source === 'bundled' ? 'bundled' : 'unmanaged', serverArgs);
}

function probeCandidate(
  command: string,
  source: ServerSource,
  detail: string,
  useShell = false,
  installationState: ResolvedServer['installationState'] = 'unmanaged',
  serverArgs: readonly string[] = ['lsp', '--stdio']
): Promise<ResolvedServer | ResolveFailure> {
  return probeServerVersion(command, detail, useShell).then(async (versionResult) => {
    if ('message' in versionResult) {
      return versionResult;
    }
    const compatibility = await probeStandardLspCompatibility(command, useShell, START_TIMEOUT_MS, undefined, serverArgs);
    if (compatibility.status === 'incompatible') {
      return {
        ...compatibilityFailure(detail, compatibility),
        ...(compatibility.kind === 'missing_required_capability' && versionResult.binaryVersion
          ? { refusedVersion: versionResult.binaryVersion }
          : {})
      };
    }
    return {
      command,
      source,
      detail,
      binaryVersion: versionResult.binaryVersion,
      installationState,
      compatibilityResult: compatibility
    };
  });
}

export function probeServerVersion(
  command: string,
  detail: string,
  useShell: boolean,
  timeoutMs = START_TIMEOUT_MS
): Promise<{ readonly binaryVersion?: string } | ResolveFailure> {
  return new Promise((resolve) => {
    // On POSIX the child leads a fresh process group so timeout cleanup can
    // terminate descendants as one bounded unit. Windows uses taskkill /T.
    const child = spawnProbeProcess(command, ['--version'], useShell);
    const stdoutChunks: Buffer[] = [];
    const stderrChunks: Buffer[] = [];
    let settled = false;
    const finish = (result: { readonly binaryVersion?: string } | ResolveFailure): void => {
      if (settled) {
        return;
      }
      settled = true;
      clearTimeout(timer);
      terminateProbeProcessTree(child);
      resolve(result);
    };
    const timer = setTimeout(() => {
      finish({
        message: `${detail} did not respond.`,
        detail: `Timed out after ${timeoutMs}ms while running ${command} --version.`,
        kind: 'other'
      });
    }, timeoutMs);

    child.stdout?.on('data', (chunk: Buffer) => stdoutChunks.push(chunk));
    child.stderr?.on('data', (chunk: Buffer) => stderrChunks.push(chunk));

    child.once('error', (error) => {
      finish({
        message: `${detail} could not start.`,
        detail: error.message,
        kind: spawnErrorKind(error)
      });
    });

    // Classify on 'close', not 'exit': the win32 wrapper reports the exit
    // code and start failures on stderr, and node can deliver 'exit' before
    // the last stderr chunks. 'close' fires only after stdio has drained, so
    // marker-based classification and the version line always observe the
    // completed probe output (#5891).
    child.once('close', (wrapperCode) => {
      const code = probeProcessExitCode(child, wrapperCode);
      // The win32 wrapper reports a target that could not start through its
      // typed marker; name the real cause instead of a bogus exit code (#5891).
      const startFailure = probeProcessStartFailure(child);
      if (startFailure) {
        finish({
          message: `${detail} could not start.`,
          detail: startFailure,
          kind: missingExecutableMessage(startFailure) ? 'missing_binary' : 'other'
        });
        return;
      }
      if (code === 0) {
        if (process.platform === 'win32' && probeWrapperReportedExitCode(child) === undefined) {
          // A completed win32 probe run always prints its exit-code marker.
          // Exit 0 with no marker means the probe never ran to completion,
          // so it cannot count as a passed version check (#5891).
          finish({
            message: `${detail} could not start.`,
            detail: `The ${command} --version check exited with code 0 but never reported a result, so it did not finish running.`,
            kind: 'other'
          });
          return;
        }
        finish({
          binaryVersion: firstOutputLine(stdoutChunks, stderrChunks)
        });
      } else {
        finish({
          message: `${detail} failed version check.`,
          detail: `${command} --version exited with code ${code}.`,
          kind: 'other'
        });
      }
    });
  });
}

/**
 * Reword a refusal whose real cause is a server from an older release, such as
 * a path or version pinned before the extension updated itself. Any other
 * failure is returned as it is.
 */
function explainOldServer(
  context: vscode.ExtensionContext,
  failure: ResolveFailure,
  lead: string,
  remedy: string
): ResolveFailure {
  const expected = knownExtensionVersion(context);
  if (expected === undefined || !serverVersionOlderThan(failure.refusedVersion, expected)) {
    return failure;
  }
  const message = `${lead} ${failure.refusedVersion}, too old for this extension (${expected}).`;
  return { ...failure, message, remedy };
}

function compatibilityFailure(detail: string, failure: LspCompatibilityFailure): ResolveFailure {
  return {
    message: `${detail} is not LSP compatible.`,
    detail: `[${failure.kind}] ${failure.detail}`,
    kind: 'other'
  };
}

function withManagedIdentity(
  resolved: ResolvedServer,
  installation: ManagedServerInstallation
): ResolvedServer {
  const combined = combineActiveManagedServerIdentity(resolved, installation);
  const placement = managedManifestPlacementDetail(installation);
  return placement === undefined
    ? combined
    : { ...combined, detail: `${combined.detail}; ${placement}` };
}

export function managedManifestPlacementDetail(
  installation: ManagedServerInstallation
): string | undefined {
  const receipt = installation.receipt;
  if (
    receipt.manifestSelection === undefined ||
    receipt.selectedManifestUrl === undefined
  ) {
    return undefined;
  }
  if (receipt.manifestSelection === 'preferred_exact') {
    return `manifest placement: preferred exact (${receipt.selectedManifestUrl}); preferred=accepted; fallback=not requested`;
  }
  return `manifest placement: exact fallback after preferred absence (${receipt.selectedManifestUrl}); preferred=direct 404; fallback=accepted`;
}

function isResolved(result: ResolvedServer | ResolveFailure): result is ResolvedServer {
  return 'command' in result;
}

function spawnErrorKind(error: unknown): ResolveFailureKind {
  if (
    typeof error === 'object'
    && error !== null
    && 'code' in error
    && (error as { code?: unknown }).code === 'ENOENT'
  ) {
    return 'missing_binary';
  }
  return missingExecutableMessage(error instanceof Error ? error.message : String(error))
    ? 'missing_binary'
    : 'other';
}

function missingExecutableMessage(message: string): boolean {
  return /ENOENT|cannot find the file|is not recognized as/i.test(message);
}

function firstOutputLine(stdoutChunks: Buffer[], stderrChunks: Buffer[]): string | undefined {
  const output = Buffer.concat(stdoutChunks.length > 0 ? stdoutChunks : stderrChunks).toString('utf8');
  return output
    .split(/\r?\n/)
    .map((line) => line.trim())
    .find(
      (line) =>
        line.length > 0 &&
        line !== '#< CLIXML' &&
        !line.startsWith('__RIPR_PROBE_EXIT_CODE__')
    );
}

/**
 * Server version parse/compare helpers. They are the single owner of the
 * "is this reported server older than the extension expects" comparison: the
 * setup diagnosis (`ripr_version_too_old`) and resolution (#13638) both use
 * them, so a PATH binary rejected here is the same one diagnosis calls old.
 */
export function parseVersion(value: string): [number, number, number] | undefined {
  for (let index = 0; index < value.length; index += 1) {
    if (!isAsciiDigit(value.charCodeAt(index))) {
      continue;
    }
    const major = readVersionNumber(value, index);
    if (!major || value.charAt(major.nextIndex) !== '.') {
      continue;
    }
    const minor = readVersionNumber(value, major.nextIndex + 1);
    if (!minor || value.charAt(minor.nextIndex) !== '.') {
      continue;
    }
    const patch = readVersionNumber(value, minor.nextIndex + 1);
    if (!patch) {
      continue;
    }
    return [major.value, minor.value, patch.value];
  }
  return undefined;
}

function readVersionNumber(value: string, startIndex: number): { value: number; nextIndex: number } | undefined {
  let nextIndex = startIndex;
  while (nextIndex < value.length && isAsciiDigit(value.charCodeAt(nextIndex))) {
    nextIndex += 1;
  }
  if (nextIndex === startIndex) {
    return undefined;
  }
  return {
    value: Number(value.slice(startIndex, nextIndex)),
    nextIndex
  };
}

function isAsciiDigit(code: number): boolean {
  return code >= 48 && code <= 57;
}

export function compareVersions(left: [number, number, number], right: [number, number, number]): number {
  for (let index = 0; index < left.length; index += 1) {
    const diff = left[index] - right[index];
    if (diff !== 0) {
      return diff;
    }
  }
  return 0;
}

/**
 * A user-facing warning when a resolved unmanaged server reports a version
 * older than the extension expects, or `undefined` when the version is current
 * or cannot be compared. An unparseable version is not treated as old: the
 * setup diagnosis already reports it as `ripr_version_unknown` (#13638).
 */
export function staleServerVersionWarning(
  resolved: Pick<ResolvedServer, 'binaryVersion' | 'source' | 'command'>,
  expectedVersion: string
): string | undefined {
  if (!serverVersionOlderThan(resolved.binaryVersion, expectedVersion)) {
    return undefined;
  }
  const where = resolved.source === 'configured'
    ? `ripr.server.path (${resolved.command})`
    : 'ripr on PATH';
  const update = resolved.source === 'configured'
    ? 'Update that binary with cargo install ripr --locked, or point ripr.server.path at a current ripr.'
    : 'Update it with cargo install ripr --locked, or set ripr.server.path to a current ripr.';
  return `${where} reports ${resolved.binaryVersion}, older than the expected ripr ${expectedVersion}; some editor features may not work. ${update}`;
}

/**
 * The SemVer prerelease identifiers that follow the first `x.y.z` in `value`
 * (`0.11.0-rc.1` -> `['rc', '1']`), `[]` for a release, or `undefined` when no
 * version parses. Build metadata (`+...`) is ignored, as SemVer requires.
 */
export function parsePrerelease(value: string): string[] | undefined {
  const match = /(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?/.exec(value);
  if (!match) {
    return undefined;
  }
  return match[4] ? match[4].split('.') : [];
}

function comparePrerelease(left: string[], right: string[]): number {
  // A release (no identifiers) has higher precedence than any prerelease.
  if (left.length === 0 || right.length === 0) {
    return right.length - left.length;
  }
  for (let index = 0; index < Math.min(left.length, right.length); index += 1) {
    const a = left[index];
    const b = right[index];
    const aNumeric = /^\d+$/.test(a);
    const bNumeric = /^\d+$/.test(b);
    if (aNumeric && bNumeric) {
      const diff = Number(a) - Number(b);
      if (diff !== 0) {
        return diff;
      }
    } else if (aNumeric !== bNumeric) {
      return aNumeric ? -1 : 1;
    } else if (a !== b) {
      return a < b ? -1 : 1;
    }
  }
  return left.length - right.length;
}

/**
 * SemVer precedence of two reported version strings, or `undefined` when either
 * does not parse. Shared by resolution and the setup diagnosis so a release
 * candidate (`0.11.0-rc.1`) is older than its release (`0.11.0`).
 */
export function compareReportedVersions(reported: string, expected: string): number | undefined {
  const actual = parseVersion(reported);
  const wanted = parseVersion(expected);
  const actualPre = parsePrerelease(reported);
  const wantedPre = parsePrerelease(expected);
  if (!actual || !wanted || !actualPre || !wantedPre) {
    return undefined;
  }
  const core = compareVersions(actual, wanted);
  return core !== 0 ? core : comparePrerelease(actualPre, wantedPre);
}

/** True only when both versions parse and `reported` is strictly older. */
export function serverVersionOlderThan(reported: string | undefined, expected: string): boolean {
  if (!reported) {
    return false;
  }
  const order = compareReportedVersions(reported, expected);
  return order !== undefined && order < 0;
}
