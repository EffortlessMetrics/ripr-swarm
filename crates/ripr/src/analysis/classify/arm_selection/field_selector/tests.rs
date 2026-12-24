use super::*;
const OWNER: &str = "fn reason(lease: &Lease) -> u64 { match lease.elapsed { Some(ms) => ms as u64, None => lease.timeout } }";
const RECORD: &str = "struct Lease { elapsed: Option<u128>, timeout: u64 }\nfn reason(lease: &Lease) -> u64 { match lease.elapsed { Some(ms) => ms as u64, None => lease.timeout } }";

#[test]
fn direct_record_projection_keeps_the_exact_field_and_constructor() -> Result<(), String> {
    let mut field = FieldSelector::new("elapsed", "Lease", OWNER).ok_or("field descriptor")?;
    assert_eq!(
        field.project("&Lease { elapsed: None, timeout: 600 }"),
        None
    );
    field.admit_source(RECORD);
    assert_eq!(
        field.project("&Lease { elapsed: Some(1001), timeout: 600 }"),
        Some("Some(1001)")
    );
    assert_eq!(
        field.project("&Lease { timeout: 1001, elapsed: None }"),
        Some("None")
    );
    for input in [
        "&Other { elapsed: Some(1001), timeout: 600 }",
        "&mut Lease { elapsed: Some(1001), timeout: 600 }",
        "&lease",
        "&fixture()",
        "&Lease { elapsed: compute(), timeout: 600 }",
        "&Lease { elapsed: Some(value), timeout: 600 }",
        "&Lease { elapsed: Some(1001), timeout: compute() }",
        "&Lease { elapsed: Some(1001), ..other }",
        "&Lease { elapsed: None, elapsed: Some(1001), timeout: 600 }",
        "&Lease { elapsed, timeout: 600 }",
        "&Lease { elapsed: 1001, timeout: 600 }",
        "&Lease { elapsed: Some(false), timeout: 600 }",
        "&Lease { elapsed: Some(-1), timeout: 600 }",
        "&Lease { #[cfg(test)] elapsed: Some(1001), timeout: 600 }",
    ] {
        assert_eq!(field.project(input), None, "{input}");
    }
    Ok(())
}

#[test]
fn unread_statement_macros_refuse_field_identity_but_standard_assertions_remain()
-> Result<(), String> {
    let input = "&Lease { elapsed: None, timeout: 600 }";
    for (body, admitted) in [
        (
            "fn test() { assert_eq!(reason(&Lease { elapsed: None, timeout: 600 }), 600); }",
            true,
        ),
        ("fn test() { foreign::shadow!(); }", false),
        ("fn test() { foreign::shadow! {} }", false),
        (
            "fn test() { use foreign::shadow as assert_eq; assert_eq!(); }",
            false,
        ),
        ("fn test() { foreign::assert_eq!(); }", false),
    ] {
        let mut field = FieldSelector::new("elapsed", "Lease", OWNER).ok_or("field descriptor")?;
        field.admit_source(&format!("{RECORD}\n{body}"));
        assert_eq!(field.project(input).is_some(), admitted, "{body}");
    }
    Ok(())
}

#[test]
fn record_and_option_namespace_ambiguity_never_admits_a_field() -> Result<(), String> {
    for source in [
        format!("{RECORD}\nfn Some(_: u128) -> Option<u128> {{ None }}"),
        format!("{RECORD}\nmod tests {{ type Lease = Other; }}"),
        format!("{RECORD}\nuse other::Option;"),
        format!("{RECORD}\nuse other::*;"),
        format!("{RECORD}\nuse super::*;"),
        format!("{RECORD}\nmacro_rules! generated {{ () => {{}} }}"),
        RECORD.replace("Option<u128>", "Other<u128>"),
        RECORD.replace("struct Lease", "struct Lease<T>"),
        RECORD.replace("elapsed: Option", "#[cfg(hidden)] elapsed: Option"),
        format!("mod nested {{ {RECORD} }}"),
        format!("#[derive(Custom)] {RECORD}"),
        format!("{RECORD}\nuse other::Debug;"),
        format!("{RECORD}\n#[custom] fn generated() {{}}"),
        format!("{RECORD}\nconst r#None: Option<u128> = Some(1001);"),
        format!("{RECORD}\nmod tests {{ type r#Lease = Other; }}"),
        format!("{RECORD}\nuse other::r#None;"),
        format!("{RECORD}\nuse other::Record as r#Lease;"),
        RECORD.replace("None => lease.timeout", "foreign::None => lease.timeout"),
    ] {
        let mut field = FieldSelector::new("elapsed", "Lease", OWNER).ok_or("field descriptor")?;
        field.admit_source(&source);
        assert_eq!(
            field.project("&Lease { elapsed: Some(1001), timeout: 600 }"),
            None,
            "{source}"
        );
    }
    Ok(())
}
