#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::{MovedErrorKeys, moved_error_keys};
use std::path::Path;

const THROW: &str = "@@THROW@@";

fn throw_line(source: &str) -> usize {
    source
        .lines()
        .position(|line| line.contains("throw"))
        .map(|index| index + 1)
        .expect("throw line")
}

fn keys(source: &str, old: &str, new: &str) -> Option<MovedErrorKeys> {
    let file = Path::new("src/m.ts");
    let source = source.replace(THROW, new);
    let line = throw_line(&source);
    let prefix = source
        .lines()
        .nth(line - 1)
        .and_then(|text| text.split("throw").next())
        .unwrap_or("");
    let old_line = format!("{prefix}throw {old};");
    let new_line = format!("{prefix}throw {new};");
    moved_error_keys(file, &source, line, &old_line, &new_line)
}

/// `None` keeps a `rejects.toMatchObject` credit when it lists `code`.
fn keeps_code_match_credit(source: &str, old: &str, new: &str) -> bool {
    keys(source, old, new).is_none()
}

/// The edit moves the listed property.
fn moves_listed_field(source: &str, old: &str, new: &str, payload: &str) -> bool {
    keys(source, old, new).is_some_and(|keys| keys.listed_in(payload))
}

const IMPORTED_PARENT: &str = r#"import { TypeError } from "./errors";
export class HttpError extends TypeError {
  code: string;
  constructor(code: string) {
    super(code);
    this.code = code;
  }
}
export async function load(n: number): Promise<number> {
  if (n < 0) {
    throw @@THROW@@;
  }
  return n;
}
"#;

const GLOBAL_PARENT: &str = r#"export class HttpError extends TypeError {
  constructor(message: string) {
    super(message);
  }
}
export async function load(n: number): Promise<number> {
  if (n < 0) {
    throw @@THROW@@;
  }
  return n;
}
"#;

/// #22338: constructor-less subclass of an imported built-in-named parent.
#[test]
fn a_constructor_less_subclass_of_an_imported_parent_keeps_its_credit() {
    let source = r#"import { TypeError } from "./errors";
export class HttpError extends TypeError {}
export async function load(n: number): Promise<number> {
  if (n < 0) {
    throw @@THROW@@;
  }
  return n;
}
"#;
    assert!(keeps_code_match_credit(
        source,
        r#"new HttpError("E_BAD")"#,
        r#"new HttpError("E_X")"#,
    ));
}

/// A parent-name binding inside the throwing function does not shadow a
/// module-level `extends TypeError`.
#[test]
fn a_throw_site_binding_does_not_shadow_the_class_parent_name() {
    let source = r#"export class HttpError extends TypeError {
  constructor(message: string) {
    super(message);
  }
}
export async function load(TypeError: number): Promise<number> {
  if (TypeError < 0) {
    throw @@THROW@@;
  }
  return TypeError;
}
"#;
    assert!(moves_listed_field(
        source,
        r#"new HttpError("E_BAD")"#,
        r#"new HttpError("E_WORSE")"#,
        r#"{ message: "E_BAD" }"#,
    ));
}

/// #22338: an imported class named like a built-in must not pass for the parent.
#[test]
fn a_custom_error_extending_an_imported_builtin_name_keeps_its_credit() {
    assert!(keeps_code_match_credit(
        IMPORTED_PARENT,
        r#"new HttpError("E_BAD")"#,
        r#"new HttpError("E_WORSE")"#,
    ));
    assert!(keeps_code_match_credit(
        IMPORTED_PARENT,
        r#"new HttpError("E_BAD")"#,
        r#"new HttpError("E_X")"#,
    ));
}

/// Control: the parent is the built-in when nothing in the file binds that name.
#[test]
fn a_custom_error_extending_an_unshadowed_builtin_parent_moves_the_field() {
    let error_parent = r#"export class HttpError extends Error {
  constructor(message: string) {
    super(message);
  }
}
export async function load(n: number): Promise<number> {
  if (n < 0) {
    throw @@THROW@@;
  }
  return n;
}
"#;
    assert!(moves_listed_field(
        error_parent,
        r#"new HttpError("E_BAD")"#,
        r#"new HttpError("E_WORSE")"#,
        r#"{ message: "E_BAD" }"#,
    ));
    assert!(moves_listed_field(
        GLOBAL_PARENT,
        r#"new HttpError("E_BAD")"#,
        r#"new HttpError("E_WORSE")"#,
        r#"{ message: "E_BAD" }"#,
    ));
}

#[test]
fn a_type_only_import_does_not_shadow_the_builtin_parent_name() {
    let source = r#"import type { TypeError } from "./errors";
export class HttpError extends TypeError {
  constructor(message: string) {
    super(message);
  }
}
export async function load(n: number): Promise<number> {
  if (n < 0) {
    throw @@THROW@@;
  }
  return n;
}
"#;
    assert!(moves_listed_field(
        source,
        r#"new HttpError("E_BAD")"#,
        r#"new HttpError("E_WORSE")"#,
        r#"{ message: "E_BAD" }"#,
    ));
}

#[test]
fn an_import_alias_binding_the_builtin_name_keeps_its_credit() {
    let source = r#"import { CustomErr as TypeError } from "./errors";
export class HttpError extends TypeError {
  code: string;
  constructor(code: string) {
    super(code);
    this.code = code;
  }
}
export async function load(n: number): Promise<number> {
  if (n < 0) {
    throw @@THROW@@;
  }
  return n;
}
"#;
    assert!(keeps_code_match_credit(
        source,
        r#"new HttpError("E_BAD")"#,
        r#"new HttpError("E_WORSE")"#,
    ));
}

#[test]
fn a_local_class_named_like_the_builtin_parent_keeps_its_credit() {
    let source = r#"class TypeError extends Error {
  code: string;
  constructor(code: string) {
    super(code);
    this.code = code;
  }
}
export class HttpError extends TypeError {
  constructor(code: string) {
    super(code);
  }
}
export async function load(n: number): Promise<number> {
  if (n < 0) {
    throw @@THROW@@;
  }
  return n;
}
"#;
    assert!(keeps_code_match_credit(
        source,
        r#"new HttpError("E_BAD")"#,
        r#"new HttpError("E_WORSE")"#,
    ));
}

#[test]
fn a_local_const_binding_the_builtin_parent_name_keeps_its_credit() {
    let source = r#"const TypeError = class extends Error {
  code: string;
  constructor(code: string) {
    super(code);
    this.code = code;
  }
};
export class HttpError extends TypeError {
  constructor(code: string) {
    super(code);
  }
}
export async function load(n: number): Promise<number> {
  if (n < 0) {
    throw @@THROW@@;
  }
  return n;
}
"#;
    assert!(keeps_code_match_credit(
        source,
        r#"new HttpError("E_BAD")"#,
        r#"new HttpError("E_WORSE")"#,
    ));
}

#[test]
fn a_middle_class_does_not_need_parent_shadowing_when_it_is_not_a_builtin_name() {
    let source = r#"import { TypeError } from "./errors";
class Middle extends TypeError {}
export class HttpError extends Middle {
  code: string;
  constructor(code: string) {
    super();
    this.code = code;
  }
}
export async function load(n: number): Promise<number> {
  if (n < 0) {
    throw @@THROW@@;
  }
  return n;
}
"#;
    assert!(keeps_code_match_credit(
        source,
        r#"new HttpError("E_BAD")"#,
        r#"new HttpError("E_WORSE")"#,
    ));
}
