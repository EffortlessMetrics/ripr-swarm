use super::*;

fn thread_id_of_parse() -> Result<std::thread::ThreadId, String> {
    parse_on_worker(Path::new("a.ts"), "const a = 1;", |_, _, _| {
        std::thread::current().id()
    })
}

#[test]
fn a_parse_off_a_worker_spawns_and_a_nested_one_runs_inline() -> Result<(), String> {
    let caller = std::thread::current().id();
    let (outer, inner) = parse_on_worker(Path::new("a.ts"), "const a = 1;", |_, _, _| {
        (std::thread::current().id(), thread_id_of_parse())
    })?;
    assert_ne!(outer, caller, "a test thread is no parse worker");
    assert_eq!(inner?, outer, "a nested parse reuses the worker's stack");
    Ok(())
}

#[test]
fn sibling_nested_parses_all_run_inline_because_the_depth_is_restored() -> Result<(), String> {
    let (outer, siblings) = parse_on_worker(Path::new("a.ts"), "const a = 1;", |_, _, _| {
        let siblings: Vec<_> = (0..3).map(|_| thread_id_of_parse()).collect();
        (std::thread::current().id(), siblings)
    })?;
    for sibling in siblings {
        assert_eq!(sibling?, outer, "each sibling finds the depth restored");
    }
    Ok(())
}

#[test]
fn nesting_past_the_inline_bound_spawns_a_fresh_worker() -> Result<(), String> {
    fn chain(left: usize) -> Result<Vec<std::thread::ThreadId>, String> {
        parse_on_worker(Path::new("a.ts"), "const a = 1;", move |_, _, _| {
            let mut ids = vec![std::thread::current().id()];
            if left > 1 {
                ids.extend(chain(left - 1)?);
            }
            Ok::<_, String>(ids)
        })?
    }
    let ids = chain(MAX_INLINE_PARSE_DEPTH + 1)?;
    assert_eq!(ids.len(), MAX_INLINE_PARSE_DEPTH + 1);
    let first_worker = ids[0];
    assert!(
        ids[..MAX_INLINE_PARSE_DEPTH]
            .iter()
            .all(|id| *id == first_worker),
        "parses up to the bound share one worker"
    );
    assert_ne!(
        ids[MAX_INLINE_PARSE_DEPTH], first_worker,
        "the parse past the bound gets a fresh worker"
    );
    Ok(())
}

#[test]
fn an_inline_panic_is_the_typed_worker_failure_and_restores_the_depth() -> Result<(), String> {
    let (failure, depth_after) = parse_on_worker(Path::new("a.ts"), "const a = 1;", |_, _, _| {
        let before = PARSE_WORKER_DEPTH.with(std::cell::Cell::get);
        let failure = parse_on_worker::<(), _>(Path::new("b.ts"), "const b = 2;", |_, _, _| {
            std::panic::resume_unwind(Box::new("injected inline parse failure"))
        });
        let after = PARSE_WORKER_DEPTH.with(std::cell::Cell::get);
        (failure, (before, after))
    })?;
    assert_eq!(failure, Err(PARSE_WORKER_FAILED.to_string()));
    assert_eq!(depth_after.0, depth_after.1);
    Ok(())
}

#[test]
fn a_nested_parse_still_honors_the_nesting_budget() -> Result<(), String> {
    let deep = format!(
        "x = {}1{};",
        "(".repeat(PARSE_NESTING_BUDGET + 1),
        ")".repeat(PARSE_NESTING_BUDGET + 1)
    );
    let refused = parse_on_worker(Path::new("a.ts"), "const a = 1;", move |_, _, _| {
        parse_on_worker(Path::new("b.ts"), &deep, |_, _, _| ())
    })?;
    assert!(refused.is_err_and(|reason| reason.contains("expression_nesting_budget")));
    Ok(())
}

#[test]
fn sequential_parses_on_one_thread_reuse_one_worker() -> Result<(), String> {
    let spawned_before = PARSE_WORKERS_SPAWNED.load(std::sync::atomic::Ordering::Relaxed);
    let first = thread_id_of_parse()?;
    let rest = (0..20)
        .map(|_| thread_id_of_parse())
        .collect::<Result<Vec<_>, _>>()?;
    assert!(
        rest.iter().all(|id| *id == first),
        "one worker serves every parse"
    );
    assert_ne!(first, std::thread::current().id());
    // Other tests spawn their own workers concurrently, so the counter is only
    // an upper bound on what this thread could have caused; the identity
    // check above is the exact reuse proof.
    let spawned = PARSE_WORKERS_SPAWNED.load(std::sync::atomic::Ordering::Relaxed);
    assert!(spawned >= spawned_before);
    // A second calling thread owns a second worker (parallelism is kept).
    let other = std::thread::spawn(thread_id_of_parse)
        .join()
        .map_err(|_| "calling thread panicked".to_string())??;
    assert_ne!(other, first, "each calling thread has its own worker");
    Ok(())
}

#[test]
fn a_worker_panic_is_the_typed_failure_and_the_next_parse_gets_a_fresh_worker() -> Result<(), String>
{
    let before = thread_id_of_parse()?;
    let _armed = injected_worker_panic::arm(Path::new("armed.ts"), 0);
    let failure = parse_on_worker::<(), _>(Path::new("armed.ts"), "const a = 1;", |_, _, _| ());
    assert_eq!(failure, Err(PARSE_WORKER_FAILED.to_string()));
    let after = thread_id_of_parse()?;
    assert_ne!(after, before, "the panicked worker is retired, not reused");
    let again = thread_id_of_parse()?;
    assert_eq!(again, after, "the replacement worker is then reused");
    Ok(())
}
