// Optional maintainer tool. Ordinary builds use the checked-in exports.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const assets = join(root, "assets/brand");
const packaging = join(root, "packaging");
const tool = process.argv[2] ? resolve(process.argv[2]) : "tauri";
function tauri(...args) {
  return tool.endsWith(".js")
    ? execFileSync(process.execPath, [tool, ...args], { cwd: root, encoding: "utf8" })
    : execFileSync(tool, args, { cwd: root, encoding: "utf8" });
}
if (tauri("--version").trim() !== "tauri-cli 2.13.1") {
  throw new Error("Use Tauri CLI 2.13.1 to export the desktop icons.");
}

const source = join(assets, "vetvi.svg");
const mark = readFileSync(source, "utf8").replaceAll("\r\n", "\n");
const shapes = mark.slice(mark.indexOf("  <path"), mark.lastIndexOf("</svg>")).trimEnd();
const tile = `<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 512 512">
  <title>Vetvi</title>
  <rect x="8" y="8" width="496" height="496" rx="112" fill="#2B2F3A"/>
  <g transform="translate(64 64)">
${shapes.replace(/^/gm, "  ")}
  </g>
</svg>
`;
// A transparent mask lets a one-ink mark work on any background.
const mask = shapes.replaceAll("#0B0F1C", "#000").replaceAll(/#[A-F0-9]{6}/g, "#fff");
const mono = `<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 384 384">
  <title>Vetvi</title>
  <mask id="owl">
${mask.replace(/^/gm, "  ")}
  </mask>
  <rect width="384" height="384" fill="#000" mask="url(#owl)"/>
</svg>
`;
const icon = join(packaging, "vetvi.svg");
const monochrome = join(assets, "vetvi-mono.svg");
writeFileSync(icon, tile);
writeFileSync(monochrome, mono);
mkdirSync(join(root, "target"), { recursive: true });
const work = mkdtempSync(join(root, "target/vetvi-art-"));
function png(input, size, destination) {
  const output = join(work, "png");
  tauri("icon", input, "-o", output, "-p", String(size));
  copyFileSync(join(output, size + "x" + size + ".png"), destination);
}
png(source, 1024, join(assets, "vetvi.png"));
png(source, 64, join(assets, "vetvi-64.png"));
png(monochrome, 1024, join(assets, "vetvi-mono.png"));
png(icon, 1024, join(packaging, "vetvi.png"));
png(icon, 128, join(packaging, "vetvi-128.png"));
tauri("icon", icon, "-o", join(work, "platforms"));
for (const ext of ["ico", "icns"]) {
  copyFileSync(join(work, "platforms", "icon." + ext), join(packaging, "vetvi." + ext));
}
