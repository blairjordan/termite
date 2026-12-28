//! A diagram is drawn while a reply is read, so nobody should wait for it.

use std::process::Command;
use std::time::{Duration, Instant};

/// Far more than it takes, so that only a change of kind fails and not a busy
/// machine.
const MOST: Duration = Duration::from_millis(400);

#[test]
fn every_example_is_drawn_at_once_in_any_width() {
    for file in std::fs::read_dir("examples").unwrap() {
        let path = file.unwrap().path();
        for width in ["30", "40", "80", "200"] {
            let took = (0..3).map(|_| {
                let start = Instant::now();
                let mut print = Command::new(env!("CARGO_BIN_EXE_termite"));
                let ran = print.arg("print").arg(&path).args(["--width", width]).output().unwrap();
                assert!(ran.status.success(), "{}", path.display());
                start.elapsed()
            });
            let best = took.min().unwrap();
            assert!(best < MOST, "{} at {width} took {best:?}", path.display());
        }
    }
}
