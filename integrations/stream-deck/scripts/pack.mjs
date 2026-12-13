// Packs the .sdPlugin folder into dist/com.rbs.streamdeck.streamDeckPlugin with the Stream Deck CLI.
//
// RBS_VERSION (the release version, such as 0.1.0-beta.2) sets the manifest's Version for
// the pack: Stream Deck wants four numbers, so 0.1.0-beta.2 becomes 0.1.0.2 and 0.1.0
// becomes 0.1.0.0. The manifest file is put back afterwards. Without it the checked-in
// Version stays (beta.2 shipped as 0.1.0.0, 2026-12-13).
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";

const manifestPath = "com.rbs.streamdeck.sdPlugin/manifest.json";

/** The four-number Stream Deck version of a release version, or an error. */
function streamDeckVersion(release) {
  const m = /^(\d+)\.(\d+)\.(\d+)(?:-[0-9A-Za-z]+\.(\d+))?$/.exec(release);
  if (!m) throw new Error(`RBS_VERSION '${release}' is not like 0.1.0 or 0.1.0-beta.2`);
  return [m[1], m[2], m[3], m[4] ?? "0"].join(".");
}

function pack() {
  mkdirSync("dist", { recursive: true });
  const r = spawnSync("npx", ["streamdeck", "pack", "com.rbs.streamdeck.sdPlugin", "--output", "dist", "--force"], { stdio: "inherit", shell: true });
  return r.status ?? 1;
}

const release = process.env.RBS_VERSION;
if (!release) {
  process.exit(pack());
}
const original = readFileSync(manifestPath, "utf8");
let status = 1;
try {
  const version = streamDeckVersion(release);
  writeFileSync(manifestPath, original.replace(/("Version":\s*")[0-9.]+(")/, `$1${version}$2`));
  console.log(`manifest Version ${version} (from ${release})`);
  status = pack();
} finally {
  writeFileSync(manifestPath, original);
}
process.exit(status);
