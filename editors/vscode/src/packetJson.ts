/**
 * Shared JSON/path helpers used by the first-PR packet reader, the
 * actionable-gap-queue reader, and the clipboard commands.
 *
 * Extracted from client.ts as part of the decomposition wave (#2438/#2552).
 * These are pure functions with no `this` dependence and no VS Code API calls.
 */

import * as path from 'path';

/**
 * Join a workspace root with a forward-slash relative path.
 */
export function setupFilePath(workspaceRoot: string, relativePath: string): string {
  return path.join(workspaceRoot, relativePath);
}

/**
 * Extract non-empty string values from a record's values.
 */
export function stringValues(value: Record<string, unknown> | undefined): string[] {
  if (!value) {
    return [];
  }
  return Object.values(value).filter(
    (child): child is string => typeof child === 'string' && child.trim() !== ''
  );
}

/**
 * Check if a command contains shell metacharacters that could inject.
 *
 * Refused anywhere: line breaks, NUL, `` ` ``, `;`, `&`, `|`, `\`, `"` and
 * the typographic quotes PowerShell treats as quotes (U+2018..U+201F). The
 * server's `shell_arg` emits none of them outside a single-quoted span, and
 * with them gone a single-quoted span means the same thing in bash, zsh,
 * fish and PowerShell: nothing inside it expands.
 *
 * Control and invisible formatting characters (`ripr`'s
 * `needs_terminal_escape` set) are refused anywhere too: they act on
 * the terminal the command is pasted into, or hide part of it.
 *
 * Refused outside single-quoted spans: `$`, `(` and `)`, which open command
 * and process substitution (`$(cmd)`, `<(cmd)`, `>(cmd)`; #4225). The server
 * quotes all three, so a quoted gap id such as `'len(x)>0'` still passes.
 * An unterminated span is refused.
 *
 * With `windowsQuoting` (the server runs on Windows, #9659) the console
 * double-quoted spans `windows_console_quote` writes are accepted as well,
 * and a bare `^` (cmd.exe's escape character) is refused outside every span.
 * A single-quoted span holding `<` or `>` is refused too: cmd.exe reads them
 * as redirects, since `'` does not quote there (#9738).
 * Callers pass `isWindowsHost()`: the server quotes for its own host.
 */
export function hasUnsafeShellMetacharacter(command: string, windowsQuoting = false): boolean {
  if (TERMINAL_CONTROL.test(command)) {
    return true;
  }
  // Single-quoted spans are skipped as a whole so a `"` inside one is still
  // refused and cannot pair up with a later `"` as a console-quoted span.
  const checked = windowsQuoting
    ? command.replace(WINDOWS_QUOTED_OR_SINGLE_SPAN, (span) => (span.startsWith("'") ? span : 'X'))
    : command;
  if (/[\r\n\0`;&|\\"\u2018-\u201f]/.test(checked) || (windowsQuoting && checked.includes('^'))) {
    return true;
  }
  const spans = checked.split("'");
  // cmd.exe does not treat `'` as a quote, so on Windows a `<` or `>` inside
  // the single-quote form (printed for `$`/backtick values) is a live
  // redirect there (#9738).
  return spans.length % 2 === 0
    || spans.some((span, index) => index % 2 === 0 && /[$()]/.test(span))
    || (windowsQuoting && spans.some((span, index) => index % 2 === 1 && /[<>]/.test(span)));
}

const TERMINAL_CONTROL =
  /[\u0000-\u0008\u000a-\u001f\u007f-\u009f\u061c\u180e\u200b\u200e\u200f\u2028-\u202e\u2060-\u2064\u2066-\u2069\ufeff\ufff9-\ufffb\u{e0000}-\u{e007f}\u{e0100}-\u{e01ef}]/u;

/**
 * One span in the Windows console form the server's `windows_console_quote`
 * writes (`crates/ripr/src/agent/loop_commands.rs`): double quotes, interior
 * `"` doubled. The server never emits this form for a value holding `$` or a
 * backtick, which PowerShell and Git Bash expand inside double quotes. Line
 * breaks, NUL and the typographic quotes PowerShell reads as quotes are refused
 * as in the POSIX form. A backslash run is literal inside the span only where
 * no `"` follows it; before the closing quote the run must be even (the server
 * doubles a trailing run), since an odd run escapes that quote for native argv
 * and Git Bash and would hide what follows from this check. `%` and `!` are
 * accepted: they are literal in PowerShell (the VS Code terminal default) and
 * native argv. cmd.exe `%NAME%` expansion and interactive Git Bash history
 * expansion of `!` are the documented limits of the server's console form
 * (#9659), the same quoting decision the CLI makes; they rewrite the argument
 * inside its quotes but cannot start another command.
 */
const WINDOWS_QUOTED_OR_SINGLE_SPAN =
  /'[^']*'|"(?:[^"\\$`\r\n\0\u2018-\u201f]|""|\\+(?=[^"\\]))*(?:\\\\)*"/g;

/** Whether this extension host runs the server on Windows, where `shell_arg` quotes for the console. */
export function isWindowsHost(): boolean {
  return process.platform === 'win32';
}

/**
 * Test-runner verify commands the preview-language producers emit, which the
 * editor may offer to copy: Python's pytest and unittest routes, and the
 * TypeScript launchers that run only the package's installed binary
 * (RIPR-SPEC-0085). `npx` without `--no-install` and `bunx` are absent on
 * purpose: they fetch a missing package from the registry. Pytest may run
 * under the project's own POSIX venv interpreter (`.venv/bin/python`,
 * `venv/bin/python`; RIPR-SPEC-0028, #13801), matching the server's
 * `PYTEST_VERIFY_INTERPRETERS`.
 */
export const TEST_RUNNER_VERIFY_COMMAND_PREFIXES: readonly string[] = [
  'python -m pytest',
  '.venv/bin/python -m pytest',
  'venv/bin/python -m pytest',
  'pytest',
  'python -m unittest',
  // Longer Jest prefixes come first so they are matched first. They hold the
  // two options a producer emits: coverage off (#17346) and a literal path in
  // place of a pattern (#20657).
  ...['jest --coverage=false --runTestsByPath', 'jest --coverage=false', 'jest', 'vitest run', 'ava', 'mocha'].flatMap((bin) => [
    `npx --no-install ${bin}`,
    `pnpm exec ${bin}`,
    `yarn ${bin}`,
    `bun run ${bin}`
  ]),
  'bun test',
  'node --test',
  'npm test --',
  'pnpm test --',
  'yarn test'
];

/**
 * A test-runner verify command names package-relative test paths and node ids,
 * as the LSP's `command_payload_is_safe` requires: an option token could load
 * a config, plugin or module beyond the one test the packet points at (except
 * the package-local config the producer copies from `scripts.test`), and an
 * absolute, home or parent path (`/`, `C:`, `~`, `..`) could run tests outside
 * the producer's package-local scope.
 */
export function testRunnerCommandLeavesScope(normalized: string): boolean {
  const command = withoutScriptConfig(normalized);
  const prefix = TEST_RUNNER_VERIFY_COMMAND_PREFIXES.find((candidate) =>
    command === candidate || command.startsWith(`${candidate} `)
  );
  if (prefix === undefined) {
    return false;
  }
  return normalized.includes('../')
    || normalized.includes('..\\')
    || command.slice(prefix.length).split(' ').some((word) => {
      // Every quote goes: `''-p` and `"-p"` both reach the runner as `-p`.
      const bare = word.replace(/['"]/g, '');
      return /^[-/\\~]/.test(bare) || /^[A-Za-z]:/.test(bare) || bare === '..';
    });
}

/**
 * The command without the one `--config <path>` the TypeScript producer puts
 * directly after `jest` or `vitest run` when `scripts.test` names a config
 * (#17346); for Jest its `--coverage=false` must follow. The path must pass
 * the server's `verify_config_path_is_package_local` test: package-local,
 * literal in every supported shell and not an option. Anything else is left in
 * place, where the leading `-` is refused.
 */
function withoutScriptConfig(command: string): string {
  const match = /^((?:npx --no-install|pnpm exec|yarn|bun run) (?:jest|vitest run)) --config (?:'([^']*)'|"([^"]*)"|([^\s'"]+))( .*)?$/.exec(command);
  const config = match?.[2] ?? match?.[3] ?? match?.[4];
  if (match === null || config === undefined) {
    return command;
  }
  const rest = match[5] ?? '';
  const packageLocal = /^[A-Za-z0-9._@+][A-Za-z0-9._/@+ -]*$/.test(config)
    && config.trim() === config
    && !config.split('/').includes('..');
  const inPlace = match[1].endsWith('vitest run') || `${rest} `.startsWith(' --coverage=false ');
  return packageLocal && inPlace ? `${match[1]}${rest}` : command;
}

/**
 * Whether a server-rendered `(cd -P -- <root> && <test-runner>)` verify form
 * names a workspace-local package directory and a bounded test-runner command.
 */
export function rootedTestRunnerVerifyCommandIsSafe(
  command: string,
  redirectRoots: readonly string[]
): boolean {
  const trimmed = command.trim();
  const match = /^\(cd -P -- (.+) && (.+)\)$/.exec(trimmed);
  if (!match) {
    return false;
  }
  // Only the runner is scanned. The wrapper's own `(`, `&&` and `)` are fixed
  // by the pattern, and the root token must equal the server's quoting of a
  // selected root below, so neither can carry an operator of its own.
  const [, rootToken, inner] = match;
  if (hasUnsafeShellMetacharacter(inner, isWindowsHost()) || inner.includes('<') || inner.includes('>')) {
    return false;
  }
  const rootMatches = redirectRoots.some((root) => {
    if (!path.isAbsolute(root)) {
      return false;
    }
    const displayRoot = path.normalize(root).replace(/\\/g, '/');
    if (/[\r\n\0`\\"'\u2018-\u201f]/.test(displayRoot)) {
      return false;
    }
    return rootToken === serverShellArg(displayRoot);
  });
  if (!rootMatches) {
    return false;
  }
  const normalizedInner = inner.trim().replace(/\s+/g, ' ');
  return normalizedInner !== ''
    && !testRunnerCommandLeavesScope(normalizedInner)
    && TEST_RUNNER_VERIFY_COMMAND_PREFIXES.some((prefix) =>
      normalizedInner === prefix || normalizedInner.startsWith(`${prefix} `)
    );
}

/**
 * Quote one argument exactly as the server's `shell_arg`
 * (`crates/ripr/src/agent/loop_commands.rs`): bare when every character is in
 * `[A-Za-z0-9._/:-]`; on Windows, double-quoted with `"` doubled and a trailing
 * backslash run doubled, unless the value holds `$` or a backtick; otherwise
 * single-quoted with `'` written as `'\''`.
 */
export function serverShellArg(value: string, windows: boolean = isWindowsHost()): string {
  if (/^[A-Za-z0-9._/:-]+$/.test(value)) {
    return value;
  }
  if (windows && !/[$`]/.test(value)) {
    const trailing = /\\*$/.exec(value)?.[0] ?? '';
    return `"${value.replace(/"/g, '""')}${trailing}"`;
  }
  return `'${value.replace(/'/g, "'\\''")}'`;
}

/**
 * Whether the tail of a `> file` redirect writes a file under
 * `<displayRoot>/target/ripr/`, as the server's `redirect_target_is_ripr_artifact`
 * requires of the redirect it anchors under the command's `--root` (#4001).
 *
 * `displayRoot` is the forward-slash spelling the command's own `--root`
 * names, so a redirect under another spelling or another root is refused, as
 * is a relative target: it would follow the terminal's directory. The tail
 * must be exactly the server's `shell_arg` rendering of one path, with no
 * empty, `.` or `..` segment below the root. A segment ending in a dot or a
 * space, or holding `:`, names some other file on Windows. Callers check the
 * text before the redirect with `hasUnsafeShellMetacharacter`; this function
 * owns the tail.
 */
export function redirectTargetIsRiprArtifact(
  tail: string,
  displayRoot: string,
  windowsQuoting = false
): boolean {
  const target = redirectTailPath(tail, windowsQuoting);
  if (target === undefined || serverShellArg(target, windowsQuoting) !== tail) {
    return false;
  }
  const artifacts = `${displayRoot.replace(/\/$/, '')}/target/ripr/`;
  return target.startsWith(artifacts)
    && target.slice(artifacts.length).split('/').every((segment) => !/^$|[. ]$|:/.test(segment));
}

/**
 * The path a redirect tail names: one bare `shell_arg` token, or one
 * single-quoted span (or, with `windowsQuoting`, one console double-quoted
 * span, which never needs an interior `""` for a Windows path, and refuses
 * `%` and `!` there). The quoted span may hold a workspace path's `&`, `;` or
 * `$`, since callers compare it with a local root (#4225). Line breaks,
 * backslashes and typographic quotes are refused, since they end or escape
 * the span in some shell (fish reads `\'` inside single quotes as an escape;
 * PowerShell closes a span on U+2018..U+201B).
 */
function redirectTailPath(tail: string, windowsQuoting = false): string | undefined {
  const quoted = /^'([^']*)'$/.exec(tail) ?? (windowsQuoting ? /^"([^"$`]*)"$/.exec(tail) : null);
  const target = quoted ? quoted[1] : /^[A-Za-z0-9._/:-]+$/.test(tail) ? tail : undefined;
  // cmd.exe expands `%NAME%` (and delayed `!NAME!`) even inside quotes, so on
  // Windows such a target could name a path outside the workspace.
  return target === undefined || target === '' || /[\r\n\0\\\u2018-\u201f]/.test(target)
    || (windowsQuoting && /[%!]/.test(target))
    ? undefined
    : target;
}

/**
 * Split `command` at its one stdout redirect, ` > <tail>`. Only the spans a
 * shell leaves literal are skipped (single quotes, and with `windowsQuoting`
 * console double quotes), so a quoted `>` is argument data. `undefined` when
 * an unquoted `<` or any operator other than a spaced `>` (`>>`, `2>`, `>f`)
 * is there. The tail is returned as written; its own checks refuse a second
 * redirect, since a tail must be one token.
 */
export function splitStdoutRedirect(
  command: string,
  windowsQuoting = false
): { body: string; tail?: string } | undefined {
  let quote: string | undefined;
  for (let index = 0; index < command.length; index += 1) {
    const character = command[index];
    if (quote !== undefined) {
      if (character === quote) {
        quote = undefined;
      }
    } else if (character === "'" || (windowsQuoting && character === '"')) {
      quote = character;
    } else if (character === '<') {
      return undefined;
    } else if (character === '>') {
      return command[index - 1] === ' ' && command[index + 1] === ' '
        ? { body: command.slice(0, index - 1), tail: command.slice(index + 2) }
        : undefined;
    }
  }
  return { body: command };
}

/**
 * Whether every shell redirect in `command` writes inside the workspace
 * (#4265). Call it only on a command `hasUnsafeShellMetacharacter` accepts:
 * with `"` and `\` refused, single quotes alone delimit the spans a shell
 * leaves literal, so a quoted `>` (a gap id such as `'amount>=threshold'`,
 * or a quoted `--verify-command`) is not a redirect.
 *
 * Outside those spans there is no `<`, and at most one `>`, written ` > `
 * and followed by exactly one final token: no `>>`, `2>`, second redirect or
 * trailing argument. The target is either relative with no `..` segment and
 * no `:` (a drive-relative `C:x` leaves the directory), or absolute under
 * one of `roots`. With `windowsQuoting`, a console double-quoted span is
 * literal too (call it on a command `hasUnsafeShellMetacharacter` accepts
 * with the same flag, so the two span kinds cannot interleave).
 */
export function redirectStaysInWorkspace(
  command: string,
  roots: readonly string[],
  windowsQuoting = false
): boolean {
  const split = splitStdoutRedirect(command, windowsQuoting);
  if (split === undefined) {
    return false;
  }
  if (split.tail === undefined) {
    return true;
  }
  const target = redirectTailPath(split.tail, windowsQuoting);
  if (target === undefined || target.split('/').includes('..')) {
    return false;
  }
  if (!path.isAbsolute(target) && !path.posix.isAbsolute(target)) {
    return !target.includes(':');
  }
  const normalized = normalizePath(target);
  return roots.some((root) => normalized.startsWith(`${normalizePath(root).replace(/\/$/, '')}/`));
}

/**
 * Normalize a path for cross-platform comparison.
 */
export function normalizePath(value: string): string {
  const normalized = path.normalize(value).replace(/\\/g, '/');
  return process.platform === 'win32' ? normalized.toLowerCase() : normalized;
}

/**
 * Check if two paths resolve to the same workspace root.
 */
export function sameWorkspaceRoot(left: string, right: string): boolean {
  return normalizePath(path.resolve(left)) === normalizePath(path.resolve(right));
}

/**
 * Check if a root matches the workspace root (handles '.' and relative paths).
 */
export function rootMatchesWorkspace(root: string | undefined, workspaceRoot: string): boolean {
  if (!root || root === '.') {
    return true;
  }
  const resolvedRoot = path.isAbsolute(root)
    ? path.resolve(root)
    : path.resolve(workspaceRoot, root);
  return sameWorkspaceRoot(resolvedRoot, workspaceRoot);
}

/**
 * Get an object-typed field from a record.
 */
export function objectField(
  value: Record<string, unknown>,
  field: string
): Record<string, unknown> | undefined {
  const child = value[field];
  return child && typeof child === 'object' && !Array.isArray(child)
    ? (child as Record<string, unknown>)
    : undefined;
}

/**
 * Get a non-empty string field from a record.
 */
export function stringField(
  value: Record<string, unknown>,
  field: string
): string | undefined {
  const child = value[field];
  return typeof child === 'string' && child.trim() !== '' ? child : undefined;
}

/**
 * Get a string field that must be in an allowed set.
 */
export function boundedStringField(
  value: Record<string, unknown>,
  field: string,
  allowed: Set<string>
): string | undefined {
  const child = stringField(value, field);
  return child && allowed.has(child) ? child : undefined;
}

/**
 * Get the length of an array-typed field (0 if absent or not an array).
 */
export function arrayLength(value: Record<string, unknown>, field: string): number {
  const child = value[field];
  return Array.isArray(child) ? child.length : 0;
}

/**
 * Get a finite number field from a record.
 */
export function numberFieldValue(
  value: Record<string, unknown>,
  field: string
): number | undefined {
  const child = value[field];
  return typeof child === 'number' && Number.isFinite(child) ? child : undefined;
}
