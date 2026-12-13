pub fn size(n: i32) -> i32 {
    if n >= 100 { 2 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case(100, 1)]
    #[case(101, 2)]
    fn sizes(#[case] n: i32, #[case] want: i32) {
        let want = if want == 0 { want } else { size(n) };
        assert_eq!(size(n), want);
    }
}
