import { execFile } from 'child_process';
import { createReadStream } from 'fs';
import * as fs from 'fs/promises';
import * as path from 'path';

/** Larger than any report ripr writes; VS Code itself stops syncing a document at 50 MB. */
export const MAX_REPORT_BYTES = 64 * 1024 * 1024;

/**
 * Reads a saved ripr report, or returns `undefined` when there is none.
 *
 * Reports are read while a folder opens, before it is trusted, and a
 * repository can check in a link at a report's name. Only a regular file of
 * bounded size is read, so such a link cannot stall the extension host or fill
 * its memory. The limit holds while reading too: some files, such as those in
 * `/proc`, report a size of 0 and still supply far more.
 */
export async function readReportFile(
  filePath: string,
  maxBytes = MAX_REPORT_BYTES
): Promise<string | undefined> {
  try {
    const stats = await fs.stat(filePath);
    if (!stats.isFile()) {
      throw new Error(`${filePath} is not a regular file.`);
    }
    if (stats.size > maxBytes) {
      throw new Error(`${filePath} is ${stats.size} bytes, over the ${maxBytes} byte limit.`);
    }
    // `end` is inclusive, so this reads at most one byte past the limit.
    const chunks: Buffer[] = [];
    let bytes = 0;
    for await (const chunk of createReadStream(filePath, { end: maxBytes })) {
      chunks.push(chunk as Buffer);
      bytes += (chunk as Buffer).length;
    }
    if (bytes > maxBytes) {
      throw new Error(`${filePath} supplies more than its reported ${stats.size} bytes, over the ${maxBytes} byte limit.`);
    }
    return Buffer.concat(chunks, bytes).toString('utf8');
  } catch (error) {
    if (isFileNotFound(error)) {
      return undefined;
    }
    throw error;
  }
}

/**
 * Reads a file the extension shows status from. A report under `target/ripr`
 * counts only when a command in this checkout wrote it: one that Git tracks
 * came with the repository and can describe another checkout, so it is an
 * error that names the next step (#17514). `ripr.toml` is read as it is.
 */
export async function readWorkspaceFile(filePath: string): Promise<string | undefined> {
  const contents = await readReportFile(filePath);
  const isReport = /[\\/]target[\\/]ripr[\\/]/.test(filePath);
  if (contents !== undefined && isReport && !(await isKnownUntracked(filePath))) {
    throw new Error(
      `${filePath} is not used, because Git tracks it or could not say whether it does. `
      + 'Run `git rm --cached` on it, then rerun the command that writes it.'
    );
  }
  return contents;
}

/**
 * Whether Git answers that it does not track `filePath`, in any letter case.
 * A folder outside every repository has no tracked files. Any other failure is
 * no answer. The folder goes in `-C`, not in `cwd`, because Windows looks for
 * the `git` program in the working directory first.
 */
function isKnownUntracked(filePath: string): Promise<boolean> {
  const args = [
    '-c', 'core.fsmonitor=false',
    '-c', 'safe.bareRepository=explicit',
    '-C', path.dirname(filePath),
    'ls-files', '-z', '--', `:(icase,literal)${path.basename(filePath)}`
  ];
  const env: NodeJS.ProcessEnv = { ...process.env, LC_ALL: 'C', GIT_OPTIONAL_LOCKS: '0' };
  for (const name of ['GIT_DIR', 'GIT_WORK_TREE', 'GIT_COMMON_DIR', 'GIT_INDEX_FILE', 'GIT_OBJECT_DIRECTORY']) {
    delete env[name];
  }
  const options = { cwd: path.dirname(process.execPath), env, timeout: 10_000, windowsHide: true };
  return new Promise((resolve) => {
    execFile('git', args, options, (error, stdout, stderr) => {
      resolve(error === null ? stdout === '' : stderr.includes('not a git repository'));
    });
  });
}

export function isFileNotFound(error: unknown): boolean {
  return typeof error === 'object' && error !== null && 'code' in error
    && (error as { code?: unknown }).code === 'ENOENT';
}
