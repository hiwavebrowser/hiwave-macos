// chrome_load.mjs <url> [x,y]: load a URL (and click at x,y) in the pinned Chrome (PARITY_CHROME_PATH), headless, wait 2 s. For probe.py.
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const page = await browser.newPage();
await page.goto(process.argv[2], { waitUntil: 'load' });
// An optional `x,y`: a trusted primary click there (CDP input, a user gesture), as NAV-INITIATOR-METADATA needs.
if (process.argv[3]) {
  const [x, y] = process.argv[3].split(',').map(Number);
  await page.mouse.click(x, y);
}
await page.waitForTimeout(2000);
await browser.close();
