#!/usr/bin/env node
/* generate.js: writes the Census2x page set (docs/design/CENSUS2X_BENCH.md).
 *
 *   node tests/stress/census2x/generate.js --out DIR
 *
 * DIR gets one HTML file per page, mode and scale (svg-inline-load-2x.html, elements-script-1x.html,
 * ...), the runtime (gen.js, bench.js, index.html) and manifest.json, which lists every file's sha-256
 * and the page set's sha. The output is not committed: tools/stress/run.py --suite census2x generates
 * it under $STRESS_SUITES/census2x/<page-set sha> and checks the sha. Everything comes from
 * targets.json and the seed in it, so the same inputs always give the same bytes
 * (scripts/tests/test_census2x.py checks that).
 */
'use strict';

var fs = require('fs');
var path = require('path');
var crypto = require('crypto');
var gen = require('./gen.js');

var HERE = __dirname;
var MODES = ['load', 'script'];
var BUDGETS = { load_ms: 2000, change_ms: 100, scroll_frame_ms: 16.7 };

function sha256(buf) { return crypto.createHash('sha256').update(buf).digest('hex'); }

function args(argv) {
    var out = {};
    for (var i = 2; i < argv.length; i++) {
        if (argv[i] === '--out') out.out = argv[++i];
        else if (argv[i] === '--targets') out.targets = argv[++i];
        else if (argv[i] === '--print-sha') out.printSha = true;
        else throw new Error('generate.js: unknown argument ' + argv[i]);
    }
    if (!out.out && !out.printSha) throw new Error('generate.js: --out DIR (or --print-sha)');
    return out;
}

function pageName(page, mode, scale) { return page + '-' + mode + '-' + scale + 'x.html'; }

// One page file. Script mode carries the same checks as load mode: the page's own gen phase must
// produce what node produced here.
function pageHtml(t, page, mode, scale) {
    var spec = t.pages[page];
    var depth = t.fixed.depth.census_max ? t.fixed.depth.census_max * t.factor : t.fixed.depth.placeholder;
    var n = Math.max(1, Math.round(spec.census_max * scale));
    var cfg = { page: page, seed: String(t.seed), n: n, depth: depth, classes: t.zipf_classes, cols: t.fixed.grid_columns.value };
    var doc = gen.generate(cfg);
    var pending = [];
    if (!t.fixed.depth.census_max && page === 'elements') pending.push('depth');
    var config = {
        page: page, mode: mode, scale: scale, n: n, census_max: spec.census_max, seed: cfg.seed, depth: depth,
        classes: cfg.classes, cols: cfg.cols, scales: t.scales, budgets: BUDGETS, pending: pending, checks: doc.checks
    };
    var head = '<!DOCTYPE html>\n<html><head><meta charset="utf-8">' +
        '<title>census2x ' + page + ' ' + mode + ' ' + scale + 'x</title>\n' +
        '<script src="gen.js"></script><script src="bench.js"></script>\n' +
        '<script>C2X.config(' + JSON.stringify(config) + ');</script>\n' +
        '<style>\n' + gen.css(page, cfg.seed, cfg.classes, cfg.cols) + '\n</style></head>\n<body>';
    var body = mode === 'load'
        ? '<div id="c2x-root">' + gen.serialize(doc.nodes) + '</div>\n<script>C2X.mark("parsed");</script>'
        : '<div id="c2x-root"></div>';
    return { html: head + body + '\n</body></html>\n', doc: doc, n: n };
}

function build(t) {
    var files = {}, pages = [];
    Object.keys(t.pages).sort().forEach(function (page) {
        MODES.forEach(function (mode) {
            t.scales.forEach(function (scale) {
                var p = pageHtml(t, page, mode, scale), name = pageName(page, mode, scale);
                files[name] = Buffer.from(p.html, 'utf8');
                pages.push({ file: name, page: page, mode: mode, scale: scale, n: p.n, elements: p.doc.elements,
                             svg: p.doc.svg, use: p.doc.use, bytes: files[name].length });
            });
        });
    });
    ['gen.js', 'bench.js', 'index.html'].forEach(function (f) { files[f] = fs.readFileSync(path.join(HERE, f)); });
    files['blank.html'] = Buffer.from('<!DOCTYPE html>\n<html><head><meta charset="utf-8"><title>census2x blank</title></head><body></body></html>\n', 'utf8');
    var shas = {};
    Object.keys(files).sort().forEach(function (f) { shas[f] = sha256(files[f]); });
    var setSha = sha256(Object.keys(shas).sort().map(function (f) { return f + ' ' + shas[f] + '\n'; }).join(''));
    var manifest = { schema: 1, page_set: setSha, seed: t.seed, source: t.source, factor: t.factor, scales: t.scales,
                     quick_scales: t.quick_scales, budgets: BUDGETS, pages: pages, files: shas };
    return { files: files, manifest: manifest };
}

function main() {
    var a = args(process.argv);
    var t = JSON.parse(fs.readFileSync(a.targets || path.join(HERE, 'targets.json'), 'utf8'));
    var set = build(t);
    if (a.out) {
        fs.mkdirSync(a.out, { recursive: true });
        Object.keys(set.files).forEach(function (f) { fs.writeFileSync(path.join(a.out, f), set.files[f]); });
        fs.writeFileSync(path.join(a.out, 'manifest.json'), JSON.stringify(set.manifest, null, 1) + '\n');
    }
    process.stdout.write(set.manifest.page_set + '\n');
}

main();
