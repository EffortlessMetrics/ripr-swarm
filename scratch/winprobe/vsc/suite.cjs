const vscode = require('vscode'); const fs = require('fs'); const path = require('path');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
exports.run = async () => {
  const out = process.env.WINPROBE_OUT; const rel = process.env.WINPROBE_FILE;
  const res = { folders: (vscode.workspace.workspaceFolders || []).map((f) => f.uri.toString()) };
  try {
    const root = vscode.workspace.workspaceFolders[0].uri;
    const uri = vscode.Uri.joinPath(root, ...rel.split('/'));
    const doc = await vscode.workspace.openTextDocument(uri);
    await vscode.window.showTextDocument(doc);
    res.eol = doc.eol === vscode.EndOfLine.CRLF ? 'CRLF' : 'LF';
    const t0 = Date.now(); let mine = [];
    while (Date.now() - t0 < 150000) {
      mine = vscode.languages.getDiagnostics(uri).filter((d) => String(d.source || '').includes('ripr'));
      if (mine.length) break;
      await sleep(1000);
    }
    res.seconds_to_first = Math.round((Date.now() - t0) / 1000);
    await sleep(8000);
    res.all = vscode.languages.getDiagnostics().map(([u, ds]) => ({ uri: u.toString(), n: ds.length,
      ds: ds.map((d) => ({ source: d.source, sev: d.severity, code: typeof d.code === 'object' ? d.code.value : d.code,
        line: d.range.start.line, c0: d.range.start.character, c1: d.range.end.character,
        text: doc.uri.toString() === u.toString() ? doc.getText(d.range) : undefined, msg: String(d.message).slice(0, 300) })) }));
    mine = vscode.languages.getDiagnostics(uri);
    if (mine.length) {
      const pos = mine[0].range.start;
      const hov = await vscode.commands.executeCommand('vscode.executeHoverProvider', uri, pos);
      res.hover = (hov || []).map((h) => h.contents.map((c) => (c.value || String(c)).slice(0, 1500)));
      const acts = await vscode.commands.executeCommand('vscode.executeCodeActionProvider', uri, mine[0].range);
      res.actions = (acts || []).map((a) => ({ title: a.title, command: a.command && a.command.command, args: JSON.stringify(a.command && a.command.arguments || null).slice(0, 600) }));
    }
    res.commands = (await vscode.commands.getCommands(true)).filter((c) => c.startsWith('ripr')).length;
    if (mine.length && vscode.window.activeTextEditor) { const p0 = mine[0].range.start; vscode.window.activeTextEditor.selection = new vscode.Selection(p0, p0); }
    res.cmds = {};
    for (const c of ['ripr.refreshDiagnostics', 'ripr.copyTopVerifyCommand', 'ripr.copyContext', 'ripr.copyTopRepairPacket',
      'ripr.copyTopReceiptCommand', 'ripr.copyAgentRepairCommand', 'ripr.copyFirstPrVerifyCommand', 'ripr.copyRepoGapMap', 'ripr.copySuggestedAssertion', 'ripr.copyTargetedTestBrief', 'ripr.copyRepairPacketAtCursor', 'ripr.copyCurrentRepairPacket', 'ripr.startCurrentRepair', 'ripr.copyAgentVerifyCommand', 'ripr.copyReceiptCommand', 'ripr.showAttemptStatus', 'ripr.openRelatedTest', 'ripr.diagnoseSetup']) {
      const row = {};
      try {
        await vscode.env.clipboard.writeText('');
        const r = await Promise.race([vscode.commands.executeCommand(c).then(() => 'ok'), sleep(12000).then(() => 'still-open-after-12s')]);
        row.result = r;
        row.clipboard = (await vscode.env.clipboard.readText()).slice(0, 1200);
        if (vscode.window.activeTextEditor && vscode.window.activeTextEditor.document.uri.toString() !== uri.toString()) { await vscode.window.showTextDocument(doc); const p0 = mine[0].range.start; vscode.window.activeTextEditor.selection = new vscode.Selection(p0, p0); row.switched_editor = true; }
        row.active = vscode.window.activeTextEditor ? vscode.window.activeTextEditor.document.uri.toString() : null;
      } catch (e) { row.error = String(e).slice(0, 300); }
      res.cmds[c] = row;
      await vscode.commands.executeCommand('workbench.action.closeQuickOpen').then(() => {}, () => {});
    }
    await vscode.window.showTextDocument(doc);
    if (mine.length) { const p0 = mine[0].range.start; vscode.window.activeTextEditor.selection = new vscode.Selection(p0, p0); }
    // an edit with the editor's own line ending, then save: diagnostics must follow
    const ed = vscode.window.activeTextEditor;
    if (ed && mine.length) {
      await ed.edit((b) => b.insert(new vscode.Position(0, 0), '\n'));
      await doc.save(); await sleep(15000);
      const after = vscode.languages.getDiagnostics(uri).filter((d) => String(d.source || '').includes('ripr'));
      res.after_edit = after.map((d) => ({ line: d.range.start.line, text: doc.getText(d.range) }));
      res.before_line = mine[0].range.start.line;
    }
  } catch (e) { res.error = String(e && e.stack || e).slice(0, 1500); }
  fs.writeFileSync(path.join(out, 'vscode-result.json'), JSON.stringify(res, null, 1));
  console.log('WINPROBE', JSON.stringify(res).slice(0, 3000));
};
