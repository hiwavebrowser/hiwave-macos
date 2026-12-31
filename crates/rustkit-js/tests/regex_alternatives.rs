//! Alternatives in a regular expression, few and many: their order, captures, backreferences, empty ones, lookarounds,
//! loops and flags. A list of more than eight compiles as a balanced tree; what it matches is what V8 answers
//! (`regex_alternatives.txt`) on both sides of that length.
use rustkit_js::{spawn_script_thread, JsRuntime, JsValue};

/// What `programs` give, one after the other, on a page's script thread.
fn answers(programs: Vec<String>) -> Vec<String> {
    let run = move || {
        let mut rt = JsRuntime::new().unwrap();
        let mut answers = Vec::new();
        for program in programs {
            answers.push(match rt.evaluate_script(&program) {
                Ok(JsValue::String(value)) => value,
                other => format!("{other:?}"),
            });
        }
        answers
    };
    spawn_script_thread("regex-alternatives", run).unwrap().join().unwrap()
}

#[test]
fn answers_as_v8_for_few_and_many() {
    let mut programs = vec![format!("{}; ''", include_str!("regex_alternatives.js"))];
    let mut wanted = vec![("the questions", "")];
    for line in include_str!("regex_alternatives.txt").lines().skip(1) {
        let (question, answer) = line.rsplit_once(" | ").expect("an answer");
        let (name, n) = question.split_once(" | ").expect("a number of alternatives");
        programs.push(format!("ask({name:?}, {n})"));
        wanted.push((question, answer));
    }
    assert_eq!(wanted.len(), 1 + 14 * 4, "the list lost lines");
    let mut wrong = Vec::new();
    for ((question, answer), got) in wanted.into_iter().zip(answers(programs)) {
        if got != answer {
            wrong.push(format!("{question}\n  V8   {answer}\n  here {got}"));
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn a_list_of_5000_words_compiles_and_matches() {
    let program = "(function () { \
        var words = [], x = 1; \
        while (words.length < 5000) { \
            var w = ''; \
            for (var i = 0; i < 6; i++) { x = (x * 1103515245 + 12345) % 2147483648; w += String.fromCharCode(97 + (x >> 16) % 26); } \
            words.push(w + words.length); \
        } \
        var one = RegExp('^(?:' + words.join('|') + ')$'), all = RegExp('\\\\b(' + words.join('|') + ')\\\\b', 'gi'), found = 0; \
        for (var i = 0; i < 5000; i += 100) found += one.test(words[i]) && !one.test(words[i] + 'x'); \
        var text = words.slice(0, 20).concat('none', words.slice(-20)).join(' ').toUpperCase(); \
        return [found, one.test(words[4999]), one.test('none'), text.match(all).length].join(); \
    })()";
    assert_eq!(answers(vec![program.to_owned()]), ["50,true,false,40"]);
}
