use super::*;

/// Lines that start with `+` are new, and lines that start with `~` are old
/// lines that git reports as added because they were indented; returns the
/// inert ones, trimmed.
fn inert(file: &str, marked: &str) -> Vec<String> {
    let mut source = String::new();
    let mut new_lines = BTreeSet::new();
    let mut old_code = BTreeSet::new();
    for (index, line) in marked.lines().enumerate() {
        let text = line.strip_prefix(['+', '~']).unwrap_or(line);
        if text.len() != line.len() {
            new_lines.insert(index + 1);
        }
        if !line.starts_with('+') && text.contains(char::is_alphanumeric) {
            old_code.insert(index + 1);
        }
        source.push_str(text);
        source.push('\n');
    }
    let lines: Vec<&str> = source.lines().collect();
    inert_new_lines(Path::new(file), &source, new_lines, old_code, false)
        .into_iter()
        .filter_map(|line| lines.get(line - 1))
        .map(|line| line.trim().to_string())
        .collect()
}

#[test]
fn static_markup_inside_a_new_element_is_inert() {
    let marked = r#"export function Unreachable({ onRetry, host }) {
+  return (
+    <View className="flex-1">
+      <Text className="title">
+        Can't reach the server
+      </Text>{" "}
+      <Text>{host}</Text>
+      <Button
+        variant="accent"
+        disabled
+        onPress={onRetry}
+      >
+        Try Again
+      </Button>
+      {host && (
+        <Hint>
+          Check the address
+        </Hint>
+      )}
+    </View>
+  );
}
"#;
    assert_eq!(
        inert("a.tsx", marked),
        [
            "return (",
            "<Text className=\"title\">",
            "Can't reach the server",
            "</Text>{\" \"}",
            "<Button",
            "variant=\"accent\"",
            "disabled",
            ">",
            "Try Again",
            "</Button>",
            "Check the address",
            "</Hint>",
            ")}",
            "</View>",
            ");",
        ]
    );
}

#[test]
fn markup_added_to_an_old_element_keeps_its_finding() {
    let marked = r#"export function Panel() {
  return (
    <Container
+      wide
    >
+      <Block label="latency" />
+      Loading
    </Container>
  );
}
"#;
    assert_eq!(inert("a.jsx", marked), Vec::<String>::new());
}

#[test]
fn types_are_inert_and_values_are_not() {
    let marked = r#"export function start(reply) {
+  const seen = new Map<
+    string,
+    { name: string }
+  >();
+  const result = reply.result as
+    | { error?: unknown }
+    | undefined;
+  const kind =
+    reply.kind;
+  return !result?.error && seen.size === 0 && kind;
}
"#;
    assert_eq!(
        inert("a.ts", marked),
        [
            "string,",
            "{ name: string }",
            ">();",
            "| { error?: unknown }",
            "| undefined;",
            "const kind =",
        ]
    );
}

/// Its type member is erased; the parameter itself keeps its finding.
#[test]
fn an_added_parameter_keeps_its_finding() {
    let marked = r#"async function createQuery({
  name,
+  budget,
}: {
  name: string;
+  budget?: string;
}) {
+  if (budget !== undefined) return 'wrong';
  return name;
}
function send(
  name: string,
+  budget?: string,
) {
+  return [name, budget];
}
"#;
    assert_eq!(inert("a.ts", marked), ["budget?: string;"]);
}

#[test]
fn an_opening_line_before_old_code_keeps_its_finding() {
    for marked in [
        "function f(a) {\n  if (a) {\n    one();\n+  } else {\n    two();\n  }\n}\n",
        "const f = wrap(\n+  () => {\n  one();\n+  }\n);\n",
    ] {
        let found = inert("a.ts", marked);
        assert!(
            !found
                .iter()
                .any(|line| line.contains("else") || line.contains("=>")),
            "{marked}: {found:?}"
        );
    }
}

#[test]
fn decorators_and_unreadable_files_keep_every_finding() {
    let source = "@A()\nclass B {\n  m(\n    a: string,\n  ) {}\n}\n";
    let lines = BTreeSet::from([4]);
    assert!(
        inert_new_lines(
            Path::new("a.ts"),
            source,
            lines.clone(),
            BTreeSet::new(),
            true
        )
        .is_empty()
    );
    assert!(
        inert_new_lines(
            Path::new("a.ts"),
            "function (",
            lines,
            BTreeSet::new(),
            false
        )
        .is_empty()
    );
}

/// #21378 review: the opening line is the only sign that old code moved.
#[test]
fn an_opening_line_around_old_code_keeps_its_finding() {
    let moved = r#"export function run(a) {
  if (a) {
    one();
+  } else {
+    // otherwise
    two();
+  }
}
"#;
    assert_eq!(inert("a.ts", moved), ["// otherwise", "}"]);
    for gap in ["", ";", "type Seen = string;", "/* later */"] {
        let moved = format!(
            "export function run(a) {{\n  if (a) {{\n    one();\n+  }} else {{\n+    {gap}\n    two();\n+  }}\n}}\n"
        );
        assert!(
            !inert("a.ts", &moved).contains(&"} else {".to_string()),
            "{moved}"
        );
    }
    for opening in ["return (", "const total =", "if ("] {
        let close = if opening == "if (" { ") {}" } else { "" };
        let end = if opening == "return (" { ");" } else { ";" };
        let end = if close.is_empty() { end } else { close };
        let moved = format!(
            "export function run(a) {{\n+  {opening}\n+    // why\n    a + 1\n+  {end}\n}}\n"
        );
        assert!(
            !inert("a.ts", &moved).contains(&opening.to_string()),
            "{moved}"
        );
    }
    let callback = r#"export function run(a) {
+  wrap(
+    () => {
      a();
+    },
+  );
}
"#;
    assert_eq!(inert("a.ts", callback), ["},", ");"]);
}

#[test]
fn an_opening_line_before_new_code_past_a_comment_is_inert() {
    let marked = r#"export function run(a) {
  if (a) {
    one();
+  } else {
+    // otherwise
+
+    two();
+  }
}
"#;
    assert_eq!(inert("a.ts", marked), ["} else {", "// otherwise", "", "}"]);
}

#[test]
fn an_empty_value_is_not_an_opening_line() {
    for value in ["() => [],", "() => ({}),", "() => {},", "[],", "{},"] {
        let marked = format!("export const value = make(\n  first,\n+  {value}\n+  second,\n);\n");
        assert_eq!(inert("a.ts", &marked), Vec::<String>::new(), "{value}");
    }
}

/// The line that closes a wrapped signature is only punctuation, but it stays
/// when a default value spans lines, as the other lines of that signature do.
#[test]
fn a_wrapped_default_value_keeps_the_closing_line_of_the_signature() {
    let wrapped = "+export function f(\n+  a: number,\n+  b = [\n+    1,\n+  ],\n+): number {\n+  return a + b[0];\n+}\n";
    assert_eq!(inert("a.ts", wrapped), ["],", "}"]);
    let arrow =
        "+export const f = (\n+  b = [\n+    1,\n+  ],\n+): number => {\n+  return b[0];\n+};\n";
    assert!(!inert("a.ts", arrow).contains(&"): number => {".to_string()));
    let one_line =
        "+export function f(\n+  a: number,\n+  b = 1,\n+): number {\n+  return a + b;\n+}\n";
    assert_eq!(inert("a.ts", one_line), ["): number {", "}"]);
}

/// #21326: git reports a line that was only indented as added, so its text
/// shows that the block around it is the change.
#[test]
fn an_opening_line_around_an_indented_line_keeps_its_finding() {
    let marked = r#"export function run(a) {
  if (a) {
    first();
+  } else {
~    second();
+  }
}
"#;
    assert_eq!(inert("a.ts", marked), ["}"]);
    assert_eq!(
        inert("a.ts", &marked.replace('~', "+")),
        ["} else {", "}"],
        "control, a new body answers for itself"
    );
    // The old line may stand anywhere in the block.
    let later = marked.replace("+  } else {\n", "+  } else {\n+    trace();\n");
    assert_eq!(inert("a.ts", &later), ["}"]);
}
