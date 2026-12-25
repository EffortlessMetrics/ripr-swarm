import * as assert from 'assert';
import * as fs from 'fs';
import * as path from 'path';

const ALLOWED_COMPLETION_EVENT_PREFIXES = ['onCommand:', 'onSettingChanged:', 'onContext:', 'onView:', 'onLink:', 'extensionInstalled:'];

// VS Code built-in when-clause keys this walkthrough may name after `onContext:`.
// `workspaceTrusted` is not a VS Code context key; the built-in is `isWorkspaceTrusted`.
const DOCUMENTED_ON_CONTEXT_KEYS = new Set(['isWorkspaceTrusted', 'resourceLangId']);

interface WalkthroughStep {
  id: string;
  title: string;
  description?: string;
  media?: { markdown?: string };
  completionEvents?: string[];
}

const EXPECTED_FLOW: Array<{ id: string; media: string; completionEvents: string[] }> = [
  {
    id: 'ripr.trustWorkspace',
    media: 'walkthrough/trust.md',
    completionEvents: ['onContext:isWorkspaceTrusted']
  },
  {
    id: 'ripr.openRustFile',
    media: 'walkthrough/open-file.md',
    completionEvents: [
      'onContext:resourceLangId == rust',
      'onContext:resourceLangId == python',
      'onContext:resourceLangId == typescript',
      'onContext:resourceLangId == typescriptreact',
      'onContext:resourceLangId == javascript',
      'onContext:resourceLangId == javascriptreact'
    ]
  },
  {
    id: 'ripr.checkSetup',
    media: 'walkthrough/setup.md',
    completionEvents: ['onCommand:ripr.diagnoseSetup']
  },
  {
    id: 'ripr.readDiagnostics',
    media: 'walkthrough/diagnostics.md',
    completionEvents: []
  },
  {
    id: 'ripr.tryCodeAction',
    media: 'walkthrough/code-action.md',
    completionEvents: ['onCommand:ripr.showStatus']
  }
];

function onContextKeys(event: string): string[] | undefined {
  if (!event.startsWith('onContext:')) {
    return undefined;
  }
  const expression = event.slice('onContext:'.length).trim();
  if (expression.length === 0) {
    return [];
  }
  return expression.split(/\s*(?:&&|\|\|)\s*/).flatMap((clause) => {
    const clean = clause.trim().replace(/^!+/, '').trim();
    const match = /^[A-Za-z_][A-Za-z0-9_]*/.exec(clean);
    return match === null ? [] : [match[0]];
  });
}

function assertDocumentedOnContextKeys(event: string, label: string): void {
  const keys = onContextKeys(event);
  if (keys === undefined) {
    return;
  }
  assert.ok(keys.length > 0, `${label} has empty onContext expression: ${event}`);
  for (const key of keys) {
    assert.ok(
      DOCUMENTED_ON_CONTEXT_KEYS.has(key),
      `${label} names undocumented key ${key}: ${event}`
    );
  }
}

suite('Walkthrough Contribution Contract', () => {
  // Compiled tests live under out/test/suite; walk three levels back
  // to the extension root rather than resolving package/media under out/.
  const packageJsonPath = path.resolve(__dirname, '../../../package.json');
  const extensionRoot = path.resolve(__dirname, '../../..');

  function manifest(): { id: string; steps: WalkthroughStep[] } {
    const parsed = JSON.parse(fs.readFileSync(packageJsonPath, 'utf8'));
    const walkthroughs = parsed.contributes?.walkthroughs;
    assert.ok(Array.isArray(walkthroughs) && walkthroughs.length === 1, 'expected exactly one walkthrough');
    return walkthroughs[0];
  }

  test('the get-started walkthrough pins its ordered flow, media, and completion events', () => {
    const walkthrough = manifest();
    assert.strictEqual(walkthrough.id, 'ripr.getStarted');
    const actual = walkthrough.steps.map((step) => ({
      id: step.id,
      media: step.media?.markdown,
      completionEvents: step.completionEvents ?? []
    }));
    assert.deepStrictEqual(actual, EXPECTED_FLOW);
  });

  test('the open-file step names ripr.toml [languages] enablement and covers all activated languages', () => {
    const parsed = JSON.parse(fs.readFileSync(packageJsonPath, 'utf8'));
    const activatedLanguages = (parsed.activationEvents as string[])
      .filter((event) => event.startsWith('onLanguage:'))
      .map((event) => event.slice('onLanguage:'.length))
      .sort();
    const openFileStep = manifest().steps.find((step) => step.id === 'ripr.openRustFile');
    assert.ok(openFileStep, 'expected ripr.openRustFile walkthrough step');
    const stepLanguages = (openFileStep.completionEvents ?? [])
      .map((event) => /^onContext:resourceLangId == ([a-z]+)$/.exec(event)?.[1])
      .filter((lang): lang is string => Boolean(lang))
      .sort();
    assert.deepStrictEqual(
      stepLanguages,
      activatedLanguages,
      'open-file walkthrough completionEvents must cover every activated language'
    );
    const media = fs.readFileSync(path.join(extensionRoot, 'walkthrough', 'open-file.md'), 'utf8');
    assert.ok(media.includes('ripr.toml'), 'open-file walkthrough must name ripr.toml as the enablement surface');
    assert.ok(media.includes('[languages]'), 'open-file walkthrough must name the [languages] table');
    assert.ok(/enabled\s*=\s*\[/.test(media), 'open-file walkthrough must show the enabled = [...] shape');
    assert.ok(media.includes('Restart Server'), 'open-file walkthrough must name the reload behavior');
    assert.ok(
      media.replace(/\s+/g, ' ').includes(
        'This step completes when the active editor shows a Rust, Python, TypeScript, or JavaScript file'
      ),
      'open-file walkthrough must cover all supported languages in its completion copy'
    );
    const readme = fs.readFileSync(path.join(extensionRoot, 'README.md'), 'utf8');
    assert.ok(readme.includes('ripr.toml'), 'README onboarding must name ripr.toml as the enablement surface');
    assert.ok(readme.includes('[languages]'), 'README onboarding must name the [languages] table');
  });

  test('marketplace README links open the editor walkthrough and PR handoff guides', () => {
    const readme = fs.readFileSync(path.join(extensionRoot, 'README.md'), 'utf8');
    // Capture the bare or angle-bracketed destination separately from any optional Markdown title.
    const inlineLink = /\]\(\s*(?:<([^>\r\n]+)>|([^\s)<>]+))(?:\s+(?:"[^"]*"|'[^']*'|\([^)]*\)))?\s*\)/g;
    const links = Array.from(readme.matchAll(inlineLink), ([, angled, bare]) => angled ?? bare);
    for (const guide of ['EDITOR_FIRST_RUN_TO_FIRST_RECEIPT.md', 'EDITOR_FIRST_PR_BRIDGE_WORKFLOW.md']) {
      const targets = links.filter((href) => href.split(/[?#]/)[0].endsWith('/' + guide));
      assert.ok(targets.length > 0, `README must link to ${guide}`);
      for (const href of targets) {
        // VSCE prefixes ../../docs with blob/HEAD/. Browsers then remove both GitHub path segments.
        assert.ok(URL.canParse(href), `Use an absolute marketplace link for ${guide}: ${href}`);
        const url = new URL(href);
        assert.strictEqual(url.origin, 'https://github.com');
        const destination = /^\/EffortlessMetrics\/ripr(?:-swarm)?\/blob\/[^/]+\/docs\/([^/]+)$/.exec(url.pathname);
        assert.strictEqual(destination?.[1], guide, href);
      }
    }
  });

  test('the check-setup step runs a contributed command and names the missing-server fixes (#13638)', () => {
    const parsed = JSON.parse(fs.readFileSync(packageJsonPath, 'utf8'));
    const contributed = new Set<string>(
      (parsed.contributes?.commands ?? []).map((command: { command: string }) => command.command)
    );
    const step = manifest().steps.find((candidate) => candidate.id === 'ripr.checkSetup');
    assert.ok(step, 'expected a ripr.checkSetup walkthrough step');
    // Every command a step links or completes on must exist, or the button is dead.
    const referenced = manifest().steps.flatMap((candidate) => [
      ...[...(candidate.description ?? '').matchAll(/\]\(command:([A-Za-z0-9_.]+)\)/g)].map((match) => match[1]),
      ...(candidate.completionEvents ?? [])
        .filter((event) => event.startsWith('onCommand:'))
        .map((event) => event.slice('onCommand:'.length))
    ]);
    assert.ok(referenced.includes('ripr.diagnoseSetup'), JSON.stringify(referenced));
    for (const command of referenced) {
      assert.ok(contributed.has(command), `walkthrough names a command the extension does not contribute: ${command}`);
    }
    assert.ok(
      (step.description ?? '').includes('](command:ripr.diagnoseSetup)'),
      'the check-setup step must offer Diagnose Setup as its action'
    );
    const media = fs.readFileSync(path.join(extensionRoot, 'walkthrough', 'setup.md'), 'utf8');
    for (const needle of [
      'ripr: Diagnose Setup',
      'ripr: server missing',
      'ripr.server.path',
      'ripr.server.downloadBaseUrl',
      'ripr.server.autoDownload',
      'cargo install ripr',
      'ripr: Restart Server'
    ]) {
      assert.ok(media.includes(needle), `setup walkthrough must name ${needle}`);
    }
    // The names the media quotes must be the ones the extension really uses.
    const titles = new Set<string>(
      (parsed.contributes?.commands ?? []).map((command: { title: string }) => command.title)
    );
    assert.ok(titles.has('ripr: Diagnose Setup') && titles.has('ripr: Restart Server'), [...titles].join(', '));
    const statusRender = fs.readFileSync(path.join(extensionRoot, 'src', 'statusRender.ts'), 'utf8');
    assert.ok(statusRender.includes('ripr: server missing'), 'status bar no longer renders "ripr: server missing"');
    const settings = Object.keys(parsed.contributes?.configuration?.properties ?? {});
    for (const setting of ['ripr.server.path', 'ripr.server.downloadBaseUrl', 'ripr.server.autoDownload']) {
      assert.ok(settings.includes(setting), `setup walkthrough names an unknown setting ${setting}`);
    }
  });

  test('onContext events reject empty expressions and undocumented keys in every clause', () => {
    assert.ok(
      !DOCUMENTED_ON_CONTEXT_KEYS.has('workspaceTrusted'),
      'workspaceTrusted must not be treated as a documented VS Code context key'
    );
    assert.deepStrictEqual(onContextKeys('onCommand:ripr.showStatus'), undefined);
    assert.deepStrictEqual(onContextKeys('onContext:'), []);
    assert.deepStrictEqual(onContextKeys('onContext:workspaceTrusted'), ['workspaceTrusted']);
    assert.deepStrictEqual(onContextKeys('onContext:isWorkspaceTrusted'), ['isWorkspaceTrusted']);
    assert.deepStrictEqual(onContextKeys('onContext:!isWorkspaceTrusted'), ['isWorkspaceTrusted']);
    assert.deepStrictEqual(onContextKeys('onContext:resourceLangId == rust'), ['resourceLangId']);
    assert.deepStrictEqual(
      onContextKeys('onContext:isWorkspaceTrusted && workspaceTrusted'),
      ['isWorkspaceTrusted', 'workspaceTrusted']
    );
    assert.throws(() => assertDocumentedOnContextKeys('onContext:', 'empty'));
    assert.throws(() => assertDocumentedOnContextKeys('onContext:workspaceTrusted', 'invented'));
    assert.throws(() =>
      assertDocumentedOnContextKeys('onContext:isWorkspaceTrusted && workspaceTrusted', 'compound')
    );
    assertDocumentedOnContextKeys('onContext:isWorkspaceTrusted', 'trust');
    assertDocumentedOnContextKeys('onContext:!isWorkspaceTrusted', 'negated');
    assertDocumentedOnContextKeys('onContext:resourceLangId == rust', 'lang');
  });

  test('every media file exists and completion events use the supported vocabulary', () => {
    for (const step of EXPECTED_FLOW) {
      assert.ok(
        fs.existsSync(path.join(extensionRoot, step.media)),
        `walkthrough media does not exist: ${step.media}`
      );
      for (const event of step.completionEvents) {
        assert.ok(
          ALLOWED_COMPLETION_EVENT_PREFIXES.some((prefix) => event.startsWith(prefix)),
          `unsupported completion event on step ${step.id}: ${event}`
        );
        assertDocumentedOnContextKeys(event, `step ${step.id}`);
      }
    }
  });
});
