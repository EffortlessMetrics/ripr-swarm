#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::python_route_matches_call_path;

#[test]
fn path_parameter_segments_match_one_concrete_segment() {
    for (route, call, expected) in [
        ("/items", "/items", true),
        ("/items/{id}", "/items/1", true),
        ("/items/{id:int}", "/items/1", true),
        ("/items/<id>", "/items/1", true),
        ("/items/<int:id>", "/items/1?verbose=1", true),
        ("/items/<int:id>", "/items/nope", false),
        ("/items/{id:int}", "/items/-1", false),
        ("/items/{id:int}", "/items/1.5", false),
        ("/items/<float:x>", "/items/1.5", true),
        ("/items/<float:x>", "/items/abc", false),
        (
            "/items/{id:uuid}",
            "/items/123e4567-e89b-12d3-a456-426614174000",
            true,
        ),
        ("/items/{id:uuid}", "/items/1", false),
        ("/items/<slug:s>", "/items/a", false),
        ("/items/{id:int:x}", "/items/1", false),
        ("/checkout", "/checkout?verbose=1", true),
        ("/users/{uid}/posts/{pid}", "/users/3/posts/9", true),
        ("/items/{id}", "/items/", false),
        ("/items/{id}", "/items", false),
        ("/items/{id}", "/items/1/extra", false),
        ("/items/{id}", "/orders/1", false),
        ("/items/{rest:path}", "/items/a/b", false),
        ("/items/<path:rest>", "/items/a", false),
        ("/items/x{id}", "/items/x1", false),
        ("/items/{}", "/items/1", false),
    ] {
        assert_eq!(
            python_route_matches_call_path(route, call),
            expected,
            "{route} vs {call}"
        );
    }
}
