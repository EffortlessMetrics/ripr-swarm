//! Named stages for long asynchronous test exchanges.
//!
//! An outer deadline that only says "timed out" does not tell which step of a
//! client/server exchange stopped making progress (#18510, #18523). A test
//! records each stage as it starts; on timeout the failure lists every stage
//! with its duration, so the step that consumed the budget is named even when
//! the stall cannot be reproduced on the reporting machine.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Shared, single-threaded stage log. Clone it into the exchange future and
/// keep one handle for the timeout report.
#[derive(Clone, Default)]
pub(crate) struct StageTrace {
    stages: Rc<RefCell<Vec<(String, Instant)>>>,
}

impl StageTrace {
    /// Marks the start of a stage; the previous stage ends here.
    pub(crate) fn enter(&self, label: impl Into<String>) {
        if let Ok(mut stages) = self.stages.try_borrow_mut() {
            stages.push((label.into(), Instant::now()));
        }
    }

    /// One line per stage: completed stages with their duration, and the
    /// stage still running when the report was taken.
    pub(crate) fn report(&self) -> String {
        self.report_at(Instant::now())
    }

    fn report_at(&self, now: Instant) -> String {
        let Ok(stages) = self.stages.try_borrow() else {
            return "stage log unavailable".to_string();
        };
        if stages.is_empty() {
            return "no stage started".to_string();
        }
        let mut lines = Vec::with_capacity(stages.len());
        for (index, (label, started)) in stages.iter().enumerate() {
            let line = match stages.get(index + 1) {
                Some((_, next)) => format!("{label}: {} ms", millis(next.duration_since(*started))),
                None => format!(
                    "{label}: still running after {} ms",
                    millis(now.duration_since(*started))
                ),
            };
            lines.push(line);
        }
        lines.join("; ")
    }

    /// Runs `exchange` under `budget`. On timeout the error names `failure`
    /// and the stage log.
    pub(crate) async fn within<Fut>(
        &self,
        budget: Duration,
        failure: &str,
        exchange: Fut,
    ) -> Result<(), String>
    where
        Fut: std::future::Future<Output = Result<(), String>>,
    {
        match tokio::time::timeout(budget, exchange).await {
            Ok(result) => result,
            Err(_) => Err(format!(
                "{failure} (budget {} ms); stages: {}",
                millis(budget),
                self.report()
            )),
        }
    }
}

fn millis(duration: Duration) -> u128 {
    duration.as_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_names_completed_stages_and_the_running_one() {
        let trace = StageTrace::default();
        assert_eq!(trace.report(), "no stage started");
        trace.enter("initialize");
        trace.enter("answer registrations");
        let report = trace.report();
        assert!(report.starts_with("initialize: "), "{report}");
        assert!(
            report.contains(" ms; answer registrations: still running after "),
            "{report}"
        );
    }

    #[test]
    fn a_stalled_exchange_names_the_stage_that_used_the_budget() -> Result<(), String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|err| err.to_string())?;
        let trace = StageTrace::default();
        let inner = trace.clone();
        let result = runtime.block_on(trace.within(
            Duration::from_millis(50),
            "exchange timed out",
            async move {
                inner.enter("fast step");
                inner.enter("stalled step");
                std::future::pending::<()>().await;
                Ok(())
            },
        ));
        let Err(error) = result else {
            return Err("a pending exchange must time out".to_string());
        };
        assert!(
            error.starts_with("exchange timed out (budget 50 ms); stages: fast step: "),
            "{error}"
        );
        assert!(
            error.contains("stalled step: still running after "),
            "{error}"
        );
        Ok(())
    }

    #[test]
    fn a_completed_exchange_returns_its_own_result() -> Result<(), String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|err| err.to_string())?;
        let trace = StageTrace::default();
        let result = runtime.block_on(trace.within(Duration::from_secs(5), "unused", async {
            Err::<(), String>("exchange error".to_string())
        }));
        assert_eq!(result, Err("exchange error".to_string()));
        Ok(())
    }
}
