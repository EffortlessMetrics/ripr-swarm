use repo_exposure_ufcs_bound_receiver_arm_subject::Window;

#[test]
fn silver_rate() {
    let w = Window::new(1);
    assert_eq!(Window::rate(&w, "silver"), "silver-v2");
}
