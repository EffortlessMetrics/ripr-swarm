// Scratch: drive the packaged VSIX in a real VS Code on a seeded repo.
// usage: node run.cjs <repoCheckout> <vsix> <workspace> <relFile> <outDir> <riprExe|PATH>
const path = require('path'); const fs = require('fs'); const cp = require('child_process');
const [repo, vsix, workspace, relFile, outDir, server] = process.argv.slice(2);
const te = require(path.join(repo, 'editors/vscode/node_modules/@vscode/test-electron'));
(async () => {
  const tmp = process.env.RUNNER_TEMP || require('os').tmpdir();
  const ext = path.join(tmp, 'vx'); const user = path.join(tmp, 'vu-' + path.basename(outDir));
  fs.mkdirSync(path.join(user, 'User'), { recursive: true }); fs.mkdirSync(outDir, { recursive: true });
  const settings = { 'ripr.baseRef': process.env.WINPROBE_BASE || 'HEAD', 'ripr.diagnosticProfile': 'full', 'ripr.server.autoDownload': false,
    'security.workspace.trust.enabled': false, 'telemetry.telemetryLevel': 'off', 'update.mode': 'none' };
  if (server !== 'PATH') settings['ripr.server.path'] = server;
  fs.writeFileSync(path.join(user, 'User', 'settings.json'), JSON.stringify(settings));
  const exe = await te.downloadAndUnzipVSCode('stable');
  const [cli, ...args] = te.resolveCliArgsFromVSCodeExecutablePath(exe);
  const r = cp.spawnSync(cli, [...args, '--extensions-dir', ext, '--install-extension', vsix, '--force'],
    { encoding: 'utf8', shell: process.platform === 'win32' });
  console.log('install:', r.status, (r.stdout || '').trim(), (r.stderr || '').trim().slice(-400));
  let code = 0;
  try {
    await te.runTests({ vscodeExecutablePath: exe, extensionDevelopmentPath: path.join(__dirname, 'dummy'),
      extensionTestsPath: path.join(__dirname, 'suite.cjs'),
      extensionTestsEnv: { WINPROBE_OUT: outDir, WINPROBE_FILE: relFile },
      launchArgs: ['--folder-uri=' + require('url').pathToFileURL(workspace).href.replace(/[()'&!^]/g, (c) => '%' + c.charCodeAt(0).toString(16)), '--extensions-dir', ext, '--user-data-dir', user, '--disable-workspace-trust', '--disable-gpu'] });
  } catch (e) { console.log('runTests error:', String(e).slice(0, 500)); code = 1; }
  // keep the extension log
  const walk = (d) => fs.existsSync(d) ? fs.readdirSync(d, { withFileTypes: true }).flatMap((e) => e.isDirectory() ? walk(path.join(d, e.name)) : [path.join(d, e.name)]) : [];
  for (const f of walk(path.join(user, 'logs'))) {
    if (/ripr|exthost\.log|renderer\.log/i.test(f)) fs.copyFileSync(f, path.join(outDir, f.replace(/[\\/:]/g, '_').slice(-120)));
  }
  process.exit(code);
})();
