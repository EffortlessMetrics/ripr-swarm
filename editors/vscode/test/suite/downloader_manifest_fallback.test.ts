import * as assert from 'assert';
import * as crypto from 'crypto';
import * as fs from 'fs';
import * as https from 'https';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';
import { RiprConfig } from '../../src/config';
import {
  ManifestBytesFetcher,
  ManifestFetchOutcome,
  ManifestPlacementRequest,
  downloadServer,
  cachedServerInstallation,
  expandZipArchive,
  listZipCentralDirectoryEntries,
  manifestPlacementPlan,
  placementArchiveUrl,
  resolveServerManifestPlacement,
  windowsPowerShellEnvironment
} from '../../src/downloader';
import { ManagedServerInstallRequest, readManagedServerInstallation } from '../../src/managedServerInstall';
import { RiprPlatform } from '../../src/platform';
import { SERVER_DISTRIBUTION_DESCRIPTORS, ServerDistributionDescriptor } from '../../src/serverDescriptor';
import { DistributionDescriptor, resolveDistributionRequest } from '../../src/distributionDescriptor';
import { withManifestResponses } from '../manifestResponses';

interface FixtureRoute {
  readonly status: number;
  readonly body?: Buffer;
  readonly location?: string;
}

interface FixtureRequest {
  readonly method: string;
  readonly path: string;
}

let generatedFixtureTls: { readonly key: Buffer; readonly cert: Buffer } | undefined;

// A one-day self-signed localhost certificate. The committed pair this
// replaced was the same shape (CN 127.0.0.1, SAN localhost) and was not a
// credential for any other host. Nothing in the suite pins the certificate
// bytes; TLS verification is disabled for the suite.
function fixtureTlsMaterial(): Promise<{ readonly key: Buffer; readonly cert: Buffer }> {
  if (generatedFixtureTls) {
    return Promise.resolve(generatedFixtureTls);
  }
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ripr-fixture-tls-'));
  const keyPath = path.join(dir, 'key.pem');
  const certPath = path.join(dir, 'cert.pem');
  return run('openssl', [
    'req',
    '-x509',
    '-newkey',
    'rsa:2048',
    '-sha256',
    '-days',
    '1',
    '-nodes',
    '-keyout',
    keyPath,
    '-out',
    certPath,
    '-subj',
    '/CN=127.0.0.1',
    '-addext',
    'subjectAltName=DNS:localhost,IP:127.0.0.1'
  ])
    .then(() => {
      generatedFixtureTls = {
        key: fs.readFileSync(keyPath),
        cert: fs.readFileSync(certPath)
      };
      return generatedFixtureTls;
    })
    .finally(() => {
      fs.rmSync(dir, { recursive: true, force: true });
    });
}

class ManifestFixtureServer {
  readonly requests: FixtureRequest[] = [];

  private readonly routes = new Map<string, FixtureRoute>();
  private server: https.Server | undefined;
  private port = 0;

  route(routePath: string, route: FixtureRoute): void {
    this.routes.set(routePath, route);
  }

  get base(): string {
    return `https://127.0.0.1:${this.port}`;
  }

  async start(): Promise<void> {
    const { key, cert } = await fixtureTlsMaterial();
    return new Promise((resolve, reject) => {
      const created = https.createServer({ key, cert }, (request, response) => {
        const requestPath = (request.url ?? '/').split('?')[0];
        this.requests.push({ method: request.method ?? 'GET', path: requestPath });
        const route = this.routes.get(requestPath);
        if (!route) {
          response.writeHead(404);
          response.end();
          return;
        }
        if (route.location) {
          response.writeHead(route.status, { location: route.location });
          response.end();
          return;
        }
        response.writeHead(route.status, { 'content-type': 'application/octet-stream' });
        response.end(route.body ?? Buffer.alloc(0));
      });
      created.on('error', reject);
      created.listen(0, '127.0.0.1', () => {
        const address = created.address();
        if (!address || typeof address === 'string') {
          reject(new Error('fixture manifest server did not bind a TCP port'));
          return;
        }
        this.port = address.port;
        this.server = created;
        resolve();
      });
    });
  }

  stop(): Promise<void> {
    const server = this.server;
    if (!server) {
      return Promise.resolve();
    }
    return new Promise((resolve, reject) => {
      server.close((error) => (error ? reject(error) : resolve()));
      server.closeAllConnections();
    });
  }
}

interface CapturedOutput {
  readonly channel: vscode.OutputChannel;
  readonly lines: string[];
}

function captureOutput(): CapturedOutput {
  const lines: string[] = [];
  const channel = {
    name: 'fixture',
    append: (value: string) => lines.push(value),
    appendLine: (value: string) => lines.push(value),
    replace: (value: string) => lines.push(value),
    clear: () => undefined,
    show: () => undefined,
    hide: () => undefined,
    dispose: () => undefined
  } as unknown as vscode.OutputChannel;
  return { channel, lines };
}

function mockContext(storageRoot: string): vscode.ExtensionContext {
  return { globalStorageUri: vscode.Uri.file(storageRoot) } as unknown as vscode.ExtensionContext;
}

function fixtureConfig(baseUrl: string): RiprConfig {
  return {
    enabled: true,
    serverPath: '',
    serverArgs: [],
    autoDownload: true,
    serverVersion: '',
    downloadBaseUrl: baseUrl,
    checkMode: 'draft',
    baseRef: 'origin/main',
    includeUnchangedTests: true,
    seamDiagnostics: true,
    diagnosticProfile: 'actionable',
    traceServer: 'off'
  };
}

function fixturePlatform(): RiprPlatform {
  return process.platform === 'win32'
    ? { target: 'fixture-target', executableName: 'ripr-fixture.exe', archiveExtension: 'zip', displayName: 'Fixture' }
    : { target: 'fixture-target', executableName: 'ripr-fixture', archiveExtension: 'tar.gz', displayName: 'Fixture' };
}

function windowsProbePayloadPath(): string {
  // Composed from SystemDrive so the source carries no local absolute
  // Windows path (the local-context gate bans that literal).
  const systemRoot = process.env.SystemRoot ?? path.join(process.env.SystemDrive ?? 'C:', 'Windows');
  const payload = path.join(systemRoot, 'System32', 'tar.exe');
  assert.ok(fs.existsSync(payload), `fixture probe payload is missing: ${payload}`);
  return payload;
}

// POSIX payload is a script, not a copy of /bin/echo: coreutils builds that
// dispatch on argv[0] (multicall) reject a renamed copy with "unknown
// program 'ripr-fixture'", so the production `--version` probe failed.
const POSIX_PROBE_SCRIPT = '#!/bin/sh\necho "ripr-fixture 0.0.0"\n';

function sha256File(filePath: string): string {
  return crypto.createHash('sha256').update(fs.readFileSync(filePath)).digest('hex');
}

function sha256Bytes(bytes: Buffer): string {
  return crypto.createHash('sha256').update(bytes).digest('hex');
}

function quotePowerShell(value: string): string {
  return `'${value.replace(/'/g, "''")}'`;
}

function run(
  command: string,
  args: string[],
  env?: NodeJS.ProcessEnv
): Promise<{ readonly stdout: string; readonly stderr: string }> {
  return new Promise((resolve, reject) => {
    const child = require('child_process').spawn(command, args, {
      env,
      shell: false,
      stdio: ['ignore', 'pipe', 'pipe']
    });
    const stdoutChunks: Buffer[] = [];
    const stderrChunks: Buffer[] = [];
    child.stdout?.on('data', (chunk: Buffer) => stdoutChunks.push(chunk));
    child.stderr?.on('data', (chunk: Buffer) => stderrChunks.push(chunk));
    child.once('error', reject);
    child.once('close', (code: number | null) => {
      const stdout = Buffer.concat(stdoutChunks).toString('utf8');
      const stderr = Buffer.concat(stderrChunks).toString('utf8');
      if (code === 0) {
        resolve({ stdout, stderr });
      } else {
        const detail = [stderr.trim(), stdout.trim()].filter((text) => text.length > 0).join(' | ');
        reject(new Error(`${command} exited with code ${code}${detail ? `: ${detail}` : ''}`));
      }
    });
  });
}

async function buildFixtureArchive(workRoot: string): Promise<{ readonly bytes: Buffer; readonly sha256: string }> {
  const staging = path.join(workRoot, 'package');
  await fs.promises.mkdir(staging, { recursive: true });
  const isWindows = process.platform === 'win32';
  const executableName = isWindows ? 'ripr-fixture.exe' : 'ripr-fixture';
  if (isWindows) {
    await fs.promises.copyFile(windowsProbePayloadPath(), path.join(staging, executableName));
  } else {
    await fs.promises.writeFile(path.join(staging, executableName), POSIX_PROBE_SCRIPT, { mode: 0o755 });
  }
  const archivePath = path.join(workRoot, isWindows ? 'ripr-server.zip' : 'ripr-server.tar.gz');
  if (isWindows) {
    await run('powershell.exe', [
      '-NoProfile',
      '-NonInteractive',
      '-Command',
      `$ErrorActionPreference = 'Stop'; Compress-Archive -Path ${quotePowerShell(`${staging}\\*`)} -DestinationPath ${quotePowerShell(archivePath)} -Force`
    ], windowsPowerShellEnvironment());
  } else {
    await run('tar', ['-czf', archivePath, '-C', staging, executableName]);
  }
  const bytes = await fs.promises.readFile(archivePath);
  if (isWindows) {
    // Prove the fixture before the download claims: the archive lists exactly
    // the probe payload, and the downloader's own extractor yields it. A
    // fixture or host-tool fault then fails here, with the observed members,
    // instead of as the downloader's missing-executable refusal (Windows
    // packaged runs 45006905751 and 46189426720).
    const members = listZipCentralDirectoryEntries(bytes).map((entry) => entry.name);
    assert.deepStrictEqual(members, [executableName], `fixture archive members: ${JSON.stringify(members)}`);
    const trial = path.join(workRoot, 'extract-trial');
    await fs.promises.mkdir(trial);
    await expandZipArchive(archivePath, trial);
    const extracted = await fs.promises.readdir(trial, { recursive: true });
    assert.deepStrictEqual(extracted, [executableName], `fixture archive extracted to: ${JSON.stringify(extracted)}`);
  }
  return { bytes, sha256: sha256Bytes(bytes) };
}

function manifestJson(version: string, archiveUrl: string, archiveSha256: string): Buffer {
  return manifestBuffer(
    JSON.stringify(
      { version, assets: { 'fixture-target': { url: archiveUrl, sha256: archiveSha256 } } },
      null,
      2
    )
  );
}

function manifestBuffer(text: string): Buffer {
  return Buffer.from(`${text}\n`, 'utf8');
}

function placementRequest(
  server: ManifestFixtureServer,
  overrides: Partial<ManifestPlacementRequest> = {}
): ManifestPlacementRequest {
  return {
    requestedVersion: '2.0.0-rc.1',
    generation: '2.0.0',
    platformTarget: 'fixture-target',
    stableManifestUrl: `${server.base}/releases/download/v2.0.0/ripr-server-manifest-v2.0.0.json`,
    rcManifestUrl: `${server.base}/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json`,
    ...overrides
  };
}

function staticFetcher(outcomes: Record<string, ManifestFetchOutcome>): ManifestBytesFetcher {
  return async (url) =>
    outcomes[url] ?? { kind: 'transport_failure', url, message: `fixture has no outcome for ${url}` };
}

suite('Downloader Manifest Placement', () => {
  let previousTlsReject: string | undefined;

  suiteSetup(() => {
    // The fixture server generates a one-day localhost certificate in this
    // process. The test host must accept it for the duration of this suite only.
    previousTlsReject = process.env.NODE_TLS_REJECT_UNAUTHORIZED;
    process.env.NODE_TLS_REJECT_UNAUTHORIZED = '0';
  });

  suiteTeardown(() => {
    if (previousTlsReject === undefined) {
      delete process.env.NODE_TLS_REJECT_UNAUTHORIZED;
    } else {
      process.env.NODE_TLS_REJECT_UNAUTHORIZED = previousTlsReject;
    }
  });

  test('the Windows PowerShell child environment drops an inherited PSModulePath in any spelling', () => {
    const parent = { PSModulePath: 'ps7-modules', PSMODULEPATH: 'ps7-modules', Path: 'bin', TEMP: 'tmp' };
    assert.deepStrictEqual(windowsPowerShellEnvironment(parent), { Path: 'bin', TEMP: 'tmp' });
    assert.deepStrictEqual(Object.keys(parent).length, 4, 'the parent environment is not modified');
  });

  test('an archive the Windows extractor cannot expand is reported as a failure', async function () {
    if (process.platform !== 'win32') {
      this.skip();
    }
    this.timeout(60_000);
    const workRoot = await fs.promises.mkdtemp(path.join(os.tmpdir(), 'ripr-unexpandable-archive-'));
    try {
      const archivePath = path.join(workRoot, 'not-an-archive.zip');
      await fs.promises.writeFile(archivePath, 'this file is not a zip archive');
      const destination = path.join(workRoot, 'out');
      await fs.promises.mkdir(destination);
      await assert.rejects(expandZipArchive(archivePath, destination));
      assert.deepStrictEqual(await fs.promises.readdir(destination), []);
    } finally {
      await fs.promises.rm(workRoot, { recursive: true, force: true });
    }
  });

  test('managed download installs a complete server from a single placement', async function () {
    this.timeout(60_000);
    const server = new ManifestFixtureServer();
    await server.start();
    const archiveRoot = await fs.promises.mkdtemp(path.join(os.tmpdir(), 'ripr-fixture-archive-'));
    const storage = await fs.promises.mkdtemp(path.join(os.tmpdir(), 'ripr-single-placement-'));
    try {
      const archive = await buildFixtureArchive(archiveRoot);
      const archivePath = `/fixtures/ripr-server-archive${process.platform === 'win32' ? '.zip' : '.tar.gz'}`;
      server.route('/ripr-server-manifest-v2.0.0.json', {
        status: 200,
        body: manifestJson('2.0.0', `${server.base}${archivePath}`, archive.sha256)
      });
      server.route(archivePath, { status: 200, body: archive.bytes });

      const output = captureOutput();
      const installed = await downloadServer(
        mockContext(storage),
        fixtureConfig(server.base),
        fixturePlatform(),
        '2.0.0',
        output.channel
      );

      assert.strictEqual(installed.receipt.installationState, 'complete');
      assert.strictEqual(installed.receipt.requestedVersion, '2.0.0');
      assert.strictEqual(installed.receipt.manifestVersion, '2.0.0');
      assert.strictEqual(installed.receipt.manifestPlacement, 'stable');
      assert.strictEqual(installed.receipt.manifestUrl, `${server.base}/ripr-server-manifest-v2.0.0.json`);
      assert.ok(installed.receipt.binaryVersion.trim().length > 0);
      const paths = server.requests.map((request) => request.path);
      assert.ok(paths.includes('/ripr-server-manifest-v2.0.0.json'), `manifest must be fetched; got: ${paths.join(' ')}`);
      assert.ok(paths.includes(archivePath), `archive must be fetched; got: ${paths.join(' ')}`);
      assert.ok(
        output.lines.some((line) => line.includes('Selected stable server manifest for generation 2.0.0')),
        `placement observation must be reported; got: ${output.lines.join(' | ')}`
      );
    } finally {
      await fs.promises.rm(storage, { recursive: true, force: true });
      await fs.promises.rm(archiveRoot, { recursive: true, force: true });
      await server.stop();
    }
  });

  test('schema-1 download uses the named RC only after a direct 404 and catalogue admission', async function () {
    this.timeout(20_000);
    const root = await fs.promises.mkdtemp(path.join(os.tmpdir(), 'ripr-catalog-placement-'));
    const generation = '2.0.0';
    const base = 'https://downloads.example/repository';
    const filename = 'ripr-server-manifest-v2.0.0.json';
    const preferred = `${base}/releases/download/v2.0.0/${filename}`;
    const rc = `${base}/releases/download/v2.0.0-rc.7`;
    const catalog: DistributionDescriptor = {
      schema: 1, productVersion: generation, channel: 'stable', releaseTag: 'v2.0.0', releaseRef: 'refs/tags/v2.0.0',
      manifestFile: filename, sourceRepository: base,
      fallbackPlacements: [{ channel: 'rc', releaseTag: 'v2.0.0-rc.7', releaseRef: 'refs/tags/v2.0.0-rc.7' }]
    };
    const generated = SERVER_DISTRIBUTION_DESCRIPTORS as ServerDistributionDescriptor[];
    const distribution = resolveDistributionRequest(generation, catalog);
    const ctx = mockContext(root);
    const runDownload = (request = distribution, storage = ctx) => downloadServer(
      storage, fixtureConfig(''), fixturePlatform(), generation, captureOutput().channel, request
    );
    const missing = { status: 404, body: Buffer.alloc(0) };
    const start = generated.length;
    try {
      const archive = await buildFixtureArchive(path.join(root, 'fixture'));
      const archiveName = `server.${fixturePlatform().archiveExtension}`;
      const bytes = manifestJson(generation, `${base}/releases/download/v2.0.0/${archiveName}`, archive.sha256);
      const digest = sha256Bytes(bytes);
      await withManifestResponses([missing], async (requests) => {
        await assert.rejects(runDownload(), /not found/i);
        assert.deepStrictEqual(requests, [preferred]);
      });
      const preferredRc = resolveDistributionRequest(generation, {
        ...catalog, channel: 'rc', releaseTag: 'v2.0.0-rc.7', releaseRef: 'refs/tags/v2.0.0-rc.7', fallbackPlacements: []
      });
      await withManifestResponses([{ status: 200, body: bytes }, { status: 200, body: archive.bytes }], async (requests) => {
        const installed = await runDownload(preferredRc, mockContext(path.join(root, 'preferred-rc')));
        assert.deepStrictEqual(requests, [`${rc}/${filename}`, `${rc}/${archiveName}`]);
        assert.strictEqual(installed.receipt.manifestSelection, 'preferred_exact');
        assert.strictEqual(installed.receipt.manifestPlacement, undefined);
      });
      generated.push({ generation, manifestSha256: digest });
      const embedded = resolveDistributionRequest(generation, {
        ...catalog, schema: 2, distributionGeneration: '1'.repeat(64), targetSetDigest: '2'.repeat(64),
        manifestSha256: '3'.repeat(64), producer: { tool: 'xtask release-distribution-catalog', schema: 'distribution-catalog/1' }
      });
      await withManifestResponses([], async (requests) => {
        await assert.rejects(runDownload(embedded), /admissions disagree/);
        await assert.rejects(async () => cachedServerInstallation(ctx, generation, fixturePlatform(), embedded), /admissions disagree/);
        assert.deepStrictEqual(requests, []);
      });
      const changed = { status: 200, body: Buffer.concat([bytes, Buffer.from(' ')]) };
      await withManifestResponses([changed], async (requests) => {
        await assert.rejects(runDownload(), /admitted manifest SHA-256/);
        assert.deepStrictEqual(requests, [preferred]);
      });
      await withManifestResponses([missing, changed], async (requests) => {
        await assert.rejects(runDownload(), /admitted manifest SHA-256/);
        assert.deepStrictEqual(requests, [preferred, `${rc}/${filename}`]);
      });
      await withManifestResponses([missing, { status: 200, body: bytes }, { status: 200, body: archive.bytes }], async (requests) => {
        const installation = await runDownload();
        assert.deepStrictEqual(requests, [preferred, `${rc}/${filename}`, `${rc}/${archiveName}`]);
        assert.strictEqual(installation.receipt.manifestSelection, 'fallback_exact_after_preferred_absent');
        assert.strictEqual(installation.receipt.manifestPlacement, 'rc_after_stable_absent');
        assert.strictEqual(installation.receipt.manifestSha256, digest);
        assert.strictEqual(installation.receipt.distributionIdentity, distribution.descriptorIdentity);
      });
      const platform = fixturePlatform();
      const typed = Buffer.from(JSON.stringify({
        schema_version: '2', product_version: generation, distribution_generation: '1'.repeat(64),
        source_repository: 'EffortlessMetrics/ripr', target_set: { targets: [platform.target], digest: '2'.repeat(64) },
        assets: { [platform.target]: {
          subject: archiveName, sha256: archive.sha256, archive_format: platform.archiveExtension, archive_size: archive.bytes.length,
          executable: { path: platform.executableName, size: 1, sha256: '0'.repeat(64) }
        } }
      }));
      const admitted = sha256Bytes(typed);
      generated.splice(start, 1, { generation, manifestSha256: admitted.toUpperCase() });
      const matching = resolveDistributionRequest(generation, {
        ...catalog, schema: 2, distributionGeneration: '1'.repeat(64), targetSetDigest: '2'.repeat(64),
        manifestSha256: admitted, producer: { tool: 'xtask release-distribution-catalog', schema: 'distribution-catalog/1' }
      });
      await withManifestResponses([missing, { status: 200, body: typed }, { status: 200, body: archive.bytes }], async (requests) => {
        const installed = await runDownload(matching);
        assert.deepStrictEqual(requests, [preferred, `${rc}/${filename}`, `${rc}/${archiveName}`]);
        assert.strictEqual(installed.receipt.manifestSha256, admitted);
        assert.strictEqual(installed.receipt.manifestSelection, 'fallback_exact_after_preferred_absent');
        assert.deepStrictEqual(await cachedServerInstallation(ctx, generation, platform, matching), installed);
      });
    } finally {
      generated.splice(start);
      await fs.promises.rm(root, { recursive: true, force: true });
    }
  });

  test('RC-channel download targets the generation-keyed placement first and refuses unadmitted RC fallback', async function () {
    this.timeout(20_000);
    const server = new ManifestFixtureServer();
    await server.start();
    const storage = await fs.promises.mkdtemp(path.join(os.tmpdir(), 'ripr-rc-fallback-'));
    try {
      const generationManifest = '/ripr-server-manifest-v2.0.0.json';
      const legacyVersionedManifest = '/ripr-server-manifest-v2.0.0-rc.1.json';
      server.route(generationManifest, { status: 404 });
      server.route(legacyVersionedManifest, { status: 404 });

      const attempt = downloadServer(
        mockContext(storage),
        fixtureConfig(server.base),
        fixturePlatform(),
        '2.0.0-rc.1',
        captureOutput().channel
      );
      await assert.rejects(attempt, /ripr-server-manifest-v2\.0\.0\.json/);

      const paths = server.requests.map((request) => request.path);
      assert.ok(
        paths.includes(generationManifest),
        `the generation-keyed manifest placement must be requested; requested: ${paths.join(' ')}`
      );
      assert.ok(
        !paths.includes(legacyVersionedManifest),
        `the legacy version-keyed manifest placement must not be requested; requested: ${paths.join(' ')}`
      );
    } finally {
      await fs.promises.rm(storage, { recursive: true, force: true });
      await server.stop();
    }
  });

  test('placement plan keys the manifest by generation and predeclares exactly one RC row on the default route', () => {
    const generation = '2.0.0';
    const requested = '2.0.0-rc.1';
    const repository = 'https://github.com/EffortlessMetrics/ripr/releases/download';

    const prerelease = manifestPlacementPlan('', requested);
    assert.strictEqual(prerelease.generation, generation);
    assert.strictEqual(prerelease.stableManifestUrl, `${repository}/v2.0.0/ripr-server-manifest-v2.0.0.json`);
    assert.strictEqual(prerelease.rcManifestUrl, `${repository}/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json`);

    const stable = manifestPlacementPlan('', generation);
    assert.strictEqual(stable.stableManifestUrl, `${repository}/v2.0.0/ripr-server-manifest-v2.0.0.json`);
    assert.strictEqual(stable.rcManifestUrl, undefined);

    const mirror = manifestPlacementPlan('https://mirror.example/base/', requested);
    assert.strictEqual(mirror.stableManifestUrl, 'https://mirror.example/base/ripr-server-manifest-v2.0.0.json');
    assert.strictEqual(mirror.rcManifestUrl, undefined);
  });

  test('placement archive URL keeps the archive on the placement that served the manifest', () => {
    assert.strictEqual(
      placementArchiveUrl(
        'https://github.com/EffortlessMetrics/ripr/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json',
        'https://github.com/EffortlessMetrics/ripr/releases/download/v2.0.0/ripr-server-v2.0.0-fixture-target.zip'
      ),
      'https://github.com/EffortlessMetrics/ripr/releases/download/v2.0.0-rc.1/ripr-server-v2.0.0-fixture-target.zip'
    );
    assert.throws(() => placementArchiveUrl('https://host/m.json', 'https://host/'), /does not name an archive file/);
  });

  test('stable exact manifest is accepted and the RC placement is never fetched', async function () {
    this.timeout(20_000);
    const server = new ManifestFixtureServer();
    await server.start();
    try {
      const manifestBytes = manifestJson(
        '2.0.0',
        `${server.base}/releases/download/v2.0.0/ripr-server-v2.0.0-fixture-target.zip`,
        '0'.repeat(64)
      );
      server.route('/releases/download/v2.0.0/ripr-server-manifest-v2.0.0.json', { status: 200, body: manifestBytes });
      const descriptor: ServerDistributionDescriptor = {
        generation: '2.0.0',
        manifestSha256: sha256Bytes(manifestBytes)
      };

      const selection = await resolveServerManifestPlacement(placementRequest(server, {
        admittedManifestSha256: descriptor.manifestSha256
      }));

      assert.strictEqual(selection.observation.placement, 'stable');
      assert.strictEqual(selection.manifest.version, '2.0.0');
      const paths = server.requests.map((request) => request.path);
      assert.ok(
        !paths.includes('/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json'),
        'the RC placement must never be fetched while stable is accepted'
      );
    } finally {
      await server.stop();
    }
  });

  test('authoritative stable absence selects the exact RC placement admitted by the same manifest digest', async function () {
    this.timeout(20_000);
    const server = new ManifestFixtureServer();
    await server.start();
    try {
      // The placement-neutral generation manifest is byte-identical on both
      // placements; the RC placement serves it under the same generation-keyed
      // name from the requesting release's own tag.
      const manifestBytes = manifestJson(
        '2.0.0',
        `${server.base}/releases/download/v2.0.0/ripr-server-v2.0.0-fixture-target.zip`,
        '0'.repeat(64)
      );
      server.route('/releases/download/v2.0.0/ripr-server-manifest-v2.0.0.json', { status: 404 });
      server.route('/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json', {
        status: 200,
        body: manifestBytes
      });
      const descriptor: ServerDistributionDescriptor = {
        generation: '2.0.0',
        manifestSha256: sha256Bytes(manifestBytes)
      };

      const selection = await resolveServerManifestPlacement(placementRequest(server, {
        admittedManifestSha256: descriptor.manifestSha256
      }));

      assert.strictEqual(selection.observation.placement, 'rc_after_stable_absent');
      assert.strictEqual(
        selection.observation.stableManifestUrl,
        `${server.base}/releases/download/v2.0.0/ripr-server-manifest-v2.0.0.json`
      );
      assert.strictEqual(
        selection.observation.rcManifestUrl,
        `${server.base}/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json`
      );
      assert.strictEqual(selection.manifestUrl, selection.observation.rcManifestUrl);
      assert.strictEqual(selection.manifest.version, '2.0.0');
      const paths = server.requests.map((request) => request.path);
      assert.deepStrictEqual(paths, [
        '/releases/download/v2.0.0/ripr-server-manifest-v2.0.0.json',
        '/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json'
      ]);
    } finally {
      await server.stop();
    }
  });

  test('redirected 404 is not absence and never falls back', async function () {
    this.timeout(20_000);
    const server = new ManifestFixtureServer();
    await server.start();
    try {
      server.route('/releases/download/v2.0.0/redirect', {
        status: 302,
        location: `${server.base}/releases/download/v2.0.0/missing`
      });
      const request = placementRequest(server, {
        stableManifestUrl: `${server.base}/releases/download/v2.0.0/redirect`,
        admittedManifestSha256: 'a'.repeat(64)
      });

      await assert.rejects(resolveServerManifestPlacement(request), /failed with HTTP 404 after redirect/);

      const paths = server.requests.map((requestPath) => requestPath.path);
      assert.ok(
        !paths.includes('/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json'),
        'a redirected 404 must not authorize the RC placement'
      );
    } finally {
      await server.stop();
    }
  });

  test('a redirect hop to a non-HTTPS URL resolves the typed transport failure instead of crashing', async function () {
    this.timeout(20_000);
    const server = new ManifestFixtureServer();
    await server.start();
    try {
      // The initial placement itself is already a non-HTTPS URL: the
      // https request call
      // would refuse the protocol, and an unguarded throw must not escape the
      // fetch promise.
      await assert.rejects(
        resolveServerManifestPlacement(placementRequest(server, {
          stableManifestUrl: 'http://127.0.0.1:9/ripr-server-manifest-v2.0.0.json',
          admittedManifestSha256: 'a'.repeat(64)
        })),
        /Refusing non-HTTPS manifest URL http:\/\/127\.0\.0\.1:9\//
      );

      // The redirect hop: the https placement answers 302 with an `http:`
      // Location. Before the guarded attempt this threw ERR_INVALID_PROTOCOL
      // synchronously inside the response callback — an uncaught exception on
      // a hop the promise executor does not own — and the fetch promise never
      // settled, hanging the install while the lock heartbeat kept running.
      server.route('/releases/download/v2.0.0/redirect', {
        status: 302,
        location: 'http://127.0.0.1:9/ripr-server-manifest-v2.0.0.json'
      });
      await assert.rejects(
        resolveServerManifestPlacement(placementRequest(server, {
          stableManifestUrl: `${server.base}/releases/download/v2.0.0/redirect`,
          admittedManifestSha256: 'a'.repeat(64)
        })),
        // The redirect allowlist (isAllowedHttpsRedirect) refuses the hop before
        // the https request call can reject the protocol.
        /Refusing redirect from https:\/\/127\.0\.0\.1:\d+\/.* to disallowed host 127\.0\.0\.1:9\./
      );

      const paths = server.requests.map((requestPath) => requestPath.path);
      assert.ok(
        !paths.includes('/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json'),
        'a refused redirect must not authorize the RC placement'
      );
    } finally {
      await server.stop();
    }
  });

  test('server errors and forbidden responses are not absence and never fall back', async function () {
    this.timeout(20_000);
    const server = new ManifestFixtureServer();
    await server.start();
    try {
      server.route('/releases/download/v2.0.0/unavailable', { status: 503 });
      server.route('/releases/download/v2.0.0/forbidden', { status: 403 });
      server.route('/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json', { status: 200, body: Buffer.from('{}') });

      await assert.rejects(
        resolveServerManifestPlacement(placementRequest(server, {
          stableManifestUrl: `${server.base}/releases/download/v2.0.0/unavailable`,
          admittedManifestSha256: 'a'.repeat(64)
        })),
        /failed with HTTP 503\./
      );
      await assert.rejects(
        resolveServerManifestPlacement(placementRequest(server, {
          stableManifestUrl: `${server.base}/releases/download/v2.0.0/forbidden`,
          admittedManifestSha256: 'a'.repeat(64)
        })),
        /failed with HTTP 403\./
      );

      const paths = server.requests.map((request) => request.path);
      assert.strictEqual(
        paths.filter((requestPath) => requestPath === '/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json')
          .length,
        0,
        'transport and authorization failures must not authorize the RC placement'
      );
    } finally {
      await server.stop();
    }
  });

  test('a wrong-digest stable manifest is a contradiction, not absence, and never falls back', async function () {
    this.timeout(20_000);
    const server = new ManifestFixtureServer();
    await server.start();
    try {
      const manifestBytes = manifestJson(
        '2.0.0',
        `${server.base}/releases/download/v2.0.0/ripr-server-v2.0.0-fixture-target.zip`,
        '0'.repeat(64)
      );
      server.route('/releases/download/v2.0.0/ripr-server-manifest-v2.0.0.json', { status: 200, body: manifestBytes });

      await assert.rejects(
        resolveServerManifestPlacement(placementRequest(server, {
          admittedManifestSha256: sha256Bytes(Buffer.from('different manifest bytes'))
        })),
        /does not match the admitted manifest SHA-256/
      );

      const paths = server.requests.map((request) => request.path);
      assert.ok(
        !paths.includes('/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json'),
        'a wrong-digest stable manifest must not authorize the RC placement'
      );
    } finally {
      await server.stop();
    }
  });

  test('an RC placement that contradicts the admission or typed identity is rejected terminally', async function () {
    this.timeout(20_000);
    const server = new ManifestFixtureServer();
    await server.start();
    try {
      server.route('/releases/download/v2.0.0/ripr-server-manifest-v2.0.0.json', { status: 404 });
      const wrongDigest = manifestJson(
        '2.0.0',
        `${server.base}/releases/download/v2.0.0-rc.1/ripr-server-v2.0.0-fixture-target.zip`,
        '0'.repeat(64)
      );
      const wrongGeneration = manifestJson(
        '1.9.9',
        `${server.base}/releases/download/v2.0.0-rc.1/ripr-server-v1.9.9-fixture-target.zip`,
        '0'.repeat(64)
      );
      const missingTarget = manifestBuffer(
        JSON.stringify({
          version: '2.0.0',
          assets: { 'other-target': { url: `${server.base}/a.zip`, sha256: '0'.repeat(64) } }
        })
      );

      // An absent RC placement stays terminal: no further lookup is derived.
      await assert.rejects(
        resolveServerManifestPlacement(placementRequest(server, {
          admittedManifestSha256: 'a'.repeat(64)
        })),
        /v2\.0\.0-rc\.1\/ripr-server-manifest-v2\.0\.0\.json failed with HTTP 404\./
      );
      server.route('/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json', {
        status: 200,
        body: wrongDigest
      });
      await assert.rejects(
        resolveServerManifestPlacement(placementRequest(server, {
          admittedManifestSha256: sha256Bytes(Buffer.from('expected other bytes'))
        })),
        /does not match the admitted manifest SHA-256/
      );
      server.route('/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json', {
        status: 200,
        body: wrongGeneration
      });
      await assert.rejects(
        resolveServerManifestPlacement(placementRequest(server, {
          admittedManifestSha256: sha256Bytes(wrongGeneration)
        })),
        /does not match distribution generation 2\.0\.0/
      );
      server.route('/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json', {
        status: 200,
        body: missingTarget
      });
      await assert.rejects(
        resolveServerManifestPlacement(placementRequest(server, {
          admittedManifestSha256: sha256Bytes(missingTarget)
        })),
        /No ripr server asset is listed for fixture-target/
      );
    } finally {
      await server.stop();
    }
  });

  test('without an admitted descriptor the RC placement is never fetched and stable absence stays terminal', async function () {
    this.timeout(20_000);
    const server = new ManifestFixtureServer();
    await server.start();
    try {
      server.route('/releases/download/v2.0.0/ripr-server-manifest-v2.0.0.json', { status: 404 });
      server.route('/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json', { status: 200, body: Buffer.from('{}') });

      await assert.rejects(
        resolveServerManifestPlacement(placementRequest(server)),
        /Stable server manifest is absent .* and no admitted RC fallback placement is available for 2\.0\.0-rc\.1\./
      );

      const paths = server.requests.map((request) => request.path);
      assert.ok(
        !paths.includes('/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json'),
        'a generation without an admitted descriptor has no fallback row'
      );
    } finally {
      await server.stop();
    }
  });

  test('transport failures are not absence and never fall back', async () => {
    const stableUrl = 'https://fixture.invalid/releases/download/v2.0.0/ripr-server-manifest-v2.0.0.json';
    const rcUrl = 'https://fixture.invalid/releases/download/v2.0.0-rc.1/ripr-server-manifest-v2.0.0.json';
    const fetchedUrls: string[] = [];
    const fetcher: ManifestBytesFetcher = async (url) => {
      fetchedUrls.push(url);
      return { kind: 'transport_failure', url, message: `Timed out while fetching ${url}.` };
    };

    await assert.rejects(
      resolveServerManifestPlacement(
        {
          requestedVersion: '2.0.0-rc.1',
          generation: '2.0.0',
          platformTarget: 'fixture-target',
          stableManifestUrl: stableUrl,
          rcManifestUrl: rcUrl,
          admittedManifestSha256: 'a'.repeat(64)
        },
        fetcher
      ),
      /Timed out while fetching/
    );
    assert.deepStrictEqual(fetchedUrls, [stableUrl], 'transport unavailability must not authorize the RC placement');
  });

  test('malformed stable manifests fail closed without a fallback attempt', async () => {
    const stableUrl = 'https://fixture.invalid/manifest.json';
    const rcUrl = 'https://fixture.invalid/rc/manifest.json';
    const fetchedUrls: string[] = [];
    const fetcher: ManifestBytesFetcher = async (url) => {
      fetchedUrls.push(url);
      return { kind: 'ok', bytes: Buffer.from('not json') };
    };

    await assert.rejects(
      resolveServerManifestPlacement(
        {
          requestedVersion: '2.0.0-rc.1',
          generation: '2.0.0',
          platformTarget: 'fixture-target',
          stableManifestUrl: stableUrl,
          rcManifestUrl: rcUrl
        },
        fetcher
      ),
      /Server manifest is not an object\.|Unexpected token/
    );
    assert.deepStrictEqual(fetchedUrls, [stableUrl], 'a malformed stable manifest must not authorize the RC placement');
  });

  suite('Managed server download adversarial integration (#1976)', () => {
    function storageInstallRequest(storage: string, version: string): ManagedServerInstallRequest {
      const platform = fixturePlatform();
      return {
        // Spell the root the way downloadServer does. `Uri.fsPath` lower-cases a
        // Windows drive letter, so the raw temp path names the same directory
        // with a different string (packaged run 46195085053).
        serversRoot: path.join(mockContext(storage).globalStorageUri.fsPath, 'servers'),
        version,
        platformTarget: platform.target,
        executableName: platform.executableName,
        archiveExtension: platform.archiveExtension
      };
    }

    test('production downloadServer rejects archive checksum mismatch before promotion', async function () {
      this.timeout(60_000);
      const server = new ManifestFixtureServer();
      await server.start();
      const archiveRoot = await fs.promises.mkdtemp(path.join(os.tmpdir(), 'ripr-adversarial-archive-'));
      const storage = await fs.promises.mkdtemp(path.join(os.tmpdir(), 'ripr-adversarial-checksum-'));
      try {
        const archive = await buildFixtureArchive(archiveRoot);
        const archivePath = `/fixtures/ripr-server-archive${process.platform === 'win32' ? '.zip' : '.tar.gz'}`;
        server.route('/ripr-server-manifest-v2.0.0.json', {
          status: 200,
          body: manifestJson('2.0.0', `${server.base}${archivePath}`, 'f'.repeat(64))
        });
        server.route(archivePath, { status: 200, body: archive.bytes });

        const attempt = downloadServer(
          mockContext(storage),
          fixtureConfig(server.base),
          fixturePlatform(),
          '2.0.0',
          captureOutput().channel
        );
        await assert.rejects(attempt, /Server archive checksum mismatch/);

        assert.strictEqual(await readManagedServerInstallation(storageInstallRequest(storage, '2.0.0')), undefined);
        const versionDir = path.join(storage, 'servers', '2.0.0', 'fixture-target');
        assert.strictEqual(fs.existsSync(versionDir), false, 'checksum failure must not promote an installation');

        const paths = server.requests.map((request) => request.path);
        assert.ok(paths.includes('/ripr-server-manifest-v2.0.0.json'));
        assert.ok(paths.includes(archivePath), 'archive may be fetched before digest verification rejects promotion');
      } finally {
        await fs.promises.rm(storage, { recursive: true, force: true });
        await fs.promises.rm(archiveRoot, { recursive: true, force: true });
        await server.stop();
      }
    });

    test('production downloadServer failed upgrade preserves prior verified cache', async function () {
      this.timeout(120_000);
      const server = new ManifestFixtureServer();
      await server.start();
      const archiveRoot = await fs.promises.mkdtemp(path.join(os.tmpdir(), 'ripr-adversarial-upgrade-'));
      const storage = await fs.promises.mkdtemp(path.join(os.tmpdir(), 'ripr-adversarial-prior-'));
      try {
        const priorArchive = await buildFixtureArchive(path.join(archiveRoot, 'prior'));
        const upgradeArchive = await buildFixtureArchive(path.join(archiveRoot, 'upgrade'));
        const priorArchivePath = `/fixtures/prior${process.platform === 'win32' ? '.zip' : '.tar.gz'}`;
        const upgradeArchivePath = `/fixtures/upgrade${process.platform === 'win32' ? '.zip' : '.tar.gz'}`;
        server.route('/ripr-server-manifest-v2.0.0.json', {
          status: 200,
          body: manifestJson('2.0.0', `${server.base}${priorArchivePath}`, priorArchive.sha256)
        });
        server.route(priorArchivePath, { status: 200, body: priorArchive.bytes });
        server.route('/ripr-server-manifest-v2.1.0.json', {
          status: 200,
          body: manifestJson('2.1.0', `${server.base}${upgradeArchivePath}`, 'e'.repeat(64))
        });
        server.route(upgradeArchivePath, { status: 200, body: upgradeArchive.bytes });

        const prior = await downloadServer(
          mockContext(storage),
          fixtureConfig(server.base),
          fixturePlatform(),
          '2.0.0',
          captureOutput().channel
        );
        assert.strictEqual(prior.receipt.installationState, 'complete');

        await assert.rejects(
          downloadServer(
            mockContext(storage),
            fixtureConfig(server.base),
            fixturePlatform(),
            '2.1.0',
            captureOutput().channel
          ),
          /Server archive checksum mismatch/
        );

        const retained = await readManagedServerInstallation(storageInstallRequest(storage, '2.0.0'));
        assert.ok(retained);
        assert.strictEqual(retained.executablePath, prior.executablePath);
        assert.strictEqual(await readManagedServerInstallation(storageInstallRequest(storage, '2.1.0')), undefined);
        assert.strictEqual(fs.existsSync(path.join(storage, 'servers', '2.1.0', 'fixture-target')), false);
      } finally {
        await fs.promises.rm(storage, { recursive: true, force: true });
        await fs.promises.rm(archiveRoot, { recursive: true, force: true });
        await server.stop();
      }
    });
  });
});
