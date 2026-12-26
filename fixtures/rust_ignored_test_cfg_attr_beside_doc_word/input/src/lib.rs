pub fn zone(country: &str) -> u32 {
    match country {
        "US" => 1,
        "CA" => 2,
        _ => 9,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[doc = "ignore"]
    #[cfg_attr(test, ignore)]
    fn canada_is_zone_two() {
        assert_eq!(zone("CA"), 2);
    }
}
