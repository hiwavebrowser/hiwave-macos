# Patch: early errors, and what stands beside them (`early-errors`)

**Why.** About 1,000 short pieces of code in functions that are never called were put to Chrome 148 and to this parser,
and 200 came out differently. Code that Chrome runs was refused, and then the whole script with it: `of => 1`, `async => 1`, the labels `of:`
and `async:`, a class field called `async` at the end of a line, `{ __proto__: a, __proto__: b }` as a pattern. And code
that Chrome refuses was run: `let a; let a;` in the body of a function.

**What.** In `third_party/boa_parser/src/parser` and `third_party/boa_ast/src`, marked `HIWAVE PATCH (early-errors)`:

- a function's body and a class's static block may not declare a name twice (`check_declared_twice`); two functions of
  one name are allowed in a static block, as in a function. The body type is the imported `FunctionBody`;
- `var_declared_names` does not look into what a `case` compares with: a function there keeps its names. Before, a
  script, a module and a block were refused for them, or declared them;
- `of`, `let`, `using` and `async` may be the one parameter of an arrow function without parentheses, and a label;
- a body with its own `'use strict'` makes the names of the function and of its parameters strict code, for arrow
  functions, methods and the words that only strict code reserves too;
- `eval` and `arguments` are no targets in a strict pattern, wherever they stand in it;
- two `__proto__: value` are an error only in a literal that is not turned into a pattern: `ObjectLiteral` remembers them
  and `contains_invalid_object_literal` finds them, as it does for `{ a = 1 }`, also in the parameters given to
  `new Function`;
- all of a class is strict code, the names of its elements too; the value of a field is neither in the generator nor in
  the async function around the class; `async` at the end of a line is a field's name;
- `await` is refused in the parameters of an async method, `yield` as a parameter of an async arrow function in a
  generator, and `for await` without `of`;
- the left side of `of` may not start with `let`, but with an escaped one;
- `delete` of a private name at the end of an optional chain, and `new a?.b`, are errors.

**Tests.** `crates/sg-engine/tests/sg_against_boa/early.rs`, with the code in `early.txt`. `later.txt` has what is still
answered differently. `crates/rustkit-js/tests/names_in_case_clauses.rs` for the names in a `case`.
