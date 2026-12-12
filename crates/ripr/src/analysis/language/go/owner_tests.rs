use super::super::{
    build_context::BuildLimit,
    owners::{Kind, Limit, SCHEMA},
    role::{GoFileRole, RoleLimit},
};
use super::owner_project::{self, Snapshot};
use crate::config::GoBuildContext;
use std::{collections::BTreeMap, path::Path};

fn scan(files: &[(&str, &str)], os: Option<&str>) -> Result<Snapshot, String> {
    let files = std::iter::once(("go.mod", "module example.org/app\n"))
        .chain(files.iter().copied())
        .map(|(path, source)| (path.to_owned(), source.as_bytes().to_vec()))
        .collect::<BTreeMap<_, _>>();
    let context = os.map(|os| GoBuildContext {
        goos: os.into(),
        goarch: "amd64".into(),
        tags: Default::default(),
    });
    owner_project::inspect_snapshot(&files, context.as_ref()).map_err(|e| format!("{e:?}"))
}

fn ids(snapshot: &Snapshot, path: &str) -> Result<Vec<String>, String> {
    let file = &snapshot.files[Path::new(path)];
    let Some(Ok(facts)) = &file.owners else {
        return Err(format!("{path}: {file:?}"));
    };
    Ok(facts.rows.iter().map(|row| row.id.to_string()).collect())
}

#[test]
fn generic_arity_and_receiver_base_are_identity_but_spelling_and_form_are_evidence()
-> Result<(), String> {
    let types = "package p\ntype Box[T,U any] struct{}\ntype Other struct{}\n";
    let original = "package p\r\n\tfunc (b *Box[T, U]) Éval() int { return 7 }\r\nfunc (Other) Éval() {}\nfunc choose[A,B any, C comparable](a A) A { return a }\n";
    let files = [("types.go", types), ("api.go", original)];
    let before = scan(&files, None)?;
    assert_eq!(before, scan(&files, None)?);
    assert_eq!(before.schema, SCHEMA);
    assert_eq!(
        ids(&before, "api.go")?,
        [
            "go:example.org/app::p::Box[#2].Éval",
            "go:example.org/app::p::Other.Éval",
            "go:example.org/app::p::choose[#3]"
        ]
    );
    let Some(Ok(facts)) = &before.files[Path::new("api.go")].owners else {
        return Err("api.go".into());
    };
    let method = &facts.rows[0];
    let Kind::Method {
        base,
        pointer: true,
        ..
    } = &method.kind
    else {
        return Err("missing pointer receiver".into());
    };
    assert_eq!(&original[base.clone()], "Box");
    assert_eq!(&original[method.name.clone()], "Éval");
    assert_eq!(
        &original[method.declaration.bytes.clone()],
        "func (b *Box[T, U]) Éval() int { return 7 }"
    );
    assert_eq!((method.declaration.line, method.declaration.column), (2, 2));
    assert_eq!(&original[method.body.bytes.clone()], "{ return 7 }");
    assert_eq!((method.body.line, method.body.column), (2, 34));
    assert!(method.exported);
    assert!(!facts.rows[2].exported);
    assert_eq!(
        facts.rows[2]
            .parameters
            .iter()
            .map(|span| &original[span.clone()])
            .collect::<Vec<_>>(),
        ["A", "B", "C"]
    );
    let renamed = original
        .replace("*Box[T, U]", "Box[X, Y]")
        .replace("A,B any", "A,Z any");
    let after = scan(&[("types.go", types), ("api.go", &renamed)], None)?;
    assert_eq!(ids(&before, "api.go")?, ids(&after, "api.go")?);
    assert_ne!(before.project_revision, after.project_revision);
    let Some(Ok(new)) = &after.files[Path::new("api.go")].owners else {
        return Err("changed api".into());
    };
    assert_ne!(facts.source_digest, new.source_digest);
    assert!(matches!(
        new.rows[0].kind,
        Kind::Method { pointer: false, .. }
    ));
    assert_eq!(
        new.rows[0]
            .parameters
            .iter()
            .map(|span| &renamed[span.clone()])
            .collect::<Vec<_>>(),
        ["X", "Y"]
    );
    let material = renamed.replace("A,Z any", "A any");
    let changed = scan(&[("types.go", types), ("api.go", &material)], None)?;
    assert_eq!(
        ids(&changed, "api.go")?[2],
        "go:example.org/app::p::choose[#2]"
    );
    Ok(())
}

#[test]
fn repeats_across_variants_and_files_discriminate_only_the_colliding_paths() -> Result<(), String> {
    let files = [
        (
            "one.go",
            "package p\nfunc init(){}\nfunc init(){}\nfunc Once(){}\n",
        ),
        ("two.go", "package p\nfunc init(){}\n"),
        (
            "calc_linux.go",
            "package p\nfunc Calc(){}\nfunc Local(){}\n",
        ),
        ("calc_windows.go", "package p\nfunc Calc(){}\n"),
        ("sub/a.go", "package p\nfunc Once(){}\n"),
        ("nested/go.mod", "module example.org/other\n"),
        ("nested/a.go", "package p\nfunc Once(){}\n"),
    ];
    let linux = scan(&files, Some("linux"))?;
    assert_eq!(
        ids(&linux, "one.go")?,
        [
            "go:example.org/app::p::init#1@one.go",
            "go:example.org/app::p::init#2",
            "go:example.org/app::p::Once"
        ]
    );
    assert_eq!(
        ids(&linux, "two.go")?,
        ["go:example.org/app::p::init#1@two.go"]
    );
    assert_eq!(
        ids(&linux, "sub/a.go")?,
        ["go:example.org/app/sub::p::Once"]
    );
    assert_eq!(
        ids(&linux, "nested/a.go")?,
        ["go:example.org/other::p::Once"]
    );
    assert_eq!(
        ids(&linux, "calc_linux.go")?,
        [
            "go:example.org/app::p::Calc@calc_linux.go",
            "go:example.org/app::p::Local"
        ]
    );
    let excluded = &linux.files[Path::new("calc_windows.go")];
    assert!(excluded.owners.is_none());
    assert_eq!(
        excluded.role.limitation,
        Some(RoleLimit::Build(BuildLimit::Excluded))
    );
    let windows = scan(&files, Some("windows"))?;
    assert_eq!(
        ids(&windows, "calc_windows.go")?,
        ["go:example.org/app::p::Calc@calc_windows.go"]
    );
    assert_ne!(linux.project_revision, windows.project_revision);
    let unresolved = scan(&files, None)?;
    assert!(
        unresolved.files[Path::new("calc_linux.go")]
            .owners
            .is_none()
    );
    let mut changed = files;
    changed[3].1 = "package p\nfunc Different(){}\n";
    let rerun = scan(&changed, Some("linux"))?;
    assert_ne!(linux.project_revision, rerun.project_revision);
    assert_eq!(
        ids(&rerun, "calc_linux.go")?[0],
        "go:example.org/app::p::Calc"
    );
    Ok(())
}

#[test]
fn no_owners_from_literals_promotions_test_or_generated_files_and_explicit_limits()
-> Result<(), String> {
    let source = r#"package p
// func Fake() {}
type I interface{ Run() }
type Widget struct{ I; F func() }
var s = "func False(){}"
func Bodyless()
func Live(){ never := func(){ Live() }; _ = never }
func (Widget) init() {}
"#;
    let snapshot = scan(
        &[
            ("p.go", source),
            (
                "g.go",
                "// Code generated by tool DO NOT EDIT.\npackage p\nfunc Live(){}\n",
            ),
            ("p_test.go", "package p\nfunc Live(){}\n"),
            ("ext_test.go", "package p_test\nfunc Live(){}\n"),
        ],
        None,
    )?;
    assert_eq!(
        ids(&snapshot, "p.go")?,
        [
            "go:example.org/app::p::Live",
            "go:example.org/app::p::Widget.init"
        ]
    );
    let Some(Ok(facts)) = &snapshot.files[Path::new("p.go")].owners else {
        return Err("p.go".into());
    };
    assert_eq!(
        facts
            .limits
            .iter()
            .map(|(why, span)| (*why, &source[span.clone()]))
            .collect::<Vec<_>>(),
        [
            (Limit::InterfaceMethod, "Run()"),
            (Limit::Bodyless, "func Bodyless()")
        ]
    );
    for (path, role) in [
        ("g.go", GoFileRole::Generated),
        ("p_test.go", GoFileRole::SamePackageTest),
        ("ext_test.go", GoFileRole::ExternalTest),
    ] {
        let file = &snapshot.files[Path::new(path)];
        assert_eq!(file.role.role, role);
        assert!(file.owners.is_none());
    }
    Ok(())
}

#[test]
fn damaged_declarations_do_not_delete_intact_siblings_or_authorize_the_file_for_binding()
-> Result<(), String> {
    let source = "package p\nfunc Head(){}\nfunc Broken(){ x := }\nfunc Tail(){}\n";
    let snapshot = scan(&[("bad.go", source)], None)?;
    assert_eq!(
        ids(&snapshot, "bad.go")?,
        ["go:example.org/app::p::Head", "go:example.org/app::p::Tail"]
    );
    let bad = &snapshot.files[Path::new("bad.go")];
    assert_eq!(bad.role.limitation, Some(RoleLimit::InvalidSyntax));
    let Some(Ok(facts)) = &bad.owners else {
        return Err("bad.go".into());
    };
    assert_eq!(
        facts
            .limits
            .iter()
            .map(|(why, span)| (*why, &source[span.clone()]))
            .collect::<Vec<_>>(),
        [(Limit::Damaged, "func Broken(){ x := }")]
    );
    let excluded = scan(
        &[
            ("bad_windows.go", source),
            ("bad_test.go", source),
            ("a.go", "package p\nfunc Head(){}\n"),
        ],
        Some("linux"),
    )?;
    assert!(excluded.files[Path::new("bad_windows.go")].owners.is_none());
    assert!(excluded.files[Path::new("bad_test.go")].owners.is_none());
    assert_eq!(ids(&excluded, "a.go")?, ["go:example.org/app::p::Head"]);
    Ok(())
}

#[cfg(unix)]
#[test]
fn relocation_keeps_the_same_portable_ids_and_revision() -> Result<(), Box<dyn std::error::Error>> {
    let inspect = || -> Result<Snapshot, Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        std::fs::write(root.path().join("go.mod"), "module example.org/app\n")?;
        for name in ["one.go", "two.go"] {
            std::fs::write(root.path().join(name), "package p\nfunc init(){}\n")?;
        }
        owner_project::inspect(root.path(), None).map_err(|e| format!("{e:?}").into())
    };
    let first = inspect()?;
    assert_eq!(
        ids(&first, "one.go")?,
        ["go:example.org/app::p::init#1@one.go"]
    );
    assert_eq!(first, inspect()?);
    Ok(())
}

#[test]
fn ambiguous_or_invalid_declarations_do_not_become_owners() -> Result<(), String> {
    let source = "package p\ntype T int\nfunc (T) Read(){}\nfunc (*T) Read(){}\nfunc (x **T) M(){}\nfunc (a,b T) N(){}\nfunc _(){}\nfunc init(n int){}\nfunc Keep(){}\n";
    let snapshot = scan(&[("a.go", source)], None)?;
    assert_eq!(ids(&snapshot, "a.go")?, ["go:example.org/app::p::Keep"]);
    let Some(Ok(facts)) = &snapshot.files[Path::new("a.go")].owners else {
        return Err("a.go".into());
    };
    assert_eq!(
        facts
            .limits
            .iter()
            .filter(|(why, _)| *why == Limit::Duplicate)
            .count(),
        2
    );
    assert_eq!(
        facts
            .limits
            .iter()
            .filter(|(why, _)| *why == Limit::UnsupportedDeclaration)
            .count(),
        4
    );
    let conflict = scan(
        &[
            ("p.go", "package p\nfunc Keep(){}\n"),
            ("other.go", "package q\nfunc Keep(){}\nfunc X(){n:=}\n"),
        ],
        None,
    )?;
    assert_eq!(ids(&conflict, "p.go")?, ["go:example.org/app::p::Keep"]);
    assert!(conflict.files[Path::new("other.go")].owners.is_none());
    Ok(())
}

#[test]
fn incomplete_variant_inventory_cannot_certify_unique_paths() -> Result<(), String> {
    use super::super::parser;
    let many = format!(
        "package p\n{}func Keep(){{}}\n",
        "func init(){}\n".repeat(parser::MAX_REGIONS)
    );
    let snapshot = scan(
        &[
            ("calc_linux.go", "package p\nfunc Keep(){}\n"),
            ("calc_windows.go", &many),
            ("sub/ok.go", "package p\nfunc Keep(){}\n"),
        ],
        Some("linux"),
    )?;
    assert!(matches!(
        &snapshot.files[Path::new("calc_linux.go")].owners,
        Some(Err(parser::Limit::Regions))
    ));
    assert!(
        snapshot.files[Path::new("calc_windows.go")]
            .owners
            .is_none()
    );
    assert_eq!(
        ids(&snapshot, "sub/ok.go")?,
        ["go:example.org/app/sub::p::Keep"]
    );
    assert_eq!(
        super::super::owners::collect("package p\n", "p".into(), || true),
        Err(parser::Limit::Cancelled)
    );
    Ok(())
}

#[test]
fn distinct_modules_can_share_one_portable_import_spelling() -> Result<(), String> {
    let snapshot = scan(
        &[
            ("lib/a.go", "package p\nfunc F(){}\nfunc Unique(){}\n"),
            ("other/go.mod", "module example.org/app/lib\n"),
            ("other/a.go", "package p\nfunc F(){}\n"),
        ],
        None,
    )?;
    assert_eq!(
        ids(&snapshot, "lib/a.go")?,
        [
            "go:example.org/app/lib::p::F@lib/a.go",
            "go:example.org/app/lib::p::Unique"
        ]
    );
    assert_eq!(
        ids(&snapshot, "other/a.go")?,
        ["go:example.org/app/lib::p::F@other/a.go"]
    );
    Ok(())
}
