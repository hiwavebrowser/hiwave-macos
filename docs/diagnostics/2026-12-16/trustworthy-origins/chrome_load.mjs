// chrome_load.mjs <url>: load a URL in the pinned Chrome (PARITY_CHROME_PATH), headless, wait 1 s. For probe.py.
// probe.test resolves to 127.0.0.1 (the not-trustworthy control); *.localhost is loopback in Chrome already.
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');
const browser = await chromium.launch({
  executablePath: process.env.PARITY_CHROME_PATH, headless: true,
  args: ['--host-resolver-rules=MAP probe.test 127.0.0.1'],
});
const page = await browser.newPage();
await page.goto(process.argv[2], { waitUntil: 'load' }).catch(e => console.error('goto', e.message.split('\n')[0]));
await page.waitForTimeout(1000);
await browser.close();
