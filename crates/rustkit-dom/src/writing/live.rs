//! The trees of `Writing`: `Read` for the page's text read again on the side, `Live` for the document itself.

use super::*;

/// The page's text read again: the nodes get the ids they have in the document.
pub(super) struct Read {
    sink: DocumentSink,
    /// How many bytes were behind the last token, and behind the one that began the text that is not in the tree yet.
    pub left: usize,
    text_left: usize,
    pub stopped_at: Option<NodeId>,
    /// With `keep_places`: each node, and how many bytes were behind the token that made it.
    made: Option<Vec<(usize, NodeId)>>,
}

impl Read {
    pub fn new() -> Self {
        Self { sink: DocumentSink::new(), left: 0, text_left: 0, stopped_at: None, made: None }
    }

    pub fn next_id(&self) -> usize {
        self.sink.doc.next_id.get()
    }

    pub fn keep_places(&mut self) {
        self.made = Some(Vec::new());
    }

    fn noted(&mut self, node: Rc<Node>) -> Rc<Node> {
        if let Some(made) = &mut self.made {
            made.push((self.left, node.id));
        }
        node
    }

    /// Note the text node that was made since the next id was `before`, if there is one.
    fn note_text(&mut self, before: usize) {
        if self.next_id() > before {
            if let Some(made) = &mut self.made {
                made.push((self.text_left, NodeId::new(before)));
            }
        }
    }
}

impl TreeSink for Read {
    type NodeId = Rc<Node>;

    fn document(&mut self) -> Rc<Node> {
        self.sink.document()
    }

    fn at(&mut self, left: usize) {
        self.left = left;
    }

    fn begin_text(&mut self) {
        self.text_left = self.left;
    }

    fn same_node(&self, a: &Rc<Node>, b: &Rc<Node>) -> bool {
        self.sink.same_node(a, b)
    }

    fn append_doctype(&mut self, name: String, public_id: String, system_id: String) {
        self.sink.append_doctype(name, public_id, system_id);
    }

    fn create_element(&mut self, name: String, namespace: Namespace, attrs: Vec<(String, String)>) -> Rc<Node> {
        let node = self.sink.create_element(name, namespace, attrs);
        self.noted(node)
    }

    fn create_comment(&mut self, data: String) -> Rc<Node> {
        let node = self.sink.create_comment(data);
        self.noted(node)
    }

    fn create_processing_instruction(&mut self, target: String, data: String) -> Rc<Node> {
        let node = self.sink.create_processing_instruction(target, data);
        self.noted(node)
    }

    fn append(&mut self, parent: &Rc<Node>, child: Rc<Node>) {
        self.sink.append(parent, child);
    }

    fn insert_before(&mut self, sibling: &Rc<Node>, child: Rc<Node>) {
        self.sink.insert_before(sibling, child);
    }

    fn append_text(&mut self, parent: &Rc<Node>, text: String) {
        let before = self.next_id();
        self.sink.append_text(parent, text);
        self.note_text(before);
    }

    fn insert_text_before(&mut self, sibling: &Rc<Node>, text: String) {
        let before = self.next_id();
        self.sink.insert_text_before(sibling, text);
        self.note_text(before);
    }

    fn parent(&self, node: &Rc<Node>) -> Option<Rc<Node>> {
        self.sink.parent(node)
    }

    fn detach(&mut self, node: &Rc<Node>) {
        self.sink.detach(node);
    }

    fn reparent_children(&mut self, from: &Rc<Node>, to: &Rc<Node>) {
        self.sink.reparent_children(from, to);
    }

    fn add_attrs_if_missing(&mut self, target: &Rc<Node>, attrs: Vec<(String, String)>) {
        self.sink.add_attrs_if_missing(target, attrs);
    }
}

/// The longest text node the parser makes, in UTF-16 units (Chrome's `Text::kDefaultLengthLimit`): many small writes into one
/// place copy no more than this each time.
const MAX_TEXT: usize = 65_536;

/// Its text is one node however long it is, as in Chrome.
fn is_style(node: &Node) -> bool {
    matches!(node.tag_name(), Some("style" | "script"))
}

/// The page as it was parsed, when its rest is read again over the live tree.
struct Before {
    doc: Document,
    /// Its nodes behind the script, in the order they were made (`Read::made`).
    made: Vec<(usize, NodeId)>,
    /// The first of `made` that the last token made or one after it, and the first that `drop_passed` has not looked at.
    now: usize,
    looked_at: usize,
    /// The templates that became the shadow root of their parent (`shadow::attach_declarative`), and that parent.
    roots: HashMap<usize, NodeId>,
}

impl Before {
    fn new(doc: Document, made: Vec<(usize, NodeId)>) -> Self {
        // Of two in one parent the first is the root.
        let mut of_host = HashMap::new();
        doc.traverse(|node| {
            if let (Some(_), Some(host)) = (shadow::declarative_mode(node), node.parent()) {
                of_host.entry(host.id).or_insert(node.id.raw());
            }
        });
        let roots = of_host.into_iter().map(|(host, template)| (template, host)).collect();
        Self { doc, made, now: 0, looked_at: 0, roots }
    }

    /// Node `id` of the page in `doc`. For a template that became a shadow root it is that root: what the page has in the
    /// template is there. The template is out of the tree, and may be freed or not.
    fn of_page(&self, doc: &Document, id: NodeId) -> Option<Rc<Node>> {
        let node = doc.get_node(id);
        if node.as_ref().is_some_and(|node| node.parent().is_some()) {
            return node;
        }
        let host = self.roots.get(&id.raw()).and_then(|host| doc.get_node(*host));
        host.and_then(|host| shadow::declarative_root(&host)).or(node)
    }
}

/// The document's own tree. A node is named by its id: a write to its data makes it another `Rc`.
pub(super) struct Live {
    doc: Rc<Document>,
    contents: Contents,
    /// The parse made the nodes `from..until` behind the running script, or behind the token that is read. Until the parser
    /// comes to one of them (`met`), it is the rest of the page, and what is written goes before it.
    from: usize,
    first: usize,
    until: usize,
    met: HashSet<usize>,
    /// The nodes made for what was written.
    own: HashSet<usize>,
    /// Met, and not yet put anywhere.
    placing: Vec<usize>,
    before: Option<Before>,
    /// How many bytes wait behind the scripts that run.
    pub held: usize,
    left: usize,
    text_left: usize,
    /// A `<head>` or `<body>` of the page that was met before its own tag, and the attributes it was then made with.
    early: Vec<(usize, AttrMap)>,
    /// The first node of the rest in a parent, and the first of those that stand right before a sibling. Looked up, not
    /// searched for: a page can have a parent with very many children.
    rest_in: HashMap<usize, Option<usize>>,
    rest_before: HashMap<usize, Option<usize>>,
    /// For an open element that was freed: not in any tree.
    stand_ins: HashMap<usize, Rc<Node>>,
    /// Nodes of the rest that the page does not make any more.
    pub dropped: HashSet<usize>,
    pub watched: bool,
    pub changes: Vec<Written>,
    arrived: Vec<usize>,
    /// The nodes made since `arrived` was last taken: what goes into one of them has not arrived by itself.
    fresh_from: usize,
}

impl Live {
    pub fn new(doc: Rc<Document>, contents: Contents, from: usize) -> Self {
        Self {
            until: doc.parsed_until.get(),
            fresh_from: doc.next_id.get(),
            doc,
            contents,
            from,
            first: from,
            met: HashSet::new(),
            own: HashSet::new(),
            placing: Vec::new(),
            before: None,
            held: 0,
            left: 0,
            text_left: 0,
            early: Vec::new(),
            rest_in: HashMap::new(),
            rest_before: HashMap::new(),
            stand_ins: HashMap::new(),
            dropped: HashSet::new(),
            watched: false,
            changes: Vec::new(),
            arrived: Vec::new(),
        }
    }

    /// Read the rest of the page over the nodes `read` tells of.
    pub fn take_over(&mut self, read: Read) {
        let Read { mut sink, made, .. } = read;
        sink.finish();
        self.before = Some(Before::new(sink.doc, made.unwrap_or_default()));
    }

    /// Node `id` as the page's text has it: also when a script freed it. Only while the rest is read again.
    pub fn as_parsed(&self, id: NodeId) -> Option<Rc<Node>> {
        self.before.as_ref()?.doc.get_node(id)
    }

    pub fn take_arrived(&mut self) -> Vec<usize> {
        self.fresh_from = self.doc.next_id.get();
        std::mem::take(&mut self.arrived)
    }

    fn is_rest(&self, id: usize) -> bool {
        self.placing.contains(&id) || (self.from..self.until).contains(&id) && !self.met.contains(&id)
    }

    /// Whether the parser has put node `id` where it is: not the rest of the page, and not a script.
    fn is_put(&self, id: usize) -> bool {
        !self.is_unmet(id) && (id < self.until || self.own.contains(&id))
    }

    /// Whether `id` is a node of the page behind the script that the parser has not come to, or has passed.
    fn is_unmet(&self, id: usize) -> bool {
        self.placing.contains(&id) || (self.first..self.until).contains(&id) && !self.met.contains(&id)
    }

    fn node(&mut self, id: usize) -> Rc<Node> {
        let node = match &self.before {
            Some(before) => before.of_page(&self.doc, NodeId::new(id)),
            None => self.doc.get_node(NodeId::new(id)),
        };
        if let Some(node) = node {
            return node;
        }
        let doc = &self.doc;
        let gone = || doc.create_node(NodeType::Element { tag_name: "div".into(), namespace: Namespace::Html.uri().into(), attributes: AttrMap::new() });
        self.stand_ins.entry(id).or_insert_with(gone).clone()
    }

    /// Where the children of `node` are: a template's are its contents.
    fn home(&self, node: Rc<Node>) -> Rc<Node> {
        let template = matches!(&node.node_type, NodeType::Element { tag_name, namespace, .. } if tag_name == "template" && namespace == Namespace::Html.uri());
        if template { (self.contents)(&node) } else { node }
    }

    /// Whether `node` is a child of `parent`.
    pub fn is_in(&self, node: NodeId, parent: NodeId) -> bool {
        self.doc.get_node(node).and_then(|n| n.parent()).is_some_and(|p| p.id == parent)
    }

    /// Move `node` to the end of what `parent` has before the rest of the page.
    pub fn put_back(&mut self, parent: NodeId, node: NodeId) {
        let parent = self.node(parent.raw());
        let next = self.rest_in(&parent);
        self.put(parent, node.raw(), next);
    }

    /// The first node of the rest among `parent`'s children, behind what the parser has put there. What a table does not
    /// take stands before the table also when it comes later.
    fn rest_in(&mut self, parent: &Rc<Node>) -> Option<Rc<Node>> {
        let known = match self.rest_in.get(&parent.id.raw()) {
            Some(None) => return None,
            Some(Some(id)) => self.doc.get_node(NodeId::new(*id)).filter(|n| is_child(n, parent)),
            None => None,
        };
        let mut at = known.or_else(|| {
            let mut last = parent.last_child();
            while let Some(node) = last.take_if(|n| !self.is_put(n.id.raw())) {
                last = node.previous_sibling();
            }
            last.or_else(|| parent.first_child())
        });
        while let Some(node) = at.take_if(|n| !self.is_rest(n.id.raw())) {
            at = node.next_sibling();
        }
        self.rest_in.insert(parent.id.raw(), at.as_ref().map(|n| n.id.raw()));
        at
    }

    /// `sibling`, or the first node of the rest that stands before it with nothing else between: what a table does not
    /// take is put before the table.
    fn rest_before(&mut self, sibling: &Rc<Node>) -> Rc<Node> {
        let known = self.rest_before.get(&sibling.id.raw()).copied();
        if known == Some(None) {
            return sibling.clone();
        }
        let known = known.flatten().and_then(|id| self.doc.get_node(NodeId::new(id)));
        if let Some(node) = known.filter(|n| self.is_rest(n.id.raw())) {
            return node;
        }
        let mut first = sibling.clone();
        while let Some(node) = first.previous_sibling().filter(|n| self.is_rest(n.id.raw())) {
            first = node;
        }
        let found = (first.id != sibling.id).then(|| first.id.raw());
        self.rest_before.insert(sibling.id.raw(), found);
        first
    }

    /// The parser comes to node `id` of the rest.
    fn meet(&mut self, id: usize) -> usize {
        self.met.insert(id);
        self.placing.push(id);
        id
    }

    /// The node of the page that the token with `left` bytes behind it made then, of which `same` is true.
    fn made_before(&mut self, left: usize, same: impl Fn(&NodeType) -> bool) -> Option<usize> {
        let before = self.before.as_ref()?;
        let first = if left == self.left { before.now } else { before.made.partition_point(|(made, _)| *made > left) };
        let mut of_token = before.made[first..].iter().take_while(|(made, _)| *made == left);
        let found = of_token.find(|(_, id)| !self.met.contains(&id.raw()) && before.doc.get_node(*id).is_some_and(|n| same(&n.node_type)));
        let id = found?.1.raw();
        Some(self.meet(id))
    }

    /// What stands before `next`, or last in `parent`, without the nodes that the parser has passed and not met.
    fn previous(&self, next: Option<&Rc<Node>>, parent: &Rc<Node>) -> Option<Rc<Node>> {
        let mut previous = next.map_or_else(|| parent.last_child(), |next| next.previous_sibling());
        while let Some(node) = previous.take_if(|n| self.is_unmet(n.id.raw())) {
            previous = node.previous_sibling();
        }
        previous
    }

    fn made(&mut self, node_type: NodeType) -> usize {
        let node = self.doc.create_node(node_type);
        if let Some(id) = node.get_attribute("id").filter(|v| !v.is_empty()) {
            self.doc.by_id_first(id, &node);
        }
        self.own.insert(node.id.raw());
        node.id.raw()
    }

    /// Whether node `id` of the page is where the parse put it. If not a script took it from there, and it stays where that
    /// script put it.
    fn is_as_parsed(&self, id: usize, node: &Rc<Node>) -> bool {
        let Some(now) = node.parent() else { return false };
        let Some(before) = &self.before else { return true };
        let Some(was) = before.doc.get_node(NodeId::new(id)).and_then(|n| n.parent()) else { return true };
        // No longer there: a script freed it, and has put the node where it is.
        before.of_page(&self.doc, was.id).is_some_and(|was| self.home(was).id == now.id)
    }

    /// Whether `parent` is in the document, or in a shadow tree of it.
    pub fn is_connected(&mut self, parent: Option<usize>) -> bool {
        let Some(parent) = parent else { return true };
        let parent = self.node(parent);
        let mut top = self.home(parent);
        while let Some(above) = top.parent().or_else(|| top.shadow_host()) {
            top = above;
        }
        top.id == self.doc.root.id
    }

    /// Whether node `id` of the rest, which the parser just came to, is to go to `parent` before `next`: not if it is there.
    fn is_to_move(&self, id: usize, node: &Rc<Node>, parent: &Rc<Node>, next: Option<&Rc<Node>>) -> bool {
        if next.is_some_and(|next| next.id == node.id) || !self.is_as_parsed(id, node) {
            return false;
        }
        // In its place: nothing that the parser has put comes after it.
        let mut previous = next.map_or_else(|| parent.last_child(), |next| next.previous_sibling());
        while let Some(node) = previous.take_if(|n| n.id.raw() != id && !self.is_put(n.id.raw())) {
            previous = node.previous_sibling();
        }
        previous.is_none_or(|previous| previous.id.raw() != id)
    }

    fn put(&mut self, parent: Rc<Node>, id: usize, next: Option<Rc<Node>>) {
        let node = self.node(id);
        if let Some(at) = self.placing.iter().rposition(|p| *p == id) {
            let moves = self.is_to_move(id, &node, &parent, next.as_ref());
            self.placing.swap_remove(at);
            if !moves {
                return;
            }
        }
        node.remove_from_parent();
        match &next {
            Some(next) => parent.insert_before(node.clone(), next.clone()),
            None => parent.append_child(node.clone()),
        }
        if id < self.until {
            return;
        }
        if parent.id.raw() < self.fresh_from {
            self.arrived.push(id);
        }
        if self.watched {
            let id_of = |n: Option<Rc<Node>>| n.map(|n| n.id.raw());
            self.changes.push(Written::Node { parent: parent.id.raw(), node: id, previous: id_of(node.previous_sibling()), next: id_of(next) });
        }
    }

    /// Put `text` behind `previous` if that is text, and if the two are not too long for one node.
    fn join(&mut self, previous: Option<Rc<Node>>, text: &str) -> bool {
        let Some(previous) = previous else { return false };
        let NodeType::Text(old) = &previous.node_type else { return false };
        let long = old.len() + text.len() > MAX_TEXT && old.encode_utf16().count() + text.encode_utf16().count() > MAX_TEXT;
        if long && self.before.is_none() && !previous.parent().is_some_and(|p| is_style(&p)) {
            return false;
        }
        if self.watched {
            self.changes.push(Written::Text { node: previous.id.raw(), old: old.clone() });
        }
        self.doc.replace_node_data(previous.id, NodeType::Text(format!("{old}{text}")));
        true
    }

    /// Written `text` for `parent` as Chrome cuts it: no text node is longer than `MAX_TEXT`. The page's own is one node
    /// here, however long.
    fn pieces(&self, text: String, parent: &Node) -> Vec<String> {
        if text.len() <= MAX_TEXT || self.before.is_some() || is_style(parent) {
            return vec![text];
        }
        let (mut pieces, mut piece, mut length) = (Vec::new(), String::new(), 0);
        for c in text.chars() {
            if length + c.len_utf16() > MAX_TEXT {
                pieces.push(std::mem::take(&mut piece));
                length = 0;
            }
            piece.push(c);
            length += c.len_utf16();
        }
        pieces.push(piece);
        pieces
    }

    fn text(&mut self, text: String) -> usize {
        match self.made_before(self.text_left, |t| matches!(t, NodeType::Text(old) if *old == text)) {
            Some(id) => id,
            None => self.made(NodeType::Text(text)),
        }
    }

    /// The page goes on as it was behind what was written into `parent`: text written last and text of the page that
    /// follows it are one node.
    pub fn join_texts(&mut self, parent: Option<usize>) {
        let Some(parent) = parent else { return };
        let parent = self.node(parent);
        let parent = self.home(parent);
        let Some(rest) = self.rest_in(&parent) else { return };
        let written = rest.previous_sibling().filter(|p| p.id.raw() >= self.until);
        if let NodeType::Text(text) = &rest.node_type {
            if self.join(written, text) {
                rest.remove_from_parent();
            }
        }
    }

    /// Take out the nodes of the rest whose tokens have been read and that no token asked for: the page does not make
    /// them now. One that a script put elsewhere stays there.
    pub fn drop_passed(&mut self, all: bool) {
        let Some(mut before) = self.before.take() else { return };
        while let Some((_, id)) = before.made.get(before.looked_at).filter(|(left, _)| all || *left >= self.left) {
            before.looked_at += 1;
            if self.met.contains(&id.raw()) {
                continue;
            }
            self.met.insert(id.raw());
            self.dropped.insert(id.raw());
            let was = before.doc.get_node(*id).and_then(|n| n.parent()).map(|p| p.id.raw());
            // Gone with its parent.
            if was.is_some_and(|was| self.dropped.contains(&was)) {
                continue;
            }
            let was = was.and_then(|was| before.of_page(&self.doc, NodeId::new(was))).map(|was| self.home(was));
            if let (Some(node), Some(was)) = (self.doc.get_node(*id), was) {
                if is_child(&node, &was) {
                    node.remove_from_parent();
                }
            }
        }
        if !all {
            self.before = Some(before);
            return;
        }
        for (id, made) in std::mem::take(&mut self.early) {
            // Its own tag never came.
            let page = before.doc.get_node(NodeId::new(id));
            let (Some(NodeType::Element { attributes: page, .. }), node) = (page.as_ref().map(|n| &n.node_type), self.node(id)) else { continue };
            let NodeType::Element { tag_name, namespace, attributes } = &node.node_type else { continue };
            let mut own = attributes.clone();
            for (name, value) in page.iter().filter(|(name, _)| !made.contains_key(name)) {
                if own.get(name) == Some(value) {
                    own.remove(name);
                }
            }
            if own.len() < attributes.len() {
                let data = NodeType::Element { tag_name: tag_name.clone(), namespace: namespace.clone(), attributes: own };
                self.doc.replace_node_data(node.id, data);
            }
        }
    }

    /// `<head>` or `<body>` of the page behind the script, when the parser makes one: what is written can begin it, and
    /// the page has only one.
    fn page_part(&mut self, made: &NodeType) -> Option<usize> {
        let NodeType::Element { tag_name, namespace, attributes } = made else { return None };
        if !matches!(tag_name.as_str(), "head" | "body") {
            return None;
        }
        // Once the rest is read its own tag makes it, with these attributes if it is the same.
        let early = self.before.is_none();
        let parts = self.doc.document_element()?.children();
        let part = parts.into_iter().find(|n| self.is_rest(n.id.raw()) && if early { n.tag_name() == Some(tag_name) } else { n.node_type == *made })?;
        if let (false, NodeType::Element { attributes: own, .. }) = (attributes.is_empty(), &part.node_type) {
            let mut merged = attributes.clone();
            merged.extend(own.iter().filter(|(name, _)| !attributes.contains_key(name)).map(|(n, v)| (n.clone(), v.clone())));
            let data = NodeType::Element { tag_name: tag_name.clone(), namespace: namespace.clone(), attributes: merged };
            self.doc.replace_node_data(part.id, data);
        }
        if early {
            self.early.push((part.id.raw(), attributes.clone()));
        }
        Some(self.meet(part.id.raw()))
    }
}

fn is_child(node: &Rc<Node>, parent: &Rc<Node>) -> bool {
    node.parent().is_some_and(|p| Rc::ptr_eq(&p, parent))
}

impl TreeSink for Live {
    type NodeId = usize;

    fn document(&mut self) -> usize {
        self.doc.root.id.raw()
    }

    fn at(&mut self, left: usize) {
        let left = left + self.held;
        self.left = left;
        if let Some(before) = &mut self.before {
            while before.made.get(before.now).is_some_and(|(made, _)| *made > left) {
                before.now += 1;
            }
            self.from = before.made.get(before.now).map_or(self.until, |(_, id)| id.raw());
        }
    }

    fn begin_text(&mut self) {
        self.text_left = self.left;
    }

    fn same_node(&self, a: &usize, b: &usize) -> bool {
        a == b
    }

    // A script stands before what is written, and a doctype before it.
    fn append_doctype(&mut self, _name: String, _public_id: String, _system_id: String) {}

    fn create_element(&mut self, name: String, namespace: Namespace, attrs: Vec<(String, String)>) -> usize {
        let attributes: AttrMap = attrs.into_iter().collect();
        let made = NodeType::Element { tag_name: name, namespace: namespace.uri().to_string(), attributes };
        match self.made_before(self.left, |before| *before == made) {
            Some(id) => id,
            None if namespace == Namespace::Html => self.page_part(&made).unwrap_or_else(|| self.made(made)),
            None => self.made(made),
        }
    }

    fn create_comment(&mut self, data: String) -> usize {
        match self.made_before(self.left, |t| matches!(t, NodeType::Comment(old) if *old == data)) {
            Some(id) => id,
            None => self.made(NodeType::Comment(data)),
        }
    }

    fn create_processing_instruction(&mut self, target: String, data: String) -> usize {
        self.made(NodeType::ProcessingInstruction { target, data })
    }

    fn append(&mut self, parent: &usize, child: usize) {
        let parent = self.node(*parent);
        let parent = self.home(parent);
        let next = self.rest_in(&parent);
        self.put(parent, child, next);
    }

    fn insert_before(&mut self, sibling: &usize, child: usize) {
        let sibling = self.node(*sibling);
        if let Some(parent) = sibling.parent() {
            let next = self.rest_before(&sibling);
            self.put(parent, child, Some(next));
        }
    }

    fn append_text(&mut self, parent: &usize, text: String) {
        let node = self.node(*parent);
        let home = self.home(node);
        let next = self.rest_in(&home);
        let mut previous = self.previous(next.as_ref(), &home);
        for text in self.pieces(text, &home) {
            if !self.join(previous.take(), &text) {
                let node = self.text(text);
                self.append(parent, node);
            }
        }
    }

    fn insert_text_before(&mut self, sibling: &usize, text: String) {
        let node = self.node(*sibling);
        let Some(parent) = node.parent() else { return };
        let next = self.rest_before(&node);
        let mut previous = self.previous(Some(&next), &parent);
        for text in self.pieces(text, &parent) {
            if !self.join(previous.take(), &text) {
                let node = self.text(text);
                self.insert_before(sibling, node);
            }
        }
    }

    fn parent(&self, node: &usize) -> Option<usize> {
        self.doc.get_node(NodeId::new(*node))?.parent().map(|p| p.id.raw())
    }

    fn detach(&mut self, node: &usize) {
        let taken = self.node(*node);
        if let Some(at) = self.placing.iter().rposition(|p| p == node) {
            if !self.is_as_parsed(*node, &taken) {
                return;
            }
            self.placing.swap_remove(at);
        }
        taken.remove_from_parent();
    }

    fn reparent_children(&mut self, from: &usize, to: &usize) {
        let from = self.node(*from);
        let mut children = self.home(from).children();
        children.retain(|c| !self.is_unmet(c.id.raw()));
        for child in children {
            child.remove_from_parent();
            self.append(to, child.id.raw());
        }
    }

    fn add_attrs_if_missing(&mut self, target: &usize, attrs: Vec<(String, String)>) {
        let node = self.node(*target);
        let NodeType::Element { tag_name, namespace, attributes } = &node.node_type else { return };
        if self.before.is_some() {
            self.early.retain(|(id, _)| id != target);
        }
        let mut merged = attributes.clone();
        for (name, value) in attrs {
            if !merged.contains_key(&name) {
                if self.watched {
                    self.changes.push(Written::Attribute { node: *target, name: name.clone() });
                }
                merged.insert(name, value);
            }
        }
        if merged.len() > attributes.len() {
            let data = NodeType::Element { tag_name: tag_name.clone(), namespace: namespace.clone(), attributes: merged };
            self.doc.replace_node_data(node.id, data);
        }
    }
}
