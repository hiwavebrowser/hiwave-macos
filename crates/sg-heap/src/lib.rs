//! sg-heap: the managed heap (allocation, collection, roots).
//!
//! Empty until SG1. This crate and the executable-memory module are the only places unsafe code is allowed; each use carries a SAFETY comment and runs under the collector's stress mode.
// unsafe is allowed here, and only here (SG1); nothing yet.
