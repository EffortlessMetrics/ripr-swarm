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
 * Whether no repository can have brought `filePath`: no folder above it is a
 * work tree, or Git answers that it does not track the file. Everything else,
 * a message on stderr included, is no answer.
 *
 * The file is asked for by its name in its folder, which covers a link, and by
 * its place in the work tree in any letter case, since a case-insensitive disk
 * opens another spelling of the folders too. The folder goes in `-C`, not in
 * `cwd`, because Windows looks for the `git` program in the working directory
 * first. Reports are read before a folder is trusted, so Git may neither fetch
 * nor start a file monitor.
 */
async function isKnownUntracked(filePath: string): Promise<boolean> {
  let realPath: string;
  let workTree: string | undefined;
  try {
    realPath = await fs.realpath(filePath);
    for (const linkOrTarget of [path.dirname(filePath), path.dirname(realPath)]) {
      const found = await workTreeAbove(await fs.realpath(linkOrTarget));
      if (found === 'unclear') {
        return false;
      }
      workTree = found ?? workTree;
    }
  } catch {
    return false;
  }
  if (workTree === undefined) {
    return true;
  }
  const inWorkTree = path.relative(workTree, realPath).split(path.sep).join('/');
  return await gitListsNothing(path.dirname(filePath), [
    `:(icase,literal)${path.basename(filePath)}`,
    ...(inWorkTree.startsWith('../') || path.isAbsolute(inWorkTree) ? [] : [`:(top,icase,literal)${inWorkTree}`])
  ]);
}

/**
 * The nearest folder from `start` up that holds a `.git` entry. `unclear` when
 * a folder on the way has the layout of a Git repository itself: Git could
 * then answer from that folder instead of from the work tree around it.
 */
async function workTreeAbove(start: string): Promise<string | 'unclear' | undefined> {
  for (let folder = start; ; folder = path.dirname(folder)) {
    if (await exists(path.join(folder, '.git'))) {
      return folder;
    }
    if (await exists(path.join(folder, 'HEAD'))
      && (await exists(path.join(folder, 'commondir'))
        || (await exists(path.join(folder, 'objects')) && await exists(path.join(folder, 'refs'))))) {
      return 'unclear';
    }
    if (path.dirname(folder) === folder) {
      return undefined;
    }
  }
}

async function exists(entry: string): Promise<boolean> {
  try {
    await fs.lstat(entry);
    return true;
  } catch (error) {
    if (isFileNotFound(error)) {
      return false;
    }
    throw error;
  }
}

function gitListsNothing(folder: string, pathspecs: string[]): Promise<boolean> {
  const args = [
    '-c', 'core.fsmonitor=false',
    '-c', 'safe.bareRepository=explicit',
    '-C', folder,
    'ls-files', '-z', '--', ...pathspecs
  ];
  const env: NodeJS.ProcessEnv = {
    ...process.env,
    GIT_OPTIONAL_LOCKS: '0',
    GIT_ADVICE: '0',
    GIT_NO_LAZY_FETCH: '1',
    // Git before 2.45 does not know the line above. This allows no protocol.
    GIT_ALLOW_PROTOCOL: ''
  };
  for (const name of ['GIT_DIR', 'GIT_WORK_TREE', 'GIT_COMMON_DIR', 'GIT_INDEX_FILE', 'GIT_OBJECT_DIRECTORY']) {
    delete env[name];
  }
  const options = { cwd: path.dirname(process.execPath), env, timeout: 10_000, windowsHide: true };
  return new Promise((resolve) => {
    execFile('git', args, options, (error, stdout, stderr) => {
      resolve(error === null && stdout === '' && stderr === '');
    });
  });
}

export function isFileNotFound(error: unknown): boolean {
  return typeof error === 'object' && error !== null && 'code' in error
    && (error as { code?: unknown }).code === 'ENOENT';
}
