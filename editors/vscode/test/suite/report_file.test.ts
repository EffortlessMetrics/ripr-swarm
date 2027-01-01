import * as assert from 'assert';
import { execFileSync } from 'child_process';
import * as fs from 'fs/promises';
import * as os from 'os';
import * as path from 'path';
import { readReportFile, readWorkspaceFile } from '../../src/reportFile';

suite('ripr report file reads', () => {
  let root: string;

  setup(async () => {
    root = await fs.mkdtemp(path.join(os.tmpdir(), 'ripr-report-file-'));
  });

  teardown(async () => {
    await fs.rm(root, { recursive: true, force: true });
  });

  test('reads a report, and a link to one', async () => {
    const report = path.join(root, 'report.json');
    await fs.writeFile(report, '{"kind":"x"}');
    assert.strictEqual(await readReportFile(report), '{"kind":"x"}');
    if (process.platform !== 'win32') {
      const link = path.join(root, 'link.json');
      await fs.symlink(report, link);
      assert.strictEqual(await readReportFile(link), '{"kind":"x"}');
    }
  });

  test('a missing report is undefined', async () => {
    assert.strictEqual(await readReportFile(path.join(root, 'absent.json')), undefined);
  });

  test('refuses a file over the limit and accepts one at it', async () => {
    const report = path.join(root, 'report.json');
    await fs.writeFile(report, '12345');
    assert.strictEqual(await readReportFile(report, 5), '12345');
    await assert.rejects(readReportFile(report, 4), /over the 4 byte limit/);
  });

  test('refuses a file that supplies more than its reported size', async function () {
    if (process.platform !== 'linux') {
      this.skip();
    }
    // A regular file of 0 bytes to `stat`, and longer than that to a reader.
    const link = path.join(root, 'proc.json');
    await fs.symlink('/proc/self/status', link);
    assert.strictEqual((await fs.stat(link)).size, 0);
    await assert.rejects(readReportFile(link, 16), /over the 16 byte limit/);
    const whole = await readReportFile(link);
    assert.ok(whole !== undefined && whole.length > 16);
  });

  test('refuses a folder and a device', async () => {
    await assert.rejects(readReportFile(root), /is not a regular file/);
    if (process.platform !== 'win32') {
      const link = path.join(root, 'device.json');
      await fs.symlink('/dev/null', link);
      await assert.rejects(readReportFile(link), /is not a regular file/);
    }
  });

  test('a saved report counts only when Git does not track it', async () => {
    const reports = path.join(root, 'target', 'ripr', 'reports');
    const report = path.join(reports, 'start-here.json');
    const config = path.join(root, 'ripr.toml');
    await fs.mkdir(reports, { recursive: true });
    await fs.writeFile(report, '{}');
    await fs.writeFile(config, '# settings');
    const git = (...args: string[]): void => {
      execFileSync('git', ['-C', root, ...args], { stdio: 'pipe' });
    };
    assert.strictEqual(await readWorkspaceFile(report), '{}', 'no repository');
    git('init');
    git('add', 'ripr.toml');
    assert.strictEqual(await readWorkspaceFile(report), '{}', 'untracked');
    git('add', '--force', '.');
    await assert.rejects(readWorkspaceFile(report), /Run `git rm --cached` on it/);
    assert.strictEqual(await readWorkspaceFile(config), '# settings');
    assert.strictEqual(await readWorkspaceFile(path.join(reports, 'absent.json')), undefined);
  });

  test('a saved report under another spelling or a repository-like folder is not used', async () => {
    const git = (...args: string[]): void => {
      execFileSync('git', ['-C', root, ...args], { stdio: 'pipe' });
    };
    const report = path.join(root, 'target', 'ripr', 'reports', 'start-here.json');
    await fs.mkdir(path.dirname(report), { recursive: true });
    await fs.writeFile(report, '{}');
    git('init');
    assert.strictEqual(await readWorkspaceFile(report), '{}', 'untracked');

    // The index can spell a folder another way than the disk does.
    const id = execFileSync('git', ['-C', root, 'hash-object', '-w', report], { encoding: 'utf8' }).trim();
    git('update-index', '--add', '--cacheinfo', `100644,${id},Target/RIPR/reports/start-here.json`);
    await assert.rejects(readWorkspaceFile(report), /is not used/, 'other letter case');
    git('rm', '--cached', '--quiet', 'Target/RIPR/reports/start-here.json');
    assert.strictEqual(await readWorkspaceFile(report), '{}', 'untracked again');

    for (const entry of ['HEAD', 'objects', 'refs']) {
      await fs.writeFile(path.join(root, 'target', entry), '');
    }
    await assert.rejects(readWorkspaceFile(report), /is not used/, 'repository layout below the work tree');
  });
});
