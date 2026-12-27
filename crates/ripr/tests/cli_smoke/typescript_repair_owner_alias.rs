use super::{run_command, workspace_root};
use serde_json::Value;
use std::fs;

#[test]
fn repair_preserves_test_scope_owner_identity() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = workspace_root().join("fixtures/typescript_vitest_wrapped_owner_call_boundary");
    let root = tempfile::tempdir()?;
    let root = root.path();
    for file in ["package.json", "ripr.toml"] {
        fs::copy(fixture.join("input").join(file), root.join(file))?;
    }
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("test"))?;
    for (from, to) in [
        ("input/src/price.ts", "src/price.ts"),
        ("diff.patch", "diff.patch"),
    ] {
        let text = fs::read_to_string(fixture.join(from))?;
        fs::write(
            root.join(to),
            text.replace("total: number)", "total: number, tier?: number)"),
        )?;
    }
    for (import, helper, expression, expected) in [
        (
            "discount as d",
            "const discount = (value: number) => value;",
            "d(90, discount(100))",
            None,
        ),
        (
            "discount as d",
            "const helpers = { d: Math.round };",
            "d(90, helpers.d(100))",
            Some("expect(d(100, helpers.d(100))).toBe(expected)"),
        ),
        (
            "discount as d",
            "const helpers = { round: Math.round };",
            "d(90, helpers.round(100))",
            Some("expect(d(100, helpers.round(100))).toBe(expected)"),
        ),
        ("discount as d", "", "d(90, d(100))", None),
        (
            "discount",
            "",
            "discount(90)",
            Some("expect(discount(100)).toBe(expected)"),
        ),
    ] {
        fs::write(
            root.join("test/price.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\nimport {{ {import} }} from '../src/price';\n{helper}\nit('checks price', () => {{\n  expect({expression}).toBe(90);\n}});\n"
            ),
        )?;
        assert_repair(root, expression, expected)?;
    }
    for (setup, expected) in [
        ("const { discount } = helpers;", None),
        ("const { round: discount } = helpers;", None),
        ("", Some("expect(discount(100)).toBe(expected)")),
    ] {
        fs::write(
            root.join("test/price.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\nimport {{ discount, discount as d }} from '../src/price';\nconst helpers = {{ discount: Math.round, round: Math.round }};\nit('checks price', () => {{\n  {setup}\n  d(90);\n  expect(discount(90)).toBe(90);\n}});\n"
            ),
        )?;
        assert_repair(root, setup, expected)?;
    }
    for (name, production) in [("discount", "d"), ("d", "discount")] {
        for keyword in ["const", "let", "var"] {
            let binding = format!("{keyword} {name} = Math.round;");
            let outside = format!("{{ {binding} }} {production}(90); expect({name}(90)).toBe(90);");
            let inside = format!("{production}(90); {{ {binding} expect({name}(90)).toBe(90); }}");
            let before = format!("{production}(90); expect({name}(90)).toBe(90); {{ {binding} }}");
            let nested = format!(
                "function sibling() {{ {binding} }} {production}(90); expect({name}(90)).toBe(90);"
            );
            let inner_free =
                format!("{{ {production}(90); expect({name}(90)).toBe(90); }} {{ {binding} }}");
            for (body, shadowed) in [
                (outside, keyword == "var"),
                (inside, true),
                (before, keyword == "var"),
                (nested, false),
                (inner_free, keyword == "var"),
            ] {
                check_scope_body(root, name, &body, shadowed)?;
            }
        }
        for keyword in ["const", "let", "var"] {
            for trivia in [" ", "/* local */", "\n", "// local\n"] {
                for (setup, shadowed) in [
                    (format!("{keyword}{trivia}{name} = Math.round;"), true),
                    (
                        format!(
                            "{keyword} helper ={trivia}async function {name}(v: number) {{ return v; }};"
                        ),
                        false,
                    ),
                ] {
                    check_declaration_case(root, name, production, &setup, shadowed)?;
                }
            }
        }
        for (declaration, shadowed) in [
            ("type NAME = number;", false),
            ("interface NAME { x: number }", false),
            ("enum NAME { x }", true),
            ("class NAME {}", true),
            ("function NAME(value: number) { return value; }", true),
            ("function NAME<T>(value: T): T { return value; }", true),
            ("async function NAME(value: number) { return value; }", true),
            ("function* NAME(value: number) { yield value; }", true),
            (
                "async function /* note */ * NAME<T>(value: T) { yield value; }",
                true,
            ),
            ("function\n NAME(value: number) { return value; }", true),
            (
                "const helper = function NAME<T>(value: T) { return value; };",
                false,
            ),
            ("", false),
        ] {
            check_declaration_case(
                root,
                name,
                production,
                &declaration.replace("NAME", name),
                shadowed,
            )?;
        }
    }
    for (import, name) in [("discount", "discount"), ("discount as d", "d")] {
        for (before, after, valid) in [
            ("const Tier = 2;", "", true),
            ("const Tier = 2; {", "}", true),
            ("{ const Tier = 2;", "}", true),
            ("{ const Tier = 2; }", "", false),
            ("", "", false),
            ("", "const Tier = 2;", false),
            ("const Tier = 2; {", "const Tier = 3; }", false),
        ] {
            let body = format!("{before} expect({name}(90, Tier)).toBe(90); {after}");
            fs::write(
                root.join("test/price.test.ts"),
                format!(
                    "import {{ it, expect }} from 'vitest';\nimport {{ {import} }} from '../src/price';\nimport type {{ Tier }} from '../src/types';\nit('checks price', () => {{\n  {body}\n}});\n"
                ),
            )?;
            let expected = format!("expect({name}(100, Tier)).toBe(expected)");
            assert_repair(root, &body, valid.then_some(expected.as_str()))?;
        }
    }
    for (imports, production, selected) in [
        (
            "import { discount, type discount as d } from '../src/price';",
            "discount",
            "d",
        ),
        (
            "import { discount as d } from '../src/price';\nimport type { discount } from '../src/price';",
            "d",
            "discount",
        ),
    ] {
        fs::write(
            root.join("test/price.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\n{imports}\nit('checks price', () => {{\n  {production}(90);\n  expect({selected}(90)).toBe(90);\n}});\n"
            ),
        )?;
        assert_repair(root, imports, None)?;
    }
    Ok(())
}

#[test]
fn namespace_repair_requires_the_selected_static_owner_member()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = "fixtures/typescript_vitest_renamed_import_off_boundary";
    let workspace = super::isolated_fixture_workspace("repair-namespace", fixture)?;
    let fixture = workspace.path().join(fixture);
    let root = fixture.join("input");
    fs::copy(fixture.join("diff.patch"), root.join("diff.patch"))?;
    fs::write(
        root.join("src/other.ts"),
        "export const discount = Math.round;",
    )?;
    let alias = "import { discount as d } from '../src/price';";
    let selected = "expect(pricing.discount(200)).toBe(180);";
    let shape = Some("expect(pricing.discount(100)).toBe(expected)");
    for (imports, module, body, expected) in [
        ("", "price", selected, shape),
        (alias, "price", selected, shape),
        (
            "",
            "price",
            "{ const pricing = { discount: Math.round }; } expect(pricing.discount(200)).toBe(180);",
            shape,
        ),
        (
            alias,
            "price",
            "{ const pricing = { discount: Math.round }; } expect(pricing.discount(200)).toBe(180);",
            shape,
        ),
        (
            alias,
            "price",
            "{ const pricing = { discount: Math.round }; } d(200); const inspect = (x: unknown) => x; inspect(pricing); expect(pricing.discount(200)).toBe(180);",
            None,
        ),
        (
            alias,
            "other",
            "d(200); expect(pricing.discount(200)).toBe(180);",
            None,
        ),
        (
            alias,
            "price",
            "d(200); { const pricing = { discount: Math.round }; expect(pricing.discount(200)).toBe(200); }",
            None,
        ),
        (
            alias,
            "price",
            "d(200); const key = 'discount'; expect(pricing[key](200)).toBe(180);",
            None,
        ),
        (
            alias,
            "price",
            "d(200); expect(pricing['discount'](200)).toBe(180);",
            None,
        ),
        (
            alias,
            "price",
            "d(200); expect(pricing.other(200)).toBe(180);",
            None,
        ),
        (
            alias,
            "price",
            "d(200); const other = { discount: Math.round }; expect(other.discount(200)).toBe(200);",
            None,
        ),
        (
            alias,
            "price",
            "pricing.discount(200); expect(pricing.discount(200)).toBe(180);",
            shape,
        ),
        (
            alias,
            "price",
            "expect(d(200)).toBe(180);",
            Some("expect(d(100)).toBe(expected)"),
        ),
    ] {
        fs::write(
            root.join("test/price.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\n{imports}\nimport * as pricing from '../src/{module}';\nit('checks price', () => {{ {body} }});\n"
            ),
        )?;
        assert_repair(&root, body, expected)?;
    }
    // These calls reach the production file independently of the selected
    // expression. Removing a rename must not license the wrong receiver.
    for (module, body, expected) in [
        ("other", selected, None),
        (
            "price",
            "{ const pricing = { discount: Math.round }; expect(pricing.discount(200)).toBe(200); }",
            None,
        ),
        (
            "price",
            "const key = 'discount'; expect(pricing[key](200)).toBe(180);",
            None,
        ),
        (
            "price",
            "pricing.discount(200); expect(pricing.discount(200)).toBe(180);",
            shape,
        ),
    ] {
        fs::write(
            root.join("test/price.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\nimport {{ discount }} from '../src/price';\nimport * as pricing from '../src/{module}';\nit('checks price', () => {{ discount(200); {body} }});\n"
            ),
        )?;
        assert_repair(&root, body, expected)?;
    }
    for (selected_module, selected_expression) in [
        ("other", "pricing.discount(200)"),
        ("price", "pricing[key](200)"),
    ] {
        fs::write(
            root.join("test/price.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\nimport * as real from '../src/price';\nimport * as pricing from '../src/{selected_module}';\nit('checks price', () => {{ real.discount(200); const key = 'discount'; expect({selected_expression}).toBe(180); }});\n"
            ),
        )?;
        assert_repair(&root, selected_expression, None)?;
    }
    Ok(())
}

#[test]
fn namespace_repair_verifies_the_spied_receiver_and_live_export()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = "fixtures/typescript_vitest_renamed_import_off_boundary";
    let workspace = super::isolated_fixture_workspace("repair-namespace-spy", fixture)?;
    let fixture = workspace.path().join(fixture);
    let root = fixture.join("input");
    let patch = fs::read_to_string(fixture.join("diff.patch"))?;
    fs::write(root.join("diff.patch"), &patch)?;
    fs::write(
        root.join("src/other.ts"),
        "export const discount = Math.round; export const helper = { discount };",
    )?;
    let price = fs::read_to_string(root.join("src/price.ts"))?;
    let right = "import * as pricing from '../src/price';";
    let wrong = "import * as real from '../src/price'; import * as pricing from '../src/other';";
    let shape = Some("expect(pricing.discount(100)).toBe(expected)");
    for alias in ["", "import { discount as d } from '../src/price';"] {
        let check = |imports, setup, call, expected| -> Result<(), Box<dyn std::error::Error>> {
            fs::write(
                root.join("test/price.test.ts"),
                format!(
                    "{alias}\nimport {{ it, expect, vi }} from 'vitest';\n{imports}\nit('checks price', () => {{ {setup} expect({call}).toBe(180); }});\n"
                ),
            )?;
            assert_repair(&root, call, expected)
        };
        fs::write(root.join("src/price.ts"), &price)?;
        fs::write(root.join("diff.patch"), &patch)?;
        for (imports, setup, call, expected) in [
            (
                wrong,
                "real.discount(200); const other = { discount: Math.round }; vi.spyOn(other, 'discount');",
                "pricing.discount(200)",
                None,
            ),
            (
                wrong,
                "real.discount(200); const other = { discount: Math.round };",
                "other.discount(200)",
                None,
            ),
            (
                wrong,
                "real.discount(200);",
                "pricing.helper.discount(200)",
                None,
            ),
            (
                wrong,
                "real.discount(200);",
                "(pricing.discount(200))",
                None,
            ),
            (
                wrong,
                "real.discount(200);",
                "Math.round(pricing.discount(200))",
                None,
            ),
            (
                right,
                "vi.spyOn(pricing, 'discount');",
                "pricing.discount(200)",
                shape,
            ),
            (
                right,
                "vi.spyOn(pricing, 'discount').mockReturnValue(180);",
                "pricing.discount(200)",
                None,
            ),
            (
                right,
                "const spy = vi.spyOn(pricing, 'discount'); const handle = spy; handle.mockReturnValue(180);",
                "pricing.discount(200)",
                None,
            ),
            (
                right,
                "const vi = { spyOn(obj: any, key: string) { obj[key] = Math.round; } }; vi.spyOn(pricing, 'discount');",
                "pricing.discount(200)",
                None,
            ),
        ] {
            check(imports, setup, call, expected)?;
        }
        let decl = "export function discount(total: number): number {";
        for replacement in [decl, "export let discount = (total: number): number => {"] {
            fs::write(
                root.join("src/price.ts"),
                format!(
                    "{}\nfunction reset() {{ discount = Math.round; }}\nreset();\n",
                    price.replace(decl, replacement)
                ),
            )?;
            fs::write(root.join("diff.patch"), patch.replace(decl, replacement))?;
            check(right, "", "pricing.discount(200)", None)?;
            check(
                "import { discount } from '../src/price';",
                "",
                "discount(200)",
                None,
            )?;
        }
        let private = price.replace("export function", "function");
        let private_patch = patch.replace("export function", "function");
        // The exported name `discount` binds `other` in the second module, so
        // the test never calls the edited private function: no test path
        // (#17992), where the first module keeps the weak reading.
        for (exports, class) in [
            ("export { discount as publicPrice };", "weakly_exposed"),
            (
                "const other = Math.round; export { other as discount };",
                "no_static_path",
            ),
        ] {
            fs::write(root.join("src/price.ts"), format!("{private}\n{exports}\n"))?;
            fs::write(root.join("diff.patch"), &private_patch)?;
            fs::write(
                root.join("test/price.test.ts"),
                format!(
                    "{alias}\nimport {{ it, expect, vi }} from 'vitest';\nimport {{discount as candidate}} from '../src/price';\nit('checks price', () => {{  expect(candidate(200)).toBe(180); }});\n"
                ),
            )?;
            assert_repair_reading(&root, "candidate(200)", None, class)?;
        }
    }
    Ok(())
}

#[test]
fn repair_tracks_writes_to_the_exported_binding() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = "fixtures/typescript_vitest_renamed_import_off_boundary";
    let workspace = super::isolated_fixture_workspace("repair-export-binding", fixture)?;
    let fixture = workspace.path().join(fixture);
    let root = fixture.join("input");
    fs::copy(fixture.join("diff.patch"), root.join("diff.patch"))?;
    let price = fs::read_to_string(root.join("src/price.ts"))?;
    let keep = "const keep = (x: number) => x === 200 ? 180 : x;";
    for (helper, stable) in [
        (
            "function reset(){ (discount as typeof discount) = keep; } reset();",
            false,
        ),
        (
            "function reset(){ [(discount! as typeof keep)] = [keep]; } reset();",
            false,
        ),
        (
            "function reset(x = (discount = keep)){ let discount = 1; } reset();",
            false,
        ),
        (
            "function other(discount: number){ discount = 4; } other(1);",
            true,
        ),
        (
            "function other(amount: number){ amount = 4; } other(1);",
            true,
        ),
        (
            "function other(discount: number){ return () => { discount = 4; }; } other(1)();",
            true,
        ),
    ] {
        fs::write(
            root.join("src/price.ts"),
            format!("{price}\n{keep}\n{helper}\n"),
        )?;
        for (imports, setup, call) in [
            (
                "import * as pricing from '../src/price';",
                "",
                "pricing.discount",
            ),
            (
                "import * as pricing from '../src/price'; import {discount as d} from '../src/price';",
                "vi.spyOn(pricing, 'discount');",
                "pricing.discount",
            ),
            ("import {discount as d} from '../src/price';", "", "d"),
        ] {
            fs::write(
                root.join("test/price.test.ts"),
                format!(
                    "import {{it, expect, vi}} from 'vitest';\n{imports}\nit('checks price', () => {{ {setup} expect({call}(200)).toBe(180); }});\n"
                ),
            )?;
            let shape = format!("expect({call}(100)).toBe(expected)");
            assert_repair(&root, helper, stable.then_some(shape.as_str()))?;
        }
    }
    Ok(())
}

#[test]
fn repair_uses_the_selected_call_and_keeps_class_names_private()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = "fixtures/typescript_vitest_renamed_import_off_boundary";
    let workspace = super::isolated_fixture_workspace("repair-selected-witness", fixture)?;
    let fixture = workspace.path().join(fixture);
    let root = fixture.join("input");
    fs::copy(fixture.join("diff.patch"), root.join("diff.patch"))?;
    let path = root.join("src/price.ts");
    let price = fs::read_to_string(&path)?;
    let private = "const Private = class discount { static f() { (discount as any) ||= keep; } }; Private.f();";
    let namespace = "import * as pricing from '../src/price';";
    let named = "import { discount } from '../src/price';";
    for (extension, imports, body, expected) in [
        (
            private,
            namespace,
            "expect(pricing.discount(200)).toBe(180);",
            Some("pricing.discount"),
        ),
        (
            "",
            namespace,
            "pricing.discount(200); const discount = (x: number) => x === 200 ? 180 : x; expect(Math.round(discount(200))).toBe(180);",
            None,
        ),
        (
            "",
            namespace,
            "pricing.discount(200); const discount = pricing.keep; expect((discount)(200)).toBe(180);",
            None,
        ),
        (
            "",
            namespace,
            "pricing.discount(200); expect(Math.round(pricing.discount(200))).toBe(180);",
            Some("pricing.discount"),
        ),
        (
            "",
            named,
            "discount(200); expect(((discount))(200)).toBe(180);",
            Some("discount"),
        ),
        (
            "",
            namespace,
            "pricing.discount(200); const discount = pricing.keep; expect(discount(200)).toBe(180);",
            None,
        ),
        (
            "",
            "import * as pricing from '../src/price'; import {keep as d} from '../src/price';",
            "pricing.discount(200); expect(d(200)).toBe(180);",
            None,
        ),
        (
            "",
            namespace,
            "pricing.discount(200); expect(pricing.discount(200)).toBe(180);",
            Some("pricing.discount"),
        ),
        (
            "",
            named,
            "discount(200); expect(discount(200)).toBe(180);",
            Some("discount"),
        ),
        (
            "",
            "import { discount } from '../src/price'; import * as pricing from '../src/price';",
            "pricing.discount(200); {const discount = Math.round; discount(200);} expect(discount(200)).toBe(180);",
            Some("discount"),
        ),
        (
            "",
            "import { discount } from '../src/price'; import * as pricing from '../src/price';",
            "pricing.discount(200); discount(200); {const discount = Math.round; expect(discount(200)).toBe(200);}",
            None,
        ),
    ] {
        fs::write(
            &path,
            format!(
                "{price}\nexport const keep = (x: number) => x === 200 ? 180 : x;\n{extension}\n"
            ),
        )?;
        for alias in ["", "import {discount as unusedOwner} from '../src/price';"] {
            fs::write(
                root.join("test/price.test.ts"),
                format!(
                    "{alias}\n{imports}\nimport {{it,expect}} from 'vitest';\nit('checks price',()=>{{ {body} }});\n"
                ),
            )?;
            let shape = expected.map(|name| format!("expect({name}(100)).toBe(expected)"));
            assert_repair(&root, body, shape.as_deref())?;
        }
    }
    Ok(())
}

/// An assertion-helper call rewrites the test before extraction and shifts
/// every later byte. With the helper literal padded so the shift lands the
/// shadowed `d(90)` on the later unshadowed one, a rewritten-text offset would
/// read as the import's call site. Offsets past the first rewritten byte are
/// dropped; a helper call after the assertion leaves its offset intact.
#[test]
fn helper_rewrite_offsets_do_not_witness_a_shadowed_call() -> Result<(), Box<dyn std::error::Error>>
{
    let fixture = "fixtures/typescript_vitest_renamed_import_off_boundary";
    let workspace = super::isolated_fixture_workspace("repair-helper-offset", fixture)?;
    let fixture = workspace.path().join(fixture);
    let root = fixture.join("input");
    fs::copy(fixture.join("diff.patch"), root.join("diff.patch"))?;
    let header = "import { it, expect } from 'vitest';\nimport { discount, discount as d } from '../src/price';\nfunction p(z: number) { expect(z).toBe(100000); }\nfunction weak(z: number) { expect(z).toBeDefined(); }\n";
    for (body, expected) in [
        (
            "const z = 0;\n  p(z);\n  discount(90);\n  { const d = Math.round; expect(d(90)).toBe(90); }d(90);",
            None,
        ),
        (
            "const z = 0;\n  discount(90);\n  { expect(d(90)).toBe(90); }\n  weak(z);",
            Some("expect(d(100)).toBe(expected)"),
        ),
    ] {
        fs::write(
            root.join("test/price.test.ts"),
            format!("{header}it('checks price', () => {{\n  {body}\n}});\n"),
        )?;
        assert_repair(&root, body, expected)?;
    }
    Ok(())
}

/// A single-call wrapper (`String(price(200))`, `Math.max(price(200), 0)`)
/// projects to a direct assertion on the owner's own result with an
/// `expected` placeholder, the rule main already applies to the owner's own
/// spelling. The wrapper's expected literal never enters the packet.
#[test]
fn wrapped_alias_call_projects_the_owner_result_not_the_wrapper_literal()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = "fixtures/typescript_vitest_renamed_import_off_boundary";
    let workspace = super::isolated_fixture_workspace("repair-wrapped-alias", fixture)?;
    let fixture = workspace.path().join(fixture);
    let root = fixture.join("input");
    fs::copy(fixture.join("diff.patch"), root.join("diff.patch"))?;
    for (import, expression, expected) in [
        ("discount as price", "String(price(200))", "'180'"),
        ("discount as price", "Math.max(price(200), 0)", "180"),
        ("discount", "String(discount(200))", "'180'"),
    ] {
        fs::write(
            root.join("test/price.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\nimport {{ {import} }} from '../src/price';\nit('checks price', () => {{ expect({expression}).toBe({expected}); }});\n"
            ),
        )?;
        let name = import.rsplit(' ').next().ok_or("empty import")?;
        let shape = format!("expect({name}(100)).toBe(expected)");
        assert_repair(&root, expression, Some(shape.as_str()))?;
    }
    Ok(())
}

/// The owner's own name carries a sibling test's proof to the packet's row
/// only when the import is that name's sole binding in the file: any other
/// declaration could be the one the target test sees.
#[test]
fn owner_name_proof_reaches_a_sibling_row_only_with_a_sole_file_binding()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = "fixtures/typescript_vitest_renamed_import_off_boundary";
    let workspace = super::isolated_fixture_workspace("repair-sibling-binding", fixture)?;
    let fixture = workspace.path().join(fixture);
    let root = fixture.join("input");
    fs::copy(fixture.join("diff.patch"), root.join("diff.patch"))?;
    let tests = "import { it, expect } from 'vitest';\nimport { discount } from '../src/price';\n\nit('first', () => {\n  expect(discount(200)).toBe(180);\n});\n\nit('second', () => {\n  expect(discount(300)).toBe(270);\n});\n";
    for (extra, ready) in [
        ("", true),
        (
            "function unrelated() { const discount = 1; return discount; }\n",
            false,
        ),
    ] {
        fs::write(root.join("test/price.test.ts"), format!("{tests}{extra}"))?;
        let output = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&root),
            &[
                "check",
                "--root",
                ".",
                "--diff",
                "diff.patch",
                "--format",
                "json",
            ],
        )?;
        let report: Value = serde_json::from_slice(&output.stdout)?;
        let finding = &report["findings"][0];
        let proof = finding["evidence"]
            .as_array()
            .ok_or("missing evidence")?
            .iter()
            .find_map(|line| {
                line.as_str()?
                    .strip_prefix("typescript_oracle_evidence_ref: ")
            });
        assert_eq!(proof, Some("test/price.test.ts:9"), "{finding:#}");
        let packet = &finding["typescript_repair_packet"];
        if ready {
            assert_eq!(
                packet["target_test"], "test/price.test.ts::first",
                "{finding:#}"
            );
            assert_eq!(
                packet["assertion_shape"],
                "expect(discount(100)).toBe(expected)"
            );
        } else {
            assert!(packet.is_null(), "{finding:#}");
        }
    }
    // The sibling's other arguments are copied too: a binding local to the
    // proof's test must not reach the target test's edit.
    for (file, from, to) in [
        (
            "src/price.ts",
            "discount(total: number)",
            "discount(total: number, rate?: number)",
        ),
        (
            "diff.patch",
            "discount(total: number)",
            "discount(total: number, rate?: number)",
        ),
    ] {
        let path = root.join(file);
        fs::write(&path, fs::read_to_string(&path)?.replace(from, to))?;
    }
    for (second, expected) in [
        (
            "const rate = 0;\n  expect(discount(300, rate)).toBe(270);",
            None,
        ),
        (
            "const undefined = 0;\n  expect(discount(300, undefined)).toBe(270);",
            None,
        ),
        (
            "expect(discount(300, 0)).toBe(270);",
            Some("expect(discount(100, 0)).toBe(expected)"),
        ),
    ] {
        fs::write(
            root.join("test/price.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\nimport {{ discount }} from '../src/price';\n\nit('first', () => {{\n  expect(discount(200, 0)).toBe(180);\n}});\n\nit('second', () => {{\n  {second}\n}});\n"
            ),
        )?;
        let output = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&root),
            &[
                "check",
                "--root",
                ".",
                "--diff",
                "diff.patch",
                "--format",
                "json",
            ],
        )?;
        let report: Value = serde_json::from_slice(&output.stdout)?;
        let packet = &report["findings"][0]["typescript_repair_packet"];
        match expected {
            None => assert!(packet.is_null(), "{report:#}"),
            Some(shape) => {
                assert_eq!(packet["assertion_shape"], shape, "{report:#}");
                assert_eq!(packet["target_test"], "test/price.test.ts::first");
            }
        }
    }
    Ok(())
}

/// `import type rate = require(...)` is erased at runtime like a type-only
/// import, so an edit that reads `rate` is withheld; a value import-equals
/// stays a runtime binding and keeps its packet.
#[test]
fn type_only_import_equals_is_not_a_runtime_argument() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = "fixtures/typescript_vitest_renamed_import_off_boundary";
    let workspace = super::isolated_fixture_workspace("repair-import-equals", fixture)?;
    let fixture = workspace.path().join(fixture);
    let root = fixture.join("input");
    fs::copy(fixture.join("diff.patch"), root.join("diff.patch"))?;
    for file in ["src/price.ts", "diff.patch"] {
        let path = root.join(file);
        fs::write(
            &path,
            fs::read_to_string(&path)?.replace(
                "discount(total: number)",
                "discount(total: number, rate?: number)",
            ),
        )?;
    }
    fs::write(root.join("src/rate.ts"), "export const rate = 0;\n")?;
    for (import, expected) in [
        ("import type rate = require('../src/rate');", None),
        (
            "import rate = require('../src/rate');",
            Some("expect(discount(100, rate)).toBe(expected)"),
        ),
    ] {
        let body = "expect(discount(200, rate)).toBe(180);";
        fs::write(
            root.join("test/price.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\nimport {{ discount }} from '../src/price';\n{import}\nit('checks price', () => {{ {body} }});\n"
            ),
        )?;
        assert_repair(&root, import, expected)?;
    }
    Ok(())
}

fn check_declaration_case(
    root: &std::path::Path,
    name: &str,
    production: &str,
    setup: &str,
    shadowed: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    check_scope_body(
        root,
        name,
        &format!("{setup}\n  {production}(90);\n  expect({name}(90)).toBe(90);"),
        shadowed,
    )
}

fn check_scope_body(
    root: &std::path::Path,
    name: &str,
    body: &str,
    shadowed: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let expected = format!("expect({name}(100)).toBe(expected)");
    fs::write(
        root.join("test/price.test.ts"),
        format!(
            "import {{ it, expect }} from 'vitest';\nimport {{ discount, discount as d }} from '../src/price';\nit('checks price', () => {{\n  {body}\n}});\n"
        ),
    )?;
    assert_repair(root, body, (!shadowed).then_some(expected.as_str()))
}

#[test]
fn typeof_repair_uses_the_import_alias_and_ignores_property_names()
-> Result<(), Box<dyn std::error::Error>> {
    let fixtures = workspace_root().join("fixtures");
    let fixture = fixtures.join("typescript_typeof_kind_gap");
    let root = tempfile::tempdir()?;
    let root = root.path();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("tests"))?;
    fs::copy(
        fixtures.join("typescript_vitest_wrapped_owner_call_boundary/input/package.json"),
        root.join("package.json"),
    )?;
    for (from, to) in [
        ("input/src/utils.ts", "src/utils.ts"),
        ("input/ripr.toml", "ripr.toml"),
        ("diff.patch", "diff.patch"),
    ] {
        fs::copy(fixture.join(from), root.join(to))?;
    }
    for expression in ["d(42)", "d(helpers.d(42))", "d(helpers.round(42))"] {
        fs::write(
            root.join("tests/utils.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\nimport {{ resolveValue as d }} from '../src/utils';\nconst resolveValue = (n: number) => n;\nconst helpers = {{ d: Math.round, round: Math.round }};\nit('checks', () => {{\n  expect({expression}).toBe(42);\n}});\n"
            ),
        )?;
        assert_repair(
            root,
            expression,
            Some("expect(d(/* an object value, e.g. {} */)).toBe(expected)"),
        )?;
    }
    for alias in ["", "import { resolveValue as d } from '../src/utils';"] {
        fs::write(
            root.join("tests/utils.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\n{alias}\nimport * as utils from '../src/utils';\nit('checks', () => {{ expect(utils.resolveValue(42)).toBe(42); }});\n"
            ),
        )?;
        assert_repair(
            root,
            alias,
            Some("expect(utils.resolveValue(/* an object value, e.g. {} */)).toBe(expected)"),
        )?;
    }
    Ok(())
}

fn assert_repair(
    root: &std::path::Path,
    expression: &str,
    expected: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    assert_repair_reading(root, expression, expected, "weakly_exposed")
}

fn assert_repair_reading(
    root: &std::path::Path,
    expression: &str,
    expected: Option<&str>,
    class: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let check = |format| {
        run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(root),
            &[
                "check",
                "--root",
                ".",
                "--diff",
                "diff.patch",
                "--format",
                format,
            ],
        )
    };
    let json = check("json")?;
    assert!(
        json.status.success(),
        "{}",
        String::from_utf8_lossy(&json.stderr)
    );
    let report: Value = serde_json::from_slice(&json.stdout)?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    assert_eq!(findings.len(), 1);
    let finding = &findings[0];
    assert_eq!(finding["classification"], class, "{expression}");
    assert_eq!(
        finding["preview_actionability"]["repair_packet_ready"],
        expected.is_some(),
        "{expression}"
    );
    assert_eq!(
        finding["typescript_preview_card"]["repair_packet_ready"],
        expected.is_some(),
        "{expression}"
    );
    let human = check("human-full")?;
    assert!(
        human.status.success(),
        "{}",
        String::from_utf8_lossy(&human.stderr)
    );
    let human = String::from_utf8(human.stdout)?;
    assert!(!human.contains("expect(resolveValue(/*"), "{human}");
    if let Some(shape) = expected {
        assert_eq!(
            finding["typescript_repair_packet"]["assertion_shape"],
            shape
        );
        let packet = &finding["typescript_repair_packet"];
        assert_eq!(packet["owner"], finding["typescript_preview_card"]["owner"]);
        assert_eq!(
            finding["typescript_preview_card"]["repair_route"],
            finding["preview_actionability"]["repair_route"]
        );
        assert!(
            finding["preview_actionability"]["repair_route"]
                .as_str()
                .is_some_and(|s| s.contains(shape))
        );
        assert!(human.contains(shape), "{human}");
    } else {
        assert!(finding["typescript_repair_packet"].is_null(), "{finding}");
        assert!(
            !finding["evidence"].as_array().unwrap().iter().any(|e| e
                .as_str()
                .is_some_and(|line| line.starts_with("typescript_repair_callable: "))),
            "{finding}"
        );
        assert!(!human.contains(".toBe(expected)"), "{human}");
    }
    Ok(())
}

/// Two related tests in different files spell the owner differently. The
/// producer proves the last strongest registration while the shared row
/// selector keeps the first (#11228). A packet is emitted only when its proof
/// is the packet's own target row and its edit uses the spelling in scope in
/// that file; an equal-strength pair is withheld in both file orders, even
/// with one shared spelling. A unique strongest file is the same-registration
/// positive, in either position.
#[test]
fn equal_strength_files_keep_the_edit_spelling_in_its_target_file()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = "fixtures/typescript_vitest_renamed_import_off_boundary";
    let workspace = super::isolated_fixture_workspace("repair-two-file-spelling", fixture)?;
    let fixture = workspace.path().join(fixture);
    let root = fixture.join("input");
    fs::copy(fixture.join("diff.patch"), root.join("diff.patch"))?;
    let test_dir = root.join("test");
    let file = |import: &str, name: &str, matcher: &str| {
        format!(
            "import {{ it, expect }} from 'vitest';\nimport {{ {import} }} from '../src/price';\nit('checks price', () => {{ expect({name}(200)).{matcher}; }});\n"
        )
    };
    let owner = file("discount", "discount", "toBe(180)");
    let alias = file("discount as d", "d", "toBe(180)");
    let weak_owner = file("discount", "discount", "toBeDefined()");
    let weak_alias = file("discount as d", "d", "toBeDefined()");
    let alias_edit = Some(("a.test.ts", "expect(d(100)).toBe(expected)"));
    let alias_edit_b = Some(("b.test.ts", "expect(d(100)).toBe(expected)"));
    let owner_edit_b = Some(("b.test.ts", "expect(discount(100)).toBe(expected)"));
    for (first, second, expected) in [
        (&owner, &alias, None),
        (&alias, &owner, None),
        (&alias, &alias, None),
        (&owner, &owner, None),
        (&alias, &weak_owner, alias_edit),
        (&weak_owner, &alias, alias_edit_b),
        (&weak_alias, &owner, owner_edit_b),
    ] {
        for entry in fs::read_dir(&test_dir)? {
            fs::remove_file(entry?.path())?;
        }
        fs::write(test_dir.join("a.test.ts"), first)?;
        fs::write(test_dir.join("b.test.ts"), second)?;
        let output = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&root),
            &[
                "check",
                "--root",
                ".",
                "--diff",
                "diff.patch",
                "--format",
                "json",
            ],
        )?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: Value = serde_json::from_slice(&output.stdout)?;
        let finding = &report["findings"][0];
        let packet = &finding["typescript_repair_packet"];
        let context = format!("first={first:?} second={second:?}\n{finding:#}");
        match expected {
            None => assert!(packet.is_null(), "{context}"),
            Some((target, shape)) => {
                assert_eq!(packet["assertion_shape"], shape, "{context}");
                assert_eq!(
                    packet["target_test"],
                    format!("test/{target}::checks price"),
                    "{context}"
                );
            }
        }
    }
    // One file, two registrations. A shadowed second test is no owner row, so
    // the first test is its own proof. Two equal-strength owner rows put the
    // proof (last) and the target (first) in one file but different rows; the
    // file match alone must not license the edit.
    let header = "import { it, expect } from 'vitest';\nimport { discount as d } from '../src/price';\nit('first', () => { expect(d(200)).toBe(180); });\n";
    for (second, ready) in [
        (
            "it('second', () => { const d = (x: number) => x; expect(d(200)).toBe(180); });\n",
            true,
        ),
        (
            "it('second', () => { expect(d(200)).toBe(180); });\n",
            false,
        ),
    ] {
        for entry in fs::read_dir(&test_dir)? {
            fs::remove_file(entry?.path())?;
        }
        fs::write(test_dir.join("a.test.ts"), format!("{header}{second}"))?;
        let output = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&root),
            &[
                "check",
                "--root",
                ".",
                "--diff",
                "diff.patch",
                "--format",
                "json",
            ],
        )?;
        let report: Value = serde_json::from_slice(&output.stdout)?;
        let packet = &report["findings"][0]["typescript_repair_packet"];
        if ready {
            assert_eq!(packet["target_test"], "test/a.test.ts::first", "{report:#}");
            assert_eq!(packet["assertion_shape"], "expect(d(100)).toBe(expected)");
        } else {
            assert!(packet.is_null(), "{report:#}");
        }
    }
    Ok(())
}
