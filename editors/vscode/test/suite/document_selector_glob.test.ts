import * as assert from 'assert';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';
import { LanguageClient } from 'vscode-languageclient/node';
import { escapeGlobLiteral, riprDocumentSelectorsForWorkspace } from '../../src/workspaceHelpers';

suite('Document selector workspace-root glob escaping', () => {
  test('glob metacharacters in the root are wrapped in bracket classes', () => {
    assert.strictEqual(escapeGlobLiteral('/w/a[1]{b,c}*?'), '/w/a[[]1[]][{]b,c[}][*][?]');
    assert.strictEqual(escapeGlobLiteral('/plain/root'), '/plain/root');
  });

  test('the installed language client matches the escaped workspace selector', () => {
    // Use the client’s exported test surface to exercise the matcher used for
    // diagnostic document filters. VS Code's own languages.match uses a different engine.
    const { matchGlobPattern } = require('vscode-languageclient/$test/common/utils/globPattern') as {
      matchGlobPattern(pattern: string, uri: vscode.Uri): boolean;
    };
    const root = vscode.Uri.file(path.join(os.tmpdir(), 'project[1]'));
    const rust = vscode.Uri.joinPath(root, 'src', 'lib.rs');
    const selector = riprDocumentSelectorsForWorkspace(root.fsPath)[0];

    assert.strictEqual(matchGlobPattern('**/*.{rs,ts}', rust), true);
    assert.strictEqual(matchGlobPattern('**/*.json', rust), false);
    assert.strictEqual(matchGlobPattern(selector.pattern, rust), true);
    const sibling = vscode.Uri.file(path.join(os.tmpdir(), 'project1', 'src', 'lib.rs'));
    assert.strictEqual(matchGlobPattern(selector.pattern, sibling), false);
  });

  test('file-operation registration dispatches only matching file URIs', async () => {
    const sent: vscode.Uri[] = [];
    const client = new LanguageClient('glob-probe', 'glob probe',
      async () => { throw new Error('registration must run without a server'); }, {
        middleware: { workspace: { didCreateFiles: async (event) => { sent.push(...event.files); } } }
      });
    const feature = client.getFeature('workspace/didCreateFiles');
    try {
      feature.register({
        id: 'glob-probe',
        registerOptions: { filters: [{ scheme: 'file', pattern: { glob: '**/*.{rs,ts}' } }] }
      });
      const root = vscode.Uri.file(os.tmpdir());
      const rust = vscode.Uri.joinPath(root, 'example.rs');
      const ts = vscode.Uri.joinPath(root, 'example.ts');
      await feature.send({ files: [rust, ts, vscode.Uri.joinPath(root, 'other.js'), rust.with({ scheme: 'other' })] });
      assert.deepStrictEqual(sent, [rust, ts]);
    } finally {
      feature.unregister('glob-probe');
      await client.dispose();
    }
  });

  test('a root containing glob metacharacters still selects its own files', async () => {
    const parent = fs.mkdtempSync(path.join(os.tmpdir(), 'ripr-glob-'));
    const rootName = 'proj[1]{a,b}';
    const root = path.join(parent, rootName);
    // Identical relative paths in distinct folders must stay distinct documents.
    async function openRustFile(folder: string): Promise<vscode.TextDocument> {
      const file = path.join(parent, folder, 'src', 'lib.rs');
      fs.mkdirSync(path.dirname(file), { recursive: true });
      const contents = `// ${folder}\npub fn f() {}\n`;
      fs.writeFileSync(file, contents);
      const uri = vscode.Uri.file(file);
      const doc = await vscode.workspace.openTextDocument(uri);
      assert.strictEqual(doc.uri.toString(), uri.toString());
      assert.strictEqual(doc.getText(), contents);
      assert.strictEqual(doc.languageId, 'rust');
      return doc;
    }
    try {
      const doc = await openRustFile(rootName);
      // The controller receives workspace folder URI fsPaths, not the raw
      // spelling returned by the OS temporary-directory API. On Windows VS
      // Code normalizes the drive letter in that URI before glob matching.
      const workspaceRoot = vscode.Uri.file(root).fsPath;
      const selectors = riprDocumentSelectorsForWorkspace(workspaceRoot);
      const rust = selectors.find((selector) => selector.language === 'rust');
      assert.ok(rust, 'rust selector present');
      assert.ok(vscode.languages.match(rust, doc) > 0, 'escaped pattern selects the file');
      for (const neighbor of ['proj1{a,b}', 'proj[1]a', 'proj1b', 'other']) {
        const other = await openRustFile(neighbor);
        assert.strictEqual(vscode.languages.match(rust, other), 0, `selector must exclude ${neighbor}`);
      }
      const unescaped = { ...rust, pattern: `${workspaceRoot.replace(/\\/g, '/')}/**/*` };
      assert.strictEqual(vscode.languages.match(unescaped, doc), 0, 'unescaped root does not match (the defect)');
    } finally {
      fs.rmSync(parent, { recursive: true, force: true });
    }
  });
});
