#[allow(non_upper_case_globals)]
const Zero: Option<u32> = Some(0);

pub fn pick(a: Option<u32>) -> u32 {
    match a {
        Zero => 1,
        Some(_) => 5,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t() {
        assert_eq!(pick(Some(0)), 1);
    }
}
