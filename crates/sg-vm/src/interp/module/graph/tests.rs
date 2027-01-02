use super::*;
use sg_bytecode::{Import, Indirect, Local};

fn name(text: &str) -> Name {
    text.encode_utf16().collect()
}

/// A module's text, as far as the graph needs it. Its specifiers are the numbers of the modules.
#[derive(Default)]
struct Text(Module);

impl Text {
    fn request(&mut self, of: usize) -> u32 {
        let of = name(&of.to_string());
        let at = self.0.requests.iter().position(|r| *r == of).unwrap_or_else(|| {
            self.0.requests.push(of);
            self.0.requests.len() - 1
        });
        at as u32
    }

    fn needs(mut self, of: usize) -> Self {
        self.request(of);
        self
    }

    fn import(mut self, what: &str, of: usize, local: &str) -> Self {
        let request = self.request(of);
        self.0.imports.push(Import { request, wanted: Wanted::Export(name(what)), local: name(local) });
        self
    }

    fn exports(mut self, what: &str) -> Self {
        let slot = self.0.locals.len() as u16;
        self.0.locals.push(Local { export: name(what), slot, fixed: false });
        self
    }

    fn passes(mut self, what: &str, of: usize, export: &str) -> Self {
        let request = self.request(of);
        self.0.indirect.push(Indirect { export: name(export), request, wanted: Wanted::Export(name(what)) });
        self
    }

    /// Has a top-level `await`.
    fn waits(mut self) -> Self {
        self.0.has_tla = true;
        self
    }

    fn all(mut self, of: usize) -> Self {
        let request = self.request(of);
        self.0.stars.push(request);
        self
    }
}

fn text() -> Text {
    Text::default()
}

fn graph(texts: Vec<Text>) -> Graph<&'static str> {
    let mut graph = Graph::new();
    let ids: Vec<ModuleId> = texts.into_iter().map(|t| graph.add(Rc::new(t.0)).unwrap()).collect();
    for &id in &ids {
        for (n, specifier) in graph.code(id).requests.clone().iter().enumerate() {
            let target: usize = String::from_utf16_lossy(specifier).parse().unwrap();
            graph.set_target(id, n, ids[target]);
        }
    }
    graph
}

const ROOT: ModuleId = ModuleId(0);

fn message(graph: &mut Graph<&'static str>) -> String {
    let fault = graph.link(ROOT).err().expect("this cannot be linked");
    String::from_utf16_lossy(&fault.message().unwrap())
}

/// Evaluates `root`, where the code of `bad` fails, and says which code ran.
fn run(graph: &mut Graph<&'static str>, root: u32, bad: Option<u32>) -> (Vec<u32>, Result<(), &'static str>) {
    let mut ran = Vec::new();
    let mut walk = graph.walk(ModuleId(root));
    loop {
        match graph.next(&mut walk) {
            Step::End(end) => return (ran, end),
            Step::Run(id) => {
                ran.push(id.0);
                graph.ran(&mut walk, if bad == Some(id.0) { Err("stopped") } else { Ok(()) });
            }
            Step::RunAsync(id) => {
                ran.push(id.0);
                graph.ran_async(&mut walk, if bad == Some(id.0) { Err("stopped") } else { Ok(()) });
            }
        }
    }
}

#[test]
fn no_graph_is_too_deep() {
    const N: usize = 100_000;
    // Each module passes on what the next one exports, and the last one leads back to the first.
    let mut texts: Vec<Text> = (0..N - 1).map(|i| text().passes("x", i + 1, "x")).collect();
    texts.push(text().exports("x").needs(0));
    texts[0] = text().import("x", 1, "x");
    let mut graph = graph(texts);
    let linked = graph.link(ROOT).unwrap();
    assert_eq!(linked.len(), N);
    assert_eq!(linked[N - 1].imports, [Binding::Slot { module: ModuleId(N as u32 - 1), slot: 0, fixed: false }]);
    let (ran, end) = run(&mut graph, 0, None);
    assert_eq!(end, Ok(()));
    assert!(ran.iter().copied().eq((0..N as u32).rev()));
    assert_eq!(run(&mut graph, 0, None), (vec![], Ok(())), "each runs once");
}

#[test]
fn a_name_that_two_modules_pass_on_is_one_binding() {
    // The two ways to module 3 meet there, which is neither a cycle nor a conflict.
    let mut graph = graph(vec![text().import("x", 1, "x"), text().all(2).all(4), text().passes("x", 3, "x"), text().exports("x"), text().passes("x", 3, "x")]);
    let linked = graph.link(ROOT).unwrap();
    assert_eq!(linked.last().unwrap().imports, [Binding::Slot { module: ModuleId(3), slot: 0, fixed: false }]);
}

#[test]
fn errors_are_chrome_s_and_link_nothing() {
    // The import whose local name comes first is the one that is reported, not the one written first.
    let mut missing = graph(vec![text().import("p", 1, "b").import("q", 1, "a"), text()]);
    let expected = "The requested module '1' does not provide an export named 'q'";
    assert_eq!((message(&mut missing), message(&mut missing)), (expected.to_owned(), expected.to_owned()));
    let mut conflict = graph(vec![text().import("x", 1, "x"), text().all(2).all(3), text().exports("x"), text().exports("x")]);
    assert_eq!(message(&mut conflict), "The requested module '1' contains conflicting star exports for name 'x'");
    let mut cycle = graph(vec![text().needs(1), text().passes("x", 2, "x"), text().passes("x", 1, "x")]);
    assert_eq!(message(&mut cycle), "Detected cycle while resolving name 'x' in '2'");
    let mut default = graph(vec![text().import("default", 1, "d"), text().all(2), text().exports("default")]);
    assert_eq!(message(&mut default), "The requested module '1' does not provide an export named 'default'");
}

#[test]
fn a_request_without_a_module_is_no_syntax_error() {
    let mut graph: Graph<&str> = Graph::new();
    let id = graph.add(Rc::new(text().needs(1).0)).unwrap();
    let fault = graph.link(id).err().unwrap();
    assert_eq!((fault.message(), fault), (None, Fault::NotGiven(id)));
}

#[test]
fn a_module_that_was_stopped_stays_stopped() {
    let end = Err("stopped");
    // Alone.
    let mut alone = graph(vec![text()]);
    alone.link(ROOT).unwrap();
    assert_eq!(run(&mut alone, 0, Some(0)), (vec![0], end));
    assert_eq!(run(&mut alone, 0, None), (vec![], end));
    // As a dependency: 1 had finished and stays so, 2 was stopped, 3 was never reached and still can run.
    let mut needed = graph(vec![text().needs(1).needs(2).needs(3), text(), text(), text()]);
    needed.link(ROOT).unwrap();
    assert_eq!(run(&mut needed, 0, Some(2)), (vec![1, 2], end));
    assert_eq!(run(&mut needed, 0, None), (vec![], end));
    assert_eq!(run(&mut needed, 1, None), (vec![], Ok(())));
    assert_eq!(run(&mut needed, 3, None), (vec![3], Ok(())));
    // In a cycle of 1 and 2: the code of 2 had ended, but it belongs to the cycle. 3 does not.
    let mut cycle = graph(vec![text().needs(1), text().needs(2), text().needs(3).needs(1), text()]);
    cycle.link(ROOT).unwrap();
    assert_eq!(run(&mut cycle, 0, Some(1)), (vec![3, 2, 1], end));
    for module in 0..3 {
        assert_eq!(run(&mut cycle, module, None), (vec![], end));
    }
    assert_eq!(run(&mut cycle, 3, None), (vec![], Ok(())));
}

/// The `await` of `module` is over. Says which modules may run now, and lets each end at once.
fn go_on(graph: &mut Graph<&'static str>, module: u32) -> Vec<u32> {
    let (mut ready, mut ran) = (BTreeMap::new(), Vec::new());
    graph.async_fulfilled(ModuleId(module), &mut ready);
    while let Some((_, id)) = ready.pop_first() {
        ran.push(id.0);
        graph.async_fulfilled(id, &mut ready);
    }
    ran
}

fn outcomes(graph: &Graph<&'static str>, modules: std::ops::Range<u32>) -> Vec<Option<Result<(), &'static str>>> {
    modules.map(|id| graph.state_result(ModuleId(id))).collect()
}

#[test]
fn a_cycle_ends_when_the_module_that_closes_it_does() {
    // 0 waits, and 1 leads back to it. 2 comes later and needs only 1.
    let mut two = graph(vec![text().needs(1).waits(), text().needs(0), text().needs(1)]);
    two.link(ROOT).unwrap();
    two.link(ModuleId(2)).unwrap();
    assert_eq!(run(&mut two, 0, None), (vec![1, 0], Ok(())));
    assert_eq!(outcomes(&two, 0..2), [None; 2]);
    assert!(two.is_evaluating_async(ModuleId(1)));
    assert_eq!(run(&mut two, 2, None), (vec![], Ok(())), "2 waits for the cycle");
    assert_eq!(go_on(&mut two, 0), [2]);
    assert_eq!(outcomes(&two, 0..3), [Some(Ok(())); 3]);

    // The same when it fails.
    let mut fails = graph(vec![text().needs(1).waits(), text().needs(0)]);
    fails.link(ROOT).unwrap();
    run(&mut fails, 0, None);
    fails.async_rejected(ROOT, "thrown");
    assert_eq!(outcomes(&fails, 0..2), [Some(Err("thrown")); 2]);
}

#[test]
fn a_module_that_waits_is_of_its_cycle_until_that_closes() {
    // 1 waits and leads back to 0; 2 is in the cycle only by way of 1.
    let texts = || vec![text().needs(1).needs(2), text().needs(0).waits(), text().needs(1)];
    let mut whole = graph(texts());
    whole.link(ROOT).unwrap();
    assert_eq!(run(&mut whole, 0, None), (vec![1], Ok(())));
    assert_eq!(outcomes(&whole, 0..3), [None; 3]);
    assert_eq!(go_on(&mut whole, 1), [2, 0]);
    assert_eq!(outcomes(&whole, 0..3), [Some(Ok(())); 3]);

    // 2 stops the walk while 1 waits: the cycle has failed, and the end of the `await` does not change that.
    let mut stopped = graph(vec![text().needs(1).needs(2), text().needs(0).waits(), text()]);
    stopped.link(ROOT).unwrap();
    assert_eq!(run(&mut stopped, 0, Some(2)), (vec![1, 2], Err("stopped")));
    assert_eq!(go_on(&mut stopped, 1), Vec::<u32>::new());
    assert_eq!(outcomes(&stopped, 0..3), [Some(Err("stopped")); 3]);
}

#[test]
fn a_namespace_shows_every_export_that_has_one_meaning() {
    let mut graph = graph(vec![
        text().exports("own").exports("default").exports("both").passes("x", 1, "renamed").all(1).all(2),
        text().exports("x").exports("both").exports("twice").exports("default").all(0),
        text().exports("twice").exports("B").exports("x2").all(2),
    ]);
    assert!(graph.link(ROOT).is_ok());
    let names = |graph: &mut Graph<_>, of| graph.exports(ModuleId(of)).iter().map(|(name, _)| String::from_utf16_lossy(name)).collect::<Vec<_>>().join(" ");
    assert_eq!(names(&mut graph, 0), "B both default own renamed x x2");
    assert_eq!(names(&mut graph, 1), "B both default own renamed twice x x2");
    assert_eq!(names(&mut graph, 2), "B twice x2");
}

#[test]
fn a_member_that_is_no_export_is_missing_and_no_fault() {
    let mut main = text().import("x", 1, "x");
    for name in ["x", "none", "twice"] {
        main.0.imports.push(Import { request: 0, wanted: Wanted::Member(self::name(name)), local: self::name(name) });
    }
    let mut graph = graph(vec![main, text().exports("x").all(2).all(3), text().exports("twice"), text().exports("twice")]);
    let linked = graph.link(ROOT).ok().unwrap();
    let x = Binding::Slot { module: ModuleId(1), slot: 0, fixed: false };
    assert_eq!(linked.last().unwrap().imports, [x, x, Binding::Missing, Binding::Missing]);
}
