// Run with node tools/parity_oracle/toolbar_panels_log.mjs.
// Drive the shipped UI with its IPC stub. The menu and Shield buttons
// consume clicks, so the document's outside-click handler cannot help.
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const { chromium } = createRequire(import.meta.url)('playwright');
const browser = await chromium.launch(getDeterministicLaunchOptions());
try {
  console.log('Chromium', browser.version());
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.addInitScript({ path: fileURLToPath(new URL('./chrome_fixtures/ipc_stub.js', import.meta.url)) });
  await page.goto(new URL('../../crates/hiwave-app/src/ui/chrome.html', import.meta.url).href);
  const shield = page.locator('#shieldBtn');
  const menu = page.locator('#toolbarMenuBtn');
  async function expectPanels(...expected) {
    const visible = await page.evaluate(() => {
      const ids = ['shieldPanel', 'historyPanel', 'downloadsPanel', 'rightSidebar'];
      return ids.filter(id => {
        const hidden = id === 'rightSidebar' ? 'collapsed' : 'hidden';
        return !document.getElementById(id).classList.contains(hidden);
      });
    });
    assert.deepEqual(visible, expected);
  }
  await shield.click();
  await expectPanels('shieldPanel');
  await menu.click();
  await expectPanels('rightSidebar');
  await menu.click();
  await expectPanels();

  await shield.click();
  await page.keyboard.press('Control+h');
  await expectPanels('historyPanel');
  await shield.click();
  await expectPanels('shieldPanel');
  // Downloads has no standalone button. Exercise its panel entry point.
  await page.evaluate(() => toggleDownloadsPanel());
  await expectPanels('downloadsPanel');
  await page.keyboard.press('Escape');
  await expectPanels();

  // Switching between expanded panels should leave the window expanded.
  const transitions = await page.evaluate(() => window.__hiwaveBoard.calls()
    .filter(cmd => cmd === 'expand_chrome' || cmd === 'collapse_chrome'));
  assert.deepEqual(transitions, ['expand_chrome', 'collapse_chrome', 'expand_chrome', 'collapse_chrome']);
  console.log('PASS toolbar panels and balanced window expansion');
} finally {
  await browser.close();
}
