#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;

#[test]
fn grouped_ranges_preserve_order_duplicates_reentry_and_boundaries() {
    let lines = [
        ("雪 /a,\".rs", 3),
        ("雪 /a,\".rs", 4),
        ("雪 /a,\".rs", 4),
        ("雪 /a,\".rs", 2),
        ("雪 /a,\".rs", 7),
        ("b.rs", 9),
        ("雪 /a,\".rs", 8),
        ("max.rs", usize::MAX - 1),
        ("max.rs", usize::MAX),
        ("max.rs", 0),
    ]
    .map(|(file, line)| AgentBriefLine::new(file, line));
    assert_eq!(
        render(&lines),
        json!([
            {"file":"雪 /a,\".rs","ranges":[[3,4],[4,4],[2,2],[7,7]]},
            {"file":"b.rs","ranges":[[9,9]]},
            {"file":"雪 /a,\".rs","ranges":[[8,8]]},
            {"file":"max.rs","ranges":[[usize::MAX-1,usize::MAX],[0,0]]}
        ])
    );
    assert_eq!(render(&[]), json!([]));
    assert_eq!(
        render(&[AgentBriefLine::new("a", 1)]),
        json!([{"file":"a","ranges":[[1,1]]}])
    );
}
