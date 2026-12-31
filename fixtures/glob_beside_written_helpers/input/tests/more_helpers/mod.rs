macro_rules! more_helpers {
    () => {
        #[test]
        fn the_sample_is_small() {
            assert_eq!(sample(), 3);
        }
    };
}
