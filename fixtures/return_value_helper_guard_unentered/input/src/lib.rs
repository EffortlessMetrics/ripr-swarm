fn inv(x: u32) -> u32 {
    100 - x
}

fn owner(x: u32) -> u32 {
    if inv(x) > 50 {
        x * 11
    } else {
        0
    }
}

pub fn api(x: u32) -> u32 {
    owner(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_input_skips_the_scaled_branch() {
        assert_eq!(api(80), 0);
    }
}
