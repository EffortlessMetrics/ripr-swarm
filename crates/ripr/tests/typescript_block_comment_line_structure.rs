//! #18312: a multi-line block comment (JSDoc or license header) keeps the
//! module's line structure, so it cannot demote an `exposed` finding that
//! the same module without the comment earns.

#![cfg(feature = "lang-typescript")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, ExposureClass};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-ts-block-comment-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(path.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(path.join("test")).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One whole-file hunk whose only change is `old_line` -> `new_line`.
fn diff_for(file: &str, old: &str, new: &str) -> String {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut body = String::new();
    for (before, after) in old_lines.iter().zip(&new_lines) {
        if before == after {
            body.push_str(&format!(" {before}\n"));
        } else {
            body.push_str(&format!("-{before}\n+{after}\n"));
        }
    }
    let count = old_lines.len();
    format!(
        "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -1,{count} +1,{count} @@\n{body}"
    )
}

fn classes(
    file: &str,
    old_source: &str,
    new_source: &str,
    test_file: &str,
    test: &str,
) -> Result<Vec<ExposureClass>, String> {
    let scratch = Scratch::create()?;
    let diff = diff_for(file, old_source, new_source);
    for (path, contents) in [
        ("ripr.toml", "[languages]\nenabled = ['typescript']\n"),
        (file, new_source),
        (test_file, test),
        ("change.diff", diff.as_str()),
    ] {
        std::fs::write(scratch.0.join(path), contents).map_err(|error| error.to_string())?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            ..CheckInput::default()
        },
        &config,
    )?;
    Ok(report
        .findings
        .iter()
        .map(|finding| finding.class.clone())
        .collect())
}

const ERRORS_OLD: &str = "export class NotFound extends Error {}\nexport class Forbidden extends Error {}\n\nexport function errorFor(status: number): Error {\n  if (status === 404) {\n    return new NotFound(\"missing\");\n  }\n  return new Forbidden(\"denied\");\n}\n";
const ERRORS_TEST: &str = "import { errorFor, Forbidden, NotFound } from \"../src/errors\";\n\ntest(\"status codes map to error classes\", () => {\n  expect(errorFor(404)).toBeInstanceOf(NotFound);\n  expect(errorFor(403)).toBeInstanceOf(Forbidden);\n});\n";
const MAIL_OLD: &str = "export const mailer = {\n  send(message: string): string {\n    return message;\n  },\n};\n\nexport function announceMail(id: number): void {\n  mailer.send(\"order \" + id);\n}\n";
const MAIL_TEST: &str = "import { announceMail, mailer } from \"../src/mail\";\n\ntest(\"announceMail\", () => {\n  const send = jest.spyOn(mailer, \"send\");\n  announceMail(7);\n  expect(send).toHaveBeenCalledWith(\"order 7\");\n});\n";

/// Comment shapes that span lines, in LF and CRLF, at the top and mid-file.
const HEADERS: [&str; 4] = [
    "/**\n * x\n */\n\n",
    "/* a\n   b */\n/* c\n   d\n   e */\n",
    "/**\r\n * x\r\n */\r\n\r\n",
    "// license\n/*\n * Copyright\n * Licensed\n */\n",
];

fn with_header(header: &str, source: &str) -> String {
    format!("{header}{source}")
}

#[test]
fn instanceof_credit_survives_a_multi_line_block_comment() -> Result<(), String> {
    let old = ERRORS_OLD;
    let new = old.replace("status === 404", "404 === status");
    let plain = classes(
        "src/errors.ts",
        old,
        &new,
        "test/errors.test.ts",
        ERRORS_TEST,
    )?;
    assert_eq!(plain, vec![ExposureClass::Exposed], "plain control");
    for header in HEADERS {
        let got = classes(
            "src/errors.ts",
            &with_header(header, old),
            &with_header(header, &new),
            "test/errors.test.ts",
            ERRORS_TEST,
        )?;
        assert_eq!(got, plain, "header {header:?}");
    }
    Ok(())
}

#[test]
fn spy_owner_credit_survives_a_multi_line_block_comment() -> Result<(), String> {
    let old = MAIL_OLD;
    let new = old.replace("\"order \" + id", "\"order #\" + id");
    let plain = classes("src/mail.ts", old, &new, "test/mail.test.ts", MAIL_TEST)?;
    assert_eq!(plain, vec![ExposureClass::Exposed], "plain control");
    for header in HEADERS {
        let got = classes(
            "src/mail.ts",
            &with_header(header, old),
            &with_header(header, &new),
            "test/mail.test.ts",
            MAIL_TEST,
        )?;
        assert_eq!(got, plain, "header {header:?}");
    }
    Ok(())
}

#[test]
fn a_comment_inside_the_owner_keeps_the_same_class() -> Result<(), String> {
    let old = MAIL_OLD.replace(
        "mailer.send(\"order \" + id);",
        "/*\n   note\n*/\n  mailer.send(\"order \" + id);",
    );
    let new = old.replace("\"order \" + id", "\"order #\" + id");
    let got = classes("src/mail.ts", &old, &new, "test/mail.test.ts", MAIL_TEST)?;
    assert_eq!(got, vec![ExposureClass::Exposed]);
    Ok(())
}

#[test]
fn instanceof_credit_survives_a_line_comment_in_a_crlf_module() -> Result<(), String> {
    let crlf = |text: &str| format!("// hi\n{text}").replace('\n', "\r\n");
    let new = ERRORS_OLD.replace("status === 404", "404 === status");
    let got = classes(
        "src/errors.ts",
        &crlf(ERRORS_OLD),
        &crlf(&new),
        "test/errors.test.ts",
        ERRORS_TEST,
    )?;
    assert_eq!(got, vec![ExposureClass::Exposed]);
    Ok(())
}
