import * as cp from 'child_process';
import * as crypto from 'crypto';
import { promises as fsp } from 'fs';
import * as https from 'https';
import * as path from 'path';
import * as vscode from 'vscode';
import { distributionManifestUrl, distributionPlacements, ResolvedDistributionRequest } from './distributionDescriptor';
import {
  AdmittedServerManifest, admitInitialRequestTarget, admitManifestBytes, admitRedirectTarget,
  assetUrlForSubject, RELEASE_ASSET_HOSTS, RedirectPolicy
} from './manifestTrust';
import { extractAdmittedArchive } from './archiveInventory';
import { RiprConfig } from './config';
import {
  distributionGeneration,
  installManagedServer,
  ManagedServerInstallation,
  ManagedServerInstallRequest,
  readManagedServerInstallation,
  ResolvedArchive,
  safeDigestEquals,
  validateManagedServerVersion
} from './managedServerInstall';
import { SERVER_START_TIMEOUT_MS } from './lspCompatibility';
import { RiprPlatform } from './platform';
import { SERVER_DISTRIBUTION_DESCRIPTORS, ServerDistributionDescriptor } from './serverDescriptor';

export interface ManifestAsset {
  readonly url: string;
  readonly sha256: string;
}

export interface ServerManifest {
  readonly version: string;
  readonly assets: Record<string, ManifestAsset>;
}

/**
 * How one manifest placement fetch ended (#3798 failure law): only a direct,
 * non-redirected HTTP 404 is authoritative absence; every other outcome is a
 * contradiction or transport failure and never authorizes a fallback.
 */
export type ManifestFetchOutcome =
  | { readonly kind: 'ok'; readonly bytes: Buffer }
  | { readonly kind: 'authoritative_absence'; readonly url: string }
  | {
      readonly kind: 'http_failure';
      readonly url: string;
      readonly statusCode: number;
      readonly redirected: boolean;
    }
  | { readonly kind: 'transport_failure'; readonly url: string; readonly message: string };

/** A manifest placement fetch that did not return a payload. */
export type ManifestFetchNonSuccess = Exclude<ManifestFetchOutcome, { readonly kind: 'ok' }>;

/** Maximum manifest JSON payload accepted from the download source. */
export const MANIFEST_MAX_BYTES = 1024 * 1024;

/** Maximum server archive payload accepted from the download source. */
export const ARCHIVE_MAX_BYTES = 200 * 1024 * 1024;

const REDIRECT_ALLOWED_HOSTS = new Set([
  'github.com',
  'www.github.com',
  'objects.githubusercontent.com',
  'release-assets.githubusercontent.com'
]);

export type ManifestBytesFetcher = (url: string) => Promise<ManifestFetchOutcome>;

/**
 * Placement observation, kept separate from manifest and archive content
 * identity (#3798): which exact manifest URL was selected, and whether the RC
 * placement was selected only after authoritative stable absence.
 */
export type ManifestPlacementObservation =
  | { readonly placement: 'stable'; readonly manifestUrl: string }
  | {
      readonly placement: 'rc_after_stable_absent';
      readonly stableManifestUrl: string;
      readonly rcManifestUrl: string;
    };

export interface SelectedServerManifest {
  readonly manifest: ServerManifest;
  readonly manifestUrl: string;
  readonly observation: ManifestPlacementObservation;
  /** Raw-byte SHA-256 of the manifest that was selected. */
  readonly manifestSha256: string;
}

export interface ManifestPlacementRequest {
  readonly requestedVersion: string;
  readonly generation: string;
  readonly platformTarget: string;
  readonly stableManifestUrl: string;
  readonly rcManifestUrl?: string;
  readonly admittedManifestSha256?: string;
}

export interface ManifestPlacementPlan {
  readonly generation: string;
  readonly stableManifestUrl: string;
  /** The one predeclared exact RC placement; never present for mirror routes. */
  readonly rcManifestUrl?: string;
}

export async function downloadServer(
  context: vscode.ExtensionContext,
  config: RiprConfig,
  platform: RiprPlatform,
  version: string,
  output: vscode.OutputChannel,
  distribution?: ResolvedDistributionRequest
): Promise<ManagedServerInstallation> {
  const managedVersion = validateManagedServerVersion(version);
  const origin = downloadOriginLabel(config, managedVersion, distribution);
  return vscode.window.withProgress(
    {
      location: vscode.ProgressLocation.Notification,
      title: `ripr: downloading server ${managedVersion} for ${platform.target} from ${origin}`,
      cancellable: false
    },
    (progress) =>
      downloadServerWithProgress(context, config, platform, managedVersion, output, progress, distribution)
  );
}

async function downloadServerWithProgress(
  context: vscode.ExtensionContext,
  config: RiprConfig,
  platform: RiprPlatform,
  version: string,
  output: vscode.OutputChannel,
  progress: vscode.Progress<{ message?: string; increment?: number }>,
  distribution?: ResolvedDistributionRequest
): Promise<ManagedServerInstallation> {
  const requestedVersion = validateManagedServerVersion(version);
  const generation = distributionGeneration(requestedVersion);
  const request = installRequest(context, requestedVersion, platform, distribution);
  return installManagedServer(request, {
    resolveArchive: async () => {
      // Schema 2 pins the raw manifest before parsing its placement-neutral archive subjects.
      if (distribution?.manifestSha256 !== undefined) {
        return downloadAdmittedAsset(config, distribution, platform, version, output, progress);
      }

      progress.report({ message: 'Fetching release manifest…' });
      if (distribution) {
        return downloadLegacyDescriptorAsset(config.downloadBaseUrl, distribution, platform, request, output);
      }
      const placement = manifestPlacementPlan(config.downloadBaseUrl, requestedVersion);
      const selection = await resolveServerManifestPlacement(
        {
          requestedVersion,
          generation,
          platformTarget: platform.target,
          stableManifestUrl: placement.stableManifestUrl,
          rcManifestUrl: placement.rcManifestUrl,
          admittedManifestSha256: request.admittedManifestSha256
        },
        fetchManifestBytesOverHttps
      );
      output.appendLine(
        selection.observation.placement === 'stable'
          ? `Selected stable server manifest for generation ${generation} at ${selection.manifestUrl}.`
          : `Stable server manifest at ${selection.observation.stableManifestUrl} is absent; selected the exact RC placement at ${selection.manifestUrl} with the admitted manifest digest.`
      );
      const asset = selection.manifest.assets[platform.target];
      if (!asset) {
        throw new Error(`No ripr server asset is listed for ${platform.target} in manifest ${selection.manifest.version}.`);
      }

      output.appendLine(`Downloading ripr server ${version} for ${platform.target}.`);
      progress.report({ message: `Downloading ${platform.executableName}…` });
      const bytes = await fetchBuffer(selectedArchiveUrl(selection, asset));
      progress.report({ message: 'Verifying checksum…' });
      return {
        manifestVersion: selection.manifest.version,
        expectedSha256: asset.sha256,
        bytes,
        manifestUrl: selection.manifestUrl,
        manifestPlacement: selection.observation.placement,
        manifestSha256: selection.manifestSha256
      };
    },
    extractArchive: async (archivePath, destination) => {
      progress.report({ message: 'Extracting…' });
      // Inventory authority (#1641): checksum-verified bytes are decoded by
      // the owned parser, policed, and budgeted before any file is created.
      // No system extractor ever touches archive bytes on this path.
      await extractAdmittedArchive(
        await fsp.readFile(archivePath),
        platform.archiveExtension,
        destination,
        platform.executableName
      );
    },
    probeExecutable: (executablePath) => probeDownloadedExecutable(executablePath)
  });
}

/**
 * Resolves the manifest for one distribution generation across its placements
 * (#3798): the exact stable placement first; on authoritative stable absence,
 * the one predeclared exact RC placement admitted by the same raw-byte
 * manifest digest. Every other outcome fails closed with its original typed
 * reason — a contradiction is not absence, and transport unavailability is
 * not absence.
 */
export async function resolveServerManifestPlacement(
  request: ManifestPlacementRequest,
  fetchManifestBytes: ManifestBytesFetcher = fetchManifestBytesOverHttps
): Promise<SelectedServerManifest> {
  const stable = await fetchManifestBytes(request.stableManifestUrl);
  if (stable.kind === 'ok') {
    const manifest = parseAdmittedManifest(stable.bytes, request.admittedManifestSha256, request.stableManifestUrl);
    assertPlacementIdentity(manifest, request, request.stableManifestUrl);
    return {
      manifest,
      manifestUrl: request.stableManifestUrl,
      observation: { placement: 'stable', manifestUrl: request.stableManifestUrl },
      manifestSha256: sha256Hex(stable.bytes)
    };
  }
  if (stable.kind !== 'authoritative_absence') {
    throw placementFetchError(stable);
  }
  if (!request.rcManifestUrl || !request.admittedManifestSha256) {
    throw new Error(
      `Stable server manifest is absent (${request.stableManifestUrl} returned 404) and no admitted RC fallback placement is available for ${request.requestedVersion}.`
    );
  }
  const rc = await fetchManifestBytes(request.rcManifestUrl);
  if (rc.kind !== 'ok') {
    throw placementFetchError(rc);
  }
  const rcManifest = parseAdmittedManifest(rc.bytes, request.admittedManifestSha256, request.rcManifestUrl);
  assertPlacementIdentity(rcManifest, request, request.rcManifestUrl);
  return {
    manifest: rcManifest,
    manifestUrl: request.rcManifestUrl,
    observation: {
      placement: 'rc_after_stable_absent',
      stableManifestUrl: request.stableManifestUrl,
      rcManifestUrl: request.rcManifestUrl
    },
    manifestSha256: sha256Hex(rc.bytes)
  };
}

/**
 * The manifest placements for a requested server version (#3798). The
 * manifest file is keyed by the distribution generation; on the default
 * GitHub release route a prerelease request carries exactly one predeclared
 * RC fallback row — its own release tag serving the same generation-keyed
 * manifest. Configured mirror routes serve a single placement directory and
 * have no accepted RC route.
 */
export function manifestPlacementPlan(downloadBaseUrl: string, requestedVersion: string): ManifestPlacementPlan {
  const generation = distributionGeneration(requestedVersion);
  const manifestFile = `ripr-server-manifest-v${generation}.json`;
  const base = downloadBaseUrl.trim();
  if (base.length > 0) {
    return { generation, stableManifestUrl: `${base.replace(/\/+$/, '')}/${manifestFile}` };
  }
  const stableManifestUrl = `https://github.com/EffortlessMetrics/ripr/releases/download/v${generation}/${manifestFile}`;
  if (requestedVersion === generation) {
    return { generation, stableManifestUrl };
  }
  return {
    generation,
    stableManifestUrl,
    rcManifestUrl: `https://github.com/EffortlessMetrics/ripr/releases/download/v${requestedVersion}/${manifestFile}`
  };
}

/**
 * The archive URL on the placement that served the manifest: RC placements
 * carry the same generation-keyed archive names, so the archive is fetched
 * beside the manifest that admitted it — identical archive identity, observed
 * placement (#3798).
 */
export function placementArchiveUrl(manifestUrl: string, assetUrl: string): string {
  const fileName = assetUrl.substring(assetUrl.lastIndexOf('/') + 1);
  if (fileName.length === 0) {
    throw new Error(`Server manifest asset URL ${assetUrl} does not name an archive file.`);
  }
  const baseDirectory = manifestUrl.substring(0, manifestUrl.lastIndexOf('/') + 1);
  return `${baseDirectory}${fileName}`;
}

export function cachedServerInstallation(
  context: vscode.ExtensionContext,
  version: string,
  platform: RiprPlatform,
  distribution?: ResolvedDistributionRequest
): Promise<ManagedServerInstallation | undefined> {
  return readManagedServerInstallation(installRequest(context, version, platform, distribution));
}

function admittedDescriptor(generation: string): ServerDistributionDescriptor | undefined {
  return SERVER_DISTRIBUTION_DESCRIPTORS.find(
    (descriptor) => descriptor.generation === generation && /^[0-9a-f]{64}$/i.test(descriptor.manifestSha256)
  );
}

function selectedArchiveUrl(selection: SelectedServerManifest, asset: ManifestAsset): string {
  if (selection.observation.placement === 'stable') {
    return asset.url;
  }
  return placementArchiveUrl(selection.manifestUrl, asset.url);
}

function installRequest(
  context: vscode.ExtensionContext,
  version: string,
  platform: RiprPlatform,
  distribution?: ResolvedDistributionRequest
): ManagedServerInstallRequest {
  const admittedManifestSha256 = admittedDescriptor(distributionGeneration(version))?.manifestSha256;
  if (admittedManifestSha256 !== undefined && distribution?.manifestSha256 !== undefined
    && !safeDigestEquals(admittedManifestSha256, distribution.manifestSha256)) {
    throw new Error('Embedded and release-catalogue manifest SHA-256 admissions disagree.');
  }
  return {
    serversRoot: path.join(context.globalStorageUri.fsPath, 'servers'),
    version,
    platformTarget: platform.target,
    executableName: platform.executableName,
    archiveExtension: platform.archiveExtension,
    ...(admittedManifestSha256 !== undefined ? { admittedManifestSha256 } : {}),
    ...(distribution !== undefined ? { distributionIdentity: distribution.descriptorIdentity } : {}),
    ...(distribution?.manifestSha256 !== undefined ? { expectedManifestSha256: distribution.manifestSha256 } : {})
  };
}

/** Schema 1 names the placements and uses the legacy asset map. Only the release catalogue can pin these bytes. */
async function downloadLegacyDescriptorAsset(
  baseUrl: string,
  distribution: ResolvedDistributionRequest,
  platform: RiprPlatform,
  request: ManagedServerInstallRequest,
  output: vscode.OutputChannel
): Promise<ResolvedArchive> {
  const selection = await fetchManifestForDistribution(baseUrl, distribution, request.version, request.admittedManifestSha256);
  const manifest = selection.manifest.parsed;
  assertPlacementIdentity(manifest, {
    generation: distributionGeneration(request.version),
    platformTarget: platform.target
  }, selection.manifestUrl);
  const asset = manifest.assets[platform.target];
  const fallback = selection.manifestSelection === 'fallback_exact_after_preferred_absent';
  const preferredRc = distribution.preferredPlacement.channel === 'rc';
  const archiveUrl = fallback || preferredRc ? placementArchiveUrl(selection.manifestUrl, asset.url) : asset.url;
  output.appendLine(`Selected server manifest at ${selection.manifestUrl} (${selection.manifestSelection}).`);
  return {
    manifestVersion: manifest.version,
    expectedSha256: asset.sha256,
    bytes: await fetchDescriptorBytes(archiveUrl, ARCHIVE_MAX_BYTES),
    manifestSha256: selection.manifest.sha256,
    manifestUrl: selection.manifestUrl,
    ...(preferredRc ? {} : { manifestPlacement: fallback ? 'rc_after_stable_absent' : 'stable' }),
    selectedManifestUrl: selection.manifestUrl,
    manifestSelection: selection.manifestSelection,
    preferredManifestObservation: selection.preferredManifestObservation,
    fallbackManifestObservation: selection.fallbackManifestObservation
  };
}

/**
 * Descriptor-bound asset download. The manifest digest gates the raw bytes
 * before any field is read; the asset URL composes from the accepted
 * placement plus the admitted bare subject, so a replaced manifest cannot
 * select its own host. The returned admission stamp flows into the install
 * receipt, binding the cache entry to the exact descriptor/manifest tuple.
 */
async function downloadAdmittedAsset(
  config: RiprConfig,
  distribution: ResolvedDistributionRequest,
  platform: RiprPlatform,
  version: string,
  output: vscode.OutputChannel,
  progress: vscode.Progress<{ message?: string; increment?: number }>
): Promise<ResolvedArchive> {
  const expectedDigest = distribution.manifestSha256 as string;
  const admitted = await fetchAdmittedManifestForDistribution(
    config.downloadBaseUrl,
    distribution,
    version,
    expectedDigest
  );
  if (admitted.manifest.productVersion !== version) {
    throw new Error(
      `Admitted manifest product version ${admitted.manifest.productVersion} does not match requested version ${version}.`
    );
  }
  const asset = admitted.manifest.assets[platform.target];
  if (!asset) {
    throw new Error(`No ripr server asset is listed for ${platform.target} in the admitted manifest.`);
  }
  const placementBase = admitted.manifestUrl.slice(0, admitted.manifestUrl.lastIndexOf('/'));
  const assetUrl = assetUrlForSubject(placementBase, asset.subject);
  output.appendLine(`Downloading ripr server ${version} for ${platform.target} from admitted placement.`);
  progress.report({ message: `Downloading ${platform.executableName}…` });
  const bytes = await fetchDescriptorBytes(assetUrl, Math.min(asset.archiveSize, ARCHIVE_MAX_BYTES));
  progress.report({ message: 'Verifying checksum…' });
  return {
    manifestVersion: admitted.manifest.productVersion,
    expectedSha256: asset.sha256,
    bytes,
    manifestSha256: expectedDigest,
    admittedManifestSha256: expectedDigest,
    selectedManifestUrl: admitted.manifestUrl,
    manifestSelection: admitted.manifestSelection,
    preferredManifestObservation: admitted.preferredManifestObservation,
    fallbackManifestObservation: admitted.fallbackManifestObservation
  };
}

export type FetchAdmittedManifest = (
  url: string,
  expectedDigest: string
) => Promise<AdmittedServerManifest>;

export type AdmittedManifestSelection = DistributionManifestSelection<AdmittedServerManifest>;

interface DistributionManifestSelection<T> {
  readonly manifest: T;
  readonly manifestUrl: string;
  readonly manifestSelection: 'preferred_exact' | 'fallback_exact_after_preferred_absent';
  readonly preferredManifestObservation: 'accepted' | 'direct_not_found';
  readonly fallbackManifestObservation: 'not_requested' | 'accepted';
}

/**
 * Fetches the descriptor-bound manifest from the preferred exact placement.
 * Only an authoritative direct 404 may select the one predeclared fallback.
 * Both placements are admitted against the same embedded manifest digest, so
 * fallback changes the observed location without changing content authority.
 */
export async function fetchAdmittedManifestForDistribution(
  baseUrl: string,
  distribution: ResolvedDistributionRequest,
  version: string,
  expectedDigest: string,
  fetchImpl: FetchAdmittedManifest = fetchAdmittedManifest
): Promise<AdmittedManifestSelection> {
  return selectDistributionManifest(baseUrl, distribution, version, expectedDigest, (url) => fetchImpl(url, expectedDigest));
}

async function selectDistributionManifest<T>(
  baseUrl: string,
  distribution: ResolvedDistributionRequest,
  version: string,
  admittedDigest: string | undefined,
  fetchAtPlacement: (url: string) => Promise<T>
): Promise<DistributionManifestSelection<T>> {
  const [preferred, ...fallbacks] = manifestCandidatesForDistribution(baseUrl, distribution, version);
  try {
    return {
      manifest: await fetchAtPlacement(preferred),
      manifestUrl: preferred,
      manifestSelection: 'preferred_exact',
      preferredManifestObservation: 'accepted',
      fallbackManifestObservation: 'not_requested'
    };
  } catch (error) {
    const fallback = fallbacks[0];
    if (fallback === undefined || admittedDigest === undefined || !isDirectManifestNotFound(error)) {
      throw error;
    }
    return {
      manifest: await fetchAtPlacement(fallback),
      manifestUrl: fallback,
      manifestSelection: 'fallback_exact_after_preferred_absent',
      preferredManifestObservation: 'direct_not_found',
      fallbackManifestObservation: 'accepted'
    };
  }
}

export async function fetchAdmittedManifest(url: string, expectedDigest: string): Promise<AdmittedServerManifest> {
  const body = await fetchDescriptorBytes(url, MANIFEST_MAX_BYTES);
  return admitManifestBytes(body, expectedDigest);
}

export function fetchPolicyFor(url: string): RedirectPolicy {
  let host = '';
  try {
    host = new URL(url).hostname;
  } catch {
    throw new Error(`Release URL ${JSON.stringify(url)} is not a valid URL.`);
  }
  return { initialHost: host, admittedHosts: RELEASE_ASSET_HOSTS };
}

/**
 * Ordered release-manifest URLs for one download: the preferred placement
 * first, then the bounded predeclared fallbacks. A configured mirror is an
 * explicit transport choice and serves the preferred placement only — it
 * never falls through to RC. Without a descriptor the legacy
 * version-pinned URL is the only candidate.
 */
export function manifestCandidatesForDistribution(
  baseUrl: string,
  distribution: ResolvedDistributionRequest | undefined,
  version: string
): string[] {
  if (!distribution) {
    return [manifestUrl(baseUrl, version)];
  }
  if (baseUrl.trim().length > 0) {
    return [distributionManifestUrl(baseUrl, distribution, distribution.preferredPlacement)];
  }
  return distributionPlacements(distribution).map((placement) =>
    distributionManifestUrl('', distribution, placement)
  );
}

/**
 * Failure of one manifest fetch that records whether the candidate is
 * simply unpublished. Only a direct (non-redirected) initial HTTP 404
 * means "this placement has no manifest"; every other failure —
 * transport errors, timeouts, HTTP 5xx, redirect-chain failures, malformed
 * bodies — propagates instead of selecting a different placement.
 */
export class ManifestFetchError extends Error {
  readonly statusCode?: number;
  readonly redirected: boolean;

  constructor(message: string, options: { statusCode?: number; redirected: boolean }) {
    super(message);
    this.name = 'ManifestFetchError';
    this.statusCode = options.statusCode;
    this.redirected = options.redirected;
  }
}

/** True when a manifest fetch failed because the candidate URL is unpublished. */
export function isDirectManifestNotFound(error: unknown): boolean {
  return error instanceof ManifestFetchError && error.statusCode === 404 && !error.redirected;
}

function manifestUrl(baseUrl: string, version: string): string {
  const file = `ripr-server-manifest-v${version}.json`;
  const base = baseUrl.trim();
  if (base.length > 0) {
    return `${base.replace(/\/+$/, '')}/${file}`;
  }
  return `https://github.com/EffortlessMetrics/ripr/releases/download/v${version}/${file}`;
}

async function fetchDescriptorBytes(url: string, maxBytes: number): Promise<Buffer> {
  const outcome = await fetchManifestBytesOverHttps(url, maxBytes, fetchPolicyFor(url));
  if (outcome.kind === 'ok') {
    return outcome.bytes;
  }
  if (outcome.kind === 'authoritative_absence') {
    throw new ManifestFetchError(`Manifest not found at ${url}.`, { statusCode: 404, redirected: false });
  }
  throw placementFetchError(outcome);
}

/** Schema 1 carries placements. The generated release catalogue supplies the optional raw-byte digest. */
export function fetchManifestForDistribution(
  baseUrl: string,
  distribution: ResolvedDistributionRequest,
  version: string,
  digest: string | undefined,
  fetchBytes: (url: string) => Promise<Buffer> = (url) => fetchDescriptorBytes(url, MANIFEST_MAX_BYTES)
): Promise<DistributionManifestSelection<{ parsed: ServerManifest; sha256: string }>> {
  return selectDistributionManifest(baseUrl, distribution, version, digest, async (url) => {
    const bytes = await fetchBytes(url);
    return { parsed: parseAdmittedManifest(bytes, digest, url), sha256: sha256Hex(bytes) };
  });
}

function downloadOriginLabel(config: RiprConfig, version: string, distribution?: ResolvedDistributionRequest): string {
  try {
    const preferred = distribution
      ? distributionManifestUrl(config.downloadBaseUrl, distribution)
      : manifestPlacementPlan(config.downloadBaseUrl, version).stableManifestUrl;
    return new URL(preferred).host;
  } catch {
    return 'the configured download mirror';
  }
}

function sha256Hex(bytes: Buffer): string {
  return crypto.createHash('sha256').update(bytes).digest('hex');
}

function parseAdmittedManifest(
  bytes: Buffer,
  admittedManifestSha256: string | undefined,
  url: string
): ServerManifest {
  if (admittedManifestSha256 !== undefined) {
    const observed = crypto.createHash('sha256').update(bytes).digest('hex');
    if (!safeDigestEquals(observed, admittedManifestSha256)) {
      throw new Error(
        `Server manifest at ${url} does not match the admitted manifest SHA-256 for its distribution generation.`
      );
    }
  }
  const parsed: unknown = JSON.parse(bytes.toString('utf8'));
  if (!parsed || typeof parsed !== 'object') {
    throw new Error('Server manifest is not an object.');
  }
  const manifest = parsed as Record<string, unknown>;
  if (typeof manifest.version !== 'string' || !manifest.assets || typeof manifest.assets !== 'object') {
    throw new Error('Server manifest is missing a string version or asset map.');
  }
  for (const [target, value] of Object.entries(manifest.assets as Record<string, unknown>)) {
    if (!value || typeof value !== 'object') {
      throw new Error(`Server manifest asset ${target} is not an object.`);
    }
    const asset = value as Record<string, unknown>;
    if (typeof asset.url !== 'string' || typeof asset.sha256 !== 'string') {
      throw new Error(`Server manifest asset ${target} is missing its URL or SHA-256 digest.`);
    }
  }
  return parsed as ServerManifest;
}

function assertPlacementIdentity(manifest: ServerManifest, request: Pick<ManifestPlacementRequest, 'generation' | 'platformTarget'>, url: string): void {
  if (manifest.version !== request.generation) {
    throw new Error(
      `Server manifest version ${manifest.version} at ${url} does not match distribution generation ${request.generation}.`
    );
  }
  if (!manifest.assets[request.platformTarget]) {
    throw new Error(`No ripr server asset is listed for ${request.platformTarget} in the manifest at ${url}.`);
  }
}

function placementFetchError(outcome: ManifestFetchNonSuccess): Error {
  if (outcome.kind === 'authoritative_absence') {
    return new Error(`GET ${outcome.url} failed with HTTP 404.`);
  }
  if (outcome.kind === 'http_failure') {
    const redirected = outcome.redirected ? ' after redirect' : '';
    return new Error(`GET ${outcome.url} failed with HTTP ${outcome.statusCode}${redirected}.`);
  }
  return new Error(outcome.message);
}

export function isAllowedHttpsRedirect(fromUrl: string, toUrl: string): boolean {
  let from: URL;
  let to: URL;
  try {
    from = new URL(fromUrl);
    to = new URL(toUrl);
  } catch {
    return false;
  }
  if (to.protocol !== 'https:') {
    return false;
  }
  if (to.host === from.host) {
    return true;
  }
  return REDIRECT_ALLOWED_HOSTS.has(to.host);
}

export function fetchManifestBytesOverHttps(
  url: string,
  maxBytes = MANIFEST_MAX_BYTES,
  policy?: RedirectPolicy
): Promise<ManifestFetchOutcome> {
  return new Promise((resolve) => {
    let settled = false;
    const finish = (outcome: ManifestFetchOutcome): void => {
      if (settled) {
        return;
      }
      settled = true;
      resolve(outcome);
    };
    const attempt = (target: string, redirects: number): void => {
      // Request creation can throw synchronously: a redirect `Location` may
      // resolve to a non-`https:` URL, and the https request call rejects
      // such a
      // protocol (`ERR_INVALID_PROTOCOL`) before any callback exists. On a
      // redirect hop that throw escapes the promise context as an uncaught
      // exception while this promise never settles, so the refusal and the
      // whole request setup must resolve the typed transport failure instead
      // (#3798: fail closed, never crash, never hang).
      let request: import('http').ClientRequest;
      try {
        if (policy && redirects === 0) {
          admitInitialRequestTarget(target, policy);
        }
        if (new URL(target).protocol !== 'https:') {
          finish({
            kind: 'transport_failure',
            url: target,
            message: `Refusing non-HTTPS manifest URL ${target}.`
          });
          return;
        }
        request = https.get(target, (response) => {
          const statusCode = response.statusCode ?? 0;
          const location = response.headers.location;
          if (statusCode >= 300 && statusCode < 400 && location) {
            response.resume();
            if (redirects >= 5) {
              finish({
                kind: 'transport_failure',
                url: target,
                message: `Too many redirects while fetching ${target}.`
              });
              return;
            }
            let redirectedUrl: string;
            try {
              redirectedUrl = policy
                ? admitRedirectTarget(target, location, policy)
                : new URL(location, target).toString();
            } catch (error) {
              finish({
                kind: 'transport_failure',
                url: target,
                message: `Invalid redirect from ${target}: ${error instanceof Error ? error.message : String(error)}`
              });
              return;
            }
            if (!isAllowedHttpsRedirect(target, redirectedUrl)) {
              finish({
                kind: 'transport_failure',
                url: target,
                message: `Refusing redirect from ${target} to disallowed host ${new URL(redirectedUrl).host}.`
              });
              return;
            }
            attempt(redirectedUrl, redirects + 1);
            return;
          }
          if (statusCode === 404 && redirects === 0) {
            response.resume();
            finish({ kind: 'authoritative_absence', url: target });
            return;
          }
          if (statusCode < 200 || statusCode >= 300) {
            response.resume();
            finish({ kind: 'http_failure', url: target, statusCode, redirected: redirects > 0 });
            return;
          }

          const contentLengthHeader = response.headers['content-length'];
          if (contentLengthHeader !== undefined) {
            const declaredLength = Number(contentLengthHeader);
            if (Number.isFinite(declaredLength) && declaredLength > maxBytes) {
              request.destroy();
              finish({
                kind: 'transport_failure',
                url: target,
                message: `Response Content-Length ${declaredLength} exceeds the ${maxBytes} byte limit while fetching ${target}.`
              });
              return;
            }
          }

          const chunks: Buffer[] = [];
          let receivedBytes = 0;
          response.on('data', (chunk: Buffer) => {
            receivedBytes += chunk.length;
            if (receivedBytes > maxBytes) {
              request.destroy();
              finish({
                kind: 'transport_failure',
                url: target,
                message: `Response body exceeds the ${maxBytes} byte limit while fetching ${target}.`
              });
              return;
            }
            chunks.push(chunk);
          });
          response.on('end', () => finish({ kind: 'ok', bytes: Buffer.concat(chunks) }));
          // A connection that dies mid-body closes the response without
          // `end`; without this guard the promise would pend forever. The
          // resolve is idempotent, so a complete response keeps its `ok`.
          response.on('close', () => {
            if (!response.complete) {
              finish({
                kind: 'transport_failure',
                url: target,
                message: `Manifest response from ${target} closed before completion.`
              });
            }
          });
          response.on('error', (error) => {
            finish({
              kind: 'transport_failure',
              url: target,
              // A body cut off by the peer arrives here as "aborted" with
              // the reset only in `code`; keep both and name the URL.
              message: requestErrorMessage(target, error instanceof Error ? error : new Error(String(error)))
            });
          });
        });
        request.on('error', (error) => {
          finish({ kind: 'transport_failure', url: target, message: requestErrorMessage(target, error) });
        });
        request.setTimeout(30_000, () => {
          request.destroy(new Error(`Timed out while fetching ${target}.`));
        });
      } catch (error) {
        finish({
          kind: 'transport_failure',
          url: target,
          message: error instanceof Error ? error.message : String(error)
        });
      }
    };
    attempt(url, 0);
  });
}

/**
 * The text of a failed request. A raw socket error ("getaddrinfo ENOTFOUND
 * host") does not say what was being fetched, so the URL is added unless the
 * error already names it (the fetch timeout does). When a host has several
 * addresses and every connection attempt fails, Node reports an
 * AggregateError whose own message is empty and whose cause is only in
 * `code`; the code is kept so the failure still reads, and still classifies,
 * as a connection problem (#13638).
 */
export function requestErrorMessage(target: string, error: Error): string {
  const code = (error as NodeJS.ErrnoException).code;
  const text = error.message.trim();
  const detail = typeof code === 'string' && code.length > 0 && !text.includes(code)
    ? `${code} ${text}`.trim()
    : text;
  if (detail.includes(target)) {
    return detail;
  }
  return `Could not fetch ${target}: ${detail.length > 0 ? detail : 'the request failed without a reported cause'}`;
}

async function fetchBuffer(url: string): Promise<Buffer> {
  const outcome = await fetchManifestBytesOverHttps(url, ARCHIVE_MAX_BYTES);
  if (outcome.kind === 'ok') {
    return outcome.bytes;
  }
  throw placementFetchError(outcome);
}

async function extractArchive(archivePath: string, destination: string, platform: RiprPlatform): Promise<void> {
  if (platform.archiveExtension === 'zip') {
    await inspectZipArchive(archivePath);
    await expandZipArchive(archivePath, destination);
    return;
  }
  await inspectTarArchive(archivePath);
  await runProcess('tar', ['-xzf', archivePath, '-C', destination]);
}

/**
 * The environment for a Windows PowerShell 5.1 (`powershell.exe`) child.
 *
 * A VS Code started from a PowerShell 7 terminal inherits that shell's
 * `PSModulePath`, which lists the PowerShell 7 module directories first.
 * Windows PowerShell then loads the PowerShell 7 copy of
 * `Microsoft.PowerShell.Archive`, whose `Expand-Archive` calls a .NET overload
 * that .NET Framework does not have, and extracts nothing. Without the
 * variable, Windows PowerShell builds its own default module path.
 */
export function windowsPowerShellEnvironment(env: NodeJS.ProcessEnv = process.env): NodeJS.ProcessEnv {
  // Windows environment names are case-insensitive; a copied environment
  // keeps whatever spelling the parent used.
  return Object.fromEntries(
    Object.entries(env).filter(([name]) => name.toLowerCase() !== 'psmodulepath'),
  );
}

/**
 * Extracts a zip archive with Windows PowerShell. `Expand-Archive` reports a
 * failed member as a non-terminating error, which leaves the exit code at 0;
 * `$ErrorActionPreference = 'Stop'` turns that into a failed process so an
 * extraction fault is reported as itself instead of as a missing executable.
 */
export async function expandZipArchive(archivePath: string, destination: string): Promise<void> {
  await runProcess(
    'powershell.exe',
    [
      '-NoProfile',
      '-ExecutionPolicy',
      'Bypass',
      '-Command',
      `$ErrorActionPreference = 'Stop'; Expand-Archive -LiteralPath ${quotePowerShell(archivePath)} -DestinationPath ${quotePowerShell(destination)} -Force`
    ],
    windowsPowerShellEnvironment()
  );
}

/** Maximum member count accepted from a server archive before extraction. */
export const ARCHIVE_MAX_MEMBERS = 1000;

/**
 * Lists a tar archive and refuses unsafe members before anything is written
 * (#13640): the post-extraction walk cannot undo writes made through a symlink
 * or `..` member, so those members must never reach `tar -x`.
 */
export async function inspectTarArchive(archivePath: string): Promise<void> {
  const names = await runProcess('tar', ['-tzf', archivePath]);
  const verbose = await runProcess('tar', ['-tvzf', archivePath]);
  assertSafeTarListing(names.split(/\r?\n/), verbose.split(/\r?\n/));
}

/**
 * Pure policy over `tar -tzf` names and `tar -tvzf` lines: rejects absolute or
 * drive-qualified paths, `..` segments, NUL/backslash tricks, symlink and
 * hard-link members, any non-file/directory type, and oversized member counts.
 */
export function assertSafeTarListing(nameLines: readonly string[], verboseLines: readonly string[]): void {
  const names = nameLines.filter((line) => line.length > 0);
  if (names.length > ARCHIVE_MAX_MEMBERS) {
    throw new Error(`Server archive lists ${names.length} members, over the ${ARCHIVE_MAX_MEMBERS} member limit.`);
  }
  for (const name of names) {
    const segments = name.split(/[\\/]/);
    if (/^[\\/]/.test(name) || /^[A-Za-z]:/.test(name) || name.includes('\0') || segments.includes('..')) {
      throw new Error(`Refusing server archive member with unsafe path ${JSON.stringify(name)}.`);
    }
  }
  for (const line of verboseLines) {
    if (line.length === 0) {
      continue;
    }
    // GNU tar marks links with a leading 'l'/'h'; bsdtar prints hard links as
    // regular rows containing "link to". Anything but '-' or 'd' is refused.
    const kind = line[0];
    if (kind !== '-' && kind !== 'd') {
      throw new Error(`Refusing server archive member of unsupported type: ${JSON.stringify(line)}.`);
    }
    if (/ link to /.test(line)) {
      throw new Error(`Refusing server archive hard link member: ${JSON.stringify(line)}.`);
    }
  }
}

/** One central-directory entry as read from a zip archive. */
export interface ZipCentralDirectoryEntry {
  readonly name: string;
  readonly externalAttributes: number;
}

const ZIP_EOCD_SIGNATURE = 0x06054b50;
const ZIP_CENTRAL_SIGNATURE = 0x02014b50;
/** General-purpose flag bit 11: the member name is UTF-8, not cp437. */
const ZIP_GP_FLAG_UTF8 = 0x0800;
/** DOS attribute mask inside `externalAttributes`: FILE_ATTRIBUTE_REPARSE_POINT. */
const ZIP_DOS_REPARSE_POINT = 0x0400;
/** Unix mode mask inside the high 16 bits of `externalAttributes`. */
const ZIP_UNIX_IFMT = 0xf000;
const ZIP_UNIX_IFREG = 0x8000;
const ZIP_UNIX_IFDIR = 0x4000;
const ZIP_MAX_COMMENT_BYTES = 0xffff;
/** Win32 device names, including superscript-digit and console aliases, with any extension. */
const WINDOWS_RESERVED_NAME = /^(con|prn|aux|nul|conin\$|conout\$|com[0-9\u00b9\u00b2\u00b3]|lpt[0-9\u00b9\u00b2\u00b3]) *(\..*)?$/i;

/**
 * Reads the central directory of a zip archive without extracting anything
 * (#13904): the listing must be validated before `Expand-Archive` writes a
 * single member, the same pre-extraction contract `inspectTarArchive` keeps
 * for the tar path (#13640).
 */
export function listZipCentralDirectoryEntries(archive: Buffer): ZipCentralDirectoryEntry[] {
  // The end-of-central-directory record can sit anywhere in the last
  // 22 + 65,535 bytes (the whole trailing comment range).
  const searchFloor = Math.max(0, archive.length - (22 + ZIP_MAX_COMMENT_BYTES));
  let eocd = -1;
  for (let cursor = archive.length - 22; cursor >= searchFloor; cursor -= 1) {
    if (archive.readUInt32LE(cursor) === ZIP_EOCD_SIGNATURE) {
      eocd = cursor;
      break;
    }
  }
  if (eocd < 0) {
    throw new Error('Server archive is not a readable zip: end-of-central-directory record not found.');
  }
  // The chosen record's comment must end the file exactly. A trailing byte or
  // an earlier record hidden inside a later comment would let this reader and
  // the extractor disagree about which directory is real.
  if (eocd + 22 + archive.readUInt16LE(eocd + 20) !== archive.length) {
    throw new Error('Refusing server archive: end-of-central-directory comment does not end the file.');
  }
  if (archive.readUInt16LE(eocd + 4) !== 0 || archive.readUInt16LE(eocd + 6) !== 0) {
    throw new Error('Refusing multi-disk server archive.');
  }
  const recordedOnDisk = archive.readUInt16LE(eocd + 8);
  const recordedCount = archive.readUInt16LE(eocd + 10);
  const centralSize = archive.readUInt32LE(eocd + 12);
  const centralOffset = archive.readUInt32LE(eocd + 16);
  // ZIP64 moves the real counts and offsets into another record this reader
  // does not parse; a managed server archive never needs it.
  if (recordedCount === 0xffff || recordedOnDisk === 0xffff || centralSize === 0xffffffff || centralOffset === 0xffffffff) {
    throw new Error('Refusing ZIP64 server archive.');
  }
  if (recordedOnDisk !== recordedCount) {
    throw new Error('Refusing multi-disk server archive.');
  }
  if (centralOffset + centralSize > eocd) {
    throw new Error('Refusing server archive: central directory extends past the end-of-central-directory record.');
  }
  const entries: ZipCentralDirectoryEntry[] = [];
  let cursor = centralOffset;
  const centralEnd = centralOffset + centralSize;
  while (cursor < centralEnd) {
    if (cursor + 46 > centralEnd || archive.readUInt32LE(cursor) !== ZIP_CENTRAL_SIGNATURE) {
      throw new Error('Refusing server archive: malformed central directory entry.');
    }
    const flags = archive.readUInt16LE(cursor + 8);
    const nameLength = archive.readUInt16LE(cursor + 28);
    const extraLength = archive.readUInt16LE(cursor + 30);
    const commentLength = archive.readUInt16LE(cursor + 32);
    if (46 + nameLength + extraLength + commentLength > centralEnd - cursor) {
      throw new Error('Refusing server archive: central directory entry extends past the directory end.');
    }
    const externalAttributes = archive.readUInt32LE(cursor + 38);
    const nameBytes = archive.subarray(cursor + 46, cursor + 46 + nameLength);
    // Expand-Archive reads the same flag; a non-UTF-8 name is decoded as
    // single bytes here and refused below if it spells anything unsafe.
    const name = (flags & ZIP_GP_FLAG_UTF8) !== 0 ? nameBytes.toString('utf8') : nameBytes.toString('latin1');
    entries.push({ name, externalAttributes });
    cursor += 46 + nameLength + extraLength + commentLength;
  }
  if (entries.length !== recordedCount) {
    throw new Error(`Refusing server archive: central directory holds ${entries.length} entries, expected ${recordedCount}.`);
  }
  return entries;
}

/**
 * Pure policy over a zip central-directory listing, mirroring
 * `assertSafeTarListing`: rejects traversal, absolute, drive-qualified or NUL
 * names, symlink members (Unix mode in the external attributes), NTFS reparse
 * points (DOS attributes), any other non-file/directory member type, and
 * oversized member counts. Because `Expand-Archive` writes through Win32, it
 * also rejects empty names, any `:` (alternate data streams), segments ending
 * in a dot or space, and reserved device names such as `CON` or `COM¹`.
 */
export function assertSafeZipListing(entries: readonly ZipCentralDirectoryEntry[]): void {
  if (entries.length > ARCHIVE_MAX_MEMBERS) {
    throw new Error(`Server archive lists ${entries.length} members, over the ${ARCHIVE_MAX_MEMBERS} member limit.`);
  }
  for (const entry of entries) {
    const segments = entry.name.split(/[\\/]/);
    // A ':' anywhere is a drive prefix or an NTFS alternate data stream on
    // the Windows extractor; an empty name has no member to write.
    if (entry.name.length === 0 || /^[\\/]/.test(entry.name) || entry.name.includes(':') || entry.name.includes('\0') || segments.includes('..')) {
      throw new Error(`Refusing server archive member with unsafe path ${JSON.stringify(entry.name)}.`);
    }
    for (const segment of segments) {
      // Win32 strips trailing dots and spaces (so `.. ` becomes `..`) and maps
      // device names to devices whatever the extension. A lone `.` is a no-op
      // component (`./ripr.exe`); `..` is refused above.
      if (segment.length > 0 && segment !== '.' && (/[. ]$/.test(segment) || WINDOWS_RESERVED_NAME.test(segment))) {
        throw new Error(`Refusing server archive member with unsafe Windows path ${JSON.stringify(entry.name)}.`);
      }
    }
    if ((entry.externalAttributes & ZIP_DOS_REPARSE_POINT) !== 0) {
      throw new Error(`Refusing server archive reparse-point member: ${JSON.stringify(entry.name)}.`);
    }
    const unixMode = (entry.externalAttributes >>> 16) & 0xffff;
    if (unixMode !== 0) {
      // Windows tools (Python zipfile.writestr and friends) store permission
      // bits without a file type, so only a *present* type is classified;
      // anything typed that is not a regular file or directory is refused,
      // which catches symlinks (0o120000) and device/fifo members.
      const fileType = unixMode & ZIP_UNIX_IFMT;
      if (fileType !== 0 && fileType !== ZIP_UNIX_IFREG && fileType !== ZIP_UNIX_IFDIR) {
        throw new Error(`Refusing server archive member of unsupported type: ${JSON.stringify(entry.name)}.`);
      }
    }
  }
}

/**
 * Lists and validates a zip archive's members before extraction (#13904), so
 * symlink and reparse-point entries never reach `Expand-Archive`.
 */
export async function inspectZipArchive(archivePath: string): Promise<void> {
  assertSafeZipListing(listZipCentralDirectoryEntries(await fsp.readFile(archivePath)));
}

function runProcess(command: string, args: string[], env?: NodeJS.ProcessEnv): Promise<string> {
  return new Promise((resolve, reject) => {
    cp.execFile(command, args, { maxBuffer: 16 * 1024 * 1024, env }, (error, stdout, stderr) => {
      if (error) {
        reject(new Error(stderr.trim() || error.message));
      } else {
        resolve(stdout);
      }
    });
  });
}

function quotePowerShell(value: string): string {
  return `'${value.replace(/'/g, "''")}'`;
}

export function probeDownloadedExecutable(
  executablePath: string,
  timeoutMs = SERVER_START_TIMEOUT_MS
): Promise<string> {
  return new Promise((resolve, reject) => {
    cp.execFile(executablePath, ['--version'], { timeout: timeoutMs }, (error, stdout, stderr) => {
      // What `execFile` sends at its timeout.
      if (error?.signal === 'SIGTERM') {
        reject(new Error(
          `Downloaded server did not answer --version within ${timeoutMs / 1000} s. `
          + 'A malware scan of the new file can hold up its first start; try again in a minute.'
        ));
        return;
      }
      if (error) {
        reject(new Error(`Downloaded server failed its version probe: ${stderr.trim() || error.message}`));
        return;
      }
      const version = firstNonemptyLine(stdout, stderr);
      if (!version) {
        reject(new Error('Downloaded server version probe produced no version text.'));
        return;
      }
      resolve(version);
    });
  });
}

function firstNonemptyLine(stdout: string, stderr: string): string | undefined {
  return (stdout || stderr)
    .split(/\r?\n/)
    .map((line) => line.trim())
    .find((line) => line.length > 0);
}
