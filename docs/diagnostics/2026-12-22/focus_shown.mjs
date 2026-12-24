import { chromium } from 'playwright'; import { readFileSync } from 'node:fs';
const b = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH }); const p = await b.newPage();
await p.setContent(readFileSync(process.argv[2], 'utf8'));
console.log(JSON.stringify({ browser: b.version(), focus: await p.evaluate('run()') }, null, 1)); await b.close();
