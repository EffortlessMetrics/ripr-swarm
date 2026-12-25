import * as fs from 'fs/promises';

/** Larger than any report ripr writes; VS Code itself stops syncing a document at 50 MB. */
export const MAX_REPORT_BYTES = 64 * 1024 * 1024;

/**
 * Reads a saved ripr report, or returns `undefined` when there is none.
 *
 * Reports are read while a folder opens, before it is trusted, and a
 * repository can check in a link at a report's name. Only a regular file of
 * bounded size is read, so such a link cannot stall the extension host or fill
 * its memory.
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
    return await fs.readFile(filePath, 'utf8');
  } catch (error) {
    if (isFileNotFound(error)) {
      return undefined;
    }
    throw error;
  }
}

export function isFileNotFound(error: unknown): boolean {
  return typeof error === 'object' && error !== null && 'code' in error
    && (error as { code?: unknown }).code === 'ENOENT';
}
