import { promises as fs } from 'fs';
import { win32 } from 'path';

// Same terminal control ranges as ripr's needs_terminal_escape. ZWJ/ZWNJ
// may be real filename characters.
const unsafeText = /[\p{Cc}"\\\u061c\u180e\u200b\u200e\u200f\u2028-\u202e\u2060-\u2064\u2066-\u2069\ufeff\ufff9-\ufffb\u{e0000}-\u{e007f}\u{e0100}-\u{e01ef}]/u;

interface ProjectCopyTarget {
  root?: string;
  command?: string;
  shell?: unknown;
  project_verify?: unknown;
}

/** The extension can receive a command target from outside the server. Only
 * copy a form reproduced from bounded argv in a real, selected project. */
export async function copiedProjectPytestCommand(
  target: ProjectCopyTarget,
  roots: readonly string[],
  realpath: (cwd: string) => Promise<string> = fs.realpath
): Promise<string | undefined> {
  const route = target.project_verify;
  if (target.root !== '.' || !route || typeof route !== 'object' || !('cwd' in route) ||
      !('args' in route) || !('program' in route) || route.program !== 'python' ||
      !Array.isArray(route.args) || route.args.length !== 3 ||
      route.args[0] !== '-m' || route.args[1] !== 'pytest') {
    return undefined;
  }
  const cwd = route.cwd;
  const selector = route.args[2];
  if (typeof cwd !== 'string' || typeof selector !== 'string' ||
      !/^(?:[A-Za-z]:\/|\/\/[^/]+\/[^/]+)/.test(cwd) ||
      /^(?:\/\/[?.]\/)/.test(cwd) || unsafeText.test(cwd + selector) ||
      cwd.split('/').some(part => /[. ]$/.test(part)) ||
      /^[-@/]/.test(selector)) {
    return undefined;
  }
  const [file, name, ...extra] = selector.split('::');
  if (extra.length || !file.endsWith('.py') || file.includes(':') ||
      file.split('/').some(part => !part || /[. ]$/.test(part)) ||
      !name || !/^[_\p{ID_Start}][_\p{ID_Continue}]*$/u.test(name)) {
    return undefined;
  }
  const selected = roots.some(root => {
    if (!win32.isAbsolute(root)) return false;
    const relative = win32.relative(root, cwd);
    return relative !== '' && relative !== '..' &&
      !relative.startsWith('..\\') && !win32.isAbsolute(relative);
  });
  if (!selected || (target.shell !== 'powershell' && target.shell !== 'bash')) {
    return undefined;
  }
  try {
    if (win32.relative(cwd, await realpath(cwd)) !== '') {
      return undefined;
    }
  } catch {
    return undefined;
  }
  const psLiteral = (value: string) => "'" + value.replace(/['\u2018-\u201b]/gu, c => c + c) + "'";
  const bashArg = (value: string) => /^[A-Za-z0-9._/:-]+$/.test(value)
    ? value : "'" + value.replace(/'/g, "'\\''") + "'";
  let expected: string;
  if (target.shell === 'powershell') {
    expected = `powershell.exe -NoProfile -NonInteractive -Command { $ErrorActionPreference = 'Stop'; Set-Location -LiteralPath ${psLiteral(cwd)}; python.exe -m pytest ${psLiteral(selector)}; exit $LASTEXITCODE }`;
  } else if (target.shell === 'bash') {
    expected = `(cd -P -- ${bashArg(cwd)} && MSYS2_ARG_CONV_EXCL='*' python -m pytest ${bashArg(selector)})`;
  } else {
    return undefined;
  }
  return target.command === expected ? expected : undefined;
}
