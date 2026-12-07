// Offline behavior controls for explicit provisioning. Tool executables are
// fixtures; passing this suite does not establish a usable Rust/editor runtime.
'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const cp = require('node:child_process');
const { test } = require('node:test');
const { parseArgs, provision, compilerIdentity, selectNextestRelease, findCommand,
  nativeRun } = require('./provision-dev.cjs');

const SOURCE_ROOT = path.resolve(__dirname, '..');
const FIXTURE_ARCH = process.arch === 'arm64' ? 'arm64' : 'x64';
const HOST = (FIXTURE_ARCH === 'arm64' ? 'aarch64' : 'x86_64') + '-unknown-linux-gnu';
const PIN = '1.95.0';
const STABLE = '1.99.1';
const COMPONENTS = ['clippy', 'llvm-tools-preview', 'rust-src', 'rustfmt'];
const NATIVE = process.platform === 'linux';
const UNIX = process.platform !== 'win32';
const RELEASE_METADATA_URL = 'https://raw.githubusercontent.com/nextest-rs/release-meta/main/releases.json';
const sha256 = bytes => crypto.createHash('sha256').update(bytes).digest('hex');

function nextestMetadata(version = '0.9.121', host = HOST) {
  const selector = version.split('.').slice(0, 2).join('.');
  const url = 'https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-'
    + version + '/cargo-nextest-' + version + '-' + host + '.tar.gz';
  return { projects: { 'cargo-nextest': { latest: selector, ranges: {
    [selector]: { latest: version, is_prerelease: false, versions: {
      [version]: { status: 'active', metadata: null,
        locations: [{ target: host, format: 'tar.gz', url,
          checksums: { sha256: sha256(JSON.stringify({ nextest: version })) } }] },
    } },
  } } } };
}

// One small native tool model owns independent installed state. Unknown commands
// fail so a new build/download path cannot silently become a successful no-op.
function nativeToolMain(runtime = {}) {
  const process = runtime.process ?? globalThis.process;
  const fs = require('node:fs');
  const path = require('node:path');
  const crypto = require('node:crypto');
  const cp = require('node:child_process');
  const statePath = process.env.RIPR_PROVISION_TEST_STATE;
  const state = JSON.parse(fs.readFileSync(statePath, 'utf8'));
  const args = process.argv.slice(2);
  const command = path.basename(process.argv[1]);
  const save = () => fs.writeFileSync(statePath, JSON.stringify(state));
  const fail = (message, code = 91) => {
    process.stderr.write(message + '\n');
    save();
    process.exit(code);
  };
  const output = text => { save(); process.stdout.write(text + '\n'); };
  const write = (name, text, mode) => {
    fs.mkdirSync(path.dirname(name), { recursive: true });
    fs.writeFileSync(name, text, mode === undefined ? undefined : { mode });
  };
  const executable = name => write(name, state.toolScript, 0o755);
  const exact = version => version + '-' + state.host;
  const selectedKey = selector => selector === 'stable' ? 'stable' :
    (/^\d+\.\d+\.\d+$/.test(selector) ? exact(selector) : selector);
  const sdk = () => {
    const key = path.basename(path.dirname(path.dirname(process.argv[1])));
    if (!state.sdks[key]) fail('fixture SDK is not installed: ' + key);
    return { key, value: state.sdks[key],
      root: path.join(process.env.RUSTUP_HOME, 'toolchains', key) };
  };
  const install = (selector, components) => {
    const key = selectedKey(selector);
    const release = key === 'stable' ? state.remoteStable : key.split('-')[0];
    const current = state.sdks[key] ?? { release, components: [] };
    current.release = release;
    current.components = [...new Set([...current.components, ...components])].sort();
    state.sdks[key] = current;
    const root = path.join(process.env.RUSTUP_HOME, 'toolchains', key);
    for (const name of ['rustc', 'cargo']) executable(path.join(root, 'bin', name));
    if (current.components.includes('rust-src')) {
      write(path.join(root, 'lib/rustlib/src/rust/library/core/src/lib.rs'), '// fixture source\n');
    }
    if (current.components.includes('llvm-tools-preview')) {
      for (const name of ['llvm-cov', 'llvm-profdata']) {
        executable(path.join(root, 'lib/rustlib', state.host, 'bin', name));
      }
    }
  };
  state.events.push({ command, executable: process.argv[1], args, cwd: process.cwd(),
    env: Object.fromEntries(['CARGO_HOME', 'RUSTUP_HOME', 'RUSTUP_TOOLCHAIN',
      'RUSTUP_AUTO_INSTALL', 'RUSTC', 'CARGO_BUILD_RUSTC', 'RUSTC_WRAPPER',
      'RUSTC_WORKSPACE_WRAPPER', 'CARGO_BUILD_RUSTC_WRAPPER',
      'CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER', 'TAR_OPTIONS', 'PATH',
      'npm_config_cache', 'NPM_CONFIG_CACHE', 'DEBIAN_FRONTEND'].map(key => [key, process.env[key] ?? null])) });
  save();
  if (state.failure?.command === command
    && (!state.failure.includes || args.includes(state.failure.includes))) {
    fail(state.failure.message ?? ('controlled native failure: ' + command), state.failure.status);
  }

  if (command === 'rustup') {
    if (args[0] === '--version') return output('rustup 1.29.1 (fixture)');
    if (args[0] === 'which') {
      const selector = args[args.indexOf('--toolchain') + 1];
      const key = selectedKey(selector);
      if (!state.sdks[key]) fail('toolchain is not installed: ' + selector, 1);
      const tool = args[args.length - 1];
      if (!['rustc', 'cargo'].includes(tool)) fail('unexpected which tool: ' + tool);
      return output(path.join(process.env.RUSTUP_HOME, 'toolchains', key, 'bin', tool));
    }
    if (args[0] === 'toolchain' && args[1] === 'install') {
      const selector = args[2];
      const components = [];
      args.forEach((arg, index) => {
        if (arg === '--component') components.push(...args[index + 1].split(','));
      });
      install(selector, components);
      if (selector === 'stable') state.stableRefreshes++;
      return output('fixture toolchain installed: ' + selector);
    }
    if (args[0] === 'component' && args[1] === 'add') {
      const at = args.indexOf('--toolchain');
      const selector = args[at + 1];
      if (!state.sdks[selectedKey(selector)]) fail('components need an installed SDK');
      const components = args.slice(2).filter((arg, index) =>
        index + 2 !== at && index + 2 !== at + 1);
      install(selector, components.flatMap(value => value.split(',')));
      return output('fixture components installed');
    }
    if (args[0] === 'component' && args[1] === 'list') {
      const selector = args[args.indexOf('--toolchain') + 1];
      const installed = state.sdks[selectedKey(selector)];
      if (!installed) fail('components need an installed SDK');
      return output(installed.components.map(value => value + ' (installed)').join('\n'));
    }
  }
  if (command === 'rustc') {
    const selected = sdk();
    if (args.join(' ') === '--print sysroot') return output(selected.root);
    if (args[0] === '-vV') return output('rustc ' + selected.value.release + ' (fixture)\n'
      + 'binary: rustc\ncommit-hash: same-release-' + selected.value.release + '\n'
      + 'host: ' + state.host + '\nrelease: ' + selected.value.release + '\nLLVM version: 21.1.0');
  }
  if (command === 'cargo') {
    const selected = sdk();
    if (args[0] === '-vV' || args[0] === '--version') {
      return output('cargo ' + selected.value.release + ' (fixture)');
    }
    if (['fmt', 'clippy'].includes(args[0]) && args.includes('--version')) {
      const component = args[0] === 'fmt' ? 'rustfmt' : 'clippy';
      if (!selected.value.components.includes(component)) fail('component absent: ' + component, 65);
      return output(component + ' 1.0.0 (fixture)');
    }
    if (args[0] === 'fetch' && args.includes('--locked')) {
      if (args.includes('--offline') && !state.cargoCached) {
        fail('locked dependency is unavailable while using offline mode', 101);
      }
      const manifest = args[args.indexOf('--manifest-path') + 1];
      if (!fs.existsSync(manifest)) fail('manifest was not passed literally: ' + manifest);
      state.cargoCached = true;
      state.fetches++;
      return output('fixture locked dependencies available');
    }
    if (args[0] === 'nextest' && args.includes('--version')) {
      const child = cp.spawnSync(path.join(process.env.CARGO_HOME, 'bin/cargo-nextest'),
        ['nextest', '--version'], { env: process.env, encoding: 'utf8' });
      process.stdout.write(child.stdout ?? '');
      process.stderr.write(child.stderr ?? '');
      process.exit(child.status ?? 1);
    }
  }
  if (command === 'llvm-cov' || command === 'llvm-profdata') {
    if (args[0] === '--version') return output('LLVM (fixture):\n  LLVM version 21.1.0');
  }
  if (command === 'cargo-nextest' && args.includes('--version')) {
    return output('cargo-nextest ' + process.env.RIPR_FIXTURE_NEXTEST_VERSION + ' (fixture)');
  }
  if (command === 'curl') {
    const url = args[args.length - 1];
    const destination = args[args.indexOf('--output') + 1];
    let bytes;
    if (url === 'https://raw.githubusercontent.com/nextest-rs/release-meta/main/releases.json') {
      bytes = state.oversizedMetadata ? ' '.repeat(4 * 1024 * 1024 + 1)
        : state.metadataText ?? JSON.stringify(state.nextestMetadata);
    } else {
      const asset = /\/cargo-nextest-(\d+\.\d+\.\d+)-[^/]+\.(tar\.gz|sha256)$/.exec(url);
      if (!asset) fail('unexpected network destination in offline control: ' + url);
      const archive = JSON.stringify({ nextest: asset[1] });
      bytes = asset[2] === 'tar.gz' ? archive
        : (state.badChecksum ? '0'.repeat(64) : crypto.createHash('sha256').update(archive).digest('hex'));
    }
    write(destination, bytes);
    return output('fixture download completed');
  }
  if (command === 'tar') {
    const archive = args[args.indexOf('--file') + 1];
    const directory = args[args.indexOf('--directory') + 1];
    const version = JSON.parse(fs.readFileSync(archive, 'utf8')).nextest;
    if (args[args.length - 1] !== 'cargo-nextest') fail('unexpected archive member');
    write(path.join(directory, 'cargo-nextest'),
      state.toolScript.replace('\n', '\nprocess.env.RIPR_FIXTURE_NEXTEST_VERSION = '
        + JSON.stringify(version) + ';\n'), 0o755);
    return output('fixture verified archive extracted');
  }
  if (command === 'npm') {
    if (args[0] === '--version') return output('11.6.0');
    const cache = process.env.npm_config_cache ?? process.env.NPM_CONFIG_CACHE
      ?? state.defaultCache ?? path.join(process.env.HOME, '.npm');
    if (JSON.stringify(args) === JSON.stringify(['config', 'get', 'cache'])) {
      // npm initializes its effective cache during config lookup, even for "get".
      try { fs.mkdirSync(cache, { recursive: true }); } catch { /* npm tolerates this. */ }
      return output(cache);
    }
    if (args[0] === 'ci') {
      if (state.failAtInstall) fail('fixture npm ci encountered an unusable cache', 83);
      const lockBytes = fs.readFileSync(path.join(process.cwd(), 'package-lock.json'));
      const lock = JSON.parse(lockBytes);
      const modules = path.join(process.cwd(), 'node_modules');
      fs.rmSync(modules, { recursive: true, force: true });
      for (const [location, metadata] of Object.entries(lock.packages)) {
        write(path.join(process.cwd(), location, 'package.json'), JSON.stringify(metadata));
      }
      write(path.join(modules, 'typescript/bin/tsc'), '// fixture compiler\n');
      write(path.join(modules, '.bin/tsc'), '// fixture tsc entrypoint\n', 0o755);
      write(path.join(modules, '.bin/vsce'), '// fixture vsce entrypoint\n', 0o755);
      state.npmInstalls++;
      state.installedLock = crypto.createHash('sha256').update(lockBytes).digest('hex');
      if (state.changeLockDuringInstall) {
        fs.appendFileSync(path.join(process.cwd(), 'package-lock.json'), '\n');
      }
      return output('fixture locked editor dependencies installed');
    }
    if (args[0] === 'ls' && args.includes('--offline')) {
      const lock = JSON.parse(fs.readFileSync(path.join(process.cwd(), 'package-lock.json')));
      for (const [location, expected] of Object.entries(lock.packages)) {
        let actual;
        try { actual = JSON.parse(fs.readFileSync(path.join(process.cwd(), location, 'package.json'))); }
        catch { fail('missing dependency: ' + location, 1); }
        if (actual.version !== expected.version) fail('invalid dependency: ' + location, 1);
      }
      return output('fixture locked dependency tree complete');
    }
    if (args.join(' ') === 'run setup:verify-editor') {
      if (!fs.existsSync(path.join(process.cwd(), 'node_modules/typescript/bin/tsc'))) {
        fail('editor smoke started without its compiler');
      }
      state.editorSmokes++;
      return output('fixture editor owner completed');
    }
  }
  if (command === 'xvfb-run' && args[0] === '-a') {
    const commandAt = args[1] === '-e' ? 3 : 1;
    if (commandAt === 3 && args[2] !== '/dev/stderr') fail('unexpected Xvfb diagnostic destination');
    if (state.xvfbFailure) {
      if (commandAt === 3) process.stderr.write(state.xvfbFailure.message + '\n');
      fail('xvfb-run: error: Xvfb failed to start', state.xvfbFailure.status);
    }
    const child = cp.spawnSync(args[commandAt], args.slice(commandAt + 1), {
      env: { ...process.env, DISPLAY: ':87' }, encoding: 'utf8' });
    process.stdout.write(child.stdout ?? '');
    process.stderr.write(child.stderr ?? '');
    process.exit(child.status ?? 1);
  }
  if (command === 'ldconfig' && args[0] === '-p') {
    return output(state.libraries.map(name => '\t' + name + ' (libc6,'
      + state.libraryArch + ') => /fixture/lib/' + name).join('\n'));
  }
  if (command === 'sudo' && args[0] === '-n') {
    if (args.length === 2 && args[1] === 'true') return output('fixture privilege probe passed');
    // Model env_reset: an inherited DEBIAN_FRONTEND is deliberately dropped.
    // The supported assignment arguments must cross this boundary themselves.
    const privilegedEnv = { PATH: process.env.PATH, HOME: process.env.HOME,
      RIPR_PROVISION_TEST_STATE: statePath };
    let at = 1;
    while (/^[A-Za-z_][A-Za-z0-9_]*=/.test(args[at] ?? '')) {
      const separator = args[at].indexOf('=');
      privilegedEnv[args[at].slice(0, separator)] = args[at].slice(separator + 1);
      at++;
    }
    if (!path.isAbsolute(args[at] ?? '')) fail('privileged command must use an absolute path');
    const child = cp.spawnSync(args[at], args.slice(at + 1),
      { env: privilegedEnv, encoding: 'utf8' });
    process.stdout.write(child.stdout ?? '');
    process.stderr.write(child.stderr ?? '');
    process.exit(child.status ?? 1);
  }
  if (command === 'apt-get' && ['update', 'install'].includes(args[0])) {
    if (process.env.DEBIAN_FRONTEND !== 'noninteractive') {
      fail('fixture apt lost DEBIAN_FRONTEND through sudo env_reset', 81);
    }
    state.aptActions.push(args[0]);
    if (args[0] === 'install') state.systemPackagesInstalled = true;
    return output('fixture noninteractive package operation passed');
  }
  if (command === 'apt-cache' && args.join(' ') === 'show libasound2t64') {
    return output('Package: libasound2t64');
  }
  if (['git', 'cc', 'make', 'pkg-config'].includes(command) && args[0] === '--version') {
    return output(command + ' (fixture)');
  }
  fail('unexpected fixture command: ' + command + ' ' + JSON.stringify(args));
}

function writeFile(filename, content, mode) {
  fs.mkdirSync(path.dirname(filename), { recursive: true });
  fs.writeFileSync(filename, content, mode === undefined ? undefined : { mode });
}

// Most controls inject a tool runner already. Execute only this exact fixture
// model without repeatedly starting Node; the command's argv, cwd, environment,
// files, output and exit still pass through the same model as the native arm.
// Shells, permission-constrained calls and changed/unknown executables remain
// native. The CLI and owned-process controls below never use this adapter.
function runFixtureModel(command, args, settings, toolScript) {
  if (settings.env?.NODE_OPTIONS) return null;
  const tool = path.basename(command);
  if (!['rustup', 'rustc', 'cargo', 'llvm-cov', 'llvm-profdata', 'curl', 'tar',
    'ldconfig', 'apt-get', 'apt-cache', 'git', 'cc', 'make', 'pkg-config'].includes(tool)
    || (tool === 'cargo' && args[0] === 'nextest')) return null;
  try {
    fs.accessSync(command, fs.constants.X_OK);
    if (!fs.statSync(command).isFile() || fs.readFileSync(command, 'utf8') !== toolScript) return null;
  } catch { return null; }
  let stdout = '';
  let stderr = '';
  let status = 0;
  const exited = Symbol('fixture tool exit');
  const context = {
    argv: [process.execPath, command, ...args],
    env: { ...(settings.env ?? process.env) },
    cwd: () => settings.cwd ?? process.cwd(),
    stdout: { write: text => { stdout += text; return true; } },
    stderr: { write: text => { stderr += text; return true; } },
    exit: code => { status = code ?? 0; throw exited; },
  };
  try { nativeToolMain({ process: context }); }
  catch (error) { if (error !== exited) throw error; }
  return { status, signal: null, stdout, stderr };
}

function makeFixture(t, options = {}) {
  const temp = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'ripr-provision-test-'));
  t.after(() => fs.rmSync(temp, { recursive: true, force: true }));
  const root = path.join(temp, 'checkout with spaces');
  const cargoHome = path.join(temp, 'cargo home');
  const rustupHome = path.join(temp, 'rustup home');
  const bin = path.join(temp, 'native tools');
  const statePath = path.join(temp, 'tool-state.json');
  const toolScript = '#!' + process.execPath + '\n(' + nativeToolMain.toString() + ')();\n';
  const state = { host: HOST, remoteStable: STABLE, nextestMetadata: nextestMetadata(), toolScript,
    sdks: {}, stableRefreshes: 0, npmInstalls: 0, editorSmokes: 0,
    cargoCached: false, fetches: 0, events: [], failure: null, aptActions: [],
    libraryArch: FIXTURE_ARCH === 'arm64' ? 'AArch64' : 'x86-64',
    libraries: ['libgtk-3.so.0', 'libnss3.so', 'libasound.so.2', 'libgbm.so.1',
      'libX11.so.6', 'libX11-xcb.so.1', 'libXss.so.1', 'libxkbfile.so.1', 'libsecret-1.so.0'] };
  writeFile(statePath, JSON.stringify(state));
  const put = (relative, content) => writeFile(path.join(root, relative), content);
  put('rust-toolchain.toml', '[toolchain]\nprofile = "minimal"\nchannel = "' + PIN
    + '"\ncomponents = ["rustfmt", "clippy"]\n');
  put('Cargo.toml', '[package]\nname = "provision-control"\nversion = "0.0.0"\nedition = "2024"\n');
  put('Cargo.lock', 'version = 4\n');
  put('.cargo/config.toml', '[env]\n' + ['TEMP', 'TMP', 'TMPDIR']
    .map(name => name + ' = { value = "target", relative = true, force = true }\n').join(''));
  put('.github/workflows/vscode-e2e.yml', 'jobs:\n  editor:\n    steps:\n'
    + '      - uses: actions/setup-node@' + 'b'.repeat(40) + '\n'
    + '        with:\n          node-version: ' + process.versions.node.split('.')[0] + '\n');
  put('.github/workflows/rust-gates.yml', 'jobs:\n  rust:\n    steps:\n'
    + '      - uses: taiki-e/install-action@' + 'a'.repeat(40) + '\n'
    + '        with:\n          tool: nextest\n'
    + '      - with:\n          components: llvm-tools-preview\n');
  put('editors/vscode/package.json', JSON.stringify({ name: 'provision-control',
    version: '0.0.0', engines: { vscode: '^1.105.0' } }));
  put('editors/vscode/package-lock.json', JSON.stringify({ lockfileVersion: 3,
    packages: { 'node_modules/typescript': { version: '6.0.3' },
      'node_modules/@vscode/test-electron': { version: '2.5.2' },
      'node_modules/@vscode/vsce': { version: '3.7.1' },
      'node_modules/fixture-transitive-dependency': { version: '1.0.0' } } }));
  for (const relative of ['tools/activate-rust.sh', 'tools/provision-dev.cjs',
    'editors/vscode/test/developerSetup.cjs']) {
    put(relative, fs.readFileSync(path.join(SOURCE_ROOT, relative)));
  }
  writeFile(path.join(cargoHome, 'bin/rustup'), toolScript, 0o755);
  writeFile(path.join(cargoHome, 'bin/cargo-nextest'),
    toolScript.replace('\n', '\nprocess.env.RIPR_FIXTURE_NEXTEST_VERSION = "0.9.121";\n'), 0o755);
  for (const name of ['curl', 'git', 'tar', 'cc', 'make', 'pkg-config', 'ldconfig',
    'sudo', 'apt-get', 'apt-cache',
    'npm', 'xvfb-run', 'Xvfb', 'xauth']) {
    if (name !== options.missingCommand) writeFile(path.join(bin, name), toolScript, 0o755);
  }
  if (options.missingCommand !== 'npm') {
    // The lookup's Node process may write only the fixture event journal.
    writeFile(statePath + '.npm.cjs', 'process.argv.splice(1, 1);\n(' + nativeToolMain.toString() + ')();');
    writeFile(path.join(bin, 'npm'), '#!/bin/bash\n'
      + 'record=()\nif [[ "$1" == config && "$NODE_OPTIONS" == *--permission* ]]; then\n'
      + '  record+=(--allow-fs-write="$RIPR_PROVISION_TEST_STATE")\nfi\n'
      + 'exec node "${record[@]}" "$RIPR_PROVISION_TEST_STATE.npm.cjs" "$0" "$@"\n', 0o755);
  }
  for (const [name, actual] of [['bash', '/bin/bash'], ['timeout', NATIVE ? '/usr/bin/timeout' : null],
    ['node', process.execPath]]) {
    if (name !== options.missingCommand) {
      if (actual) fs.symlinkSync(actual, path.join(bin, name));
      else writeFile(path.join(bin, name), toolScript, 0o755);
    }
  }
  const env = {
    HOME: path.join(temp, 'home'),
    CARGO_HOME: cargoHome,
    RUSTUP_HOME: rustupHome,
    PATH: cargoHome + '/bin' + path.delimiter + bin,
    RIPR_PROVISION_TEST_STATE: statePath,
  };
  const executions = { model: 0, native: 0 };
  const deps = { root, env, platform: 'linux', arch: FIXTURE_ARCH,
    nodeVersion: process.versions.node, uid: 1000, glibcVersion: '2.39',
    print: () => {},
    run: (command, args, settings) => {
      const modeled = !options.native && runFixtureModel(command, args, settings, toolScript);
      if (modeled) { executions.model++; return modeled; }
      executions.native++;
      return cp.spawnSync(command, args, {
        cwd: settings.cwd, env: settings.env, encoding: 'utf8',
        timeout: Math.min(settings.timeoutMs ?? 10000, 10000), maxBuffer: 1024 * 1024,
      });
    } };
  const read = () => JSON.parse(fs.readFileSync(statePath, 'utf8'));
  const update = mutate => { const next = read(); mutate(next); fs.writeFileSync(statePath, JSON.stringify(next)); };
  const run = argv => provision(parseArgs(argv), deps);
  const cli = argv => cp.spawnSync(process.execPath,
    [path.join(root, 'tools/provision-dev.cjs'), ...argv],
    { cwd: temp, env, encoding: 'utf8', timeout: 15000, maxBuffer: 1024 * 1024 });
  return { root, cargoHome, rustupHome, bin, env, deps, put, read, update, run, cli, executions,
    manifest: path.join(root, 'Cargo.toml'),
    lock: path.join(root, 'editors/vscode/package-lock.json'),
    modules: path.join(root, 'editors/vscode/node_modules') };
}

function assertComponents(state, selectors, additional = []) {
  for (const selector of selectors) {
    assert.ok(state.sdks[selector], 'SDK should be installed: ' + selector);
    assert.deepEqual(state.sdks[selector].components, [...COMPONENTS, ...additional].sort(),
      'every selected SDK needs formatting, lint, source, and matching LLVM tools');
  }
}

// The TERM acknowledgement must not come from the supervised Node process: a
// loaded runner can starve its event loop past the escalation grace, so the
// process is SIGKILLed before the handler runs and the .term file never
// appears even though the owned group received the signal. This supervisor is
// blocked in wait(2), so the trap writes the acknowledgement as soon as the
// group is signalled. It publishes .term.ready first, so cancellation cannot
// begin before the trap is armed.
const TERM_SUPERVISOR_SCRIPT = [
  '#!/bin/sh',
  'term=$1',
  'shift',
  'trap \'printf observed > "$term"\' TERM',
  ': > "$term.ready"',
  '"$@" &',
  'patient=$!',
  'status=0',
  'while kill -0 "$patient" 2>/dev/null; do',
  '  wait "$patient" 2>/dev/null && status=0 || status=$?',
  'done',
  'exit $status',
  '',
].join('\n');

function ownedProcessMain() {
  const fs = require('node:fs');
  const path = require('node:path');
  const cp = require('node:child_process');
  const [role, directory, behavior = 'ignore-term'] = process.argv.slice(2);
  // Installing any handler keeps this fixture resistant to TERM; the group
  // acknowledgement is recorded by the supervisor that started it.
  process.on('SIGTERM', () => {
    if (role === 'parent' && behavior === 'parent-exits') process.exit(0);
  });
  process.on('SIGINT', () => fs.writeFileSync(path.join(directory, role + '.int'), 'observed'));
  const stat = fs.readFileSync('/proc/self/stat', 'utf8');
  const fields = stat.slice(stat.lastIndexOf(')') + 2).split(' ');
  // Read our actual visible proc identity while alive; it can differ from the
  // namespace PID used by Node and kill(2). Do not guess /proc/<process.pid>.
  const identityFile = path.join(directory, role + '.pid');
  fs.writeFileSync(identityFile + '.partial', JSON.stringify({
    pid: process.pid, procPid: Number(fs.readlinkSync('/proc/self')),
    startTime: fields[19], procGroup: Number(fields[2]),
  }));
  fs.renameSync(identityFile + '.partial', identityFile);
  const supervisor = process.argv[5];
  if (role === 'parent') {
    cp.spawn('/bin/sh', [supervisor, path.join(directory, 'descendant.term'),
      process.execPath, process.argv[1], 'descendant', directory, behavior, supervisor],
    { stdio: 'ignore' });
  }
  const pulse = path.join(directory, role + '.pulse');
  setInterval(() => {
    fs.writeFileSync(pulse + '.partial', String(Date.now()));
    fs.renameSync(pulse + '.partial', pulse);
  }, 20);
}

function terminalState(identity) {
  try { process.kill(identity.pid, 0); }
  catch (error) {
    if (error.code === 'ESRCH') return { terminal: true, state: 'gone' };
    return { terminal: false, state: 'native existence unobserved: ' + error.code };
  }
  try {
    const stat = fs.readFileSync('/proc/' + identity.procPid + '/stat', 'utf8');
    const fields = stat.slice(stat.lastIndexOf(')') + 2).split(' ');
    if (fields[19] !== identity.startTime) return { terminal: false, state: 'identity changed' };
    const state = fields[0];
    return { terminal: state === 'Z' || state === 'X', state };
  } catch (error) {
    // kill(2) observed a native PID. A missing/hidden proc entry is unknown,
    // not proof of death, including when the proc mount uses ancestor PIDs.
    return { terminal: false, state: 'proc state unobserved: ' + error.code };
  }
}

async function until(predicate, message, budget = 5000) {
  const deadline = Date.now() + budget;
  while (!predicate()) {
    if (Date.now() >= deadline) assert.fail(message);
    await new Promise(resolve => setTimeout(resolve, 20));
  }
}

function makeProcessFixture(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'ripr-provision-process-'));
  const program = path.join(root, 'owned-process.cjs');
  writeFile(program, '(' + ownedProcessMain.toString() + ')();\n');
  const supervisor = path.join(root, 'term-supervisor.sh');
  writeFile(supervisor, TERM_SUPERVISOR_SCRIPT, 0o755);
  const termFile = role => path.join(root, role + '.term');
  const readyFile = role => termFile(role) + '.ready';
  const invocation = (behavior = 'ignore-term') => ({
    file: '/bin/sh',
    args: [supervisor, termFile('parent'), process.execPath, program,
      'parent', root, behavior, supervisor],
  });
  const pids = () => ['parent', 'descendant'].map(role => {
    const filename = path.join(root, role + '.pid');
    return { role, ...(fs.existsSync(filename)
      ? JSON.parse(fs.readFileSync(filename, 'utf8')) : { pid: null }) };
  });
  t.after(async () => {
    for (const identity of pids()) {
      if (identity.pid && !terminalState(identity).terminal) {
        assert.notEqual(terminalState(identity).state, 'identity changed',
          'do not terminate a reused PID');
        // These native IDs came from our fresh, owned fixture, never from a
        // pathname guess. Cleanup must work even when proc visibility is unknown.
        try { process.kill(identity.pid, 'SIGKILL'); }
        catch (error) { if (error.code !== 'ESRCH') throw error; }
      }
    }
    await until(() => pids().every(identity => !identity.pid || terminalState(identity).terminal),
      'owned fixture process remained live after cleanup', 2000);
    fs.rmSync(root, { recursive: true, force: true });
  });
  const observe = () => {
    const observations = pids().map(identity => {
      const { role, pid, procPid } = identity;
      assert.ok(pid > 0 && procPid > 0, role + ' never reached the intended fixture');
      assert.ok(fs.existsSync(readyFile(role)),
        role + ' supervisor was never armed for the owned group TERM');
      assert.equal(fs.existsSync(termFile(role)), true,
        role + ' did not observe the owned group TERM');
      const observation = terminalState(identity);
      assert.equal(observation.terminal, true, role + ' remains live after nativeRun returned');
      return role + ': ' + observation.state + ' (native PID ' + pid + ', proc PID ' + procPid + ')';
    });
    // Linux init may retain an orphan zombie. Distinguish that terminal state
    // from native reaping; neither is a running descendant.
    t.diagnostic('Owned process terminal states: ' + observations.join(', '));
  };
  return { root, program, supervisor, termFile, readyFile, invocation, pids, observe,
    env: { PATH: '/usr/bin:/bin', HOME: root } };
}

async function cancelProcessFixture(t, behavior = 'ignore-term') {
  const f = makeProcessFixture(t);
  const invocation = f.invocation(behavior);
  const driver = path.join(f.root, 'driver.cjs');
  const resultFile = path.join(f.root, 'result.json');
  writeFile(driver, "'use strict';\nconst fs = require('node:fs');\n"
    + 'const { nativeRun } = require(' + JSON.stringify(path.join(__dirname, 'provision-dev.cjs')) + ');\n'
    + 'nativeRun(' + JSON.stringify(invocation.file) + ', ' + JSON.stringify(invocation.args) + ', '
    + JSON.stringify({ cwd: f.root, env: f.env, capture: true, timeoutMs: 8000, killAfterMs: 150 })
    + ').then(result => { fs.writeFileSync(' + JSON.stringify(resultFile)
    + ', JSON.stringify(result)); process.exitCode = result.status; })'
    + '.catch(error => { console.error(error); process.exitCode = 1; });\n');
  const child = cp.spawn(process.execPath, [driver], { cwd: f.root, env: f.env, stdio: 'ignore' });
  let closed = false;
  const exit = new Promise((resolve, reject) => {
    child.on('error', reject);
    child.on('close', (status, signal) => { closed = true; resolve({ status, signal }); });
  });
  t.after(async () => {
    if (!closed) child.kill('SIGKILL');
    await exit;
  });
  const pulseFile = path.join(f.root, 'descendant.pulse');
  await until(() => f.pids().every(({ pid }) => pid) && fs.existsSync(pulseFile)
    && ['parent', 'descendant'].every(role => fs.existsSync(f.readyFile(role))),
  'descendant never reached cancellation control');
  const initialPulse = fs.readFileSync(pulseFile, 'utf8');
  await until(() => fs.readFileSync(pulseFile, 'utf8') !== initialPulse,
    'descendant heartbeat never advanced before cancellation');
  const [parent, descendant] = f.pids();
  assert.equal(descendant.procGroup, parent.procGroup,
    'the counterexample must stay in the command process group');
  assert.equal(terminalState(descendant).terminal, false,
    'the liveness oracle must observe the running descendant');
  assert.equal(child.kill('SIGTERM'), true);
  // Bounded handshake, not one sample of a live process table: each supervisor
  // records the group TERM from a process blocked in wait(2), so the
  // acknowledgement cannot be starved past the escalation grace.
  await until(() => ['parent', 'descendant'].every(role => fs.existsSync(f.termFile(role))),
    'owned group never acknowledged the cancellation TERM', 4000);
  await until(() => closed, 'cancellation driver did not exit after group cleanup');
  const nativeExit = await exit;
  assert.equal(nativeExit.status, 143);
  assert.equal(nativeExit.signal, null);
  const result = JSON.parse(fs.readFileSync(resultFile, 'utf8'));
  assert.equal(result.cancelled, true);
  assert.equal(result.signal, 'SIGTERM');
  assert.equal(result.status, 143);
  return { ...f, pulseFile };
}

test('Given an invalid option, parsing refuses instead of silently selecting a partial setup', () => {
  for (const args of [['--unknown'], ['--ensure', '--ensure'], ['--rust-only', '--rust-only'],
    ['--nextest-version'], ['--nextest-version', 'latest'],
    ['--nextest-version', '1.2'], ['--nextest-version', '1.2.3; touch surprise']]) {
    assert.throws(() => parseArgs(args), 'expected refusal: ' + JSON.stringify(args));
  }
});

test('Given an exact compiler identity, freezing excludes nightly, partial, and absent identities', () => {
  assert.deepEqual(compilerIdentity('rustc 1.99.1 (fixture)\nhost: ' + HOST + '\nrelease: 1.99.1\n'),
    { release: STABLE, host: HOST, exact: STABLE + '-' + HOST });
  for (const text of ['', 'release: 1.99.1\n', 'host: ' + HOST + '\nrelease: 1.99\n',
    'host: ' + HOST + '\nrelease: 1.99.1-nightly\n']) {
    assert.throws(() => compilerIdentity(text));
  }
});

test('Given official release metadata, Nextest selection follows the declared stable range and exact target', () => {
  const metadata = nextestMetadata();
  const newer = nextestMetadata('0.10.0-rc.1').projects['cargo-nextest'].ranges['0.10'];
  newer.is_prerelease = true;
  metadata.projects['cargo-nextest'].ranges['0.10'] = newer;
  assert.deepEqual(selectNextestRelease(metadata, HOST), {
    version: '0.9.121',
    url: 'https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-0.9.121/'
      + 'cargo-nextest-0.9.121-' + HOST + '.tar.gz',
    sha256: sha256(JSON.stringify({ nextest: '0.9.121' })),
  });
});

test('Given incomplete or nonstable release metadata, no Nextest download is selected', () => {
  const cases = [
    ['missing project', () => ({})],
    ['missing stable selector', data => { delete data.projects['cargo-nextest'].latest; return data; }],
    ['floating alias', data => { data.projects['cargo-nextest'].latest = 'stable'; return data; }],
    ['missing selected range', data => { delete data.projects['cargo-nextest'].ranges['0.9']; return data; }],
    ['prerelease version', () => nextestMetadata('0.9.122-rc.1')],
    ['leading-zero version', () => nextestMetadata('0.09.121')],
  ];
  const changeRange = change => data => {
    change(data.projects['cargo-nextest'].ranges['0.9']);
    return data;
  };
  const changeRelease = change => changeRange(range => change(range.versions['0.9.121']));
  cases.push(
    ['range marked prerelease', changeRange(range => { range.is_prerelease = true; })],
    ['range stability absent', changeRange(range => { delete range.is_prerelease; })],
    ['version outside the selected range', changeRange(range => {
      range.latest = '0.10.0';
      range.versions['0.10.0'] = nextestMetadata('0.10.0')
        .projects['cargo-nextest'].ranges['0.10'].versions['0.10.0'];
    })],
    ['missing release row', changeRange(range => { delete range.versions['0.9.121']; })],
    ['inactive release', changeRelease(release => { release.status = 'inactive'; })],
    ['draft release', changeRelease(release => { release.draft = true; })],
    ['prerelease release', changeRelease(release => { release.prerelease = true; })],
    ['missing target archive', changeRelease(release => { release.locations = []; })],
    ['ambiguous target archive', changeRelease(release => { release.locations.push({ ...release.locations[0] }); })],
    ['different target', changeRelease(release => { release.locations[0].target = 'other-unknown-linux-gnu'; })],
    ['different archive format', changeRelease(release => { release.locations[0].format = 'zip'; })],
    ['noncanonical asset URL', changeRelease(release => { release.locations[0].url += '?unreviewed=1'; })],
    ['malformed checksum', changeRelease(release => { release.locations[0].checksums.sha256 = 'a'.repeat(63); })],
  );
  assert.throws(() => selectNextestRelease(null, HOST));
  for (const [name, change] of cases) {
    assert.throws(() => selectNextestRelease(change(nextestMetadata()), HOST), undefined, name);
  }
});

test('Given a wrong Node major, setup refuses before any installation', { skip: !UNIX }, async t => {
  const f = makeFixture(t);
  f.deps.nodeVersion = (Number(process.versions.node.split('.')[0]) + 1) + '.0.0';
  await assert.rejects(f.run([]), error =>
    error.message.includes('Node ' + f.deps.nodeVersion)
    && error.message.includes('required Node ' + process.versions.node.split('.')[0])
    && error.message.includes('node_runtime'));
  assert.equal(f.read().events.length, 0);
  assert.deepEqual(f.read().sdks, {});
  assert.equal(fs.existsSync(f.modules), false);
});

test('Given a rootless headless host without Xvfb, full setup fails before Rust or npm changes',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t, { missingCommand: 'Xvfb' });
    await assert.rejects(f.run([]), /Xvfb|display|native|system/i);
    assert.deepEqual(f.read().sdks, {});
    assert.equal(f.read().npmInstalls, 0);
    assert.equal(fs.existsSync(f.modules), false);
  });

test('Given a missing native library, full setup fails before downloads even with a display configured',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.env.DISPLAY = ':1';
    f.update(state => { state.libraries = state.libraries.filter(name => name !== 'libnss3.so'); });
    await assert.rejects(f.run([]), /libnss3|native librar/i);
    assert.deepEqual(f.read().sdks, {});
    assert.equal(f.read().npmInstalls, 0);
    assert.equal(f.read().events.some(event => event.command === 'curl'), false);
  });

test('Given native libraries for another architecture, their names do not establish editor prerequisites',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.update(state => { state.libraryArch = FIXTURE_ARCH === 'arm64' ? 'x86-64' : 'AArch64'; });
    await assert.rejects(f.run([]), /native librar|libgtk|architecture/i);
    assert.deepEqual(f.read().sdks, {});
    assert.equal(f.read().npmInstalls, 0);
  });

test('Given unreadable requirement authority, setup does not guess a Rust version',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    fs.rmSync(path.join(f.root, 'rust-toolchain.toml'));
    await assert.rejects(f.run(['--rust-only']), error =>
      /source_requirements/.test(error.message)
      && /rust-toolchain\.toml/.test(error.message)
      && /complete checkout/.test(error.message));
    assert.equal(f.read().events.length, 0);
    assert.deepEqual(f.read().sdks, {});
  });

test('Given sudo env_reset, explicit package provisioning keeps APT noninteractive without changing the caller',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.env.DEBIAN_FRONTEND = 'interactive';
    const original = { ...f.env };
    await f.run(['--ensure', '--rust-only', '--install-system-deps']);
    assert.deepEqual(f.env, original);
    assert.deepEqual(f.read().aptActions, ['update', 'install']);
    assert.equal(f.read().systemPackagesInstalled, true);
    const apt = f.read().events.filter(event => event.command === 'apt-get');
    assert.equal(apt.length, 2, 'both native APT operations must execute');
    for (const event of apt) {
      assert.equal(event.env.DEBIAN_FRONTEND, 'noninteractive');
      assert.equal(event.executable, path.join(f.bin, 'apt-get'));
    }
    assert.equal(f.read().cargoCached, true, 'normal provisioning must continue after package installation');
  });

test('Given a noninteractive sudo denial, setup preserves its native status and starts no package installation',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.update(state => {
      state.failure = { command: 'sudo', includes: 'true', status: 82,
        message: 'fixture noninteractive privilege denied' };
    });
    await assert.rejects(f.run(['--ensure', '--rust-only', '--install-system-deps']),
      error => error.exitCode === 82 && /noninteractive privilege denied/.test(error.message));
    assert.deepEqual(f.read().aptActions, []);
    assert.deepEqual(f.read().sdks, {});
  });

test('Given ldconfig outside the caller PATH, setup uses the scoped sbin fallback without changing that PATH',
  { skip: !UNIX }, async t => {
    for (const fallbackNeeded of [false, true]) {
      const f = makeFixture(t, { missingCommand: fallbackNeeded ? 'ldconfig' : undefined });
      const fallback = path.join(f.root, 'fixture system sbin/ldconfig');
      writeFile(fallback, f.read().toolScript, 0o755);
      const original = { ...f.env };
      const probes = [];
      f.deps.findCommand = (name, env) => {
        if (name !== 'ldconfig') return findCommand(name, env);
        probes.push(env.PATH);
        return env.PATH === '/usr/sbin:/sbin' ? fallback : findCommand(name, env);
      };
      await f.run(['--ensure']);
      assert.deepEqual(f.env, original);
      assert.deepEqual(probes, fallbackNeeded ? [original.PATH, '/usr/sbin:/sbin'] : [original.PATH]);
      const observed = f.read().events.find(event => event.command === 'ldconfig');
      assert.ok(observed, 'the resolved library-cache command must execute');
      assert.equal(observed.executable, fallbackNeeded ? fallback : path.join(f.bin, 'ldconfig'));
      assert.equal(observed.env.PATH, original.PATH);
      assert.equal(f.read().editorSmokes, 1);
    }
  });

test('Given a new image, provisioning installs pinned and frozen stable SDKs with every required component',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    const report = await f.run(['--rust-only']);
    assertComponents(f.read(), [PIN + '-' + HOST, 'stable', STABLE + '-' + HOST]);
    assert.equal(report.rust_pin, PIN + '-' + HOST);
    assert.equal(report.stable_exact, STABLE + '-' + HOST);
    assert.equal(report.full_development_ready, false);
    assert.equal(report.fresh_task, 'not_proven');
    assert.equal(report.editor_host, 'not_run');
    assert.equal(f.read().npmInstalls, 0);
    assert.equal(f.read().cargoCached, true);
  });

test('Given newer official stable metadata, provisioning installs that exact Nextest release',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.update(state => { state.nextestMetadata = nextestMetadata('0.9.122'); });
    const report = await f.run(['--rust-only']);
    assert.equal(report.nextest_version, '0.9.122');
    const observed = cp.spawnSync(path.join(f.cargoHome, 'bin/cargo-nextest'),
      ['nextest', '--version'], { env: f.env, encoding: 'utf8' });
    assert.equal(observed.status, 0);
    assert.match(observed.stdout, /^cargo-nextest 0\.9\.122 /);
    const metadataReads = f.read().events.filter(event => event.command === 'curl'
      && event.args.includes(RELEASE_METADATA_URL));
    assert.equal(metadataReads.length, 1);
  });

test('Given healthy ensure or an explicit Nextest version, setup bypasses release metadata discovery',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.update(state => { state.metadataText = '{invalid metadata'; });
    const reused = await f.run(['--ensure', '--rust-only']);
    assert.equal(reused.nextest_version, '0.9.121');
    assert.equal(f.read().events.some(event => event.command === 'curl'), false);
    const pinned = await f.run(['--rust-only', '--nextest-version', '0.9.122']);
    assert.equal(pinned.nextest_version, '0.9.122');
    assert.equal(f.read().events.some(event => event.args.includes(RELEASE_METADATA_URL)), false);
  });

test('Given malformed, missing-stable or oversized metadata, setup preserves the installed Nextest executable',
  { skip: !UNIX }, async t => {
    for (const mode of ['malformed', 'missing-stable', 'oversized']) {
      const f = makeFixture(t);
      const executable = path.join(f.cargoHome, 'bin/cargo-nextest');
      const before = sha256(fs.readFileSync(executable));
      f.update(state => {
        if (mode === 'malformed') state.metadataText = '{invalid metadata';
        if (mode === 'missing-stable') state.nextestMetadata = { projects: { 'cargo-nextest': { ranges: {} } } };
        if (mode === 'oversized') state.oversizedMetadata = true;
      });
      await assert.rejects(f.run(['--rust-only']), error => {
        if (mode === 'malformed') return error instanceof SyntaxError;
        return mode === 'missing-stable' ? /stable release/.test(error.message)
          : /read budget/.test(error.message);
      });
      assert.equal(f.read().events.filter(event => event.args.includes(RELEASE_METADATA_URL)).length, 1);
      assert.equal(sha256(fs.readFileSync(executable)), before);
      assert.equal(f.read().events.some(event => event.command === 'tar'), false);
      assert.equal(f.read().fetches, 0);
    }
  });

test('Given a changed repository pin, ensure installs that SDK and fetches with its exact compiler',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    await f.run(['--rust-only']);
    f.put('rust-toolchain.toml', '[toolchain]\nprofile = "minimal"\nchannel = "1.100.0"\n'
      + 'components = ["rustfmt", "clippy", "rust-analyzer"]\n');
    const report = await f.run(['--rust-only', '--ensure']);
    assert.equal(report.rust_pin, '1.100.0-' + HOST);
    assertComponents(f.read(), ['1.100.0-' + HOST, 'stable', STABLE + '-' + HOST], ['rust-analyzer']);
    const fetches = f.read().events.filter(event => event.command === 'cargo' && event.args[0] === 'fetch');
    assert.ok(fetches.length > 0, 'the dependency consumer must run');
    const current = fetches[fetches.length - 1];
    assert.equal(current.env.RUSTUP_TOOLCHAIN, '1.100.0-' + HOST);
    assert.equal(current.env.RUSTC, path.join(f.rustupHome, 'toolchains', '1.100.0-' + HOST, 'bin/rustc'));
    assert.equal(current.args[current.args.indexOf('--manifest-path') + 1], f.manifest);
  });

test('Given a later upstream stable release, ensure preserves the image release until explicit provisioning',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    await f.run(['--rust-only']);
    f.update(state => { state.remoteStable = '1.100.0'; });
    const reused = await f.run(['--rust-only', '--ensure']);
    assert.equal(reused.stable_exact, STABLE + '-' + HOST);
    assert.equal(f.read().stableRefreshes, 1);
    assert.equal(f.read().sdks['1.100.0-' + HOST], undefined);
    const refreshed = await f.run(['--rust-only']);
    assert.equal(refreshed.stable_exact, '1.100.0-' + HOST);
    assertComponents(f.read(), ['1.100.0-' + HOST]);
    assert.equal(f.read().stableRefreshes, 2);
  });

test('Given missing components on installed SDKs, ensure repairs them without advancing stable',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    await f.run(['--rust-only']);
    f.update(state => {
      state.sdks[PIN + '-' + HOST].components = ['rustfmt'];
      state.sdks[STABLE + '-' + HOST].components = ['clippy', 'rust-src', 'rustfmt'];
    });
    await f.run(['--ensure', '--rust-only']);
    assertComponents(f.read(), [PIN + '-' + HOST, 'stable', STABLE + '-' + HOST]);
    assert.equal(f.read().stableRefreshes, 1);
  });

test('An unusable default npm cache fails before ci with the native cause and recovery',
  { skip: !NATIVE }, async t => {
    const f = makeFixture(t);
    const cache = path.join(f.env.HOME, 'default cache');
    fs.mkdirSync(cache, { recursive: true });
    fs.chmodSync(cache, 0o555);
    t.after(() => { if (fs.existsSync(cache)) fs.chmodSync(cache, 0o755); });
    f.update(state => { state.defaultCache = cache; state.failAtInstall = true; });
    if (process.getuid() === 0) {
      // Root can bypass mode bits. Inject the same native refusal at the
      // exclusive probe open while retaining real child processes and paths.
      const open = fs.openSync;
      t.mock.method(fs, 'openSync', (filename, flags, ...rest) => {
        if (flags === 'wx+' && path.basename(filename).startsWith('.ripr-provision-')) {
          throw Object.assign(new Error('EACCES: permission denied, open ' + filename), { code: 'EACCES' });
        }
        return open(filename, flags, ...rest);
      });
    }
    await assert.rejects(f.run(['--ensure']), error => error.exitCode === 1
      && /EACCES/.test(error.message) && /npm_config_cache=/.test(error.message)
      && !/corrupt/i.test(error.message));
    const events = f.read().events;
    assert.deepEqual(events.filter(event => event.command === 'npm').map(event => event.args),
      [['config', 'get', 'cache']]);
    assert.equal(fs.existsSync(path.join(f.modules, '.ripr-provision-lock.json')), false);
  });

test('An explicit npm cache with spaces is used by lookup, install and offline reuse',
  { skip: !NATIVE }, t => {
    const f = makeFixture(t);
    const cache = path.join(f.env.HOME, 'chosen cache ');
    f.env.NPM_CONFIG_CACHE = cache;
    const physicalHome = path.join(path.dirname(f.env.HOME), 'physical home');
    fs.mkdirSync(physicalHome);
    fs.symlinkSync(physicalHome, f.env.HOME);
    fs.chmodSync(f.env.HOME, 0o311); // Traverse and create, without listing the parent.
    const lock = fs.readFileSync(f.lock);
    const first = f.cli(['--ensure']);
    fs.chmodSync(f.env.HOME, 0o700);
    assert.equal(first.status, 0, first.stderr);
    assert.match(first.stdout, /\(created\)/);
    assert.deepEqual(fs.readdirSync(cache), []);
    assert.match(first.stdout, /npm cache/i);
    fs.writeFileSync(path.join(cache, 'sentinel'), 'keep');
    const second = f.cli(['--ensure']);
    assert.equal(second.status, 0, second.stderr);
    assert.deepEqual(fs.readdirSync(cache), ['sentinel']);
    assert.equal(fs.readFileSync(path.join(cache, 'sentinel'), 'utf8'), 'keep');
    const events = f.read().events.filter(event => event.command === 'npm');
    const editor = path.dirname(f.lock);
    assert.deepEqual(events.filter(event => event.args[0] !== 'run').map(event => event.args),
      [['config', 'get', 'cache'], ['ci', '--include=dev'], ['ls', '--all', '--include=dev', '--offline'],
        ['config', 'get', 'cache'], ['ls', '--all', '--include=dev', '--offline']]);
    for (const event of events) {
      assert.equal(event.cwd, editor);
      assert.equal(event.env.RUSTC, events.find(call => call.args[0] === 'ci').env.RUSTC);
      assert.equal(event.env.NPM_CONFIG_CACHE, cache);
      assert.equal(event.env.npm_config_cache, null);
      assert.equal(event.executable, path.join(f.bin, 'npm'));
    }
    assert.deepEqual(fs.readFileSync(f.lock), lock);
  });

test('Unsafe npm cache selections preserve existing contents and reject before installation',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    fs.mkdirSync(f.env.HOME);
    const file = path.join(f.env.HOME, 'file');
    const link = path.join(f.env.HOME, 'link');
    const dangling = path.join(f.env.HOME, 'dangling');
    fs.writeFileSync(file, 'keep');
    fs.symlinkSync(f.root, link);
    fs.symlinkSync(path.join(f.env.HOME, 'absent'), dangling);
    const unsafe = [
      [file, /ENOTDIR/], [dangling, /ENOTDIR|ELOOP/], [path.join(link, 'escaped'), /ENOTDIR|ELOOP/],
      [f.root, /outside the checkout/], ['/', /below the filesystem root/],
      ['relative', /one absolute/], [f.root + '/../outside', /traversal/],
      [f.root + '/tracked-cache', /outside the checkout/], [f.env.HOME + '\n/extra', /control characters/],
    ];
    for (const [cache, reason] of unsafe) {
      f.env.npm_config_cache = cache;
      await assert.rejects(f.run([]), error => reason.test(error.message) && /npm_config_cache=/.test(error.message));
    }
    assert.equal(f.read().events.filter(event => event.command === 'npm' && event.args[0] === 'config').length, unsafe.length);
    assert.equal(fs.readFileSync(file, 'utf8'), 'keep');
    assert.equal(fs.existsSync(path.join(f.root, 'escaped')), false);
    assert.equal(fs.existsSync(path.join(f.root, 'tracked-cache')), false);
    assert.equal(fs.existsSync(path.join(f.env.HOME, 'absent')), false);
    assert.equal(f.read().events.some(event => event.command === 'npm' && event.args[0] === 'ci'), false);
  });

test('Native npm cache probe errors retain the cause and clean only owned files',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    const cache = path.join(f.env.HOME, 'caller cache');
    f.env.npm_config_cache = cache;
    fs.mkdirSync(cache, { recursive: true });
    fs.writeFileSync(path.join(cache, 'sentinel'), 'preserve');
    // Inject a native error only into the descriptor write in this process.
    // The child npm and its cwd, environment and command line remain real fixtures.
    const write = fs.writeFileSync;
    for (const code of ['EACCES', 'EROFS', 'ENOSPC']) {
      fs.writeFileSync = (file, data, ...args) => {
        if (typeof file === 'number' && Buffer.isBuffer(data) && data.toString() === 'ripr') {
          throw Object.assign(new Error(`${code}: fixture filesystem write`), { code });
        }
        return write(file, data, ...args);
      };
      try {
        await assert.rejects(f.run(['--ensure']), new RegExp(code + ': fixture filesystem write'));
      } finally { fs.writeFileSync = write; }
      assert.deepEqual(fs.readdirSync(cache), ['sentinel']);
    }
    assert.equal(f.read().npmInstalls, 0);
    assert.equal(fs.readFileSync(path.join(cache, 'sentinel'), 'utf8'), 'preserve');
  });

test('A failed npm cache query preserves native stderr and exit',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.update(state => { state.failure = { command: 'npm', includes: 'config',
      status: 72, message: 'fixture configuration failure' }; });
    await assert.rejects(f.run([]), error => error.exitCode === 72
      && /fixture configuration failure.*npm_config_cache=/s.test(error.message));
    assert.equal(f.read().npmInstalls, 0);
  });

test('Given matching locked editor dependencies, ensure reuses them without rerunning npm ci',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    const installed = await f.run([]);
    assert.equal(f.read().npmInstalls, 1);
    assert.equal(f.read().editorSmokes, 1);
    assert.equal(installed.editor_host, 'passed');
    assert.equal(installed.full_development_ready, false);
    assert.equal(installed.fresh_task, 'not_proven');
    const lockHash = sha256(fs.readFileSync(f.lock));
    const before = f.read().events.length;
    await f.run(['--ensure']);
    assert.equal(f.read().npmInstalls, 1);
    assert.equal(f.read().installedLock, lockHash);
    assert.equal(f.read().stableRefreshes, 1);
    const writes = f.read().events.slice(before).filter(event => event.command === 'rustup'
      && (event.args[0] === 'toolchain' || event.args.join(' ').startsWith('component add')));
    assert.deepEqual(writes, [], 'healthy ensure must not mutate Rust installations');
  });

test('Given caller tar options, only the editor smoke gains ownership-safe extraction and the caller stays unchanged',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.env.TAR_OPTIONS = '--warning=no-unknown-keyword';
    const original = { ...f.env };
    await f.run([]);
    assert.deepEqual(f.env, original);
    const smoke = f.read().events.find(event => event.command === 'npm'
      && event.args.join(' ') === 'run setup:verify-editor');
    assert.ok(smoke, 'the delegated editor smoke must execute');
    assert.equal(smoke.env.TAR_OPTIONS, '--warning=no-unknown-keyword --no-same-owner');
    const install = f.read().events.find(event => event.command === 'npm' && event.args[0] === 'ci');
    assert.ok(install);
    assert.equal(install.env.TAR_OPTIONS, original.TAR_OPTIONS);
  });

test('Given a failing Xvfb or canonical editor smoke, setup retains native diagnostics and the original status',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.update(state => {
      state.xvfbFailure = { status: 78, message: 'fixture native X socket could not create a listener' };
    });
    await assert.rejects(f.run([]), error => error.exitCode === 78
      && /native X socket could not create a listener/.test(error.message));
    assert.equal(f.read().editorSmokes, 0);
    assert.equal(f.read().fetches, 0);
    f.update(state => {
      state.xvfbFailure = null;
      state.failure = { command: 'npm', includes: 'run', status: 79,
        message: 'fixture canonical editor prerequisite failed' };
    });
    await assert.rejects(f.run(['--ensure']), error => error.exitCode === 79
      && /canonical editor prerequisite failed/.test(error.message));
    assert.equal(f.read().npmInstalls, 1, 'the failed smoke must not invalidate a complete locked install');
    assert.equal(f.read().fetches, 0);
  });

test('Given a changed locked source at the same version, ensure reinstalls before the editor smoke',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.env.npm_config_cache = path.join(f.env.HOME, 'selected cache');
    await f.run([]);
    const lock = JSON.parse(fs.readFileSync(f.lock, 'utf8'));
    lock.packages['node_modules/typescript'].resolved = 'https://registry.invalid/reviewed-typescript-6.0.3.tgz';
    fs.writeFileSync(f.lock, JSON.stringify(lock));
    await f.run(['--ensure']);
    assert.equal(f.read().npmInstalls, 2);
    assert.equal(f.read().installedLock, sha256(fs.readFileSync(f.lock)));
    const installed = JSON.parse(fs.readFileSync(path.join(f.modules, 'typescript/package.json')));
    assert.equal(installed.version, '6.0.3');
    assert.equal(installed.resolved, 'https://registry.invalid/reviewed-typescript-6.0.3.tgz');
    const installs = f.read().events.filter(event => event.command === 'npm' && event.args[0] === 'ci');
    assert.ok(installs.every(event => event.env.npm_config_cache === f.env.npm_config_cache));
  });

test('Given damaged installed dependencies, a matching stamp cannot suppress repair',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.env.npm_config_cache = path.join(f.env.HOME, 'selected cache');
    await f.run([]);
    fs.rmSync(path.join(f.modules, 'typescript/bin/tsc'));
    await f.run(['--ensure']);
    assert.equal(f.read().npmInstalls, 2);
    assert.equal(fs.existsSync(path.join(f.modules, 'typescript/bin/tsc')), true);
    const installs = f.read().events.filter(event => event.command === 'npm' && event.args[0] === 'ci');
    assert.ok(installs.every(event => event.env.npm_config_cache === f.env.npm_config_cache));
  });

test('Given different installed dependency versions, a matching stamp cannot prove a locked install',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    await f.run([]);
    writeFile(path.join(f.modules, '@vscode/test-electron/package.json'), '{"version":"0.0.0"}');
    await f.run(['--ensure']);
    assert.equal(f.read().npmInstalls, 2);
    assert.equal(JSON.parse(fs.readFileSync(path.join(f.modules, '@vscode/test-electron/package.json'))).version, '2.5.2');
  });

test('Given a deleted packaging entrypoint or transitive dependency, ensure repairs the editor tree',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.env.npm_config_cache = path.join(f.env.HOME, 'selected cache');
    await f.run([]);
    fs.rmSync(path.join(f.modules, '.bin/vsce'));
    await f.run(['--ensure']);
    assert.equal(f.read().npmInstalls, 2);
    assert.equal(fs.existsSync(path.join(f.modules, '.bin/vsce')), true);
    fs.rmSync(path.join(f.modules, 'fixture-transitive-dependency/package.json'));
    await f.run(['--ensure']);
    assert.equal(f.read().npmInstalls, 3);
    assert.equal(fs.existsSync(path.join(f.modules, 'fixture-transitive-dependency/package.json')), true);
    const installs = f.read().events.filter(event => event.command === 'npm' && event.args[0] === 'ci');
    assert.ok(installs.every(event => event.env.npm_config_cache === f.env.npm_config_cache));
  });

test('Given a lockfile changed during npm ci, no reusable install stamp or editor success is published',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.update(state => { state.changeLockDuringInstall = true; });
    await assert.rejects(f.run([]), /chang|lock/i);
    assert.equal(f.read().npmInstalls, 1, 'the lock change must occur inside the install control');
    assert.equal(f.read().editorSmokes, 0);
    assert.equal(fs.existsSync(path.join(f.modules, '.ripr-provision-lock.json')), false);
  });

test('Given a native SDK installer failure, its status survives and downstream installation never starts',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.update(state => { state.failure = { command: 'rustup', includes: 'install', status: 73 }; });
    await assert.rejects(f.run([]), error => error.exitCode === 73);
    assert.deepEqual(f.read().sdks, {});
    assert.equal(f.read().npmInstalls, 0);
    assert.equal(f.read().fetches, 0);
    assert.equal(f.read().editorSmokes, 0);
  });

test('Given a failed locked reinstall, ensure cannot report editor success or reuse the failed state',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    await f.run([]);
    f.put('editors/vscode/package.json', JSON.stringify({ name: 'changed-control',
      version: '0.0.0', engines: { vscode: '^1.105.0' } }));
    f.update(state => { state.failure = { command: 'npm', includes: 'ci', status: 74 }; });
    await assert.rejects(f.run(['--ensure']), error => error.exitCode === 74);
    assert.equal(f.read().editorSmokes, 1);
    assert.equal(fs.existsSync(path.join(f.modules, '.ripr-provision-lock.json')), false);
    f.update(state => { state.failure = null; });
    await f.run(['--ensure']);
    assert.equal(f.read().npmInstalls, 2);
  });

test('Given a mismatched Nextest download digest, the old executable remains intact and no archive is executed',
  { skip: !UNIX }, async t => {
    for (const authority of ['sidecar', 'metadata']) {
      const f = makeFixture(t);
      const nextest = path.join(f.cargoHome, 'bin/cargo-nextest');
      const before = sha256(fs.readFileSync(nextest));
      f.update(state => {
        if (authority === 'sidecar') state.badChecksum = true;
        else state.nextestMetadata.projects['cargo-nextest'].ranges['0.9']
          .versions['0.9.121'].locations[0].checksums.sha256 = 'f'.repeat(64);
      });
      await assert.rejects(f.run([]), /SHA-256|checksum/i);
      assert.equal(sha256(fs.readFileSync(nextest)), before);
      assert.equal(f.read().events.some(event => event.command === 'tar'), false);
      assert.equal(f.read().npmInstalls, 0);
      assert.equal(f.read().editorSmokes, 0);
    }
  });

test('Given an empty Cargo cache, ensure fetches the locked dependencies and records usable cached state',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    await f.run(['--ensure', '--rust-only']);
    assert.equal(f.read().cargoCached, true);
    const fetches = f.read().events.filter(event => event.command === 'cargo' && event.args[0] === 'fetch');
    assert.equal(fetches.length, 2);
    assert.ok(fetches[0].args.includes('--offline'));
    assert.equal(fetches[1].args.includes('--offline'), false);
  });

test('Given an offline Cargo failure unrelated to the cache, setup preserves its status without an online retry',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.update(state => { state.failure = { command: 'cargo', includes: '--offline', status: 76 }; });
    await assert.rejects(f.run(['--ensure', '--rust-only']), error => error.exitCode === 76);
    const fetches = f.read().events.filter(event => event.command === 'cargo' && event.args[0] === 'fetch');
    assert.equal(fetches.length, 1);
    assert.ok(fetches[0].args.includes('--offline'));
    assert.equal(f.read().cargoCached, false);
  });

test('Given a cleanup error after a native failure, the first native status still determines failure',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    f.update(state => { state.failure = { command: 'rustup', includes: 'install', status: 77 }; });
    const realRemove = fs.rmSync;
    let cleanupAttempted = false;
    let warningAttempted = false;
    f.deps.print = message => {
      if (message.startsWith('Provisioning temporary files retained:')) {
        warningAttempted = true;
        throw new Error('controlled diagnostic sink failure');
      }
    };
    fs.rmSync = (filename, options) => {
      if (String(filename).startsWith(path.join(f.root, 'target', 'provision-'))) {
        cleanupAttempted = true;
        throw Object.assign(new Error('controlled cleanup refusal'), { code: 'EACCES' });
      }
      return realRemove(filename, options);
    };
    try {
      await assert.rejects(f.run(['--rust-only']), error => error.exitCode === 77);
      assert.equal(cleanupAttempted, true);
      assert.equal(warningAttempted, true);
    } finally { fs.rmSync = realRemove; }
  });

test('Given conflicting compiler overrides, setup refuses before installation and preserves the caller environment',
  { skip: !UNIX }, async t => {
    const f = makeFixture(t);
    Object.assign(f.env, { RUSTUP_TOOLCHAIN: 'nightly', RUSTC: '/missing compiler/rustc',
      CARGO_BUILD_RUSTC: '/another compiler/rustc', RUSTC_WRAPPER: '/wrapper',
      RUSTC_WORKSPACE_WRAPPER: '/workspace-wrapper', CARGO_BUILD_RUSTC_WRAPPER: '/cargo-wrapper',
      CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER: '/cargo-workspace-wrapper' });
    const original = { ...f.env };
    await assert.rejects(f.run(['--rust-only']), /wrapper|compiler|RUSTC/i);
    assert.deepEqual(f.env, original);
    assert.deepEqual(f.read().sdks, {});
    assert.equal(f.read().npmInstalls, 0);
    assert.equal(f.read().fetches, 0);
  });

test('Given an explicit different compiler without wrappers, setup refuses before downloading either SDK',
  { skip: !UNIX }, async t => {
    for (const name of ['RUSTC', 'CARGO_BUILD_RUSTC']) {
      const f = makeFixture(t);
      f.env[name] = '/missing compiler/rustc';
      const original = { ...f.env };
      await assert.rejects(f.run(['--rust-only']), /compiler|RUSTC/i);
      assert.deepEqual(f.env, original);
      assert.deepEqual(f.read().sdks, {});
      assert.equal(f.read().events.some(event => event.command === 'curl'), false);
    }
  });

test('Given CLI help or invalid arguments, native children never begin provisioning',
  { skip: !UNIX }, t => {
    const f = makeFixture(t);
    const help = f.cli(['--help']);
    assert.equal(help.status, 0, help.stderr);
    assert.match(help.stdout, /ensure/);
    const bad = f.cli(['--unknown-option']);
    assert.notEqual(bad.status, 0);
    assert.match(bad.stderr, /unknown|usage|option/i);
    assert.equal(f.read().events.length, 0);
    assert.deepEqual(f.read().sdks, {});
  });

test('Given an updated stable release, Copilot bootstrap refreshes it and checkout startup selects the pin',
  { skip: !NATIVE }, async t => {
    const entrypoint = fs.readFileSync(path.join(SOURCE_ROOT, '.github/copilot-instructions.md'), 'utf8');
    const commands = heading => {
      const section = entrypoint.split('## ' + heading + '\n')[1]?.split('\n## ')[0];
      const block = section?.match(/```bash\n([\s\S]+?)\n```/);
      assert.ok(block, 'missing Bash recipe under ' + heading);
      return block[1];
    };
    const f = makeFixture(t);
    await f.run(['--rust-only']);
    const nextStable = '1.100.0';
    const checkoutPin = '1.98.2';
    f.update(state => { state.remoteStable = nextStable; });
    f.put('rust-toolchain.toml', '[toolchain]\nprofile = "minimal"\nchannel = "' + checkoutPin
      + '"\ncomponents = ["rustfmt", "clippy"]\n');
    fs.symlinkSync('/usr/bin/mkdir', path.join(f.bin, 'mkdir'));
    const shell = body => f.deps.run('/bin/bash', ['--noprofile', '--norc', '-ec', body],
      { cwd: f.root, env: f.env });

    const bootstrap = shell(commands('Prepare a GitHub Actions environment'));
    assert.equal(bootstrap.status, 0, bootstrap.stdout + bootstrap.stderr);
    assert.equal(f.read().stableRefreshes, 2);
    assertComponents(f.read(), [checkoutPin + '-' + HOST, nextStable + '-' + HOST]);
    assert.deepEqual(f.read().aptActions, ['update', 'install']);
    assert.equal(f.read().editorSmokes, 1);

    const started = shell(commands('Start work on the checkout') + '\nprintf "%s\\n" "$RUSTUP_TOOLCHAIN"');
    assert.equal(started.status, 0, started.stdout + started.stderr);
    assert.equal(started.stdout.trim().split('\n').at(-1), checkoutPin + '-' + HOST);
    assert.equal(f.read().stableRefreshes, 2);
  });

test('Given a CLI invocation from another directory, the checked-out pin and space-containing homes drive installation',
  { skip: !NATIVE }, t => {
    const f = makeFixture(t);
    const result = f.cli(['--rust-only']);
    assert.equal(result.status, 0, result.stdout + result.stderr);
    assertComponents(f.read(), [PIN + '-' + HOST, 'stable', STABLE + '-' + HOST]);
    assert.equal(f.read().cargoCached, true);
    assert.equal(f.read().npmInstalls, 0);
  });

test('Given a native CLI installer failure, the process exits with that status without a success claim',
  { skip: !NATIVE }, t => {
    const f = makeFixture(t);
    f.update(state => { state.failure = { command: 'rustup', includes: 'install', status: 75 }; });
    const result = f.cli(['--rust-only']);
    assert.equal(result.status, 75, result.stdout + result.stderr);
    assert.deepEqual(f.read().sdks, {});
    assert.equal(f.read().fetches, 0);
    assert.doesNotMatch(result.stdout, /"full_development_ready"\s*:\s*true/);
  });

test('Given a deadline and TERM-resistant descendants, nativeRun returns after the owned group is terminal',
  { skip: !NATIVE, timeout: 8000 }, async t => {
    const f = makeProcessFixture(t);
    const invocation = f.invocation();
    const termListeners = process.listenerCount('SIGTERM');
    const intListeners = process.listenerCount('SIGINT');
    const result = await nativeRun(invocation.file, invocation.args,
      { cwd: f.root, env: f.env, capture: true, timeoutMs: 1500, killAfterMs: 150 });
    assert.equal(result.timedOut, true);
    assert.notEqual(result.status, 0);
    f.observe();
    assert.equal(process.listenerCount('SIGTERM'), termListeners);
    assert.equal(process.listenerCount('SIGINT'), intListeners);
  });

test('Given SIGTERM during a native command, cancellation preserves status 143 and terminates owned descendants',
  { skip: !NATIVE, timeout: 10000 }, async t => {
    const f = await cancelProcessFixture(t);
    f.observe();
  });

test('Given a parent that exits on TERM, cancellation still stops the same-group descendant heartbeat before returning',
  { skip: !NATIVE, timeout: 10000 }, async t => {
    const f = await cancelProcessFixture(t, 'parent-exits');
    const pulseAtReturn = fs.readFileSync(f.pulseFile, 'utf8');
    await new Promise(resolve => setTimeout(resolve, 350));
    assert.equal(fs.readFileSync(f.pulseFile, 'utf8'), pulseAtReturn,
      'the descendant heartbeat continued after nativeRun returned');
    f.observe();
  });

test('The fixture model preserves native provisioning events, files and failure status',
  { skip: !UNIX }, async t => {
    const normalize = (fixture, value) => JSON.stringify(value)
      .replaceAll(path.dirname(fixture.root), '<fixture>')
      .replaceAll(/\/target\/provision-[A-Za-z0-9]{6}/g, '/target/provision-<owned>');
    const files = fixture => {
      const base = path.dirname(fixture.root);
      const entries = [];
      const visit = directory => {
        for (const name of fs.readdirSync(directory).sort()) {
          const file = path.join(directory, name);
          const stat = fs.lstatSync(file);
          const row = [path.relative(base, file), stat.mode & 0o777];
          if (stat.isSymbolicLink()) entries.push([...row, 'link', fs.readlinkSync(file)]);
          else if (stat.isDirectory()) { entries.push([...row, 'directory']); visit(file); }
          else entries.push([...row, 'file', fs.readFileSync(file, 'utf8')]);
        }
      };
      visit(base);
      return entries;
    };
    for (const injected of [null, { command: 'rustup', includes: 'install', status: 77 }]) {
      const native = makeFixture(t, { native: true });
      const modeled = makeFixture(t);
      const outcomes = [];
      for (const fixture of [native, modeled]) {
        if (injected) fixture.update(state => { state.failure = injected; });
        try { outcomes.push(await fixture.run(['--ensure'])); }
        catch (error) { outcomes.push({ status: error.exitCode, message: error.message }); }
      }
      assert.deepEqual(normalize(modeled, outcomes[1]), normalize(native, outcomes[0]));
      assert.deepEqual(normalize(modeled, modeled.read()), normalize(native, native.read()));
      assert.deepEqual(normalize(modeled, files(modeled)), normalize(native, files(native)));
      assert.ok(modeled.executions.model > 0, 'known fixture tools must avoid repeated Node startup');
      assert.equal(native.executions.model, 0);
      if (injected) assert.equal(outcomes[1].status, 77);
      else {
        assert.ok(modeled.executions.native > 0, 'activation and the npm permission boundary remain native');
        assert.equal(outcomes[1].editor_host, 'passed');
      }
    }
  });

test('Changed, nonexecutable and permission-constrained fixture tools retain native refusal',
  { skip: !UNIX }, t => {
    const f = makeFixture(t);
    const command = path.join(f.bin, 'git');
    const script = f.read().toolScript;
    const marker = path.join(f.root, 'native-fallback');
    fs.appendFileSync(command, '\nrequire("node:fs").writeFileSync('
      + JSON.stringify(marker) + ', "native"); process.exit(73);\n');
    const changed = f.deps.run(command, ['--version'], { cwd: f.root, env: f.env });
    assert.equal(changed.status, 73);
    assert.equal(fs.readFileSync(marker, 'utf8'), 'native');
    assert.equal(f.executions.model, 0);

    fs.writeFileSync(command, script);
    fs.chmodSync(command, 0o644);
    const nonexecutable = f.deps.run(command, ['--version'], { cwd: f.root, env: f.env });
    assert.equal(nonexecutable.error?.code, 'EACCES');
    assert.equal(f.executions.model, 0);

    fs.chmodSync(command, 0o755);
    const restricted = f.deps.run(command, ['--version'],
      { cwd: f.root, env: { ...f.env, NODE_OPTIONS: '--permission --allow-fs-read=*' } });
    assert.notEqual(restricted.status, 0);
    assert.match(restricted.stderr, /ERR_ACCESS_DENIED/);
    assert.equal(f.executions.model, 0);
    assert.equal(f.executions.native, 3);
  });
