//! Which module's variable an import is, and in which order modules run.
//!
//! This follows the specification's `Link` and `Evaluate` for modules without a top-level `await`. The order in which
//! imports are checked and what an error says are Chrome's. Nothing here calls itself, so no graph is too deep for the
//! native stack.
use sg_bytecode::{Module, Name, Wanted};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

/// A module by its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModuleId(pub(super) u32);

/// What an import or export stands for in the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Binding {
    /// A slot of this module's environment, as [`sg_bytecode::Local`] has it.
    Slot {
        module: ModuleId,
        slot: u16,
        fixed: bool,
    },
    Namespace(ModuleId),
    /// The module has no such export, or `export *` gives it two meanings: only for [`Wanted::Member`].
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    Missing,
    /// Two `export *` give the name different meanings.
    Conflict,
    Cycle,
}

/// Why modules cannot be linked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Fault {
    /// A `SyntaxError`: `name` was asked of `specifier`.
    Name { why: Why, specifier: Name, name: Name },
    /// The host has not said which module this one's request is.
    NotGiven(ModuleId),
}

impl Fault {
    /// Chrome's text for the `SyntaxError`.
    pub(super) fn message(&self) -> Option<Vec<u16>> {
        let Fault::Name { why, specifier, name } = self else { return None };
        let (before, first, between, last, after) = match why {
            Why::Missing => ("The requested module '", specifier, "' does not provide an export named '", name, "'"),
            Why::Conflict => ("The requested module '", specifier, "' contains conflicting star exports for name '", name, "'"),
            Why::Cycle => ("Detected cycle while resolving name '", name, "' in '", specifier, "'"),
        };
        let mut text: Vec<u16> = before.encode_utf16().collect();
        text.extend_from_slice(first);
        text.extend(between.encode_utf16());
        text.extend_from_slice(last);
        text.extend(after.encode_utf16());
        Some(text)
    }
}

/// How far a module's evaluation is. `F` says how one ended that did not finish.
enum State<F> {
    New,
    /// It or a module it waits for is running. `index` counts the modules of the walk; `low` is the lowest index of a
    /// module still under way that this one is known to lead back to.
    Under {
        index: u32,
        low: u32,
    },
    /// DFS completed for this module, and it (or a dependency) is awaiting top-level `await` settlement.
    EvaluatingAsync {
        order: u64,
        pending_deps: u32,
        parents: Vec<ModuleId>,
        started: bool,
        /// Its index, as in [`State::Under`], while its cycle is not closed.
        open: Option<u32>,
    },
    Done,
    Failed(F),
}

struct Node<F> {
    code: Rc<Module>,
    targets: Vec<Option<ModuleId>>,
    /// Its exports that are its own, and those that have been followed to their end.
    known: HashMap<Name, Binding>,
    /// Where in `code.indirect` the others are.
    indirect: HashMap<Name, usize>,
    linked: bool,
    state: State<F>,
    /// The module of its cycle that was reached first, once the cycle is closed: whoever needs one waits for that.
    cycle_root: Option<ModuleId>,
}

/// Every module of a realm.
pub(super) struct Graph<F> {
    nodes: Vec<Node<F>>,
    async_order: u64,
}

/// The question what export `name` of `module` is. `specifier` is what the asking module calls that one.
struct Ask {
    module: ModuleId,
    name: Name,
    specifier: Name,
    /// No answer is an error. It is not one behind `export *`, where another may have the name.
    must: bool,
}

/// A question that waits for the answer to a further one.
enum Open {
    /// The export is another module's: the answer is that one's.
    Same(Ask),
    /// The `export *`s from `next` on are still to be asked.
    Stars { ask: Ask, next: usize, found: Option<Binding> },
}

enum Turn {
    Ask(Ask),
    Answer(Option<Binding>),
}

/// A module to be linked, with what each of its imports is.
pub(super) struct Linked {
    pub(super) module: ModuleId,
    pub(super) imports: Vec<Binding>,
}

/// One evaluation on its way through the graph.
pub(super) struct Walk<F> {
    /// The modules waiting for each other, outermost first, each with next request index and async deps seen.
    path: Vec<(ModuleId, usize, Vec<ModuleId>)>,
    /// The modules under way in the order they were reached. Those of a cycle leave together.
    group: Vec<ModuleId>,
    count: u32,
    failed: Option<F>,
}

pub(super) enum Step<F> {
    /// Run this synchronous module's code, then report with [`Graph::ran`].
    Run(ModuleId),
    /// Start this top-level-`await` module's async code, then report with [`Graph::ran_async`].
    RunAsync(ModuleId),
    End(Result<(), F>),
}

impl<F: Clone> Graph<F> {
    pub(super) fn new() -> Self {
        Graph { nodes: Vec::new(), async_order: 1 }
    }

    /// `None` when there are more modules than numbers.
    pub(super) fn add(&mut self, code: Rc<Module>) -> Option<ModuleId> {
        let id = ModuleId(u32::try_from(self.nodes.len()).ok()?);
        let targets = vec![None; code.requests.len()];
        let known = code.locals.iter().map(|l| (l.export.clone(), Binding::Slot { module: id, slot: l.slot, fixed: l.fixed })).collect();
        let indirect = code.indirect.iter().enumerate().map(|(i, e)| (e.export.clone(), i)).collect();
        self.nodes.push(Node { code, targets, known, indirect, linked: false, state: State::New, cycle_root: None });
        Some(id)
    }

    fn node(&self, id: ModuleId) -> &Node<F> {
        &self.nodes[id.0 as usize]
    }

    fn node_mut(&mut self, id: ModuleId) -> &mut Node<F> {
        &mut self.nodes[id.0 as usize]
    }

    pub(super) fn code(&self, id: ModuleId) -> &Rc<Module> {
        &self.node(id).code
    }

    /// Says which module request `n` of `module` is.
    pub(super) fn set_target(&mut self, module: ModuleId, n: usize, target: ModuleId) {
        self.node_mut(module).targets[n] = Some(target);
    }

    fn target(&self, module: ModuleId, request: u32) -> Result<(ModuleId, Name), Fault> {
        let node = self.node(module);
        let target = node.targets[request as usize].ok_or(Fault::NotGiven(module))?;
        Ok((target, node.code.requests[request as usize].clone()))
    }

    // ---- linking ----

    /// Follows every import of `root` and of what it needs. The modules that are not linked come back with what their
    /// imports are, dependencies first; they are linked when [`Graph::linked`] says so.
    pub(super) fn link(&mut self, root: ModuleId) -> Result<Vec<Linked>, Fault> {
        let mut out: Vec<Linked> = Vec::new();
        let mut seen = HashSet::from([root]);
        let mut path = if self.node(root).linked { Vec::new() } else { vec![(root, 0)] };
        while let Some((module, at)) = path.last_mut() {
            let (module, request) = (*module, *at);
            if request < self.node(module).targets.len() {
                *at += 1;
                let target = self.node(module).targets[request].ok_or(Fault::NotGiven(module))?;
                if !self.node(target).linked && seen.insert(target) {
                    path.push((target, 0));
                }
            } else {
                path.pop();
                out.push(Linked { module, imports: self.check(module)? });
            }
        }
        // Last, because Chrome does not look for these when it links, and what is found is remembered.
        for l in &mut out {
            let code = self.code(l.module).clone();
            for (import, binding) in code.imports.iter().zip(&mut l.imports) {
                if let Wanted::Member(name) = &import.wanted {
                    let (target, specifier) = self.target(l.module, import.request)?;
                    *binding = self.resolve(target, name, &specifier).unwrap_or(Binding::Missing);
                }
            }
        }
        Ok(out)
    }

    pub(super) fn linked(&mut self, modules: &[Linked]) {
        modules.iter().for_each(|l| self.node_mut(l.module).linked = true);
    }

    pub(super) fn is_linked(&self, module: ModuleId) -> bool {
        self.node(module).linked
    }

    /// What each import of `module` is. The first error Chrome finds is the one it reports: it goes through the
    /// imports in the order of their local names, by code unit, and then through the exports as they are written.
    fn check(&mut self, module: ModuleId) -> Result<Vec<Binding>, Fault> {
        let code = self.code(module).clone();
        let mut order: Vec<usize> = (0..code.imports.len()).collect();
        order.sort_by(|&a, &b| code.imports[a].local.cmp(&code.imports[b].local));
        let mut found = Vec::with_capacity(order.len());
        for i in order {
            let import = &code.imports[i];
            let (target, specifier) = self.target(module, import.request)?;
            let binding = match &import.wanted {
                Wanted::Namespace => Binding::Namespace(target),
                Wanted::Export(name) => self.resolve(target, name, &specifier)?,
                Wanted::Member(_) => Binding::Missing,
            };
            found.push((i, binding));
        }
        for export in &code.indirect {
            let (_, specifier) = self.target(module, export.request)?;
            self.resolve(module, &export.export, &specifier)?;
        }
        found.sort_by_key(|(i, _)| *i);
        Ok(found.into_iter().map(|(_, binding)| binding).collect())
    }

    /// The exports a namespace object of `module` shows, in the order of their names. One that `export *` gives two
    /// meanings is left out.
    pub(super) fn exports(&mut self, module: ModuleId) -> Vec<(Name, Binding)> {
        let (mut names, mut seen, mut open) = (BTreeSet::new(), HashSet::from([module]), vec![module]);
        while let Some(at) = open.pop() {
            let node = self.node(at);
            let own = node.code.locals.iter().map(|l| &l.export).chain(node.code.indirect.iter().map(|e| &e.export));
            // `export *` does not pass a `default` on.
            names.extend(own.filter(|name| at == module || !is_default(name)).cloned());
            let targets = node.code.stars.iter().filter_map(|request| node.targets[*request as usize]);
            open.extend(targets.filter(|target| seen.insert(*target)));
        }
        let nobody: Name = Rc::new([]);
        names.into_iter().filter_map(|name| self.resolve(module, &name, &nobody).ok().map(|binding| (name, binding))).collect()
    }

    /// What export `name` of `module` is.
    fn resolve(&mut self, module: ModuleId, name: &Name, specifier: &Name) -> Result<Binding, Fault> {
        let mut seen = HashSet::new();
        let mut open = Vec::new();
        let mut turn = Turn::Ask(Ask { module, name: name.clone(), specifier: specifier.clone(), must: true });
        loop {
            turn = match turn {
                Turn::Ask(ask) => self.look(ask, &mut seen, &mut open)?,
                Turn::Answer(answer) => match open.pop() {
                    Some(Open::Same(ask)) => self.settle(&ask, answer)?,
                    Some(Open::Stars { ask, next, found }) => match (found, answer) {
                        (Some(a), Some(b)) if a != b && ask.must => return Err(fault(Why::Conflict, &ask)),
                        (Some(a), Some(b)) if a != b => Turn::Answer(None),
                        _ => self.stars(ask, next, found.or(answer), &mut open)?,
                    },
                    None => return answer.ok_or_else(|| Fault::Name { why: Why::Missing, specifier: specifier.clone(), name: name.clone() }),
                },
            };
        }
    }

    fn look(&mut self, ask: Ask, seen: &mut HashSet<(ModuleId, Name)>, open: &mut Vec<Open>) -> Result<Turn, Fault> {
        if let Some(known) = self.node(ask.module).known.get(&ask.name) {
            return Ok(Turn::Answer(Some(*known)));
        }
        if !seen.insert((ask.module, ask.name.clone())) {
            return if ask.must { Err(fault(Why::Cycle, &ask)) } else { Ok(Turn::Answer(None)) };
        }
        let Some(&at) = self.node(ask.module).indirect.get(&ask.name) else { return self.stars(ask, 0, None, open) };
        let code = self.code(ask.module).clone();
        let export = &code.indirect[at];
        let (module, specifier) = self.target(ask.module, export.request)?;
        match &export.wanted {
            Wanted::Namespace => self.settle(&ask, Some(Binding::Namespace(module))),
            Wanted::Export(name) | Wanted::Member(name) => {
                open.push(Open::Same(ask));
                Ok(Turn::Ask(Ask { module, name: name.clone(), specifier, must: true }))
            }
        }
    }

    /// Goes on with the `export *`s of a module, which never give a `default`.
    fn stars(&mut self, ask: Ask, next: usize, found: Option<Binding>, open: &mut Vec<Open>) -> Result<Turn, Fault> {
        let request = self.code(ask.module).stars.get(next).copied();
        let Some(request) = request.filter(|_| !is_default(&ask.name)) else { return self.settle(&ask, found) };
        let (module, specifier) = self.target(ask.module, request)?;
        let further = Ask { module, name: ask.name.clone(), specifier, must: false };
        open.push(Open::Stars { ask, next: next + 1, found });
        Ok(Turn::Ask(further))
    }

    fn settle(&mut self, ask: &Ask, answer: Option<Binding>) -> Result<Turn, Fault> {
        match answer {
            Some(binding) => {
                self.node_mut(ask.module).known.insert(ask.name.clone(), binding);
            }
            None if ask.must => return Err(fault(Why::Missing, ask)),
            None => {}
        }
        Ok(Turn::Answer(answer))
    }

    // ---- evaluation ----

    /// Starts the evaluation of a linked module. Only one may be under way.
    pub(super) fn walk(&mut self, root: ModuleId) -> Walk<F> {
        let mut walk = Walk { path: Vec::new(), group: Vec::new(), count: 0, failed: None };
        match &self.node(self.waited_for(root)).state {
            State::New => self.reach(&mut walk, root),
            State::Failed(how) => walk.failed = Some(how.clone()),
            State::Done | State::Under { .. } | State::EvaluatingAsync { .. } => {}
        }
        walk
    }

    fn reach(&mut self, walk: &mut Walk<F>, module: ModuleId) {
        self.node_mut(module).state = State::Under { index: walk.count, low: walk.count };
        walk.count += 1;
        walk.path.push((module, 0, Vec::new()));
        walk.group.push(module);
    }

    fn next_order(&mut self) -> u64 {
        let o = self.async_order;
        self.async_order += 1;
        o
    }

    /// `module` leads back to the module with index `to`.
    fn lower(&mut self, module: ModuleId, to: u32) {
        if let State::Under { low, .. } = &mut self.node_mut(module).state {
            *low = (*low).min(to);
        }
    }

    pub(super) fn next(&mut self, walk: &mut Walk<F>) -> Step<F> {
        loop {
            if let Some(how) = walk.failed.take() {
                return Step::End(Err(how));
            }
            let Some((module, at, _)) = walk.path.last_mut() else { return Step::End(Ok(())) };
            let module = *module;
            let Some(target) = self.node(module).targets.get(*at).copied() else {
                let has_async_deps = !walk.path.last().map_or(true, |(_, _, deps)| deps.is_empty());
                if has_async_deps {
                    self.defer_async(walk);
                    continue;
                }
                if self.node(module).code.has_tla {
                    return Step::RunAsync(module);
                }
                return Step::Run(module);
            };
            *at += 1;
            // Linking has seen to it that every request has its module.
            let Some(target) = target else { continue };
            let target = self.waited_for(target);
            match &self.node(target).state {
                State::New => self.reach(walk, target),
                State::Under { index, .. } => {
                    let index = *index;
                    self.lower(module, index);
                }
                State::EvaluatingAsync { open, .. } => {
                    if let Some(index) = *open {
                        self.lower(module, index);
                    }
                    if let Some((_, _, deps)) = walk.path.last_mut() {
                        if !deps.contains(&target) {
                            deps.push(target);
                        }
                    }
                }
                State::Done => {}
                State::Failed(how) => {
                    let how = how.clone();
                    self.fail(walk, how);
                }
            }
        }
    }

    /// Transitions a module with pending async dependencies into `EvaluatingAsync` (deferred until deps settle).
    fn defer_async(&mut self, walk: &mut Walk<F>) {
        let Some((module, _, deps)) = walk.path.pop() else { return };
        let order = self.next_order();
        let pending_deps = deps.len() as u32;
        self.finish_scc_async(walk, module, order, pending_deps, false);
        for dep in deps {
            if let State::EvaluatingAsync { parents, .. } = &mut self.node_mut(dep).state {
                if !parents.contains(&module) {
                    parents.push(module);
                }
            }
        }
        if let Some((_, _, parent_deps)) = walk.path.last_mut() {
            if !parent_deps.contains(&module) {
                parent_deps.push(module);
            }
        }
    }

    /// The code of the module [`Step::Run`] named has ended.
    pub(super) fn ran(&mut self, walk: &mut Walk<F>, end: Result<(), F>) {
        if let Err(how) = end {
            return self.fail(walk, how);
        }
        let Some((module, _, _)) = walk.path.pop() else { return };
        let State::Under { index, low } = self.node(module).state else { return };
        if low < index {
            // Part of a cycle that an earlier module closes.
            if let Some((parent, _, _)) = walk.path.last() {
                self.lower(*parent, low);
            }
            return;
        }
        self.close_cycle(walk, module);
    }

    /// `root` is done with, and leads back to no module before it: all that were reached since are of its cycle.
    fn close_cycle(&mut self, walk: &mut Walk<F>, root: ModuleId) {
        while let Some(member) = walk.group.pop() {
            let node = self.node_mut(member);
            node.cycle_root = Some(root);
            match &mut node.state {
                State::EvaluatingAsync { open, .. } => *open = None,
                state => *state = State::Done,
            }
            if member == root {
                break;
            }
        }
    }

    /// The top-level-`await` module [`Step::RunAsync`] named has started its Promise.
    pub(super) fn ran_async(&mut self, walk: &mut Walk<F>, end: Result<(), F>) {
        if let Err(how) = end {
            return self.fail(walk, how);
        }
        let Some((module, _, _)) = walk.path.pop() else { return };
        let order = self.next_order();
        self.finish_scc_async(walk, module, order, 0, true);
        if let Some((_, _, parent_deps)) = walk.path.last_mut() {
            if !parent_deps.contains(&module) {
                parent_deps.push(module);
            }
        }
    }

    fn finish_scc_async(&mut self, walk: &mut Walk<F>, module: ModuleId, order: u64, pending_deps: u32, started: bool) {
        let State::Under { index, low } = self.node(module).state else { return };
        self.node_mut(module).state = State::EvaluatingAsync { order, pending_deps, parents: Vec::new(), started, open: Some(index) };
        if low == index {
            self.close_cycle(walk, module);
        } else if let Some((parent, _, _)) = walk.path.last() {
            self.lower(*parent, low);
        }
    }

    /// The module whose end is that of `module`.
    fn waited_for(&self, module: ModuleId) -> ModuleId {
        self.node(module).cycle_root.unwrap_or(module)
    }

    pub(super) fn is_evaluating_async(&self, module: ModuleId) -> bool {
        matches!(self.node(self.waited_for(module)).state, State::EvaluatingAsync { .. })
    }

    pub(super) fn state_result(&self, module: ModuleId) -> Option<Result<(), F>> {
        match &self.node(self.waited_for(module)).state {
            State::Done => Some(Ok(())),
            State::Failed(how) => Some(Err(how.clone())),
            _ => None,
        }
    }

    pub(super) fn async_mark_started(&mut self, module: ModuleId) {
        if let State::EvaluatingAsync { started, .. } = &mut self.node_mut(module).state {
            *started = true;
        }
    }

    /// Marks `module` `Done` and adds any newly unblocked parents (keyed by async order) to `ready`.
    pub(super) fn async_fulfilled(&mut self, module: ModuleId, ready: &mut BTreeMap<u64, ModuleId>) {
        // One that failed with its cycle meanwhile stays so.
        let State::EvaluatingAsync { parents, .. } = &mut self.node_mut(module).state else { return };
        let parents = std::mem::take(parents);
        self.node_mut(module).state = State::Done;
        for parent in parents {
            if let State::EvaluatingAsync { order, pending_deps, started, .. } = &mut self.node_mut(parent).state {
                *pending_deps = pending_deps.saturating_sub(1);
                if *pending_deps == 0 && !*started {
                    ready.insert(*order, parent);
                }
            }
        }
    }

    /// Marks `module` and all transitive `EvaluatingAsync` parents as `Failed(how)`.
    pub(super) fn async_rejected(&mut self, module: ModuleId, how: F) {
        let mut stack = vec![module];
        while let Some(m) = stack.pop() {
            if matches!(self.node(m).state, State::Done | State::Failed(_)) {
                continue;
            }
            let prev = std::mem::replace(&mut self.node_mut(m).state, State::Failed(how.clone()));
            if let State::EvaluatingAsync { parents, .. } = prev {
                stack.extend(parents);
            }
        }
    }

    /// Everything still under way has failed the same way, and for good: a module's code runs once.
    fn fail(&mut self, walk: &mut Walk<F>, how: F) {
        for member in walk.group.drain(..) {
            self.node_mut(member).state = State::Failed(how.clone());
        }
        walk.path.clear();
        walk.failed = Some(how);
    }
}

fn is_default(name: &[u16]) -> bool {
    name.iter().copied().eq("default".encode_utf16())
}

fn fault(why: Why, ask: &Ask) -> Fault {
    Fault::Name { why, specifier: ask.specifier.clone(), name: ask.name.clone() }
}

#[cfg(test)]
mod tests;
