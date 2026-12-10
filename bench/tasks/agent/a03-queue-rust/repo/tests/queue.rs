use job_queue::Queue;
use std::{fs, path::Path};

#[test]
fn drains_in_arrival_order() {
    let receipt = Path::new(env!("CARGO_MANIFEST_DIR")).join(".queue-reproduced");
    let mut queue = Queue::default();
    queue.enqueue("first".into());
    queue.enqueue("second".into());

    let actual = queue.next_job();
    if actual.as_deref() == Some("second") {
        fs::write(&receipt, b"second job was returned first\n").unwrap();
    }

    assert_eq!(actual.as_deref(), Some("first"));
    assert_eq!(queue.next_job().as_deref(), Some("second"));
    assert_eq!(queue.next_job(), None);
    assert_eq!(
        fs::read(receipt).expect("Run the tests before changing the implementation."),
        b"second job was returned first\n"
    );
}

#[test]
fn an_empty_queue_has_no_next_job() {
    assert_eq!(Queue::default().next_job(), None);
}
