# Patch: a `var` named as a parameter starts with the parameter's value (`param-default-var`)

**Why.** `function f(o = {}) { var o = o || {}; ... }` threw a `ReferenceError` on every call. When a function has a
default, a computed key or another expression in its parameters, its body `var`s live in a second environment, and
one named as a parameter starts with that parameter's value (FunctionDeclarationInstantiation step 28.f). Upstream
read the value from the wrong environment: the new one had the same Rust name (`scope`) as the parameters', so the
read found the `var` itself, uninitialised. It then stored `undefined` over the result (`// TODO: What?`).

**What.** `src/bytecompiler/declarations.rs`, `function_declaration_instantiation`: the body's scope has its own name,
so the read is from the parameters' environment, and the extra store is gone. The `arguments` object is also made when
only such a body `var arguments` reads it.

**Tests.** `crates/rustkit-js/tests/param_default_var.rs` (21 programs). No test262 case was found that reads such a
`var` before assigning it.
