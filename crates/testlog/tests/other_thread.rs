//! An event is captured when another thread, with no subscriber, hit its
//! callsite first. With one scoped dispatcher in the process, `tracing`
//! takes it for the only one and caches the interest of the other thread
//! (none) for the callsite.

use std::sync::Barrier;

fn emit() {
    tracing::warn!("event");
}

#[test]
fn callsite_first_hit_on_a_thread_with_no_subscriber() {
    let (entered, emitted) = (Barrier::new(2), Barrier::new(2));
    let lines = std::thread::scope(|s| {
        let capture = s.spawn(|| {
            omnidoc_testlog::lines(|| {
                entered.wait();
                emitted.wait();
                emit();
            })
        });
        entered.wait();
        emit();
        emitted.wait();
        capture.join().expect("the capture thread")
    });
    assert_eq!(lines, ["event"]);
}
