//! The stylesheet parser answers however deeply a sheet nests blocks or `@supports` conditions.
//! Where Chrome for Testing 148.0.7778.216 answers, the answer is Chrome's
//! (`tools/parity_oracle/css_nesting_depth_more_log.mjs`,
//! `docs/diagnostics/2026-12-02/css_nesting_depth/cft148_more.txt`). Each deep case runs on a
//! thread with an 8 MB stack (a main thread's). Runs in `cargo test -p rustkit-cssparser`.

use rustkit_cssparser::parse_stylesheet;

fn rules_on_main_sized_stack(css: String) -> usize {
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || parse_stylesheet(&css).map(|ast| ast.rules.len()).unwrap_or(0))
        .unwrap()
        .join()
        .unwrap()
}

fn nested_media(n: usize) -> String {
    format!("{}#t {{ color: green }}{}", "@media all { ".repeat(n), " }".repeat(n))
}

fn nested_rules(n: usize) -> String {
    format!("#t {{ {}color: green{} }}", "& { ".repeat(n), " }".repeat(n))
}

fn supports(condition: &str) -> String {
    format!("@supports {condition} {{ #t {{ color: green }} }}")
}

#[test]
fn nested_blocks_at_a_sane_depth_apply_as_in_chrome() {
    // Chrome 148: 1 to 5000 nested @media blocks, and 1 to 1000 nested style rules, apply.
    assert_eq!(rules_on_main_sized_stack(nested_media(50)), 1);
    assert_eq!(rules_on_main_sized_stack(nested_rules(50)), 1);
}

#[test]
fn deeply_nested_blocks_get_an_answer() {
    let _ = rules_on_main_sized_stack(nested_media(100_000));
    let _ = rules_on_main_sized_stack(nested_rules(100_000));
}

#[test]
fn supports_conditions_in_parentheses_decide_as_in_chrome_at_any_depth() {
    // Chrome 148: `(((display: block)))` 10000 deep is true; `not (not (... (display: nonsense)))`
    // is true with one `not` and false with 10000.
    let parens = |n: usize| format!("{}display: block{}", "(".repeat(n), ")".repeat(n));
    assert_eq!(rules_on_main_sized_stack(supports(&parens(10_000))), 1);
    assert_eq!(rules_on_main_sized_stack(supports("not (display: nonsense)")), 1);
    let not_chain = |n: usize| format!("not {}(display: nonsense){}", "(not ".repeat(n - 1), ")".repeat(n - 1));
    assert_eq!(rules_on_main_sized_stack(supports(&not_chain(10_000))), 0);
}

#[test]
fn deeply_nested_supports_conditions_get_an_answer() {
    let deep = format!("{}display: block{}", "(".repeat(100_000), ")".repeat(100_000));
    let _ = rules_on_main_sized_stack(supports(&deep));
}

/// A nested rule that names its parent twice, nested `n` deep: each level's selector is twice its parent's.
fn doubling_rules(n: usize) -> String {
    format!(".a {{ {}color: green{} }}", "&& { ".repeat(n), " }".repeat(n))
}

#[test]
fn a_nested_selector_that_doubles_at_each_level_stays_bounded() {
    // Three levels: `.a.a.a.a.a.a.a.a`, eight of them, as written out.
    let css = doubling_rules(3);
    let ast = parse_stylesheet(&css).unwrap();
    assert_eq!(ast.rules.iter().map(|r| r.selector.as_str()).collect::<Vec<_>>(), [".a.a.a.a.a.a.a.a"]);
    // Twenty levels would be a selector of two megabytes, and each level up to it is parsed again: a sheet of
    // a hundred and thirty bytes must not cost that. Past the bound the rule is left out; nothing longer is kept.
    // Chrome for Testing 148.0.7778.216 applies the rule at 3, 12, 16 and 20 levels (it does not expand the
    // text), and gave no answer in two minutes for a sheet holding 40 and 99 levels: from 16 levels on, leaving
    // the rule out is a stated difference.
    let (rules, longest) = std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(|| {
            let ast = parse_stylesheet(&doubling_rules(20)).unwrap();
            (ast.rules.len(), ast.rules.iter().map(|r| r.selector.len()).max().unwrap_or(0))
        })
        .unwrap()
        .join()
        .unwrap();
    assert!(longest <= 64 * 1024, "{rules} rules, the longest selector {longest} bytes");
}

#[test]
fn many_nested_selectors_under_the_bound_for_one_are_bounded_together() {
    // Fourteen doubling levels make a selector of 32 KiB, under the bound for one selector; a thousand rules
    // nested in it would each carry it again: 32 MiB of selector text from a sheet of about 14 KiB. The sheet's
    // total stops that: the rules past it are left out.
    let siblings: String = (0..1000).map(|i| format!("& .b{i} {{ color: red }} ")).collect();
    let css = format!(".a {{ {}{siblings}{} }}", "&& { ".repeat(14), " }".repeat(14));
    let total = std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || parse_stylesheet(&css).unwrap().rules.iter().map(|r| r.selector.len()).sum::<usize>())
        .unwrap()
        .join()
        .unwrap();
    assert!(total <= 4 * 1024 * 1024, "{total} bytes of selectors");
    // A sheet after it starts from nothing: the total is one sheet's.
    assert_eq!(parse_stylesheet(".a { & .b { color: red } }").unwrap().rules.len(), 1);
}
