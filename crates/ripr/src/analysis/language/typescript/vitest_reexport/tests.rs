use super::with_vitest_imports;
use std::borrow::Cow;

#[test]
fn an_import_of_a_reexport_names_vitest_at_the_same_offsets() -> Result<(), String> {
    let source = "import { expect, it } from 'vite-plus/test'\nimport { vi } from \"@effect/vitest\";\nit('a', () => {})\n";
    let read = with_vitest_imports(source);
    if !read.contains("from 'vitest'        \n") || !read.contains("from \"vitest\"        ;\n") {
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
    ] {
        if !matches!(with_vitest_imports(source), Cow::Borrowed(text) if text == source) {
            return Err(source.to_string());
        }
    }
    Ok(())
}
