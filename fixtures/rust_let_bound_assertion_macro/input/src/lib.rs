pub fn choose(n: u32, k: u32) -> u32 {
    if k >= n { return 0; }
    (0..k).fold(1, |acc, i| acc * (n - i) / (i + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! check_choose {
        ($n:expr, $k:expr, $r:expr) => {{
            let n: u32 = $n;
            let k: u32 = $k;
            let expected: u32 = $r;
            assert_eq!(choose(n, k), expected);
        }};
    }

    #[test]
    fn module_wrapper() {
        let _ = choose(1, 0);
        check_choose!(9, 4, 126);
        check_choose!(0, 0, 1);
        check_choose!(2, 3, 0);
    }

    #[test]
    fn local_wrapper() {
        macro_rules! local_choose {
            ($n:expr, $k:expr, $r:expr) => {{
                let n: u32 = $n;
                let k: u32 = $k;
                let expected: u32 = $r;
                assert_eq!(choose(n, k), expected);
            }};
        }
        let _ = choose(1, 0);
        local_choose!(9, 4, 126);
        local_choose!(0, 0, 1);
        local_choose!(2, 3, 0);
    }
}
