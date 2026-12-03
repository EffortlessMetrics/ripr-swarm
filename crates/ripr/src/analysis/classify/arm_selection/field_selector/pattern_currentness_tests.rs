use super::*;
#[test]
fn original_foreign_patterns_and_changed_owner_bodies_cannot_borrow_admission() -> Result<(), String>
{
    let body = "fn reason(lease: &Lease) -> u64 { match lease.elapsed { Some(ms) => ms as u64, None => lease.timeout } }";
    let source = format!("struct Lease {{ elapsed: Option<u128>, timeout: u64 }}\n{body}");
    let input = "&Lease { elapsed: None, timeout: 600 }";
    let mut field = FieldSelector::new("elapsed", "Lease", body).ok_or("field descriptor")?;
    field.admit_source(&source);
    assert_eq!(field.project(input), Some("None"));
    field.admit_source(&source.replace("None => lease.timeout", "None => 1"));
    assert_eq!(field.project(input), None);
    field.admit_source(&source);
    assert_eq!(field.project(input), Some("None"));
    field.require_original_pattern("foreign::None");
    field.admit_source(&source);
    assert_eq!(field.project(input), None);
    Ok(())
}
