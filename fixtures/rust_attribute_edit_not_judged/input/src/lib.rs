/// Errors of a range scan.
#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("Zero is not a valid step")]
    ZeroStep,
}

#[derive(serde::Serialize)]
pub struct Row {
    #[serde(rename = "exitCodes")]
    pub codes: u32,
}

pub fn check(step: u32) -> Result<u32, ScanError> {
    if step == 0 {
        return Err(ScanError::ZeroStep);
    }
    Ok(step)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_step_message() {
        assert_eq!(
            check(0).unwrap_err().to_string(),
            "Zero is not a valid parameter step"
        );
    }
}
