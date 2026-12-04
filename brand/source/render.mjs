// Render SVG/HTML files to PNG at exact sizes with headless Chromium (Playwright).
// Usage: node render.mjs jobs.json   — each job: {src, out, w, h, transparent}
import { createRequire } from 'node:module';
import { readFileSync, mkdirSync } from 'node:fs';
import { dirname } from 'node:path';
import { execSync } from 'node:child_process';

const require = createRequire(import.meta.url);
let playwright;
try { playwright = require('playwright'); }
catch { playwright = require(execSync('npm root -g').toString().trim() + '/playwright'); }

const jobs = JSON.parse(readFileSync(process.argv[2], 'utf8'));
const browser = await playwright.chromium.launch();
const page = await browser.newPage();
for (const j of jobs) {
  await page.setViewportSize({ width: j.w, height: j.h });
  if (j.src.endsWith('.html')) {
    await page.goto('file://' + j.src);
  } else {
    const svg = readFileSync(j.src, 'utf8');
    await page.setContent(`<html><body style="margin:0;background:transparent">
      <img src="data:image/svg+xml;base64,${Buffer.from(svg).toString('base64')}"
           style="display:block;width:${j.w}px;height:${j.h}px"></body></html>`);
  }
  await page.evaluate(() => document.fonts.ready);
  mkdirSync(dirname(j.out), { recursive: true });
  await page.screenshot({ path: j.out, omitBackground: j.transparent, clip: { x: 0, y: 0, width: j.w, height: j.h } });
}
await browser.close();
console.log(`rendered ${jobs.length} files`);
