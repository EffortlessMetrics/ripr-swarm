#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;

/// `raise TypeError(msg)` shows a local only when the statement on the line
/// before it, in the same block, sets that local to the text.
#[test]
fn a_local_gives_the_message_only_from_the_statement_before() {
    let read = |body: &str| {
        let source = format!("def area(w, flag, msg):\n{body}    return w\n");
        let raise_line = source
            .lines()
            .position(|line| line.contains("raise "))
            .map_or(0, |line| line + 1);
        message_line(Path::new("core.py"), &source, raise_line, "too low")
    };
    assert_eq!(read("    raise TypeError(\"too low\")\n"), Some(2));
    assert_eq!(
        read("    msg = \"too low\"\n    raise TypeError(msg)\n"),
        Some(2)
    );
    assert_eq!(
        read(
            "    msg = (\n        \"w is \"\n        \"too low\"\n    )\n    raise TypeError(msg)\n"
        ),
        Some(3)
    );
    assert_eq!(
        read("    msg = \"too low\"  # why\n\n    # now\n    raise TypeError(msg)\n"),
        Some(2)
    );
    for body in [
        // The assignment may not run, or something runs after it.
        "    if flag:\n        msg = \"too low\"\n    raise TypeError(msg)\n",
        "    if flag: msg = \"too low\"\n    raise TypeError(msg)\n",
        "    if flag:\n        msg = \"too low\"\n    else:\n        raise TypeError(msg)\n",
        "    msg = \"too low\"\n    msg += flag\n    raise TypeError(msg)\n",
        "    msg = \"too low\"\n    msg = flag\n    raise TypeError(msg)\n",
        "    msg = \"too low\"; msg = flag\n    raise TypeError(msg)\n",
        "    msg = \"too low\"\n    if flag: raise TypeError(msg)\n",
        "    msg = \"too low\"; w + flag\n    raise TypeError(msg)\n",
        // Another name, or a value that is not the text.
        "    other = \"too low\"\n    raise TypeError(msg)\n",
        "    msg = \"too low\".upper()\n    raise TypeError(msg)\n",
        "    raise TypeError(msg)  # too low\n",
    ] {
        assert_eq!(read(body), None, "{body}");
    }
}
