//! `JSON`: its lists, and what must stop while it is not built.
use super::*;

/// What this part lacks must stop the program instead of answering. A program leaves the list when the part answers
/// it, and goes into a recorded list.
const MUST_STOP: &[&str] = &[
    "print(JSON.stringify({}));",
    "print(Object.getOwnPropertyDescriptor(globalThis, 'JSON').writable);",
];

#[test]
fn what_json_lacks_stops_the_program() {
    must_stop(MUST_STOP);
}
