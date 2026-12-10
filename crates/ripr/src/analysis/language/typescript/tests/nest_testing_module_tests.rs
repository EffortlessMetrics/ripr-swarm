//! #18085: a NestJS test that gets the class under test from a compiled
//! testing module in a hook (`service = module.get(AppService)`) relates its
//! method calls like a receiver built by `new AppService()`. The controls pin
//! modules that do not hand back the class as written.

use super::*;

const CHANGED: &str = "    return `Hello, ${name || 'Earth'}!`;";
const OWNER: &str = "import { Injectable } from '@nestjs/common';\n\n@Injectable()\nexport class AppService {\n  getHello(name?: string): string {\n    return `Hello, ${name || 'Earth'}!`;\n  }\n}\n";

/// Removes the scratch project when dropped, so a failed setup step leaves
/// no directory behind.
struct ScratchRoot(std::path::PathBuf);

impl Drop for ScratchRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A spec whose `beforeEach` compiles `module` and writes `resolve` to
/// `service`.
fn spec(module: &str, resolve: &str) -> String {
    format!(
        "import {{ Test, TestingModule }} from '@nestjs/testing';\nimport {{ AppService }} from './app.service';\n\ndescribe('AppService', () => {{\n  let service: AppService;\n  beforeEach(async () => {{\n    const module: TestingModule = await {module}.compile();\n    service = {resolve};\n  }});\n  it('greets', () => {{\n    expect(service.getHello()).toBe('Hello, World!');\n  }});\n}});\n"
    )
}

fn finding(label: &str, spec: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    let _cleanup = ScratchRoot(root.clone());
    ts_write_file(&root.join("src/app.service.ts"), OWNER)?;
    ts_write_file(&root.join("src/app.service.spec.ts"), spec)?;
    TypeScriptAdapter
        .analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &[changed_with_lines("src/app.service.ts", &[(6, CHANGED)])],
        )?
        .findings
        .into_iter()
        .next()
        .ok_or_else(|| format!("{label}: expected a finding for `getHello`"))
}

#[test]
fn a_testing_module_get_in_a_hook_relates_the_provided_class() -> Result<(), String> {
    for (label, module, resolve) in [
        (
            "nest-get",
            "Test.createTestingModule({ providers: [AppService] })",
            "module.get<AppService>(AppService)",
        ),
        (
            "nest-resolve",
            "Test.createTestingModule({ providers: [AppService] })",
            "await module.resolve(AppService)",
        ),
        (
            "nest-controllers",
            "Test.createTestingModule({ controllers: [AppService], providers: [] })",
            "module.get(AppService)",
        ),
    ] {
        let finding = finding(label, &spec(module, resolve))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
        assert!(!finding.related_tests.is_empty(), "{label}");
    }
    Ok(())
}

#[test]
fn a_testing_module_that_does_not_hand_back_the_class_stays_unrelated() -> Result<(), String> {
    for (label, module, resolve) in [
        (
            "nest-override",
            "Test.createTestingModule({ providers: [AppService] }).overrideProvider(AppService).useValue({ getHello: () => 'Hello, World!' })",
            "module.get(AppService)",
        ),
        (
            "nest-use-value",
            "Test.createTestingModule({ providers: [{ provide: AppService, useValue: { getHello: () => 'Hello, World!' } }] })",
            "module.get(AppService)",
        ),
        (
            "nest-use-class",
            "Test.createTestingModule({ providers: [AppService, { provide: AppService, useClass: Object }] })",
            "module.get(AppService)",
        ),
        (
            "nest-quoted-provide",
            "Test.createTestingModule({ providers: [AppService, { 'provide': AppService, useValue: {} }] })",
            "module.get(AppService)",
        ),
        (
            "nest-shorthand-provide",
            "Test.createTestingModule({ providers: [AppService, { provide, useValue: {} }] })",
            "module.get(AppService)",
        ),
        (
            "nest-unlisted",
            "Test.createTestingModule({ providers: [] })",
            "module.get(AppService)",
        ),
        (
            "nest-spread",
            "Test.createTestingModule({ providers: [...shared, AppService] })",
            "module.get(AppService)",
        ),
        (
            "nest-other-object",
            "Test.createTestingModule({ providers: [AppService] })",
            "registry.get(AppService)",
        ),
        (
            "nest-unawaited-resolve",
            "Test.createTestingModule({ providers: [AppService] })",
            "module.resolve(AppService)",
        ),
        (
            "nest-token",
            "Test.createTestingModule({ providers: [AppService] })",
            "module.get('AppService')",
        ),
    ] {
        let finding = finding(label, &spec(module, resolve))?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
        assert!(finding.related_tests.is_empty(), "{label}");
    }
    Ok(())
}
