# Patch: `eval` of a TrustedScript (`trusted-script-eval`)

Trusted Types: with no CSP enforcing them, `eval(trustedScript)` runs the script's text, as does an indirect
`(0, eval)(trustedScript)`. Boa's `eval` returned any non-string unchanged, so a page that does
`eval(policy.createScript(code))` (YouTube's anti-abuse code does) got the object back and never ran `code`.
`new Function(trustedScript)` and `Function(args, trustedScript)` already worked: they stringify their arguments.
Pinned against Chrome for Testing 148.0.7778.216 in `crates/rustkit-bindings/src/web_trusted_types_tests.rs`.

**Change.**
- `builtins/symbol/mod.rs`: `registered(key)`, the registered symbol of that key, for host hooks.
- `builtins/eval/mod.rs` `perform_eval`: if the argument is an object, read its `Symbol.for("rustkit.trustedScriptText")`
  property; a string there is the code to run. Any other value is returned as before.
- `crates/rustkit-bindings/src/web_trusted_types.js` defines that property as a non-enumerable getter on
  `TrustedScript.prototype`, answering the text held for the instance.

**Limits.** Chrome shows no such property; a page that defines that symbol on an object makes `eval(object)` run
the property's string, which it could have done by passing the string. Only `eval` of an object pays the extra
property read. No CSP enforcement exists, so nothing is refused.
