use super::declarations::subtests::{Registration, SelectorLimit, Tree, TreeLimit};
use super::{FileResult, discover};

fn facts(body: &str) -> Result<(String, Tree), String> {
    let source = format!(
        "package p\nimport tt \"testing\"\ntype fake struct{{}}\nfunc(fake) Run(string,func(*tt.T)){{}}\nfunc TestRoot(t *tt.T){{\n{body}\n}}\n"
    );
    let FileResult::Discovered(mut found) = discover("policy_test.go", &source)? else {
        return Err("missing declarations".into());
    };
    let owner = found.rows.first().ok_or("missing test declaration")?;
    let tree = found
        .subtests
        .remove(&owner.declaration.start)
        .ok_or("no subtest facts")?;
    Ok((source, tree))
}

fn registrations(body: &str) -> Result<(String, Vec<Registration>), String> {
    let (source, Tree::Registered(rows)) = facts(body)? else {
        return Err("limited tree".into());
    };
    Ok((source, rows))
}

#[test]
fn exact_nested_occurrences_bind_receiver_spans_and_keep_regex_as_data() -> Result<(), String> {
    let (source, rows) = registrations(
        r#"
 t.Run("outer case",func(child *tt.T) {
    child.Run(`x.[a]+`,func(*tt.T){})
    { child:=fake{}; child.Run("shadow",func(*tt.T){}) }
 })
 {t:=fake{}; t.Run("impostor",func(*tt.T){})}
 t.Run("after",func(*tt.T){})
 "#,
    )?;
    assert_eq!(rows.len(), 3);
    for (r, (name, component, parent, parameter)) in rows.iter().zip([
        ("\"outer case\"", "outer_case", None, "t"),
        ("`x.[a]+`", "x.[a]+", Some(0), "child"),
        ("\"after\"", "after", None, "t"),
    ]) {
        assert!(r.literal);
        assert_eq!(r.component.as_deref(), Ok(component));
        assert_eq!(r.parent, parent);
        assert_eq!(r.retrieval_parent, parent);
        assert_eq!(&source[r.receiver.clone()], parameter);
        assert_eq!(&source[r.name.clone()], name);
        assert!(source[r.callback.clone()].starts_with("func("));
        assert!(source[r.call.clone()].starts_with(&format!("{parameter}.Run(")));
    }
    assert!(rows[0].callback.contains(&rows[1].call.start));
    Ok(())
}

#[test]
fn computed_and_ambiguous_names_retain_occurrences_and_nearest_parent() -> Result<(), String> {
    let (source, rows) = registrations(
        r#"
 t.Run("scope",func(s *tt.T) {
    s.Run("a b",func(*tt.T){})
    s.Run("a_b",func(*tt.T){})
    s.Run("a\tb",func(*tt.T){})
    s.Run("a#01",func(*tt.T){})
    s.Run("",func(*tt.T){})
    s.Run("x/y",func(*tt.T){})
    s.Run(getName(),func(u *tt.T){u.Run("below",func(*tt.T){})})
    s.Run("unproven",func(*tt.T){})
    s.Run("\x01",func(*tt.T){})
 })
 "#,
    )?;
    assert_eq!(rows.len(), 11);
    assert_eq!(rows[0].component, Ok("scope".into()));
    for (row, limit) in rows[1..].iter().zip([
        SelectorLimit::Duplicate,
        SelectorLimit::Duplicate,
        SelectorLimit::Duplicate,
        SelectorLimit::NumberedSuffix,
        SelectorLimit::Empty,
        SelectorLimit::Slash,
        SelectorLimit::Computed,
        SelectorLimit::Parent,
        SelectorLimit::UnknownSibling,
        SelectorLimit::UnsupportedLiteral,
    ]) {
        assert_eq!(row.component, Err(limit));
        assert_eq!(row.retrieval_parent, Some(0));
    }
    assert_eq!(rows[8].parent, Some(7));
    assert!(!rows[7].literal);
    assert_eq!(&source[rows[7].name.clone()], "getName()");
    assert_ne!(rows[1].call, rows[2].call);
    Ok(())
}

#[test]
fn alien_callbacks_and_captured_or_repeated_receivers_do_not_donate_identity() -> Result<(), String>
{
    let (_, rows) = registrations(
        r#"
 t.Run("bad callback",func(i int){})
 t.Run("parent",func(s *tt.T) {
    t.Run("outer registration",func(*tt.T){})
    for i:=0;i<2;i++ {s.Run("loop",func(*tt.T){})}
 })
 f:=func(){t.Run("in unowned closure",func(*tt.T){})}; _=f
 "#,
    )?;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].component, Err(SelectorLimit::UnknownSibling));
    assert_eq!(rows[1].parent, None);
    assert_eq!(rows[1].component, Err(SelectorLimit::UnknownSibling));
    assert_eq!(rows[2].component, Err(SelectorLimit::MayRepeat));
    assert_eq!(rows[2].retrieval_parent, None);
    Ok(())
}

#[test]
fn changed_receivers_and_over_budget_trees_are_explicit() -> Result<(), String> {
    for changed in [
        "t = other",
        "take(&t)",
        "*t = *other",
        "t, fresh := other, 1; _ = fresh",
    ] {
        let (_, tree) = facts(&format!("{changed}\nt.Run(\"x\",func(*tt.T){{}})"))?;
        assert_eq!(
            tree,
            Tree::Limited(TreeLimit::ReceiverMayChange),
            "{changed}"
        );
    }
    let (_, tree) = facts(&"t.Run(\"x\",func(*tt.T){})\n".repeat(129))?;
    assert_eq!(tree, Tree::Limited(TreeLimit::Subjects));
    let nested = "t.Run(\"x\",func(t *tt.T){".repeat(9) + &"})".repeat(9);
    let (_, tree) = facts(&nested)?;
    assert_eq!(tree, Tree::Limited(TreeLimit::Depth));
    Ok(())
}

#[test]
fn normalized_literals_and_opaque_helpers_keep_separate_selector_authority() -> Result<(), String> {
    let (_, rows) = registrations(
        r#"
 t.Run("x\ty",func(child *tt.T) {
    helper(child)
    child.Run("unknown",func(*tt.T){})
 })
 t.Run("\x41\u0042\103",func(*tt.T){})
 "#,
    )?;
    assert_eq!(rows[0].component, Ok("x_y".into()));
    assert_eq!(rows[1].component, Err(SelectorLimit::UnknownSibling));
    assert_eq!(rows[1].retrieval_parent, Some(0));
    assert_eq!(rows[2].component, Ok("ABC".into()));
    Ok(())
}

#[test]
#[cfg(unix)]
fn workspace_returns_bound_subtests_with_file_currentness() -> Result<(), Box<dyn std::error::Error>>
{
    let project = tempfile::tempdir()?;
    std::fs::write(
        project.path().join("go.mod"),
        "module example.org/workspace\n",
    )?;
    std::fs::write(project.path().join("policy.go"), "package p\n")?;
    let file = project.path().join("policy_test.go");
    let source = "package p\nimport \"testing\"\nfunc TestRoute(t *testing.T){t.Run(\"x\",func(*testing.T){})}\n";
    std::fs::write(&file, source)?;
    let read = || -> Result<(String, String), Box<dyn std::error::Error>> {
        let files =
            super::super::workspace::inspect(project.path()).map_err(|e| format!("{e:?}"))?;
        let Some(Ok(FileResult::Discovered(result))) =
            &files[std::path::Path::new("policy_test.go")].declarations
        else {
            return Err("missing file facts".into());
        };
        let Some(Tree::Registered(rows)) = result.subtests.get(&result.rows[0].declaration.start)
        else {
            return Err("missing current subtests".into());
        };
        assert_eq!(rows.len(), 1);
        Ok((
            result.source_digest.clone(),
            rows[0]
                .component
                .as_ref()
                .map_err(|e| format!("{e:?}"))?
                .clone(),
        ))
    };
    let before = read()?;
    assert_eq!(before.1, "x");
    std::fs::write(&file, source.replace("\"x\"", "\"new name\""))?;
    let after = read()?;
    assert_eq!(after.1, "new_name");
    assert_ne!(before.0, after.0);
    Ok(())
}

#[test]
fn damage_inside_one_callback_preserves_intact_siblings() -> Result<(), String> {
    let (_, rows) = registrations(
        r#"
 t.Run("before",func(*tt.T){})
 t.Run("broken",func(t *tt.T){ _ = 1 + })
 t.Run("after",func(*tt.T){})
 "#,
    )?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].parent, None);
    assert_eq!(rows[1].parent, None);
    assert_eq!(rows[0].component, Err(SelectorLimit::UnknownSibling));
    assert_eq!(rows[1].component, Err(SelectorLimit::UnknownSibling));
    Ok(())
}

#[test]
fn callback_damage_needs_intact_boundaries_and_a_shadowing_parameter() -> Result<(), String> {
    let source = r#"package p
import "testing"
func TestBad(t *testing.T){
  t.Run("before",func(*testing.T){})
  t.Run("broken",func(t *testing.T){_ = 1 + })
  t.Run("after",func(*testing.T){})
}
func TestOther(*testing.T) {}
"#;
    let FileResult::Discovered(result) = discover("example_test.go", source)? else {
        return Err("missing file".into());
    };
    assert_eq!(result.damaged.len(), 1);
    assert_eq!(
        &source[result.damaged[0].clone()],
        "func(t *testing.T){_ = 1 + }"
    );
    for broken in [
        source.replace("func(t *testing.T){_", "func(child *testing.T){_"),
        source.replace("t.Run(\"before\"", "_ = 2 + ;\nt.Run(\"before\""),
        source.replace("func(t *testing.T){_ = 1 + }", "func(t *testing.T){_ = 1 +"),
        source.replace("t.Run(\"broken\"", "other.Run(\"broken\""),
    ] {
        let FileResult::Discovered(result) = discover("example_test.go", &broken)? else {
            continue;
        };
        assert!(
            result.rows.iter().all(|row| row.name != "TestBad"),
            "{broken}"
        );
    }
    Ok(())
}
