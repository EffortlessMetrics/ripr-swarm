//! #21589: keep `exposed` for `rejects.toMatchObject` when the thrown error is
//! not the simple built-in case, while the two `{ name: "Error" }` controls
//! stay `weakly_exposed`.

use super::*;
use crate::config::load_for_root;
use crate::domain::ExposureClass;
use crate::{CheckInput, Mode, OutputFormat, check_workspace_with_config};
fn classify_in_workspace(
    label: &str,
    owner_src: &str,
    old_line: &str,
    new_line: &str,
    test_src: &str,
) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(
        &root.join("ripr.toml"),
        "[languages]\nenabled = ['typescript']\n",
    )?;
    ts_write_file(
        &root.join("package.json"),
        r#"{"name":"pkg","scripts":{"test":"vitest"},"devDependencies":{"vitest":"^1.0.0"}}"#,
    )?;
    let head = owner_src.replace(old_line.trim(), new_line.trim());
    ts_write_file(&root.join("src/m.ts"), &head)?;
    ts_write_file(
        &root.join("src/m.test.ts"),
        &format!(
            "import {{ expect, it }} from \"vitest\";\nimport {{ load }} from \"./m\";\n{test_src}\n"
        ),
    )?;
    let line = head
        .lines()
        .position(|line| line.trim() == new_line.trim())
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: edited line not in head"))?;
    let diff = format!(
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -{line} +{line} @@\n-{old}\n+{new}\n",
        line = line,
        old = old_line.trim_end(),
        new = new_line.trim_end(),
    );
    ts_write_file(&root.join("change.diff"), &diff)?;
    let output = check_workspace_with_config(
        CheckInput {
            root: root.clone(),
            diff_file: Some(root.join("change.diff")),
            format: OutputFormat::Json,
            mode: Mode::Draft,
            include_unchanged_tests: false,
            ..CheckInput::default()
        },
        &load_for_root(&root)?,
    )?;
    let _ = std::fs::remove_dir_all(&root);
    if output.findings.len() != 1 {
        return Err(format!(
            "{label}: expected one finding, got {}",
            output.findings.len()
        ));
    }
    let finding = &output.findings[0];
    let json = serde_json::to_value(finding).map_err(|error| error.to_string())?;
    json["class"]
        .as_str()
        .ok_or_else(|| format!("{label}: no class field: {json}"))
        .and_then(|class| match class {
            "exposed" => Ok(ExposureClass::Exposed),
            "weakly_exposed" => Ok(ExposureClass::WeaklyExposed),
            "no_static_path" => Ok(ExposureClass::NoStaticPath),
            other => Err(format!("{label}: unexpected class {other}")),
        })
}

fn assert_exposed(class: ExposureClass, label: &str) -> Result<(), String> {
    if matches!(class, ExposureClass::Exposed) {
        Ok(())
    } else {
        Err(format!("{label}: expected exposed, got {class:?}"))
    }
}

fn assert_weak(class: ExposureClass, label: &str) -> Result<(), String> {
    if matches!(class, ExposureClass::WeaklyExposed) {
        Ok(())
    } else {
        Err(format!("{label}: expected weakly_exposed, got {class:?}"))
    }
}

const REJECTS_NAME: &str = r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ name: "Error" });
});"#;

const REJECTS_CODE: &str = r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ code: "NEW" });
});"#;

const REJECTS_INVALID: &str = r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ code: "INVALID" });
});"#;

const THROW_OLD: &str = r#"    throw new Error("OLD");"#;
const THROW_NEW: &str = r#"    throw new Error("NEW");"#;

/// Shape 1: the old argument itself may throw before the error is built.
#[test]
fn old_throw_argument_may_throw_keeps_exposed() -> Result<(), String> {
    let owner = r#"function readMessage(): string {
  throw new TypeError("read failed");
}
export async function load(id: number): Promise<number> {
  if (id < 0) {
    throw new Error(readMessage());
  }
  return id;
}
"#;
    assert_exposed(
        classify_in_workspace(
            "shape-1",
            owner,
            r#"    throw new Error(readMessage());"#,
            r#"    throw new Error("NEW");"#,
            REJECTS_NAME,
        )?,
        "old argument may throw",
    )
}

/// Shape 2: `Error` is a local alias of a class that stores the edit in `code`.
#[test]
fn aliased_error_constructor_keeps_exposed() -> Result<(), String> {
    let owner = r#"class HttpError extends Error {
  code: string;
  constructor(code: string) {
    super(code);
    this.code = code;
  }
}
const Error = HttpError;
export async function load(id: number): Promise<number> {
  if (id < 0) {
    throw new Error("OLD");
  }
  return id;
}
"#;
    assert_exposed(
        classify_in_workspace("shape-2", owner, THROW_OLD, THROW_NEW, REJECTS_CODE)?,
        "aliased Error",
    )
}

/// Shape 3: the error constructor can throw while building the instance.
#[test]
fn constructor_that_throws_keeps_exposed() -> Result<(), String> {
    let owner = r#"function validate(status: number) {
  if (status === 401) {
    throw { code: "INVALID" };
  }
  return status;
}
export class HttpError extends Error {
  status: number;
  constructor(status: number) {
    super("bad");
    this.status = validate(status);
  }
}
export async function load(id: number): Promise<number> {
  if (id < 0) {
    throw new HttpError(401);
  }
  return id;
}
"#;
    assert_exposed(
        classify_in_workspace(
            "shape-3",
            owner,
            r#"    throw new HttpError(401);"#,
            r#"    throw new HttpError(402);"#,
            REJECTS_INVALID,
        )?,
        "constructor throws",
    )
}

/// Shape 4: a same-named wrapper remaps the rejection after a direct owner call.
#[test]
fn same_named_wrapper_after_owner_call_keeps_exposed() -> Result<(), String> {
    let owner = r#"export async function load(n: number): Promise<number> {
  if (n < 0) {
    throw new Error("OLD");
  }
  return n;
}
export const wrapper = {
  load(n: number) {
    return load(n).catch((error) =>
      Promise.reject({ code: (error as Error).message })
    );
  },
};
"#;
    let test = r#"it("c", async () => {
  await load(0);
  await expect(wrapper.load(-1)).rejects.toMatchObject({ code: "NEW" });
});"#;
    assert_exposed(
        classify_in_workspace("shape-4", owner, THROW_OLD, THROW_NEW, test)?,
        "wrapper after owner call",
    )
}

/// Shape 4 control: calling only the wrapper is not an owner-rooted payload.
#[test]
fn wrapper_only_call_reads_no_static_path() -> Result<(), String> {
    let owner = r#"export async function load(n: number): Promise<number> {
  if (n < 0) {
    throw new Error("OLD");
  }
  return n;
}
export const wrapper = {
  load(n: number) {
    return load(n).catch((error) =>
      Promise.reject({ code: (error as Error).message })
    );
  },
};
"#;
    let test = r#"it("c", async () => {
  await expect(wrapper.load(-1)).rejects.toMatchObject({ code: "NEW" });
});"#;
    let class = classify_in_workspace("shape-4-control", owner, THROW_OLD, THROW_NEW, test)?;
    if !matches!(class, ExposureClass::NoStaticPath) {
        return Err(format!(
            "wrapper only: expected no_static_path, got {class:?}"
        ));
    }
    Ok(())
}

/// Shape 5: an inner function throws while the outer export settles every path.
#[test]
fn inner_throw_with_all_settled_keeps_exposed() -> Result<(), String> {
    let owner = r#"export function load(n: number): Promise<number> {
  function check(v: number) {
    if (v < 0) {
      throw new Error("OLD");
    }
  }
  return Promise.allSettled([Promise.resolve().then(() => check(n))]).then(
    () => n
  );
}
"#;
    assert_exposed(
        classify_in_workspace(
            "shape-5",
            owner,
            r#"      throw new Error("OLD");"#,
            r#"      throw new Error("NEW");"#,
            REJECTS_NAME,
        )?,
        "allSettled around inner throw",
    )
}

/// Shape 6: a field is installed on the class prototype outside the constructor.
#[test]
fn prototype_field_outside_class_keeps_exposed() -> Result<(), String> {
    let owner = r#"export class HttpError extends Error {
  constructor(message: string) {
    super(message);
  }
}
HttpError.prototype.code = "OLD";
export async function load(id: number): Promise<number> {
  if (id < 0) {
    throw new HttpError("msg");
  }
  return id;
}
"#;
    assert_exposed(
        classify_in_workspace(
            "shape-6",
            owner,
            r#"    throw new HttpError("msg");"#,
            r#"    throw new HttpError("other");"#,
            REJECTS_CODE,
        )?,
        "prototype assignment",
    )
}

/// Control 1: only the message moved on a direct owner call.
#[test]
fn direct_owner_name_pin_stays_weak() -> Result<(), String> {
    let owner = r#"export async function load(id: number): Promise<number> {
  if (id < 0) {
    throw new Error("bad id " + id);
  }
  return id;
}
"#;
    assert_weak(
        classify_in_workspace(
            "control-1",
            owner,
            r#"    throw new Error("bad id " + id);"#,
            r#"    throw new Error("wrong id " + id);"#,
            REJECTS_NAME,
        )?,
        "direct owner",
    )
}

/// Control 2: only the message moved when called through `import * as m`.
#[test]
fn namespace_owner_name_pin_stays_weak() -> Result<(), String> {
    let owner = r#"export async function load(id: number): Promise<number> {
  if (id < 0) {
    throw new Error("bad id " + id);
  }
  return id;
}
"#;
    let test = r#"import * as m from "./m";
it("c", async () => {
  await expect(m.load(-1)).rejects.toMatchObject({ name: "Error" });
});"#;
    assert_weak(
        classify_in_workspace(
            "control-2",
            owner,
            r#"    throw new Error("bad id " + id);"#,
            r#"    throw new Error("wrong id " + id);"#,
            test,
        )?,
        "namespace import",
    )
}

/// `load` throws `new Error(<old>)`, edited to `new Error("NEW")`, below
/// `helper`. The test lists only `name`.
fn old_argument_class(label: &str, helper: &str, old: &str) -> Result<ExposureClass, String> {
    let old_line = format!("    throw new Error({old});");
    let owner = format!(
        "{helper}\nexport async function load(id: number): Promise<number> {{\n  if (id < 0) {{\n{old_line}\n  }}\n  return id;\n}}\n"
    );
    classify_in_workspace(label, &owner, &old_line, THROW_NEW, REJECTS_NAME)
}

/// Control 3: the old argument calls something that is not seen to throw, so
/// the test passes on both versions.
#[test]
fn old_argument_call_not_seen_to_throw_stays_weak() -> Result<(), String> {
    for (label, helper, old) in [
        (
            "plain",
            "function msg(id: number) { return 'bad ' + id; }",
            "msg(id)",
        ),
        ("built-in", "", "['a', id].join()"),
        ("imported", "import { msg } from './msg';", "msg(id)"),
        (
            "caught",
            "function msg(id: number) { try { throw new TypeError('x'); } catch { return 'bad ' + id; } }",
            "msg(id)",
        ),
        (
            "nested",
            "function msg(id: number) { const fail = () => { throw new TypeError('x'); }; return 'bad ' + id + typeof fail; }",
            "msg(id)",
        ),
        (
            "not-awaited",
            "async function msg(id: number) { throw new TypeError('x' + id); }",
            "msg(id) as unknown as string",
        ),
        (
            "bound-twice",
            "function msg(id: number): string { throw new TypeError('x' + id); }\nexport function other(msg: () => string) { return msg(); }",
            "msg(id)",
        ),
    ] {
        assert_weak(old_argument_class(label, helper, old)?, label)?;
    }
    Ok(())
}

/// Shape 1 in its other spellings: the called function is seen to throw.
#[test]
fn old_argument_call_seen_to_throw_keeps_exposed() -> Result<(), String> {
    for (label, helper, old) in [
        (
            "arrow",
            "const msg = (id: number): string => { throw new TypeError('x' + id); };",
            "msg(id)",
        ),
        (
            "conditional",
            "function msg(id: number) { if (id < 0) { throw new TypeError('x'); } return 'bad'; }",
            "msg(id)",
        ),
        (
            "awaited",
            "async function msg(id: number): Promise<string> { throw new TypeError('x' + id); }",
            "await msg(id)",
        ),
    ] {
        assert_exposed(old_argument_class(label, helper, old)?, label)?;
    }
    Ok(())
}

/// `load` throws `new HttpError("a")`, edited to `"b"`, and the test pins
/// `code` to `pinned`.
fn error_class_reading_of(
    label: &str,
    constructor: &str,
    beside: &str,
    pinned: &str,
) -> Result<ExposureClass, String> {
    let owner = format!(
        "export class HttpError extends Error {{\n  constructor(message: string, code: string = \"X\") {{\n    super(message);\n    {constructor}\n  }}\n}}\n{beside}\nexport async function load(id: number): Promise<number> {{\n  if (id < 0) {{\n    throw new HttpError(\"a\");\n  }}\n  return id;\n}}\n"
    );
    let test = format!(
        "it(\"c\", async () => {{\n  await expect(load(-1)).rejects.toMatchObject({{ code: \"{pinned}\" }});\n}});"
    );
    classify_in_workspace(
        label,
        &owner,
        r#"    throw new HttpError("a");"#,
        r#"    throw new HttpError("b");"#,
        &test,
    )
}

/// The pinned `code` is the same on both versions.
fn error_class_reading(
    label: &str,
    constructor: &str,
    beside: &str,
) -> Result<ExposureClass, String> {
    error_class_reading_of(label, constructor, beside, "X")
}

/// Control 4: ordinary constructors, none of which is seen to throw or has
/// anything written to its prototype.
#[test]
fn ordinary_error_class_constructor_stays_weak() -> Result<(), String> {
    for (label, constructor, beside) in [
        ("plain", "this.code = code;", ""),
        (
            "new-target",
            "Object.setPrototypeOf(this, new.target.prototype); this.code = code;",
            "",
        ),
        (
            "own-prototype",
            "Object.setPrototypeOf(this, HttpError.prototype); this.code = code;",
            "",
        ),
        ("new-date", "this.code = code; this.at = new Date();", ""),
        ("date-now", "this.code = code; this.at = Date.now();", ""),
        ("string-of", "this.code = String(code);", ""),
        ("upper", "this.code = code.toUpperCase();", ""),
        (
            "similar-name",
            "this.code = code;",
            "export const label = () => (HttpError as any).prototypeName;",
        ),
        (
            "local-format",
            "this.code = keep(code);",
            "function keep(code: string) { return code; }",
        ),
    ] {
        assert_weak(error_class_reading(label, constructor, beside)?, label)?;
    }
    Ok(())
}

/// Shapes 3 and 6 in their other spellings: here each test tells the two
/// versions apart.
#[test]
fn error_class_seen_to_throw_or_patched_keeps_exposed() -> Result<(), String> {
    for (label, constructor, beside, pinned) in [
        (
            "validated",
            "this.code = code; this.at = String(validate(message));",
            "function validate(text: string) { if (text === 'b') { throw { code: 'NONE' }; } return text; }",
            "X",
        ),
        (
            "defined",
            "",
            "Object.defineProperty(HttpError.prototype, 'code', { get() { return this.message; } });",
            "b",
        ),
        (
            "defined-several",
            "",
            "Object.defineProperties(HttpError.prototype, { code: { get() { return this.message; } } });",
            "b",
        ),
    ] {
        assert_exposed(
            error_class_reading_of(label, constructor, beside, pinned)?,
            label,
        )?;
    }
    Ok(())
}
