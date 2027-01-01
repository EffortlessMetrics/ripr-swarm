use super::with_vitest_imports;
use std::borrow::Cow;
use std::path::Path;

#[test]
fn an_import_of_a_reexport_names_vitest_at_the_same_offsets() -> Result<(), String> {
    let source = "import { expect, it } from 'vite-plus/test'\nimport { vi } from \"@effect/vitest\";\nit('a', () => {})\n";
    let read = with_vitest_imports(Path::new("a.test.ts"), source);
    if !read.contains("from 'vitest'        \n") || !read.contains("from \"vitest\"/*@eff*/;\n") {
        return Err(read.into_owned());
    }
    if read.len() != source.len() || read.find("it('a'") != source.find("it('a'") {
        return Err(format!("offsets moved: {read}"));
    }
    Ok(())
}

#[test]
fn any_other_mention_stays_as_written() -> Result<(), String> {
    for source in [
        "const name = 'vite-plus/test'\n",
        "vi.mock('vite-plus/test')\n",
        "import { page } from 'vite-plus/test/browser'\n",
        "import { it } from 'vitest'\n",
        "const refrom = xfrom 'vite-plus/test'\n",
        "const text = \"import { it } from 'vite-plus/test'\"\n",
        "const text = `import { it } from 'vite-plus/test'`\n",
        "// import { it } from 'vite-plus/test'\n",
        "export function scaffold() {\n  return \"import { it } from '@effect/vitest'\"\n}\n",
    ] {
        if !matches!(with_vitest_imports(Path::new("a.test.ts"), source), Cow::Borrowed(text) if text == source)
        {
            return Err(source.to_string());
        }
    }
    Ok(())
}

#[test]
fn only_the_declaration_changes_beside_the_same_words() -> Result<(), String> {
    let text = "const text = \"import { it } from 'vite-plus/test'\"\n";
    for declaration in [
        "import { it } from 'vite-plus/test'\n",
        "import * as vt from /* runner */ 'vite-plus/test'\n",
        "export * from 'vite-plus/test'\n",
        "export { it } from 'vite-plus/test'\n",
    ] {
        let source = format!("{text}{declaration}");
        let expected = format!(
            "{text}{}",
            declaration.replace("'vite-plus/test'", "'vitest'        ")
        );
        let read = with_vitest_imports(Path::new("a.test.ts"), &source);
        if read != expected {
            return Err(format!("{source} reads {read}"));
        }
    }
    Ok(())
}
