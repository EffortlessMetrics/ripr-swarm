use super::scope::{Enclosing, Kind, Limitation, Owner, ScopeFacts};
use super::{
    GoAdapter,
    imports::{ProjectFile, Target},
};
use std::ops::Range;

type Result = std::result::Result<(), String>;

fn facts(source: &str) -> std::result::Result<ScopeFacts<'_>, String> {
    ScopeFacts::collect(source, || false).map_err(|e| format!("{e:?}"))
}

fn token(source: &str, site: &str, name: &str) -> Range<usize> {
    let offsets: Vec<_> = source.match_indices(site).map(|(i, _)| i).collect();
    assert_eq!(offsets.len(), 1, "site {site:?}");
    let index = site.find(name);
    assert!(index.is_some(), "missing {name} in {site}");
    let start = offsets[0] + index.unwrap_or_default();
    start..start + name.len()
}

fn local(
    f: &ScopeFacts<'_>,
    source: &str,
    name: &str,
    use_site: &str,
    decl_site: &str,
    kind: Kind,
) {
    let expected = token(source, decl_site, name);
    let actual = f.owner_at(token(source, use_site, name), |_| Enclosing::Absent);
    assert!(
        matches!(&actual, Owner::Declared(b) if b.kind == kind && b.declaration == expected),
        "expected {kind:?} at {expected:?} for {use_site}, got {actual:?}"
    );
}

#[test]
fn nested_and_sibling_owners_restore_the_exact_import() -> Result {
    for (name, path) in [
        ("testing", "testing"),
        ("assert", "github.com/stretchr/testify/assert"),
        ("require", "github.com/stretchr/testify/require"),
        ("cmp", "github.com/google/go-cmp/cmp"),
        ("alias", "example.org/other"),
    ] {
        let source = format!(
            r#"package p
import {name} "{path}"
func outer() {{
    {name}.Before()
    {{
        {name} := {name}.Factory()
        {name}.First()
        {{ var {name} = {name}.Next(); {name}.Inner() }}
        {name}.Restored()
    }}
    {{ {name} := other(); {name}.Sibling() }}
    {name}.After()
}}
func otherFunc({name} Thing) {{ {name}.Parameter() }}
func untouched() {{ {name}.Outside() }}
"#
        );
        let f = facts(&source)?;
        let file = "p/owner.go";
        let project = ProjectFile {
            file,
            captured_source: &source,
            package: &1_u32,
            revision: "r1",
        };
        let imports = GoAdapter::imports(
            file,
            Some(project),
            &source,
            |written| {
                if written == "example.org/other" {
                    Target::Repository {
                        id: &2,
                        declared_name: "other",
                    }
                } else {
                    Target::External
                }
            },
            || false,
        )
        .map_err(|e| format!("{e:?}"))?;
        let lookup = f.import_lookup(file, "r1", &imports);
        let spec = format!("{name} \"{path}\"");
        let expected_span = token(&source, &spec, &spec);
        for method in ["Before", "Factory", "After", "Outside"] {
            let span = token(&source, &format!("{name}.{method}"), name);
            assert_eq!(
                f.owner_at(span, &lookup),
                Owner::Enclosing(Enclosing::Import {
                    path,
                    declaration: expected_span.clone()
                })
            );
        }
        let before = token(&source, &format!("{name}.Before"), name);
        for stale in [
            f.import_lookup("other.go", "r1", &imports),
            f.import_lookup(file, "r2", &imports),
        ] {
            assert_eq!(
                f.owner_at(before.clone(), stale),
                Owner::Limited(Limitation::EnclosingAuthority)
            );
        }
        let nested = token(&source, &format!("{name}.First"), name);
        let selected = f.owner_at(nested, &lookup);
        let exact = token(&source, &format!("{name} := {name}"), name);
        assert!(
            matches!(&selected, Owner::Declared(binding) if binding.declaration == exact),
            "expected inner declaration {exact:?}, got {selected:?}"
        );
        for (method, decl, kind) in [
            ("First", format!("{name} := {name}"), Kind::Short),
            ("Next", format!("{name} := {name}"), Kind::Short),
            ("Inner", format!("{name} = {name}"), Kind::Var),
            ("Restored", format!("{name} := {name}"), Kind::Short),
            ("Sibling", format!("{name} := other"), Kind::Short),
            ("Parameter", format!("{name} Thing"), Kind::Parameter),
        ] {
            local(&f, &source, name, &format!("{name}.{method}"), &decl, kind);
        }
    }
    Ok(())
}

#[test]
fn implicit_blocks_and_case_local_identity() -> Result {
    let s = r#"package p
func f(x any, c chan int) {
 if x,y := x,1; y>0 { use(x,1) } else { use(x,2) }
 for x := range xs { use(x,3) }; for x = range xs { use(x,4) }
 switch x := x.(type) { case int: use(x,5); default: use(x,6) }
 select { case x := <-c: use(x,7); default: use(x,8) }
 x, added := x,1; use(x,9); use(added,10)
}"#;
    let f = facts(s)?;
    for (i, decl, kind) in [
        (1, "x,y :=", Kind::Short),
        (2, "x,y :=", Kind::Short),
        (3, "x := range", Kind::Range),
        (4, "x any", Kind::Parameter),
        (5, "x := x.(type)", Kind::TypeSwitch),
        (6, "x := x.(type)", Kind::TypeSwitch),
        (7, "x := <-c", Kind::Receive),
        (8, "x any", Kind::Parameter),
        (9, "x any", Kind::Parameter),
    ] {
        local(&f, s, "x", &format!("x,{i})"), decl, kind);
    }
    local(&f, s, "x", "x, added :=", "x any", Kind::Parameter);
    local(&f, s, "added", "added,10", "added :=", Kind::Short);
    let resolve = |site| f.owner_at(token(s, site, "x"), |_| Enclosing::Absent);
    assert_ne!(resolve("x,5)"), resolve("x,6)"));
    Ok(())
}

#[test]
fn generic_receivers_function_literals_and_package_bindings() -> Result {
    let s = r#"package p
type Box[A any] struct { field A }
func (receiver *Box[T]) M(value T) (result T) {
 type Local struct { next *Local }
 thunk := func(value Local) { call(value,1); call(receiver,2) }
 call(value,3); call(result,4); call(thunk,5)
 fn := receiver.M; fn = other; call(fn,6)
 return
}
func generic[P any](p P) { var q P; use(q) }
func before() { call(K,7); call(V,8); call(before,9); call(Box[int]{},10) }
const K = 3
var V = 4
"#;
    let f = facts(s)?;
    for (name, use_site, decl, kind) in [
        ("A", "field A", "A any", Kind::TypeParameter),
        ("T", "value T", "T])", Kind::TypeParameter),
        ("Local", "*Local", "Local struct", Kind::Type),
        ("value", "value,1", "value Local", Kind::Parameter),
        ("receiver", "receiver,2", "receiver *Box", Kind::Receiver),
        ("value", "value,3", "value T", Kind::Parameter),
        ("result", "result,4", "result T", Kind::Result),
        ("thunk", "thunk,5", "thunk :=", Kind::Short),
        ("fn", "fn,6", "fn := receiver", Kind::Short),
        ("P", "q P", "P any", Kind::TypeParameter),
        ("K", "K,7", "K = 3", Kind::Const),
        ("V", "V,8", "V = 4", Kind::Var),
        ("before", "before,9", "before()", Kind::Function),
        ("Box", "Box[int]", "Box[A", Kind::Type),
    ] {
        local(&f, s, name, use_site, decl, kind);
    }
    assert_eq!(
        f.package_declarations()
            .map_err(|e| format!("{e:?}"))?
            .count(),
        5
    );
    Ok(())
}

#[test]
fn nonbindings_damage_conflicts_and_cache_identity() -> Result {
    let s = r#"package p
func damaged() { return x + }
func intact() {
    // panic is fine
    _ = "panic"; type S struct { panic int }; s.panic = 1
    panic: for { break panic }
    { panic := f; panic(1) }; panic(2); recover()
}
"#;
    let f = facts(s)?;
    local(&f, s, "panic", "panic(1)", "panic := f", Kind::Short);
    for site in ["panic(2)", "recover()"] {
        let name = site.split('(').next().unwrap_or_default();
        assert_eq!(
            f.owner_at(token(s, site, name), |_| Enclosing::Predeclared),
            Owner::Enclosing(Enclosing::Predeclared)
        );
    }
    for site in [
        "// panic",
        "\"panic\"",
        "panic int",
        "s.panic",
        "panic:",
        "break panic",
    ] {
        assert_eq!(
            f.owner_at(token(s, site, "panic"), |_| Enclosing::Predeclared),
            Owner::NotAUse
        );
    }
    assert_eq!(
        f.owner_at(token(s, "return x", "x"), |_| Enclosing::Absent),
        Owner::Limited(Limitation::DamagedSyntax)
    );
    assert_eq!(f, facts(s)?);
    assert_ne!(f.cache_key([0; 32]), f.cache_key([1; 32]));
    let changed = s.replace("panic := f", "other := f");
    let updated = facts(&changed)?;
    assert_ne!(updated.cache_key([0; 32]), f.cache_key([0; 32]));
    assert_eq!(
        updated.owner_at(token(&changed, "panic(1)", "panic"), |_| {
            Enclosing::Predeclared
        }),
        Owner::Enclosing(Enclosing::Predeclared)
    );
    Ok(())
}

#[test]
fn file_and_package_authority_is_checked_only_after_local_lookup() -> Result {
    let s = "package p\nvar X int\nfunc f() { use(X); use(Y); { Y := 0; use(Y,1) } }";
    let f = facts(s)?;
    let declared_elsewhere = Enclosing::OtherFile {
        path: "sibling.go",
        declaration: 24..25,
    };
    assert_eq!(
        f.owner_at(token(s, "use(Y)", "Y"), |_| declared_elsewhere.clone()),
        Owner::Enclosing(declared_elsewhere.clone())
    );
    assert_eq!(
        f.owner_at(token(s, "use(X)", "X"), |_| declared_elsewhere),
        Owner::Limited(Limitation::ConflictingDeclarations)
    );
    assert_eq!(
        f.owner_at(token(s, "use(Y)", "Y"), |_| Enclosing::Limited),
        Owner::Limited(Limitation::EnclosingAuthority)
    );
    let resolved = f.owner_at(token(s, "Y,1", "Y"), |_| Enclosing::Limited);
    assert!(
        matches!(resolved,Owner::Declared(binding) if binding.declaration == token(s,"Y :=","Y"))
    );
    Ok(())
}

#[test]
fn composite_keys_require_lexical_authority() -> Result {
    let s = "package p\nfunc f(key int) { _ = map[int]int{key:1}; _ = T{key:2}; _ = struct{key int}{key:3} }";
    let f = facts(s)?;
    local(&f, s, "key", "key:1", "f(key int)", Kind::Parameter);
    assert_eq!(
        f.owner_at(token(s, "key:2", "key"), |_| Enclosing::Absent),
        Owner::Limited(Limitation::CompositeKey)
    );
    assert_eq!(
        f.owner_at(token(s, "key:3", "key"), |_| Enclosing::Absent),
        Owner::NotAUse
    );
    Ok(())
}

#[test]
fn a_statement_snippet_cannot_declare_a_package_owner() -> Result {
    let s = "package p\nimpostor := 1\nfunc intact(param int) { use(impostor); use(param) }";
    let f = facts(s)?;
    assert!(matches!(
        f.package_declarations(),
        Err(Limitation::DamagedSyntax)
    ));
    assert_eq!(
        f.owner_at(token(s, "use(impostor)", "impostor"), |_| Enclosing::Absent),
        Owner::Limited(Limitation::DamagedSyntax)
    );
    local(&f, s, "param", "use(param)", "param int", Kind::Parameter);
    Ok(())
}

#[test]
fn unresolved_import_registration_cannot_leak_across_a_local_shadow() -> Result {
    let source = r#"package p
import tt "testing"
import "other.test/unknown/v2"
func f() { { tt := local(); tt.Inner() }; tt.After() }
"#;
    let f = facts(source)?;
    let file = "p/owner.go";
    let project = ProjectFile {
        file,
        captured_source: source,
        package: &1_u32,
        revision: "r1",
    };
    let imports = GoAdapter::imports(file, Some(project), source, |_| Target::External, || false)
        .map_err(|e| format!("{e:?}"))?;
    let lookup = f.import_lookup(file, "r1", &imports);
    let expected = token(source, "tt :=", "tt");
    assert!(
        matches!(f.owner_at(token(source,"tt.Inner","tt"),&lookup),Owner::Declared(b) if b.declaration == expected)
    );
    assert_eq!(
        f.owner_at(token(source, "tt.After", "tt"), lookup),
        Owner::Limited(Limitation::EnclosingAuthority)
    );
    Ok(())
}
