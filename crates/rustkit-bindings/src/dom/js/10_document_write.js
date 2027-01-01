
    // ---- document.write (HTML §8.4.3), for a script that the parser waits for: what it writes is read at once, where
    // the parser is, and a script in it runs before `write` returns, or the parser waits for it and the engine runs it
    // (dom/written.rs). docs/design/DOCUMENT_WRITE.md says what is not here: a write after the document was parsed.
    var parseJson = JSON.parse, warnOf = g.console && g.console.warn, runScript = __rk.runDocumentScript;
    var LATE = "Failed to execute 'write' on 'Document': It isn't possible to write into a document from an asynchronously-loaded external script unless it is explicitly opened.";
    // Read on to the next script and run it. `false`: there is nothing more to read now.
    function readWritten() {
        var mutation = HOOKS.mutation, told = N.writing('read', !!mutation);
        domVersion++;
        if (typeof told !== 'string') return false;
        told = parseJson(told);
        if (mutation && told.changes.length) mutation.parsed(told.changes, wrap);
        if (HOOKS.slots) HOOKS.slots();
        if (HOOKS.parsed || (told.frames && HOOKS.frames)) {
            for (var i = 0; i < told.came.length; i++) {
                var node = wrap(told.came[i]);
                if (told.frames && HOOKS.frames) HOOKS.frames.parsed(node);
                if (HOOKS.parsed) HOOKS.parsed(node);
            }
        }
        if (told.script === null) return false;
        var level = N.writing('enter', told.script), was = currentScript;
        currentScript = wrap(told.script);
        try {
            runScript(N.writing('text', told.script));
        } catch (e) {
            __rk.reportError(e);
        } finally {
            currentScript = was;
            N.writing('leave', level);
        }
        return true;
    }
    __rk.readWritten = readWritten;
    function writeText(d, args, end) {
        var text = '';
        docStateOf(d);
        // Not by the global `String`, which a page may replace. A symbol throws.
        for (var i = 0; i < args.length; i++) text += `${args[i]}`;
        if (d !== doc) return void __rk.unsupported('Document', 'write (another document)');
        var how = N.writing('write', text + end);
        if (how === 0) while (readWritten());
        else if (how === 2) __rk.unsupported('Document', 'write (too much written)');
        else if (how === 4 || (how === 1 && currentScript !== null && N.attr(gen, slotOf(currentScript).id, 'src') !== null)) {
            if (warnOf) warnOf(LATE);
        } else if (how === 1) __rk.unsupported('Document', 'write (no parser script runs)');
    }
    var writers = {
        write: function write() { writeText(this, arguments, ''); },
        writeln: function writeln() { writeText(this, arguments, '\n'); },
        open: function open() {
            docStateOf(this);
            if (arguments.length > 2) return g.open(arguments[0], arguments[1], arguments[2]);
            if (this !== doc || N.writing('place') !== true) __rk.unsupported('Document', 'open (no parser script runs)');
            return this;
        },
        // Nothing to end: the parser goes on with the page.
        close: function close() { docStateOf(this); }
    };
    for (var writer in writers) {
        defineOwn(Document.prototype, writer, { value: writers[writer], writable: true, enumerable: true, configurable: true });
    }
})(globalThis);
