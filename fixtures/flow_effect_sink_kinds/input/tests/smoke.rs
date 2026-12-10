use flow_effect_sink_kinds::{configure, event, log, overlap, persist, unknown, write, Sink};

#[test]
fn exercises_changed_calls() {
    let mut sink = Sink::default();
    let mut config = Sink::default();
    event(&mut sink, 4);
    write(&mut sink, 4);
    persist(&mut sink, 4);
    log(4);
    configure(&mut config, 4);
    unknown(&mut sink, 4);
    overlap(&mut sink, &mut config, 4);
}
