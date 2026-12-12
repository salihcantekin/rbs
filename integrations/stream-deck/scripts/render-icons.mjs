// Renders the plugin icon PNGs (256 and 512) from an SVG with Playwright's Chromium.
import { writeFileSync } from "node:fs";
import { createRequire } from "node:module";
const require = createRequire(import.meta.url);
const { chromium } = require("playwright");

const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">
<rect width="256" height="256" rx="56" fill="#1c2136"/>
<g transform="translate(32 32) scale(3)"><path d="M33.30 5.75 Q33.30 4.25 34.60 5.00 L54.08 16.25 Q55.38 17.00 54.08 17.75 L41.96 24.75 Q40.66 25.50 39.36 24.75 L34.60 22.00 Q33.30 21.25 33.30 19.75 Z M55.38 20.00 Q56.68 19.25 56.68 20.75 L56.68 43.25 Q56.68 44.75 55.38 44.00 L43.26 37.00 Q41.96 36.25 41.96 34.75 L41.96 29.25 Q41.96 27.75 43.26 27.00 Z M54.08 46.25 Q55.38 47.00 54.08 47.75 L34.60 59.00 Q33.30 59.75 33.30 58.25 L33.30 44.25 Q33.30 42.75 34.60 42.00 L39.36 39.25 Q40.66 38.50 41.96 39.25 Z M30.70 58.25 Q30.70 59.75 29.40 59.00 L9.92 47.75 Q8.62 47.00 9.92 46.25 L22.04 39.25 Q23.34 38.50 24.64 39.25 L29.40 42.00 Q30.70 42.75 30.70 44.25 Z M8.62 44.00 Q7.32 44.75 7.32 43.25 L7.32 20.75 Q7.32 19.25 8.62 20.00 L20.74 27.00 Q22.04 27.75 22.04 29.25 L22.04 34.75 Q22.04 36.25 20.74 37.00 Z M9.92 17.75 Q8.62 17.00 9.92 16.25 L29.40 5.00 Q30.70 4.25 30.70 5.75 L30.70 19.75 Q30.70 21.25 29.40 22.00 L24.64 24.75 Q23.34 25.50 22.04 24.75 Z" fill="#8a63ff"/></g></svg>`;
const out = "com.rbs.streamdeck.sdPlugin/imgs/";
const browser = await chromium.launch();
for (const [size, name] of [[256, "plugin.png"], [512, "plugin@2x.png"]]) {
	const page = await browser.newPage({ viewport: { width: size, height: size } });
	await page.setContent(`<body style="margin:0;background:transparent">${svg.replace('width="256" height="256"', `width="${size}" height="${size}"`)}</body>`);
	writeFileSync(out + name, await page.screenshot({ omitBackground: true }));
}
await browser.close();
