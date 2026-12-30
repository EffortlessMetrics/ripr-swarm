macro_rules! stand_in {
    () => {
        static scale: fn(u32) -> u32 = |n| n * 5;
    };
}
