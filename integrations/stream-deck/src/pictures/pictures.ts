import { positionOf, volumeText } from "../fader.js";
import { tokens, tokens as t } from "./tokens.js";

/** The state of a link as a key shows it. */
export type LinkText = { title: string; hint?: string };

/** What a key looks like, before it is drawn. Tests compare these. */
export interface KeyLook {
	/** SVG shapes in a 64 by 64 box, drawn with the tone's colour. */
	glyph: string;
	label: string;
	/** A second, lighter line (time, target, status). */
	sub?: string;
	tone: "neutral" | "accent" | "live" | "dim" | "warn" | "go";
	/** Icon size class; default medium. */
	size?: "small" | "medium" | "large";
	/** Colour of an `accent` tone; defaults to the token. */
	accent?: string;
	/** Blinking ring (recording, live): `pulse` is the current phase. */
	ring?: boolean;
	pulse?: boolean;
	/** A small dot in the badge corner (what is on air). */
	dot?: boolean;
	/** The user set a Stream Deck title: it is drawn by the app, so draw no text. */
	untitled?: boolean;
}

export function esc(s: string): string {
	return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

/** Cuts text to at most two lines of `maxChars`, ellipsised. */
export function fit(text: string): string[] {
	const words = text.trim().split(/\s+/).filter(Boolean);
	const lines: string[] = [];
	let cur = "";
	for (const w of words) {
		if (!cur) cur = w;
		else if ((cur + " " + w).length <= t.maxChars) cur += " " + w;
		else {
			lines.push(cur);
			cur = w;
		}
	}
	if (cur) lines.push(cur);
	const out = lines.slice(0, 2).map((l) => (l.length > t.maxChars ? l.slice(0, t.maxChars - 1) + "…" : l));
	if (lines.length > 2) out[1] = (out[1] ?? "").replace(/.?$/, "…");
	return out;
}

/** The RBS mark (crates/rbs-app/assets/brand/rbs-mark.svg), 64 by 64. */
const MARK = "M33.30 5.75 Q33.30 4.25 34.60 5.00 L54.08 16.25 Q55.38 17.00 54.08 17.75 L41.96 24.75 Q40.66 25.50 39.36 24.75 L34.60 22.00 Q33.30 21.25 33.30 19.75 Z M55.38 20.00 Q56.68 19.25 56.68 20.75 L56.68 43.25 Q56.68 44.75 55.38 44.00 L43.26 37.00 Q41.96 36.25 41.96 34.75 L41.96 29.25 Q41.96 27.75 43.26 27.00 Z M54.08 46.25 Q55.38 47.00 54.08 47.75 L34.60 59.00 Q33.30 59.75 33.30 58.25 L33.30 44.25 Q33.30 42.75 34.60 42.00 L39.36 39.25 Q40.66 38.50 41.96 39.25 Z M30.70 58.25 Q30.70 59.75 29.40 59.00 L9.92 47.75 Q8.62 47.00 9.92 46.25 L22.04 39.25 Q23.34 38.50 24.64 39.25 L29.40 42.00 Q30.70 42.75 30.70 44.25 Z M8.62 44.00 Q7.32 44.75 7.32 43.25 L7.32 20.75 Q7.32 19.25 8.62 20.00 L20.74 27.00 Q22.04 27.75 22.04 29.25 L22.04 34.75 Q22.04 36.25 20.74 37.00 Z M9.92 17.75 Q8.62 17.00 9.92 16.25 L29.40 5.00 Q30.70 4.25 30.70 5.75 L30.70 19.75 Q30.70 21.25 29.40 22.00 L24.64 24.75 Q23.34 25.50 22.04 24.75 Z";

/**
 * Colour of the thin frame round every key; "" draws none. The user sets it once for all keys
 * (global setting `frame`); the badge in the top left corner is always drawn.
 */
const brand = { frame: tokens.brand as string };
export function setFrameColor(color: string | undefined): void {
	brand.frame = color === "none" ? "" : /^#[0-9a-f]{6}$/i.test(color ?? "") ? (color as string) : tokens.brand;
}

const FONT = `font-family="Segoe UI, Helvetica, Arial, sans-serif"`;

/** Draws a key: a soft gradient tile, a round badge with the glyph, and one or two text lines. */
export function drawKey(k: KeyLook): string {
	const tone = k.tone;
	const main = tone === "live" ? t.live : tone === "accent" ? (k.accent ?? t.accent) : tone === "warn" ? t.warn : tone === "go" ? t.go : tone === "dim" ? t.fgDim : t.fg;
	const [top, bottom] = tone === "accent" ? [mix(k.accent ?? t.accent, "#1a1c21", 0.55), mix(k.accent ?? t.accent, "#101114", 0.18)] : t.bg[tone];
	const gid = `g${top.slice(1)}${bottom.slice(1)}`; // unique per colour pair, so tiles shown together do not share one gradient
	const text = tone === "dim" ? t.fgDim : tone === "warn" ? t.warn : t.fg;
	const sz = t.iconSize[k.size ?? "medium"];
	const lines = fit(k.label);
	const row = (y: number, txt: string, size: number, weight: number, fill: string, opacity = 1) =>
		`<text x="72" y="${y}" text-anchor="middle" ${FONT} font-size="${size}" font-weight="${weight}" fill="${fill}" fill-opacity="${opacity}">${esc(txt)}</text>`;
	const body = k.untitled
		? ""
		: k.sub
			? row(108, lines[0] ?? "", t.labelSize, 600, text) + row(129, k.sub, t.subSize, 400, text, 0.8)
			: lines.map((l, i) => row((lines.length > 1 ? 108 : 122) + i * t.labelLineHeight, l, t.labelSize, 600, text)).join("");
	// With no text the badge sits lower, centred in the tile.
	const cy = k.untitled ? 72 : sz.y;
	const ring = k.ring
		? `<circle cx="72" cy="${cy}" r="${sz.radius + 5}" fill="none" stroke="${main}" stroke-width="3" stroke-opacity="${k.pulse === false ? 0.15 : 0.7}"/>`
		: "";
	const dot = k.dot ? `<circle cx="${72 + 24}" cy="${cy - 24}" r="6" fill="${main}" stroke="${top}" stroke-width="2.5"/>` : "";
	return (
		`<svg xmlns="http://www.w3.org/2000/svg" width="${t.size}" height="${t.size}" viewBox="0 0 ${t.size} ${t.size}">` +
		`<defs><linearGradient id="${gid}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${top}"/><stop offset="1" stop-color="${bottom}"/></linearGradient></defs>` +
		`<rect width="${t.size}" height="${t.size}" rx="${t.radius}" fill="url(#${gid})"/>` +
		`<rect x="1.5" y="1.5" width="${t.size - 3}" height="${t.size - 3}" rx="${t.radius - 1.5}" fill="none" stroke="#fff" stroke-opacity=".09" stroke-width="3"/>` +
		(brand.frame ? `<rect x="2" y="2" width="${t.size - 4}" height="${t.size - 4}" rx="${t.radius - 2}" fill="none" stroke="${brand.frame}" stroke-opacity=".7" stroke-width="4"/>` : "") +
		ring +
		`<circle cx="72" cy="${cy}" r="${sz.radius}" fill="${main}" fill-opacity="${tone === "neutral" ? 0.1 : 0.18}"/>` +
		`<g transform="translate(${72 - 32 * sz.scale} ${cy - 32 * sz.scale}) scale(${sz.scale})" fill="none" stroke="${main}" stroke-width="${(6.5 / sz.scale) * 0.5625}" stroke-linecap="round" stroke-linejoin="round" color="${main}">${k.glyph}</g>` +
		dot +
		`<g transform="translate(${t.badge.x} ${t.badge.y}) scale(${t.badge.size / 64})"><path d="${MARK}" fill="${t.brand}"/></g>` +
		body +
		`</svg>`
	);
}

/** Mixes two #rrggbb colours: `amount` of `a`. */
function mix(a: string, b: string, amount: number): string {
	const p = (c: string, i: number) => parseInt(c.slice(1 + i * 2, 3 + i * 2), 16);
	const h = (i: number) => Math.round(p(a, i) * amount + p(b, i) * (1 - amount)).toString(16).padStart(2, "0");
	return `#${h(0)}${h(1)}${h(2)}`;
}

// ---- glyphs (64 by 64) -----------------------------------------------------------

/**
 * Phosphor Icons (MIT, https://phosphoricons.com), Bold weight; Fill for stop, pause and play. Each
 * icon is a 256 by 256 outline drawn as filled shapes, scaled into the 64 box the key code uses.
 */
const icon = (_name: string, shapes: string) => `<g transform="scale(.25)" fill="currentColor" stroke="none">${shapes}</g>`;

export const glyphs = {
	scene: icon("monitor", `<path d="M208,36H48A28,28,0,0,0,20,64V176a28,28,0,0,0,28,28H208a28,28,0,0,0,28-28V64A28,28,0,0,0,208,36Zm4,140a4,4,0,0,1-4,4H48a4,4,0,0,1-4-4V64a4,4,0,0,1,4-4H208a4,4,0,0,1,4,4Zm-40,52a12,12,0,0,1-12,12H96a12,12,0,0,1,0-24h64A12,12,0,0,1,172,228Z"/>`),
	recordIdle: icon("record", `<path d="M128,20A108,108,0,1,0,236,128,108.12,108.12,0,0,0,128,20Zm0,192a84,84,0,1,1,84-84A84.09,84.09,0,0,1,128,212Zm0-148a64,64,0,1,0,64,64A64.07,64.07,0,0,0,128,64Zm0,104a40,40,0,1,1,40-40A40,40,0,0,1,128,168Z"/>`),
	stop: icon("stop", `<path d="M216,56V200a16,16,0,0,1-16,16H56a16,16,0,0,1-16-16V56A16,16,0,0,1,56,40H200A16,16,0,0,1,216,56Z"/>`),
	pause: icon("pause", `<path d="M216,48V208a16,16,0,0,1-16,16H160a16,16,0,0,1-16-16V48a16,16,0,0,1,16-16h40A16,16,0,0,1,216,48ZM96,32H56A16,16,0,0,0,40,48V208a16,16,0,0,0,16,16H96a16,16,0,0,0,16-16V48A16,16,0,0,0,96,32Z"/>`),
	play: icon("play", `<path d="M240,128a15.74,15.74,0,0,1-7.6,13.51L88.32,229.65a16,16,0,0,1-16.2.3A15.86,15.86,0,0,1,64,216.13V39.87a15.86,15.86,0,0,1,8.12-13.82,16,16,0,0,1,16.2.3L232.4,114.49A15.74,15.74,0,0,1,240,128Z"/>`),
	stream: icon("broadcast", `<path d="M128,84a44,44,0,1,0,44,44A44.05,44.05,0,0,0,128,84Zm0,64a20,20,0,1,1,20-20A20,20,0,0,1,128,148Zm77.39,12.7A83.94,83.94,0,0,1,190.61,184a12,12,0,0,1-17.89-16,59.92,59.92,0,0,0,0-80,12,12,0,0,1,17.89-16,84.07,84.07,0,0,1,14.78,88.7ZM83.28,168a12,12,0,0,1-17.89,16,83.94,83.94,0,0,1,0-112A12,12,0,0,1,83.28,88a59.92,59.92,0,0,0,0,80ZM252,128a123.63,123.63,0,0,1-35.43,86.78A12,12,0,1,1,199.43,198a99.88,99.88,0,0,0,0-140,12,12,0,0,1,17.14-16.8A123.63,123.63,0,0,1,252,128ZM56.57,198a12,12,0,0,1-17.14,16.8,123.89,123.89,0,0,1,0-173.56A12,12,0,0,1,56.57,58a99.88,99.88,0,0,0,0,140Z"/>`),
	eyeOpen: icon("eye", `<path d="M251,123.13c-.37-.81-9.13-20.26-28.48-39.61C196.63,57.67,164,44,128,44S59.37,57.67,33.51,83.52C14.16,102.87,5.4,122.32,5,123.13a12.08,12.08,0,0,0,0,9.75c.37.82,9.13,20.26,28.49,39.61C59.37,198.34,92,212,128,212s68.63-13.66,94.48-39.51c19.36-19.35,28.12-38.79,28.49-39.61A12.08,12.08,0,0,0,251,123.13Zm-46.06,33C183.47,177.27,157.59,188,128,188s-55.47-10.73-76.91-31.88A130.36,130.36,0,0,1,29.52,128,130.45,130.45,0,0,1,51.09,99.89C72.54,78.73,98.41,68,128,68s55.46,10.73,76.91,31.89A130.36,130.36,0,0,1,226.48,128,130.45,130.45,0,0,1,204.91,156.12ZM128,84a44,44,0,1,0,44,44A44.05,44.05,0,0,0,128,84Zm0,64a20,20,0,1,1,20-20A20,20,0,0,1,128,148Z"/>`),
	eyeShut: icon("eye-slash", `<path d="M56.88,31.93A12,12,0,1,0,39.12,48.07l16,17.65C20.67,88.66,5.72,121.58,5,123.13a12.08,12.08,0,0,0,0,9.75c.37.82,9.13,20.26,28.49,39.61C59.37,198.34,92,212,128,212a131.34,131.34,0,0,0,51-10l20.09,22.1a12,12,0,0,0,17.76-16.14ZM128,188c-29.59,0-55.47-10.73-76.91-31.88A130.69,130.69,0,0,1,29.52,128c5.27-9.31,18.79-29.9,42-44.29l90.09,99.11A109.33,109.33,0,0,1,128,188Zm123-55.12c-.36.81-9,20-28,39.16a12,12,0,1,1-17-16.9A130.48,130.48,0,0,0,226.48,128a130.36,130.36,0,0,0-21.57-28.12C183.46,78.73,157.59,68,128,68c-3.35,0-6.7.14-10,.42a12,12,0,1,1-2-23.91c3.93-.34,8-.51,12-.51,36,0,68.63,13.67,94.49,39.52,19.35,19.35,28.11,38.8,28.48,39.61A12.08,12.08,0,0,1,251,132.88Z"/>`),
	speaker: icon("speaker-none", `<path d="M157.27,21.22a12,12,0,0,0-12.64,1.31L75.88,76H32A20,20,0,0,0,12,96v64a20,20,0,0,0,20,20H75.88l68.75,53.47A12,12,0,0,0,164,224V32A12,12,0,0,0,157.27,21.22ZM36,100H68v56H36Zm104,99.46L92,162.12V93.88l48-37.34Z"/>`),
	speakerOn: icon("speaker-high", `<path d="M157.27,21.22a12,12,0,0,0-12.64,1.31L75.88,76H32A20,20,0,0,0,12,96v64a20,20,0,0,0,20,20H75.88l68.75,53.47A12,12,0,0,0,164,224V32A12,12,0,0,0,157.27,21.22ZM36,100H68v56H36Zm104,99.46L92,162.13V93.87l48-37.33ZM212,128a44,44,0,0,1-11,29.11,12,12,0,1,1-18-15.88,20,20,0,0,0,0-26.43,12,12,0,0,1,18-15.86A43.94,43.94,0,0,1,212,128Zm40,0a83.87,83.87,0,0,1-21.39,56,12,12,0,0,1-17.89-16,60,60,0,0,0,0-80,12,12,0,1,1,17.88-16A83.87,83.87,0,0,1,252,128Z"/>`),
	speakerOff: icon("speaker-x", `<path d="M157.27,21.22a12,12,0,0,0-12.64,1.31L75.88,76H32A20,20,0,0,0,12,96v64a20,20,0,0,0,20,20H75.88l68.75,53.47A12,12,0,0,0,164,224V32A12,12,0,0,0,157.27,21.22ZM36,100H68v56H36Zm104,99.47L92,162.12V93.88l48-37.34Zm108.49-55.95a12,12,0,0,1-17,17L216,145l-15.51,15.52a12,12,0,0,1-17-17L199,128l-15.52-15.51a12,12,0,0,1,17-17L216,111l15.51-15.51a12,12,0,0,1,17,17L233,128Z"/>`),
	next: icon("arrow-right", `<path d="M224.49,136.49l-72,72a12,12,0,0,1-17-17L187,140H40a12,12,0,0,1,0-24H187L135.51,64.48a12,12,0,0,1,17-17l72,72A12,12,0,0,1,224.49,136.49Z"/>`),
	previous: icon("arrow-left", `<path d="M228,128a12,12,0,0,1-12,12H69l51.52,51.51a12,12,0,0,1-17,17l-72-72a12,12,0,0,1,0-17l72-72a12,12,0,0,1,17,17L69,116H216A12,12,0,0,1,228,128Z"/>`),
	replay: icon("clock-counter-clockwise", `<path d="M140,80v41.21l34.17,20.5a12,12,0,1,1-12.34,20.58l-40-24A12,12,0,0,1,116,128V80a12,12,0,0,1,24,0ZM128,28A99.38,99.38,0,0,0,57.24,57.34c-4.69,4.74-9,9.37-13.24,14V64a12,12,0,0,0-24,0v40a12,12,0,0,0,12,12H72a12,12,0,0,0,0-24H57.77C63,86,68.37,80.22,74.26,74.26a76,76,0,1,1,1.58,109,12,12,0,0,0-16.48,17.46A100,100,0,1,0,128,28Z"/>`),
	camera: icon("webcam", `<path d="M168,104a40,40,0,1,0-40,40A40,40,0,0,0,168,104Zm-56,0a16,16,0,1,1,16,16A16,16,0,0,1,112,104Zm112,92H140v-8.87a84,84,0,1,0-24,0V196H32a12,12,0,0,0,0,24H224a12,12,0,0,0,0-24ZM68,104a60,60,0,1,1,60,60A60.07,60.07,0,0,1,68,104Z"/>`),
	screenshot: icon("camera", `<path d="M208,52H182.42L170,33.34A12,12,0,0,0,160,28H96a12,12,0,0,0-10,5.34L73.57,52H48A28,28,0,0,0,20,80V192a28,28,0,0,0,28,28H208a28,28,0,0,0,28-28V80A28,28,0,0,0,208,52Zm4,140a4,4,0,0,1-4,4H48a4,4,0,0,1-4-4V80a4,4,0,0,1,4-4H80a12,12,0,0,0,10-5.34L102.42,52h51.15L166,70.66A12,12,0,0,0,176,76h32a4,4,0,0,1,4,4ZM128,84a48,48,0,1,0,48,48A48.05,48.05,0,0,0,128,84Zm0,72a24,24,0,1,1,24-24A24,24,0,0,1,128,156Z"/>`),
	marker: icon("flag", `<path d="M40.14,46.88A12,12,0,0,0,36,56V224a12,12,0,0,0,24,0V181.72c22.84-17.12,42.1-9.12,70.68,5,16.23,8,34.74,17.2,54.8,17.2,14.72,0,30.28-4.94,46.38-18.88A12,12,0,0,0,236,176V56a12,12,0,0,0-19.86-9.07c-24.71,21.41-44.53,13.31-74.82-1.68C113.19,31.27,78.17,13.94,40.14,46.88ZM212,170.26c-22.84,17.13-42.1,9.11-70.68-5C118.16,153.76,90.33,140,60,153.87V61.69c22.84-17.12,42.1-9.12,70.68,5,16.23,8,34.74,17.2,54.8,17.2A63,63,0,0,0,212,78.08Z"/>`),
	studio: icon("columns", `<path d="M100,28H64A20,20,0,0,0,44,48V208a20,20,0,0,0,20,20h36a20,20,0,0,0,20-20V48A20,20,0,0,0,100,28ZM96,204H68V52H96ZM192,28H156a20,20,0,0,0-20,20V208a20,20,0,0,0,20,20h36a20,20,0,0,0,20-20V48A20,20,0,0,0,192,28Zm-4,176H160V52h28Z"/>`),
	transition: icon("arrows-left-right", `<path d="M216.49,184.49l-32,32a12,12,0,0,1-17-17L179,188H48a12,12,0,0,1,0-24H179l-11.52-11.51a12,12,0,0,1,17-17l32,32A12,12,0,0,1,216.49,184.49Zm-145-64a12,12,0,0,0,17-17L77,92H208a12,12,0,0,0,0-24H77L88.49,56.49a12,12,0,0,0-17-17l-32,32a12,12,0,0,0,0,17Z"/>`),
	warn: icon("warning-circle", `<path d="M128,20A108,108,0,1,0,236,128,108.12,108.12,0,0,0,128,20Zm0,192a84,84,0,1,1,84-84A84.09,84.09,0,0,1,128,212Zm-12-80V80a12,12,0,0,1,24,0v52a12,12,0,0,1-24,0Zm28,40a16,16,0,1,1-16-16A16,16,0,0,1,144,172Z"/>`),
	library: icon("books", `<path d="M235.57,193.73,202.38,35.93a20,20,0,0,0-23.76-15.48L131.81,30.51a19.82,19.82,0,0,0-11,6.65A20,20,0,0,0,104,28H56A20,20,0,0,0,36,48V208a20,20,0,0,0,20,20h48a20,20,0,0,0,20-20V90.25l25.62,121.82A20,20,0,0,0,169.15,228a20.27,20.27,0,0,0,4.23-.45l46.81-10.06A20.1,20.1,0,0,0,235.57,193.73ZM148.19,88.65l39-8.38,2.53,12-39,8.38Zm7.46,35.5,39-8.38,9.16,43.58-39,8.38Zm24.06-79.39,2.53,12-39,8.38-2.53-12ZM60,88h40v80H60Zm40-36V64H60V52ZM60,204V192h40v12Zm112.29-.76-2.53-12,39-8.38,2.53,12Z"/>`),
	profile: icon("sliders-horizontal", `<path d="M40,92H70.06a36,36,0,0,0,67.88,0H216a12,12,0,0,0,0-24H137.94a36,36,0,0,0-67.88,0H40a12,12,0,0,0,0,24Zm64-24A12,12,0,1,1,92,80,12,12,0,0,1,104,68Zm112,96H201.94a36,36,0,0,0-67.88,0H40a12,12,0,0,0,0,24h94.06a36,36,0,0,0,67.88,0H216a12,12,0,0,0,0-24Zm-48,24a12,12,0,1,1,12-12A12,12,0,0,1,168,188Z"/>`),
	preview: icon("monitor-play", `<path d="M168,120a12,12,0,0,1-5.12,9.83l-40,28A12,12,0,0,1,104,148V92a12,12,0,0,1,18.88-9.83l40,28A12,12,0,0,1,168,120Zm68-56V176a28,28,0,0,1-28,28H48a28,28,0,0,1-28-28V64A28,28,0,0,1,48,36H208A28,28,0,0,1,236,64Zm-24,0a4,4,0,0,0-4-4H48a4,4,0,0,0-4,4V176a4,4,0,0,0,4,4H208a4,4,0,0,0,4-4ZM160,216H96a12,12,0,0,0,0,24h64a12,12,0,0,0,0-24Z"/>`),
	goLive: icon("rocket-launch", `<path d="M227.85,46.89a20,20,0,0,0-18.74-18.74c-13.13-.77-46.65.42-74.48,28.24L131,60H74.36a19.83,19.83,0,0,0-14.14,5.86L25.87,100.19a20,20,0,0,0,11.35,33.95l37.14,5.18,42.32,42.32,5.19,37.18A19.88,19.88,0,0,0,135.34,235a20.13,20.13,0,0,0,6.37,1,19.9,19.9,0,0,0,14.1-5.87l34.34-34.35A19.85,19.85,0,0,0,196,181.64V125l3.6-3.59C227.43,93.54,228.62,60,227.85,46.89ZM76,84h31L75.75,115.28l-27.23-3.8ZM151.6,73.37A72.27,72.27,0,0,1,204,52a72.17,72.17,0,0,1-21.38,52.41L128,159,97,128ZM172,180l-27.49,27.49-3.8-27.23L172,149Zm-72,22c-8.71,11.85-26.19,26-60,26a12,12,0,0,1-12-12c0-33.84,14.12-51.32,26-60A12,12,0,1,1,68.18,175.3C62.3,179.63,55.51,187.8,53,203c15.21-2.51,23.37-9.3,27.7-15.18A12,12,0,1,1,100,202Z"/>`),
	info: icon("info", `<path d="M108,84a16,16,0,1,1,16,16A16,16,0,0,1,108,84Zm128,44A108,108,0,1,1,128,20,108.12,108.12,0,0,1,236,128Zm-24,0a84,84,0,1,0-84,84A84.09,84.09,0,0,0,212,128Zm-72,36.68V132a20,20,0,0,0-20-20,12,12,0,0,0-4,23.32V168a20,20,0,0,0,20,20,12,12,0,0,0,4-23.32Z"/>`),
	filter: icon("magic-wand", `<path d="M252,152a12,12,0,0,1-12,12H228v12a12,12,0,0,1-24,0V164H192a12,12,0,0,1,0-24h12V128a12,12,0,0,1,24,0v12h12A12,12,0,0,1,252,152ZM56,76H68V88a12,12,0,0,0,24,0V76h12a12,12,0,1,0,0-24H92V40a12,12,0,0,0-24,0V52H56a12,12,0,0,0,0,24ZM184,188h-4v-4a12,12,0,0,0-24,0v4h-4a12,12,0,0,0,0,24h4v4a12,12,0,0,0,24,0v-4h4a12,12,0,0,0,0-24ZM222.14,82.83,82.82,222.14a20,20,0,0,1-28.28,0L33.85,201.46a20,20,0,0,1,0-28.29L173.17,33.86a20,20,0,0,1,28.28,0l20.69,20.68A20,20,0,0,1,222.14,82.83ZM159,112,144,97,53.65,187.31l15,15Zm43.31-43.31-15-15L161,80l15,15Z"/>`),
	bus: icon("sliders", `<path d="M68,102.06V40a12,12,0,0,0-24,0v62.06a36,36,0,0,0,0,67.88V216a12,12,0,0,0,24,0V169.94a36,36,0,0,0,0-67.88ZM56,148a12,12,0,1,1,12-12A12,12,0,0,1,56,148ZM164,88a36.07,36.07,0,0,0-24-33.94V40a12,12,0,0,0-24,0V54.06a36,36,0,0,0,0,67.88V216a12,12,0,0,0,24,0V121.94A36.07,36.07,0,0,0,164,88Zm-36,12a12,12,0,1,1,12-12A12,12,0,0,1,128,100Zm108,68a36.07,36.07,0,0,0-24-33.94V40a12,12,0,0,0-24,0v94.06a36,36,0,0,0,0,67.88V216a12,12,0,0,0,24,0V201.94A36.07,36.07,0,0,0,236,168Zm-36,12a12,12,0,1,1,12-12A12,12,0,0,1,200,180Z"/>`),
	volume: icon("speaker-high", `<path d="M157.27,21.22a12,12,0,0,0-12.64,1.31L75.88,76H32A20,20,0,0,0,12,96v64a20,20,0,0,0,20,20H75.88l68.75,53.47A12,12,0,0,0,164,224V32A12,12,0,0,0,157.27,21.22ZM36,100H68v56H36Zm104,99.46L92,162.13V93.87l48-37.33ZM212,128a44,44,0,0,1-11,29.11,12,12,0,1,1-18-15.88,20,20,0,0,0,0-26.43,12,12,0,0,1,18-15.86A43.94,43.94,0,0,1,212,128Zm40,0a83.87,83.87,0,0,1-21.39,56,12,12,0,0,1-17.89-16,60,60,0,0,0,0-80,12,12,0,1,1,17.88-16A83.87,83.87,0,0,1,252,128Z"/>`),
};

/** A key whose link to RBS is down. */
export function linkKey(text: LinkText): string {
	return drawKey({ glyph: glyphs.warn, label: text.title, tone: "warn" });
}

export function toDataUrl(svg: string): string {
	return `data:image/svg+xml;charset=utf8,${encodeURIComponent(svg)}`;
}

/** Text of a dial's touch strip (the built-in $B1 layout). */
export function dialFeedback(title: string, volume: number | undefined, muted: boolean | undefined): { title: string; value: string; indicator: { value: number } } {
	if (volume === undefined) return { title, value: "-", indicator: { value: 0 } };
	return { title, value: muted ? "Muted" : volumeText(volume), indicator: { value: muted ? 0 : Math.round(positionOf(volume) * 100) } };
}
