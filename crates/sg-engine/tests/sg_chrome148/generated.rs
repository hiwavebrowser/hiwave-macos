//! Generated programs.
use super::*;

/// Generates programs that end: loops are bounded and functions call only earlier ones.
struct Gen {
    state: u64,
    names: Vec<String>,
    functions: usize,
    next: usize,
    /// Inside a loop or function, where a string must not be able to double each time.
    numeric: bool,
}

impl Gen {
    fn below(&mut self, n: usize) -> usize {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        (self.state >> 11) as usize % n
    }

    fn pick(&mut self, list: &[&str]) -> String {
        list[self.below(list.len())].to_owned()
    }

    fn name(&mut self) -> String {
        let i = self.below(self.names.len());
        self.names[i].clone()
    }

    fn expr(&mut self, depth: usize) -> String {
        if depth == 0 || self.below(5) == 0 {
            return match self.below(3) {
                0 => self.pick(&["0", "1", "-1", "2", "7", "2147483647", "-2147483648", "0.5", "-0", "1e10", "NaN", "null", "undefined", "true", "false", "'3'", "'a'", "''", "'0x1f'"]),
                _ => self.name(),
            };
        }
        let d = depth - 1;
        match self.below(12) {
            0..=4 => {
                let op = self.pick(&["+", "+", "-", "*", "/", "%", "&", "|", "^", "<<", ">>", ">>>", "<", "<=", ">", ">=", "==", "!=", "===", "!=="]);
                format!("({} {op} {})", self.expr(d), self.expr(d))
            }
            5 => format!("({} {} {})", self.expr(d), self.pick(&["&&", "||", ","]), self.expr(d)),
            6 => format!("({} ? {} : {})", self.expr(d), self.expr(d), self.expr(d)),
            7 => format!("{}({})", self.pick(&["-", "+", "~", "!", "typeof ", "void "]), self.expr(d)),
            8 => format!("({} = {})", self.name(), self.value(d)),
            9 => {
                let name = self.name();
                self.pick(&["(N++)", "(N--)", "(++N)", "(--N)"]).replace('N', &name)
            }
            10 if self.functions > 0 => format!("f{}({}, {})", self.below(self.functions), self.value(d), self.value(d)),
            _ => format!("`${{{}}}|${{{}}}`", self.expr(d), self.expr(d)),
        }
    }

    /// An expression for storing or passing on.
    fn value(&mut self, depth: usize) -> String {
        let e = self.expr(depth);
        if self.numeric { format!("({e}) {}", self.pick(&["| 0", "* 0.5", "- 1", "% 1000"])) } else { e }
    }

    fn statements(&mut self, depth: usize, in_function: bool) -> String {
        let scope = self.names.len();
        let mut out = String::new();
        for _ in 0..1 + self.below(4) {
            out += &self.statement(depth, in_function);
        }
        self.names.truncate(scope);
        out
    }

    fn declare(&mut self, keyword: &str) -> String {
        let name = format!("v{}", self.next);
        self.next += 1;
        // Now and then the initialiser names the binding itself.
        let early = self.below(20) == 0;
        if early {
            self.names.push(name.clone());
        }
        let text = format!("{keyword} {name} = {};\n", self.value(2));
        if !early {
            self.names.push(name);
        }
        text
    }

    fn statement(&mut self, depth: usize, in_function: bool) -> String {
        if depth == 0 {
            return format!("print({}, {});\n", self.expr(2), self.name());
        }
        let d = depth - 1;
        match self.below(13) {
            0 | 1 => format!("{} {} {};\n", self.name(), self.pick(&["=", "-=", "*=", "|=", "&&=", "??="]), self.value(3)),
            2 => self.declare("let"),
            3 => self.declare("const"),
            4 => format!("if ({}) {{\n{}}} else {{\n{}}}\n", self.expr(3), self.statements(d, in_function), self.statements(d, in_function)),
            5 | 6 => {
                let outer = std::mem::replace(&mut self.numeric, true);
                let (i, n) = (format!("i{}", self.next), 1 + self.below(4));
                self.next += 1;
                let exit = if self.below(3) == 0 { format!("if ({}) {};\n", self.expr(2), self.pick(&["break", "continue"])) } else { String::new() };
                let body = self.statements(d, in_function);
                // The closure sees each turn's own variable.
                let text = format!("let g{i} = () => 0; for (let {i} = 0; {i} < {n}; {i}++) {{ if ({i} == 1) g{i} = () => {i}++;\n{exit}{body}}} print(g{i}(), g{i}());\n");
                self.numeric = outer;
                text
            }
            7 => {
                let catch = format!("catch (e) {{ print('caught', typeof e);\n{}}}", self.statements(d, in_function));
                let finally = format!("finally {{ print('finally');\n{}}}", self.statements(d, in_function));
                let after = match self.below(3) {
                    0 => catch,
                    1 => finally,
                    _ => format!("{catch} {finally}"),
                };
                format!("try {{\n{}}} {after}\n", self.statements(d, in_function))
            }
            8 => format!("if ({}) throw {};\n", self.expr(2), self.expr(1)),
            9 => {
                let cases: String = (0..3).map(|_| format!("case {}: {}{}", self.expr(1), self.statements(d, in_function), self.pick(&["break;\n", ""]))).collect();
                format!("switch ({}) {{ {cases} default: {} }}\n", self.expr(2), self.statements(d, in_function))
            }
            10 if in_function => format!("if ({}) return {};\n", self.expr(2), self.value(2)),
            11 => format!("(() => {{ {} }})();\n", self.statements(d, false)),
            _ => format!("print({}, {});\n", self.expr(3), self.expr(2)),
        }
    }

    fn program(seed: u64) -> String {
        let mut g = Gen { state: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1, names: vec!["a".into(), "b".into()], functions: 0, next: 0, numeric: false };
        let mut out = String::from("var a = 1, b = 'x';\n");
        for i in 0..1 + g.below(3) {
            let names = std::mem::replace(&mut g.names, vec!["a".into(), "p".into(), "q".into()]);
            g.numeric = true;
            let default = if g.below(3) == 0 { " = p" } else { "" };
            let body = g.statements(2, true);
            out += &format!("function f{i}(p, q{default}) {{\n{body}return {};\n}}\n", { g.names = vec!["p".into(), "q".into()]; g.value(2) });
            (g.numeric, g.names, g.functions) = (false, names, i + 1);
        }
        out + &g.statements(3, false) + &g.statements(3, false)
    }
}

#[test]
fn generated_programs_answer_as_chrome_does() {
    let count = std::env::var("SG_GENERATE").ok().and_then(|n| n.parse().ok()).unwrap_or(300);
    let seed = std::env::var("SG_SEED").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
    let programs: Vec<String> = (seed..seed + count).map(Gen::program).collect();
    // The recorded answers are for the seeds every run uses; another seed has only the fork to go by.
    if (seed, count) == (1, 300) {
        as_chrome("GENERATED", programs);
    } else {
        same(programs);
    }
}
