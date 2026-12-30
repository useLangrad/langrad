import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync } from "node:fs";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { where } from "../../../site/app/where.js";

const site = new URL("../../../site/", import.meta.url);
const read = (file) => readFileSync(new URL(file, site));
const IPHONE = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko)";
const ANDROID = "Mozilla/5.0 (Linux; Android 15; Pixel 9";
const MAC = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Safari/605.1.15";

test("phones, computers and pages inside other apps are told apart", () => {
  for (const [agent, touch, phone, inside] of [
    [`${IPHONE} Version/18.5 Mobile/15E148 Safari/604.1`, 5, "iphone", false],
    [`${IPHONE} CriOS/140.0.0.0 Mobile/15E148 Safari/604.1`, 5, "iphone", false],
    [`${IPHONE} Mobile/15E148 Twitter for iPhone/11.2`, 5, "iphone", true],
    [`${IPHONE} Mobile/15E148 Instagram 390.0.0.0`, 5, "iphone", true],
    [`${IPHONE} Mobile/15E148`, 5, "iphone", true],
    [`${ANDROID}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36`, 5, "android", false],
    [`${ANDROID}; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/140.0.0.0 Mobile Safari/537.36`, 5, "android", true],
    [`${ANDROID}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36 Telegram-Android/12.0`, 5, "android", true],
    [MAC, 0, "", false],
    [MAC, 5, "iphone", false], // an iPad
    ["Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36", 10, "", false],
  ]) assert.deepEqual(where(agent, touch), { phone, inside }, agent);
});

test("the version of the phone app fits its files", () => {
  execFileSync(process.execPath, [fileURLToPath(new URL("../tools/app-version.mjs", site)), "--check"], { stdio: "pipe" });
});

test("all the app needs is kept for use without internet", () => {
  const files = JSON.parse(/^const FILES = (.*);$/m.exec(read("app/sw.js"))[1]);
  for (const name of readdirSync(new URL("app/", site))) if (/\.(js|css|svg)$/.test(name) && name !== "sw.js") assert.ok(files[name], name);
  const css = read("app/page.css").toString();
  for (const [, url] of css.matchAll(/url\(([^)]+)\)/g)) assert.ok(files[url], url);
});

test("the icons have the sizes the manifest names", () => {
  const { icons } = JSON.parse(read("app/manifest.webmanifest"));
  const all = [...icons.map((i) => [i.src, i.sizes]), ["icons/apple-touch-icon.png", "180x180"]];
  for (const [file, size] of all) {
    const png = read(`app/${file}`);
    assert.equal(`${png.readUInt32BE(16)}x${png.readUInt32BE(20)}`, size, file);
  }
  for (const file of ["icons/apple-touch-icon.png", "icons/icon-512-maskable.png"]) assert.equal(read(`app/${file}`)[25], 2, `${file} must not be transparent`);
});
