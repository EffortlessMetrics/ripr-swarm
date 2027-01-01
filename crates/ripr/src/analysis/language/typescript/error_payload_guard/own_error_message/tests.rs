use super::*;

/// The messages for `throw new Gone('LOW')` changed to `throw new Gone('low')`.
fn low(files: &[(&str, &str)]) -> Option<(String, String)> {
    messages(files, "throw new Gone('LOW');", "throw new Gone('low')")
}

fn messages(files: &[(&str, &str)], old: &str, new: &str) -> Option<(String, String)> {
    let files: BTreeMap<String, String> = files
        .iter()
        .map(|(path, text)| ((*path).to_string(), (*text).to_string()))
        .collect();
    own_error_messages(Path::new("src/f.ts"), old, new, &|path| {
        files.get(path.to_string_lossy().as_ref()).cloned()
    })
}

fn pair(old: &str, new: &str) -> Option<(String, String)> {
    Some((old.to_string(), new.to_string()))
}

#[test]
fn a_class_that_hands_its_argument_on_gives_it_as_the_message() {
    for class in [
        "class Gone extends Error {}",
        "export class Gone extends TypeError {}",
        "export default class Gone extends Error { name = 'Gone' }",
        "class Gone extends Error { constructor(message: string) { super(message); this.name = 'Gone' } }",
        "class Gone extends Error { constructor(message?: string, readonly status = 410) { super(message); Object.setPrototypeOf(this, new.target.prototype); Error.captureStackTrace?.(this, Gone); } }",
        "class Gone extends Error { constructor(m: string) { super(m); if (Error.captureStackTrace) { Error.captureStackTrace(this, Gone); } } }",
        "class Gone extends Error { constructor(public message: string) { super(); } }",
        "class Gone extends Error { constructor(m: string) { super(); this.message = m; } }",
        "class Gone extends Error { constructor(m: string, options?: ErrorOptions) { super(m, options); } }",
        "class Base extends Error { constructor(code: string, m: string) { super(m); } }\nclass Gone extends Base { constructor(m: string) { super('gone', m); } }",
    ] {
        assert_eq!(low(&[("src/f.ts", class)]), pair("LOW", "low"), "{class}");
    }
    let prefixed =
        "class Gone extends Error { constructor(id: string) { super(`no ${id}` + '!'); } }";
    assert_eq!(low(&[("src/f.ts", prefixed)]), pair("no LOW!", "no low!"));
}

#[test]
fn a_class_that_hides_its_argument_gives_one_message() {
    for (class, message) in [
        (
            "class Gone extends Error { constructor(id: string) { super('too low'); } }",
            "too low",
        ),
        (
            "class Gone extends Error { constructor(id: string, m = 'low') { super(m); } }",
            "low",
        ),
        (
            "class Gone extends Error { constructor(id: string, m?: string) { super(m ?? 'low'); } }",
            "low",
        ),
        ("class Gone extends Error { message = 'low' }", "low"),
        ("class Gone extends Error { ['message'] = 'low' }", "low"),
        (
            "class Gone extends Error { constructor(m: string) { super(m); this.message = 'low'; } }",
            "low",
        ),
        (
            "class Base extends Error { constructor(id: string) { super('low'); } }\nclass Gone extends Base {}",
            "low",
        ),
        (
            "class Gone extends Error { constructor(id: string) { super(` ${id.toLowerCase()} `.trim()); } }",
            "low",
        ),
        (
            "class Gone extends Error { constructor(readonly id: string) { super(); } }",
            "",
        ),
    ] {
        assert_eq!(
            low(&[("src/f.ts", class)]),
            pair(message, message),
            "{class}"
        );
    }
}

#[test]
fn the_changed_argument_is_followed_by_its_position() {
    let class = "class Gone extends Error { constructor(readonly status: number, m: string) { super(m); } }";
    assert_eq!(
        messages(
            &[("src/f.ts", class)],
            "throw new Gone(404, 'LOW')",
            "throw new Gone(404, 'low')"
        ),
        pair("LOW", "low")
    );
    assert_eq!(
        messages(
            &[("src/f.ts", class)],
            "throw new Gone(404, 'low')",
            "throw new Gone(410, 'low')"
        ),
        pair("low", "low")
    );
}

#[test]
fn a_class_is_followed_through_relative_imports() {
    let class = "export class Gone extends Error {}";
    for files in [
        vec![
            ("src/f.ts", "import { Gone } from './errors'"),
            ("src/errors.ts", class),
        ],
        vec![
            ("src/f.ts", "import { Gone } from './errors.js'"),
            ("src/errors.ts", class),
        ],
        vec![
            ("src/f.ts", "import { Lost as Gone } from '../lib'"),
            ("lib/index.ts", "export { Gone as Lost } from './gone'"),
            ("lib/gone.ts", class),
        ],
        vec![
            ("src/f.ts", "import Gone from './errors'"),
            (
                "src/errors.ts",
                "class Gone extends Error {}\nexport default Gone",
            ),
        ],
        vec![
            (
                "src/f.ts",
                "import { Base } from './base'\nclass Gone extends Base {}",
            ),
            (
                "src/base.ts",
                "class Root extends Error {}\nexport { Root as Base }",
            ),
        ],
    ] {
        assert_eq!(low(&files), pair("LOW", "low"), "{files:?}");
    }
    for files in [
        vec![
            ("src/f.ts", "import { Gone } from 'errors'"),
            ("src/errors.ts", class),
        ],
        vec![("src/f.ts", "import { Gone } from './errors'")],
        vec![
            ("src/f.ts", "import { Gone } from './errors'"),
            ("src/errors.ts", "export * from './gone'"),
            ("src/gone.ts", class),
        ],
        vec![
            ("src/f.ts", "import { Gone } from './errors'"),
            (
                "src/errors.ts",
                "import { Gone } from './f'\nexport { Gone }",
            ),
        ],
    ] {
        assert_eq!(low(&files), None, "{files:?}");
    }
}

#[test]
fn a_class_that_cannot_be_followed_gives_nothing() {
    for class in [
        "class Gone extends Error { constructor(id: string) { super(id.slice(1)); } }",
        "class Gone extends Error { get message() { return 'low' } }",
        "class Gone extends Error { message: string }",
        "class Gone extends Error { [KEY] = 'low' }",
        "class Gone extends Error { constructor(m: string) { check(m); super(m); } }",
        "class Gone extends Error { constructor(m: string) { super(m, { cause: read() }); } }",
        "class Gone extends Error { constructor(m: string) { super(m); this.message += '!'; } }",
        "class Gone extends Error { constructor(m: string) { super(m); if (m) { this.message = 'x'; } } }",
        "class Gone extends Error { constructor(...parts: string[]) { super(parts[0]); } }",
        "class Gone extends Error { constructor({ m }: { m: string }) { super(m); } }",
        "class Gone extends mixin(Error) {}",
        "class Gone {}",
        "@log class Gone extends Error {}",
        "class Error {}\nclass Gone extends Error {}",
        "class Gone extends Error {}\nGone.prototype.message = 'low'",
        "class Gone extends Error {}\nObject.defineProperty(Gone.prototype, 'message', { value: 'low' })",
        "class Gone extends Error {}\nfunction f(Gone: any) {}",
        "function make() { class Gone extends Error {} }",
        "const Gone = class extends Error {}",
        "class Gone extends Gone {}",
    ] {
        assert_eq!(low(&[("src/f.ts", class)]), None, "{class}");
    }
    let class = [(
        "src/f.ts",
        "class Gone extends Error {}\nclass Lost extends Error {}",
    )];
    for (old, new) in [
        ("throw new Gone('LOW')", "throw new Lost('low')"),
        ("throw new Gone('LOW')", "throw new Gone(low)"),
        ("throw new Gone(...low)", "throw new Gone('low')"),
        ("throw Gone('LOW')", "throw Gone('low')"),
        ("throw new Error('LOW')", "throw new Error('low')"),
    ] {
        assert_eq!(messages(&class, old, new), None, "{old} -> {new}");
    }
}
