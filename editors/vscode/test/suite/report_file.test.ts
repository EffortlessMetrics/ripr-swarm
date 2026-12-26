import * as assert from 'assert';
import * as fs from 'fs/promises';
import * as os from 'os';
import * as path from 'path';
import { readReportFile } from '../../src/reportFile';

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
});
