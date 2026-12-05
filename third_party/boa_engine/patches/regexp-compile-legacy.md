# Patch: `RegExp.prototype.compile` throws on a subclass or cross-realm instance (`regexp-compile-legacy`)

**Why.** With Annex B on (#1681), Boa's `RegExp.prototype.compile` recompiled any RegExp object.
test262 tests ECMA-262 Annex B.2.4.1 with the TC39 legacy RegExp features proposal (feature
`legacy-regexp`): `compile` throws a TypeError when the object's [[LegacyFeaturesEnabled]] is
false (made with a NewTarget other than its realm's %RegExp%, as `new (class extends RegExp {})()`
is) or when its [[Realm]] is not the current realm.
`annexB/built-ins/RegExp/prototype/compile/this-subclass-instance.js` passed before Annex B only
because `compile` did not exist, and failed with it.

**What.** `src/builtins/regexp/mod.rs`: `RegExp` gains `legacy_realm: Option<Realm>`, the
object's [[Realm]] when [[LegacyFeaturesEnabled]] is true, `None` otherwise. `RegExpInitialize`
(so `new RegExp`, `RegExp()`, RegExpCreate, `JsRegExp::new`) and a literal's object set it to the
current realm; the constructor clears it when NewTarget is not the current realm's %RegExp%;
records kept in a literal cache hold `None`. `compile` throws a TypeError unless it equals the
current realm, and keeps it across the recompile. The struct now derives a real `Trace` (only
`legacy_realm` is traced; the other fields are `unsafe_ignore_trace`, as the whole struct's
`unsafe_empty_trace` had them).

**Where it differs from Chrome.** Chrome (V8; Node 25.8.1 measured) does not throw for a subclass
instance: `new (class extends RegExp {})('a').compile('b')` recompiles. This patch follows the
spec text test262 asserts.

**Tests.** `crates/rustkit-js/tests/regexp_compile_legacy.rs`: a subclass instance (direct,
`.call`, `Reflect.construct` with another NewTarget) throws; `new RegExp`, `RegExp()` and literals
still recompile. The subclass test fails without the patch.
