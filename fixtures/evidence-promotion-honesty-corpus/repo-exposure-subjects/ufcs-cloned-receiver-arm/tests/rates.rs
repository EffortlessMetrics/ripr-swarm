use repo_exposure_ufcs_cloned_receiver_arm_subject::Window;

#[test]
fn silver_rate() {
    let w = Window::new(1);
    assert_eq!(Window::rate(&w.clone(), "silver"), "silver-v2");
}
