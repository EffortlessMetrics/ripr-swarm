#![cfg(not(ripr_lib_test_skip = "analysis::go_list"))]
use super::*;
use std::io::Cursor;

const LIMITS: Limits = Limits {
    bytes: 4096,
    packages: 4,
    depth: 8,
    string_bytes: 128,
};

struct Chunks<'a> {
    data: Cursor<&'a [u8]>,
    size: usize,
}

impl Read for Chunks<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let size = self.size.min(buf.len());
        self.data.read(&mut buf[..size])
    }
}

#[test]
fn consecutive_package_test_and_error_rows_survive_chunk_boundaries() -> Result<(), ParseError> {
    let json = br#"{"ImportPath":"local/p","Name":"p","Module":{"Path":"local","Dir":"/tmp/p","GoMod":"/tmp/p/go.mod","Main":true},"GoFiles":["p.go"],"XTestGoFiles":["ext_test.go"]}
{"ImportPath":"local/p_test [local/p.test]","Name":"p_test","ForTest":"local/p","TestGoFiles":["p_test.go"]}{"ImportPath":"local/p.test","Name":"main"}
{"ImportPath":"missing","Incomplete":true,"Error":{"Err":"quoted \"brace}\" and backslash \\","ImportStack":null},"DepsErrors":[{"Err":"offline","ImportStack":["local/p"]}]}"#;
    for size in [1, 3, 31, json.len()] {
        let rows = parse(
            Chunks {
                data: Cursor::new(json),
                size,
            },
            LIMITS,
        )?;
        assert_eq!(rows.len(), 4);
        assert_eq!(
            rows[0].module.as_ref().map(|m| m.path.as_str()),
            Some("local")
        );
        assert_eq!(rows[0].x_test_go_files, ["ext_test.go"]);
        assert_eq!(rows[1].for_test.as_deref(), Some("local/p"));
        assert_eq!(rows[2].name.as_deref(), Some("main"));
        assert!(rows[3].incomplete);
        assert_eq!(
            rows[3].error.as_ref().map(|e| e.err.as_str()),
            Some("quoted \"brace}\" and backslash \\")
        );
        assert_eq!(rows[3].deps_errors[0].err, "offline");
    }
    Ok(())
}

#[test]
fn applies_exact_limits_to_total_wire_bytes_packages_and_skipped_fields() {
    let input = br#" {"ImportPath":"p","unused":[["01234567890"]]} "#;
    let exact = Limits {
        bytes: input.len(),
        packages: 1,
        depth: 3,
        string_bytes: 11,
    };
    assert_eq!(
        parse(&input[..], exact).map(|rows| rows.len()).ok(),
        Some(1)
    );
    for limits in [
        Limits {
            bytes: exact.bytes - 1,
            ..exact
        },
        Limits {
            packages: 0,
            ..exact
        },
        Limits { depth: 2, ..exact },
        Limits {
            string_bytes: 10,
            ..exact
        },
    ] {
        assert!(matches!(
            parse(&input[..], limits),
            Err(ParseError::OutputTooLarge)
        ));
    }
    let two = [input.as_slice(), input.as_slice()].concat();
    assert!(matches!(
        parse(
            two.as_slice(),
            Limits {
                packages: 1,
                ..LIMITS
            }
        ),
        Err(ParseError::OutputTooLarge)
    ));
}

#[test]
fn malformed_or_truncated_tail_never_returns_a_successful_prefix() {
    let good = br#"{"ImportPath":"p"}"#;
    for tail in [
        &b"{"[..],
        b"[]",
        b"42",
        b"null",
        br#"{"Name":"p"}"#,
        br#"{"ImportPath":""}"#,
        br#"{"ImportPath":"q","Error":{"Err":3}}"#,
        br#"{"ImportPath":"q","Error":["diag",null,null]}"#,
        br#"{"ImportPath":"q","DepsErrors":[["diag",null,null]]}"#,
        br#"{"ImportPath":"q","Module":["path","dir","file",true,null]}"#,
        br#"{"ImportPath":"q","u":[}}"#,
        b"{\"ImportPath\":\"q\",\"u\":\"\xff\"}",
    ] {
        let input = [good.as_slice(), tail].concat();
        assert!(
            matches!(
                parse(input.as_slice(), LIMITS),
                Err(ParseError::MalformedOutput)
            ),
            "{tail:?}"
        );
    }
    assert!(matches!(
        parse(&b" \t\n"[..], LIMITS),
        Err(ParseError::MalformedOutput)
    ));
}

#[test]
fn stops_reading_after_a_bound_and_distinguishes_pipe_failure() {
    let mut source = Cursor::new([b' '; 100]);
    let result = parse(
        &mut source,
        Limits {
            bytes: 12,
            ..LIMITS
        },
    );
    assert!(matches!(result, Err(ParseError::OutputTooLarge)));
    assert_eq!(source.position(), 13);

    struct BrokenPipe;
    impl Read for BrokenPipe {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }
    let input = Cursor::new(br#"{"ImportPath":"p"}"#).chain(BrokenPipe);
    assert!(
        matches!(parse(input, LIMITS), Err(ParseError::Read(err)) if err.kind() == io::ErrorKind::BrokenPipe)
    );
}
