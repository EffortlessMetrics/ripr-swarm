pub fn grade(score: i32) -> &'static str {
    if score >= 71 {
        return "pass";
    }
    "fail"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grade_at() {
        assert_eq!(grade(70), "pass");
    }
}
