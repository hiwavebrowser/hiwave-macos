//! The text form, the assembler and the verifier. Run by `cargo test -p sg-bytecode`.
use sg_bytecode::{assemble, verify, AsmError, Assembler, Const, Fault, Function, Imm, Op, Part, Position};
use std::rc::Rc;

const SUM: &str = r#"function sum params 1 length 1 near 6 far 1 feedback 3 strict
   0: LoadInt r3, 0
   1: LoadInt r4, -7
   2: JumpNotLt r4, r2, @6, fb0
   3: Add r3, r3, r4, fb1
   4: Inc r4, r4, fb2
   5: Loop @2
   6: LoadConst r5, k1
   7: StoreFar far0, r5
   8: LoadImm r5, hole
   9: CheckHole r5, k0
  10: Return r3
k0: "a\u0022\u005c\ud800z"
k1: -0.0
k2: NaN
k3: 1000000000000000fn
k4: 0n
handler 0..6 -> 9 r5
"#;

#[test]
fn the_text_form_reads_back_as_written() {
    let f = assemble(SUM).expect("parses");
    assert_eq!(f.to_string(), SUM);
    assert_eq!(verify(&f), Ok(()));
    assert_eq!(f.code[2], Op::JumpNotLt { a: 4, b: 2, to: 3, fb: 0 });
    let Const::Str(s) = &f.consts[0] else { panic!("a string") };
    assert_eq!(s[..], [0x61, 0x22, 0x5C, 0xD800, 0x7A]);
    let Const::Double(zero) = f.consts[1] else { panic!("a double") };
    assert!(zero == 0.0 && zero.is_sign_negative());
    assert_eq!(f.consts[3..], [Const::BigInt([15, 1].into()), Const::BigInt([].into())]);
}

#[test]
fn every_instruction_reads_back_as_written() {
    // Built from the table itself, so a new instruction cannot be left out.
    for name in Op::NAMES {
        let mut found = false;
        'outer: for n in 0..=5 {
            let mut trials = vec![String::new()];
            for _ in 0..n {
                let kinds = ["r3", "7", "k2", "f1", "t2", "@9", "fb4", "far2", "null"];
                trials = trials.iter().flat_map(|t| kinds.map(|k| if t.is_empty() { k.to_owned() } else { format!("{t}, {k}") })).collect();
            }
            for t in trials {
                let line = format!("   0: {name} {t}");
                let line = line.trim_end();
                if let Ok(f) = assemble(line) {
                    assert_eq!(f.to_string().lines().nth(1), Some(line));
                    found = true;
                    break 'outer;
                }
            }
        }
        assert!(found, "{name} has no text form");
    }
}

#[test]
fn text_that_is_not_an_instruction_is_refused_with_its_line() {
    let bad = ["0: Nope r1", "0: Move r1", "0: Move r1, r2, r3", "0: Move r1, k2", "0: Move r256, r1", "1: Move r1, r2", "k1: 2.0", "junk"];
    // A code unit is four hex digits: a sign is not one.
    for bad in bad.into_iter().chain(["k0: \"\\u+fff\"", "k0: \"\\u12\"", "k0: n", "k0: +fn"]) {
        assert_eq!(assemble(&format!("function f\n{bad}\n")).map_err(|e| e.line), Err(2), "{bad}");
    }
}

/// A tagged template's strings are constants, and one of its strings may be missing but not how it was written.
#[test]
fn a_tagged_template_reads_back_as_written_and_is_checked() {
    let text = |parts: &str| {
        format!("function f params 0 length 0 near 3 far 0 feedback 0\n   0: LoadTemplate r2, t1\n   1: Return r2\nk0: \"a\"\nk1: 1.5\nt0: k0/k0\nt1:{parts}\n")
    };
    let f = assemble(&text(" k0/k0 -/k0")).expect("parses");
    assert_eq!(f.to_string(), text(" k0/k0 -/k0"));
    assert_eq!(verify(&f), Ok(()));
    assert_eq!(f.templates[1][..], [Part { cooked: Some(0), raw: 0 }, Part { cooked: None, raw: 0 }]);
    let fault = |parts: &str| verify(&assemble(&text(parts)).expect("parses")).map_err(|e| (e.at, e.fault));
    for bad in ["", " k1/k0", " k0/k1", " k0/k2", " -/k1", " k0/k0 k9/k0"] {
        assert_eq!(fault(bad), Err((1, Fault::Template)), "{bad}");
    }
    for bad in [" k0", " k0/-", " k0/", " 0/0", " k0/k0/k0"] {
        assert_eq!(assemble(&text(bad)).map_err(|e| e.line), Err(7), "{bad}");
    }
    let none = text("").replace("\nt1:", "").replace("t1", "t7");
    assert_eq!(verify(&assemble(&none).expect("parses")).map_err(|e| (e.at, e.fault)), Err((0, Fault::Template)));
}

/// `SUM` with one line replaced.
fn fault(line: usize, with: &str) -> Option<(usize, Fault)> {
    let mut lines: Vec<&str> = SUM.lines().collect();
    lines[line] = with;
    verify(&assemble(&lines.join("\n")).expect("parses")).err().map(|e| (e.at, e.fault))
}

#[test]
fn the_verifier_names_the_fault_and_where_it_is() {
    assert_eq!(fault(1, "0: LoadInt r6, 0"), Some((0, Fault::Register)));
    assert_eq!(fault(2, "1: Move r0, r6"), Some((1, Fault::Register)));
    assert_eq!(fault(8, "7: StoreFar far1, r5"), Some((7, Fault::Register)));
    assert_eq!(fault(3, "2: JumpNotLt r4, r2, @11, fb0"), Some((2, Fault::Jump)));
    assert_eq!(fault(3, "2: Jump @2"), Some((2, Fault::Jump)), "a jump back is not charged");
    assert_eq!(fault(6, "5: Loop @7"), Some((5, Fault::Jump)));
    assert_eq!(fault(6, "5: JumpTrue r3, @1"), Some((5, Fault::Jump)), "a conditional jump back is not charged");
    assert_eq!(fault(11, "10: Move r3, r3"), Some((10, Fault::FallsOff)));
    assert_eq!(fault(7, "6: LoadConst r5, k5"), Some((6, Fault::Constant)));
    assert_eq!(fault(7, "6: LoadConstFar r5, k5"), Some((6, Fault::Constant)), "the long index has the same bound");
    assert_eq!(fault(7, "6: LoadConstFar r5, k1"), None);
    assert_eq!(fault(10, "9: CheckHole r5, k1"), Some((9, Fault::Name)));
    assert_eq!(fault(10, "9: CheckHole r5, k3"), Some((9, Fault::Name)));
    let mut longer = assemble(SUM).expect("parses");
    longer.consts[3] = Const::BigInt([1, 0].into());
    assert_eq!(verify(&longer).map_err(|e| (e.at, e.fault)), Err((0, Fault::Shape)), "a zero at the end");
    assert_eq!(fault(4, "3: Add r3, r3, r4, fb3"), Some((3, Fault::Feedback)));
    // The slot shared by the places past a function's last is only for a function that has used all its own.
    assert_eq!(fault(4, "3: Add r3, r3, r4, fb65535"), Some((3, Fault::Feedback)));
    let mut lines: Vec<&str> = SUM.lines().collect();
    lines[4] = "3: Add r3, r3, r4, fb65535";
    let mut full = assemble(&lines.join("\n")).expect("parses");
    full.feedback = sg_bytecode::SHARED_FEEDBACK;
    assert_eq!(verify(&full).map_err(|e| (e.at, e.fault)), Ok(()));
    assert_eq!(fault(4, "3: Closure r3, f0, r1"), Some((3, Fault::Function)));
    assert_eq!(fault(4, "3: Call r3, r3, 1, fb0"), None);
    assert_eq!(fault(4, "3: Call r3, r3, 2, fb0"), Some((3, Fault::Register)), "the window ends past the frame");
    for bad in ["handler 2..2 -> 9 r5", "handler 0..12 -> 9 r5", "handler 0..6 -> 11 r5", "handler 0..6 -> 3 r5", "handler 3..6 -> 2 r5", "handler 0..6 -> 9 r6"] {
        assert_eq!(fault(17, bad), Some((0, Fault::Handler)), "{bad}");
    }
    for bad in ["function f params 5 near 6", "function f params 1 near 257", "function f params 254 near 255"] {
        assert_eq!(fault(0, bad), Some((0, Fault::Shape)), "{bad}");
    }
    assert_eq!(verify(&Function { near: 2, ..Function::default() }).unwrap_err().fault, Fault::Shape);
    // The arguments object has the register after the parameters, and only a mapped one shares anything.
    let head = "function sum params 1 length 1 near 6 far 1 feedback 3";
    assert_eq!(fault(0, &format!("{head} arguments mapped")), None);
    assert_eq!(fault(0, "function f params 4 near 6 far 1 feedback 3 arguments"), Some((0, Fault::Shape)), "no register for the object");
    assert_eq!(fault(0, &format!("{head} mapped")), Some((0, Fault::Shape)), "mapped, and no object");
    let shares = |head: &str, with: &str| {
        let mut lines: Vec<&str> = SUM.lines().collect();
        (lines[0], lines[1]) = (head, with);
        verify(&assemble(&lines.join("\n")).expect("parses")).err().map(|e| (e.at, e.fault))
    };
    assert_eq!(shares(&format!("{head} arguments mapped"), "0: MapArgument r3, r4, 0, 0"), None);
    assert_eq!(shares(&format!("{head} arguments mapped"), "0: MapArgument r3, r4, 1, 0"), Some((0, Fault::Shape)), "not a parameter");
    assert_eq!(shares(&format!("{head} arguments"), "0: MapArgument r3, r4, 0, 0"), Some((0, Fault::Shape)), "the object is not mapped");
}

/// `SUM` with these handlers in place of its own.
fn nesting(handlers: &[&str]) -> Option<(usize, Fault)> {
    let mut lines: Vec<String> = SUM.lines().take(17).map(str::to_owned).collect();
    lines.extend(handlers.iter().map(|h| format!("handler {h} -> 9 r5")));
    verify(&assemble(&lines.join("\n")).expect("parses")).err().map(|e| (e.at, e.fault))
}

/// `Function::handler` takes the first range that holds the instruction, so the table has to say the same thing
/// whichever way it is read.
#[test]
fn two_handler_ranges_are_apart_or_the_one_listed_first_is_inside_the_other() {
    for good in [
        &["2..4", "0..6"][..],
        &["4..6", "0..2"],
        &["0..3", "3..6"],
        &["0..3", "0..6"],
        &["3..6", "0..6"],
        &["2..3", "1..5", "0..6"],
        &["0..2", "3..5", "0..6", "7..8"],
        &["4..5", "0..1", "3..6", "0..2", "0..7"],
    ] {
        assert_eq!(nesting(good), None, "{good:?}");
    }
    assert_eq!(nesting(&["0..6", "2..4"]), Some((1, Fault::Handler)), "the outer range is first, so the inner one never runs");
    assert_eq!(nesting(&["0..4", "2..6"]), Some((1, Fault::Handler)), "they overlap in part");
    assert_eq!(nesting(&["2..6", "0..4"]), Some((1, Fault::Handler)), "they overlap in part");
    assert_eq!(nesting(&["0..6", "0..6"]), Some((1, Fault::Handler)), "the second one never runs");
    assert_eq!(nesting(&["0..6", "0..3"]), Some((1, Fault::Handler)), "outer first, from the same instruction");
    assert_eq!(nesting(&["0..6", "3..6"]), Some((1, Fault::Handler)), "outer first, to the same instruction");
    assert_eq!(nesting(&["0..2", "0..6", "3..5"]), Some((2, Fault::Handler)), "outer before the second of two inside it");
    assert_eq!(nesting(&["2..3", "0..6", "1..5"]), Some((2, Fault::Handler)), "the middle one of three is last");
    assert_eq!(nesting(&["0..2", "4..6", "1..5"]), Some((2, Fault::Handler)), "one range across two that are apart");
}

#[test]
fn positions_are_in_the_order_of_the_code_and_inside_it() {
    let at = |pcs: &[u32]| {
        let mut f = assemble(SUM).expect("parses");
        f.positions = pcs.iter().map(|&pc| Position { pc, line: 1, column: pc + 1 }).collect();
        (verify(&f).err().map(|e| (e.at, e.fault)), f.position(10).map(|p| p.pc))
    };
    assert_eq!(at(&[]), (None, None));
    assert_eq!(at(&[0, 3, 10]), (None, Some(10)));
    assert_eq!(at(&[2, 9]), (None, Some(9)));
    assert_eq!(at(&[3, 0]).0, Some((1, Fault::Position)), "the search in `Function::position` needs them sorted");
    assert_eq!(at(&[0, 3, 3]).0, Some((2, Fault::Position)), "two for one instruction");
    assert_eq!(at(&[0, 11]).0, Some((1, Fault::Position)), "after the last instruction");
}

/// A function holding `f` and nothing else.
fn around(f: Function) -> Function {
    let mut outer = assemble("function f near 2\n0: ReturnUndefined").unwrap();
    outer.functions.push(Rc::new(f));
    outer
}

#[test]
fn functions_nested_as_deep_as_source_can_nest_them_are_checked_without_recursion() {
    let mut f = assemble("function g near 2\n0: Return r2").unwrap();
    for _ in 0..200_000 {
        f = around(f);
    }
    let got = verify(&f).map_err(|e| e.fault);
    // Taken apart from the outside in: dropping it whole recurses as deep as it nests.
    while let Some(inner) = f.functions.pop() {
        f = Rc::try_unwrap(inner).expect("held once");
    }
    assert_eq!(got, Err(Fault::Register), "the fault is in the innermost function");
}

#[test]
fn a_function_many_others_hold_is_checked_once() {
    // Each level holds the one below twice: 2^64 visits if every reference were followed, and with nothing wrong
    // anywhere there is no fault to stop at.
    let mut f = assemble("function g near 2\n0: ReturnUndefined").unwrap();
    for _ in 0..64 {
        f = around(f);
        let again = f.functions[0].clone();
        f.functions.push(again);
    }
    assert_eq!(verify(&f), Ok(()));
}

#[test]
fn a_fault_in_a_nested_function_is_found() {
    let inner = assemble("function g near 2\n0: Return r2").unwrap();
    let mut outer = assemble("function f near 2\n0: ReturnUndefined").unwrap();
    outer.functions.push(Rc::new(inner));
    assert_eq!(verify(&outer).unwrap_err().fault, Fault::Register);
}

#[test]
fn labels_resolve_in_both_directions_and_constants_are_shared() {
    let mut a = Assembler::new();
    let (top, out) = (a.label(), a.label());
    a.bind(top);
    let fb = a.feedback().unwrap();
    a.jump(Op::JumpNotLt { a: 0, b: 1, to: 0, fb }, out);
    a.jump(Op::Loop { to: 0 }, top);
    a.bind(out);
    a.emit(Op::ReturnUndefined {});
    let word = [0x61, 0x62];
    assert_eq!((a.string(&word).unwrap(), a.double(0.0).unwrap(), a.string(&word).unwrap()), (0, 1, 0));
    assert_eq!((a.double(-0.0).unwrap(), a.double(0.0).unwrap()), (2, 1), "the zeros differ");
    let f = Function { near: 2, ..a.finish().unwrap() };
    assert_eq!(f.code[0], Op::JumpNotLt { a: 0, b: 1, to: 1, fb: 0 });
    assert_eq!(f.code[1], Op::Loop { to: 0 });
    assert_eq!(verify(&f), Ok(()));
}

#[test]
fn a_far_compare_and_branch_and_an_unbound_label_are_errors() {
    let far = |n: usize| {
        let mut a = Assembler::new();
        let end = a.label();
        a.jump(Op::JumpLt { a: 0, b: 0, to: 0, fb: 0 }, end);
        (0..n).for_each(|_| a.emit(Op::LoadImm { d: 0, v: Imm::Null }));
        a.bind(end);
        a.finish().map(|f| f.code[0])
    };
    assert_eq!(far(32767), Ok(Op::JumpLt { a: 0, b: 0, to: 32767, fb: 0 }));
    assert_eq!(far(32768), Err(AsmError::JumpTooFar));
    let mut a = Assembler::new();
    let never = a.label();
    a.jump(Op::Jump { to: 0 }, never);
    assert_eq!(a.finish().err(), Some(AsmError::Unbound));
}

#[test]
fn the_inner_handler_wins_and_positions_cover_what_follows_them() {
    let mut a = Assembler::new();
    let l: Vec<_> = (0..4).map(|_| a.label()).collect();
    a.position(1, 1);
    for (i, &label) in l.iter().enumerate() {
        a.bind(label);
        if i == 2 {
            a.position(2, 5);
            a.position(2, 7);
        }
        a.emit(Op::ReturnUndefined {});
    }
    a.handler(l[1], l[2], l[3], 0);
    a.handler(l[0], l[3], l[3], 1);
    a.handler(l[1], l[1], l[3], 2);
    a.position(3, 1);
    let f = Function { near: 2, ..a.finish().unwrap() };
    assert_eq!(f.positions.len(), 2, "a position with no instruction after it is dropped");
    assert_eq!(verify(&f), Ok(()));
    assert_eq!(f.handlers.len(), 2, "an empty range is dropped");
    assert_eq!([0, 1, 2, 3].map(|pc| f.handler(pc).map(|h| h.value)), [Some(1), Some(0), Some(1), None]);
    assert_eq!([0, 1, 2, 3].map(|pc| f.position(pc).map(|p| (p.line, p.column))), [Some((1, 1)), Some((1, 1)), Some((2, 7)), Some((2, 7))]);
}
