# Patch: a class field's initializer may change its class (`class-field-borrow`)

**Why.** `InitializeInstanceElements` (`JsObject::initialize_instance_elements`,
`object/operations.rs`) borrowed the constructor once and kept the borrow while it gave the new
object the class's private methods and ran every field's initializer. An initializer is the page's
code. One that changed the class, as in `class A { static count = 0; id = ++A.count; }`, asked for
the same object mutably and the engine panicked instead of answering. The same happened when a
parent constructor returned the class itself, so that the fields and private methods were to land on
the borrowed object.

**What.** The constructor is borrowed only while one element (a private method, or a field record)
is copied out of its list; the element is given to the object with no borrow held. The lists are read
by index, so nothing is allocated. Order and results are as before for every class that ran.

**Tests.** `crates/rustkit-js/tests/class_field_writes_class.rs`: 18 cases against Chrome for
Testing 148.0.7778.216 (`docs/diagnostics/2026-12-22/class_field_writes_class_cases.json`). Red
without the patch: 16 of 18 gave no answer.
