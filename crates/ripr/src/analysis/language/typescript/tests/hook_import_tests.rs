//! #21253: a `let Panel;` that a hook sets to one literal dynamic import
//! links the tests that render or call it, and a block that only declares
//! names leaves the file's imports linked.

use super::*;

const PANEL: &str = "export function Panel(props: { spot?: string }) {\n  return <p>{props.spot || 'left'}</p>;\n}\n";

fn linked(label: &str, test: &str) -> Result<bool, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/Panel.tsx"), PANEL)?;
    ts_write_file(&root.join("src/Other.tsx"), PANEL)?;
    ts_write_file(&root.join("test/view.test.tsx"), test)?;
    let line = |text: &str| crate::analysis::diff::ChangedLine {
        line: 2,
        text: text.to_string(),
        new_side_line: 2,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/Panel.tsx"),
        added_lines: vec![line("  return <p>{props.spot || 'left'}</p>;")],
        removed_lines: vec![line("  return <p>{props.spot || 'right'}</p>;")],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    let findings = result?.findings;
    let finding = findings
        .first()
        .ok_or_else(|| format!("{label}: expected a finding"))?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
    Ok(finding.ripr.reach.state == StageState::Yes)
}

const HEAD: &str = "import { render, screen } from '@testing-library/react';\nimport { beforeEach, describe, expect, it, vi } from 'vitest';\n";

fn hook_test(hook: &str, test: &str) -> String {
    format!(
        "{HEAD}describe('view', () => {{\n  let Panel: any;\n  let lib: any;\n  beforeEach(async () => {{\n    {hook}\n  }});\n  it('shows the spot', () => {{\n    {test}\n    expect(screen.getByRole('paragraph').textContent).toBe('left');\n  }});\n}});\n"
    )
}

#[test]
fn a_hook_assigned_dynamic_import_links_the_test() -> Result<(), String> {
    const RENDER: &str = "render(<Panel />);";
    for (label, hook, test) in [
        (
            "hook-import-picked",
            "vi.resetModules(); ({ Panel } = await import('../src/Panel'));",
            RENDER,
        ),
        (
            "hook-import-renamed",
            "({ Panel: Panel } = await import('../src/Panel'));",
            RENDER,
        ),
        (
            "hook-import-member",
            "Panel = (await import('../src/Panel')).Panel;",
            RENDER,
        ),
        (
            "hook-import-namespace",
            "lib = await import('../src/Panel');",
            "render(lib.Panel({}));",
        ),
    ] {
        assert!(linked(label, &hook_test(hook, test))?, "{label}");
    }
    Ok(())
}

#[test]
fn a_name_written_any_other_way_stays_unlinked() -> Result<(), String> {
    const LOAD: &str = "({ Panel } = await import('../src/Panel'));";
    for (label, hook, test) in [
        (
            "hook-import-other-module",
            "({ Panel } = await import('../src/Other'));".to_string(),
            "",
        ),
        (
            "hook-import-two-modules",
            format!("{LOAD} ({{ Panel }} = await import('../src/Other'));"),
            "",
        ),
        (
            "hook-import-other-export",
            "({ Fake: Panel } = await import('../src/Panel'));".to_string(),
            "",
        ),
        (
            "hook-import-then-fake",
            format!("{LOAD} Panel = vi.fn();"),
            "",
        ),
        (
            "hook-import-cast-fake",
            format!("{LOAD} (Panel as any) = vi.fn();"),
            "",
        ),
        (
            "hook-import-default-value",
            "({ Panel = vi.fn() } = await import('../src/Panel'));".to_string(),
            "",
        ),
        (
            "hook-import-computed",
            "({ Panel } = await import(target));".to_string(),
            "",
        ),
        (
            "hook-import-not-awaited",
            "({ Panel } = import('../src/Panel') as any);".to_string(),
            "",
        ),
        (
            "hook-import-shadowed",
            LOAD.to_string(),
            "const Panel = () => null;",
        ),
        (
            "hook-import-swapped-in-loop",
            format!("{LOAD} for (Panel of [vi.fn()]) {{}}"),
            "",
        ),
    ] {
        let test = format!("{test} render(<Panel />);");
        assert!(!linked(label, &hook_test(&hook, &test))?, "{label}");
    }
    Ok(())
}

/// The first test renders the static import; the second holds `body`.
fn beside(body: &str) -> String {
    format!(
        "{HEAD}import {{ Panel }} from '../src/Panel';\ndescribe('view', () => {{\n  it('shows the spot', () => {{\n    render(<Panel />);\n    expect(screen.getByRole('paragraph').textContent).toBe('left');\n  }});\n  it('other', async () => {{\n    {body}\n  }});\n}});\n"
    )
}

#[test]
fn a_block_that_declares_a_name_leaves_the_import_linked() -> Result<(), String> {
    for (label, body) in [
        (
            "block-try-key",
            "try { const { Panel: Production } = await import('..'); expect(Production({})).toBeNull(); } finally { vi.resetModules(); }",
        ),
        (
            "block-if-key",
            "if (process.env.CI) { const { Panel: Production } = load(); expect(Production).toBeNull(); }",
        ),
        (
            "block-loop-key",
            "for (const mode of ['a']) { const { Panel: Production } = load(mode); expect(Production).toBeNull(); }",
        ),
    ] {
        assert!(linked(label, &beside(body))?, "{label}");
    }
    Ok(())
}
