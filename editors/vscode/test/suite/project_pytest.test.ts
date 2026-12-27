import * as assert from 'assert';
import { validatedAgentLoopCommand } from '../../src/agentHandoff';
import { copiedProjectPytestCommand } from '../../src/projectPytest';

suite('Windows project pytest clipboard', () => {
  const drive = 'C:';
  const root = `${drive}/work`;
  const cwd = `${root}/service's [ledger] $/src`;
  const selector = 'tests/Pat’s rates.py::test_total';
  // These are the shell strings from Rust's windows_python_pytest_forms.
  // Keep them as producer fixtures so a change to either consumer is observable.
  const forms = {
    bash: `(cd -P -- '${root}/service'\\''s [ledger] $/src' && MSYS2_ARG_CONV_EXCL='*' python -m pytest 'tests/Pat’s rates.py::test_total')`,
    powershell: `powershell.exe -NoProfile -NonInteractive -Command { $ErrorActionPreference = 'Stop'; Set-Location -LiteralPath '${root}/service''s [ledger] $/src'; $python = (Get-Command -Name python -CommandType Application)[0].Path; if ($python -notlike '*.exe') { throw 'The selected python is a shim. Activate a native Python interpreter to use this form.' }; & $python -m pytest 'tests/Pat’’s rates.py::test_total'; exit $LASTEXITCODE }`,
  };
  const route = { cwd, program: 'python', args: ['-m', 'pytest', selector], shells: forms };
  const target = (shell: keyof typeof forms) => ({
    label: 'gap_project_verify', root: '.', shell, command: forms[shell], project_verify: route,
  });
  const realpath = async (path: string) => {
    assert.ok(path === cwd || path === root);
    return path.replace(/\//g, '\\');
  };

  test('copies the producer form for the selected shell and project', async () => {
    assert.strictEqual(await copiedProjectPytestCommand(target('bash'), [root], realpath), forms.bash);
    assert.strictEqual(await copiedProjectPytestCommand(target('powershell'), [root], realpath), forms.powershell);
  });

  test('refuses a different root, the workspace root itself, and a junction outside the workspace', async () => {
    const request = target('powershell');
    assert.strictEqual(await copiedProjectPytestCommand(request, [`${root}shop`], realpath), undefined);
    assert.strictEqual(await copiedProjectPytestCommand(request, [cwd], realpath), undefined);
    assert.strictEqual(await copiedProjectPytestCommand(request, [root], async () => ['D:', 'other', 'src'].join('/')), undefined);
    assert.strictEqual(await copiedProjectPytestCommand(request, [root], async () => {
      throw new Error('directory no longer exists');
    }), undefined);
  });

  test('uses exact physical directory spelling below a Windows drive', async () => {
    const request = target('bash');
    assert.strictEqual(await copiedProjectPytestCommand(request, [root], async path =>
      path === root ? `${drive.toLowerCase()}/Work` : cwd), undefined);
    assert.strictEqual(await copiedProjectPytestCommand(request, [root], async path =>
      path === cwd ? cwd.replace('/work/', '/Work/') : root), undefined);
    assert.strictEqual(await copiedProjectPytestCommand(request, [root], async path =>
      path.replace(/^C:/, 'c:')), forms.bash);
  });

  test('refuses a mismatched selector, shell, or status even when the saved shell text agrees', async () => {
    const request = target('powershell');
    const differentSelector = {
      ...request, project_verify: { ...route, args: ['-m', 'pytest', 'tests/other.py::test_total'] },
    };
    assert.strictEqual(await copiedProjectPytestCommand(differentSelector, [root], realpath), undefined);
    assert.strictEqual(await copiedProjectPytestCommand({ ...request, shell: 'bash' }, [root], realpath), undefined);
    const changedStatus = forms.powershell.replace('exit $LASTEXITCODE', 'exit 0');
    const changedCommand = {
      ...request, command: changedStatus,
      project_verify: { ...route, shells: { ...forms, powershell: changedStatus } },
    };
    assert.strictEqual(await copiedProjectPytestCommand(changedCommand, [root], realpath), undefined);
  });

  test('keeps the existing root-relative agent verify action eligible without a project route', async () => {
    const legacy = { root: '.', label: 'gap_verify', command: 'ripr agent verify --root . --json' };
    assert.strictEqual(await copiedProjectPytestCommand(legacy, [root], realpath), undefined);
    assert.strictEqual(validatedAgentLoopCommand(legacy, [root]), legacy.command);
  });
});
