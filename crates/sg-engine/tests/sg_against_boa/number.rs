//! `Number`: its lists, and what must stop while it is not built.
use super::*;

/// What this part lacks must stop the program instead of answering. A program leaves the list when the part answers
/// it, and goes into a recorded list.
const MUST_STOP: &[&str] = &[
    "print((5).toFixed(2));",
    "print((255).toString(16));",
    "print(Object(1) + 1);",
    "var o = {valueOf: Number.prototype.valueOf};",
];

#[test]
fn what_number_lacks_stops_the_program() {
    must_stop(MUST_STOP);
}
