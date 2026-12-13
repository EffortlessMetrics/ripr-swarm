pub fn measured(value: i32) -> i32 {
    if value > 4 { 9 } else { 2 }
}

pub fn via(value: i32) -> i32 {
    measured(value)
}

pub fn twice(value: i32) -> i32 {
    via(value)
}

pub fn thrice(value: i32) -> i32 {
    twice(value)
}

pub fn beside(value: i32) -> i32 {
    value
}

#[cfg(test)]
mod tests {
    #[test]
    fn aa_unindexed() {
        let _ = i32::from_be(2);
    }

    #[test]
    fn ab_indexed() {
        let _ = super::beside(2);
    }

    #[test]
    fn ac_macro() {
        let _ = stringify!(2);
    }

    #[test]
    fn via() {
        let _ = 2;
    }

    #[test]
    fn zy_direct() {
        let _ = super::measured(2);
    }

    #[test]
    fn zz_wrapper() {
        let _ = super::thrice(2);
    }
}
