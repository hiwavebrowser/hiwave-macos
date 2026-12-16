// chrome_load.mjs <url>: load a URL in the pinned Chrome (PARITY_CHROME_PATH), headless, wait 2 s. For probe.py.
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const page = await browser.newPage();
await page.goto(process.argv[2], { waitUntil: 'load' });
await page.waitForTimeout(2000);
await browser.close();
