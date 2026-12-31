use rows::State;

#[test]
fn a_busy_state_steps() {
    assert_eq!(State::Busy(1).step(), State::Busy(2));
}

#[test]
fn a_busy_state_steps_by_path() {
    assert_eq!(State::step(State::Busy(1)), State::Busy(2));
}
