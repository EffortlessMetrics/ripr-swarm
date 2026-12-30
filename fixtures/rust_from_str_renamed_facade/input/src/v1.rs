use std::str::FromStr;
#[derive(Debug, PartialEq)]
pub enum Unit { Byte, Mega }
impl FromStr for Unit {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "b" => Ok(Self::Byte),
            "m" => Ok(Self::Mega),
            _ => Err(format!("unknown unit {}", s)),
        }
    }
}
