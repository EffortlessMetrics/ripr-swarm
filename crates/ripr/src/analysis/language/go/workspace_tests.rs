use super::{
    declarations::{FileResult, subtests::Tree},
    inspect,
};
#[test]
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
        let files = inspect(project.path(), None).map_err(|e| format!("{e:?}"))?;
        let Some(Ok(FileResult::Discovered(result))) =
            &files[std::path::Path::new("policy_test.go")].declarations
        else {
            return Err("missing file facts".into());
        };
        let Some(Tree::Registered { rows, .. }) =
            result.subtests.get(&result.rows[0].declaration.start)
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
