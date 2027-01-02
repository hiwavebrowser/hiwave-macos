// Download WebKit/PerformanceTests/StyleBench/resources/style-bench.js from
// https://github.com/WebKit/WebKit/blob/06bd6249108d17f748d2f0255d7322febbb2b74c/PerformanceTests/StyleBench/resources/style-bench.js
// Run node tools/parity_oracle/stylebench.mjs ./style-bench.js /tmp/stylebench
// Then STYLEBENCH_DIR=/tmp/stylebench cargo test -p rustkit-engine --lib -- stylebench_snapshots --ignored --nocapture
// This checks the cascade on snapshots, not the interactive benchmark score.
import { chromium } from 'playwright';
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { join } from 'node:path';

const [source, dir] = process.argv.slice(2);
const code = readFileSync(source, 'utf8');
if (createHash('sha256').update(code).digest('hex') !== '88482b166b9c9f2b4c13717f85d92373c6e06d376850ac0d5007f51cb5aedd04')
    throw Error('Expected WebKit StyleBench at 06bd6249108d17f748d2f0255d7322febbb2b74c');
mkdirSync(dir, { recursive: true });
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
try {
    console.log('Chromium', browser.version());
    for (const width of [1280, 400]) {
        const page = await browser.newPage({ viewport: { width, height: 900 } });
        for (const mode of width === 1280 ? [0, 1, 2, 3, 4, 5] : [5]) {
            await page.goto('about:blank');
            await page.setContent('<!doctype html><div id="testroot"></div>');
            await page.addScriptTag({ content: code });
            await page.evaluate(i => {
                window.bench = new StyleBench(StyleBench.predefinedConfigurations()[i]);
            }, mode);
            for (const step of [0, 1]) {
                const snapshot = await page.evaluate(mutated => {
                    if (mutated) {
                        const n = bench.configuration.mutationsPerStep;
                        bench.addClasses(n);
                        bench.removeClasses(n);
                        bench.addLeafElements(n);
                        bench.removeLeafElements(n);
                        bench.mutateAttributes(n);
                    }
                    const nodes = [...bench.testRoot.querySelectorAll('*')];
                    nodes.forEach((node, i) => node.setAttribute('data-test-index', i));
                    const colors = nodes.map(node => getComputedStyle(node).backgroundColor);
                    const html = '<!doctype html><html><head>' + bench.baseStyle.outerHTML +
                        bench.testStyle.outerHTML + '</head><body>' + bench.testRoot.outerHTML + '</body></html>';
                    return { html, colors };
                }, step);
                const name = [width, mode, step].join('-');
                console.log(name, snapshot.colors.length);
                writeFileSync(join(dir, name + '.json'), JSON.stringify(snapshot));
            }
        }
        await page.close();
    }
} finally {
    await browser.close();
}
