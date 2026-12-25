use literal_row_exit_residuals::over;

struct P {
    a: u32,
}

struct H;

impl H {
    fn f() {
        std::process::exit(0)
    }
}

mod m {
    pub fn f() {
        std::process::exit(0)
    }
}

fn finish(_: u32) -> bool {
    std::process::exit(0)
}

fn finish_u() -> u32 {
    std::process::exit(0)
}

fn mapped(_: u32) -> u32 {
    std::process::exit(0)
}

fn in_tuple() {
    let _t = (std::process::exit(0), 1);
}

fn in_array() {
    let _a = [std::process::exit(0), 1];
}

fn in_struct() {
    let _p = P { a: std::process::exit(0) };
}

fn in_cast() {
    let _c = finish_u() as u64;
}

fn in_sum() {
    let _b = finish_u() + 1;
}

fn while_true() {
    while true {
        std::process::exit(0)
    }
}

fn labeled_loop() {
    'a: loop {
        std::process::exit(0)
    }
}

#[test]
fn an_exit_in_a_tuple() {
    in_tuple();
    assert_eq!(over(10), true);
    assert_eq!(over(9), false);
}

#[test]
fn an_exit_in_an_array() {
    in_array();
    assert_eq!(over(10), true);
    assert_eq!(over(9), false);
}

#[test]
fn an_exit_in_a_struct_literal() {
    in_struct();
    assert_eq!(over(10), true);
    assert_eq!(over(9), false);
}

#[test]
fn an_exit_in_a_cast() {
    in_cast();
    assert_eq!(over(10), true);
    assert_eq!(over(9), false);
}

#[test]
fn an_exit_in_a_sum() {
    in_sum();
    assert_eq!(over(10), true);
    assert_eq!(over(9), false);
}

#[test]
fn a_helper_handed_to_some_map() {
    Some(1).map(mapped);
    assert_eq!(over(10), true);
    assert_eq!(over(9), false);
}

#[test]
fn an_associated_function_helper() {
    H::f();
    assert_eq!(over(10), true);
    assert_eq!(over(9), false);
}

#[test]
fn a_helper_in_a_module() {
    m::f();
    assert_eq!(over(10), true);
    assert_eq!(over(9), false);
}

#[test]
fn a_function_pointer_alias() {
    let p = finish;
    p(0);
    assert_eq!(over(10), true);
    assert_eq!(over(9), false);
}

#[test]
fn a_while_true_helper() {
    while_true();
    assert_eq!(over(10), true);
    assert_eq!(over(9), false);
}

#[test]
fn a_labeled_loop_helper() {
    labeled_loop();
    assert_eq!(over(10), true);
    assert_eq!(over(9), false);
}

#[test]
fn a_bound_err_question_mark() -> Result<(), &'static str> {
    let r: Result<(), &str> = Err("x");
    r?;
    assert_eq!(over(10), true);
    assert_eq!(over(9), false);
    Ok(())
}
