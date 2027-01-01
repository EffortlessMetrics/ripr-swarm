macro_rules! fuzz_case {
    (|$data:ident| $body:block) => {
        pub fn run($data: u64) $body
    };
}

fuzz_case!(|data| {
    assert_eq!(core_fx::scale(data) >= data, true);
});
