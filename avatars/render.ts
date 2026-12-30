// Draws the avatar sheets in this folder with Bloub (https://github.com/meowsora/bloub, MIT).
//
//   git clone https://github.com/meowsora/bloub && git -C bloub checkout 362393c
//   bun avatars/render.ts bloub
//
// Bloub needs WebGL 2, so this runs it in headless Chromes with throwaway profiles.
//
// `<material>/<n>.webp` has every shape in one color, without the eyes above and with them below, so
// the app can move the two apart. The last is ink for a dark window. `flat/body.webp`, for the phone,
// is every color without the eyes, smaller. `shapes.bin` has each shape's outline and how far out its eyes
// may go, as 128 little-endian floats each, clockwise from the right.
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const source = resolve(process.argv[2] ?? "bloub", "packages/core/src");
const chrome = process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

const page = `
import { COLORS, SHAPES } from ${JSON.stringify(join(source, "index.ts"))};
import { mountAvatar } from ${JSON.stringify(join(source, "player/index.ts"))};
const CELL = 320, SMALL = 240;
const [material] = location.hash.slice(1).split("+");
const frame = () => new Promise((done) => requestAnimationFrame(done));
const rows = [...COLORS.map((c) => [c.id, "light"]), ["ink", "dark"]];
const save = async (sheet, name) => {
  const blob = await sheet.convertToBlob({ type: "image/webp", quality: 0.84 });
  await fetch("/" + name + ".webp", { method: "POST", body: blob });
};
try {
  const outlines = new Float32Array(SHAPES.flatMap((s) => [s.radii, s.safeRadii].flatMap((r) => r.filter((_, i) => i % 4 === 0))));
  await fetch("/shapes.bin", { method: "POST", body: outlines });
  const small = new OffscreenCanvas(SHAPES.length * SMALL, rows.length * SMALL), thin = small.getContext("2d");
  thin.imageSmoothingQuality = "high";
  for (const [row, [color, theme]] of rows.entries()) {
    const sheet = new OffscreenCanvas(SHAPES.length * CELL, 2 * CELL);
    const pen = sheet.getContext("2d", { willReadFrequently: true });
    for (const [y, state] of ["body", "idle"].entries()) {
      const ready = [];
      const avatars = SHAPES.map((own) => {
        const { radii, safeRadii, zoom, shiftY, faceY, travel } = own;
        // Eyes with no room are left out.
        const shape = state === "body" ? { radii, safeRadii: safeRadii.map(() => 0), zoom, shiftY, faceY, travel } : own.id;
        const canvas = document.body.appendChild(document.createElement("canvas"));
        let done, fail;
        ready.push(new Promise((d, f) => ([done, fail] = [d, f])));
        const avatar = mountAvatar(canvas, { material, state: "idle", color, theme, shape, size: CELL / 2, paused: true,
          onMaterialError: fail, onRenderStatus: (status, cause) => (status === "ready" ? done() : fail(cause ?? status)) });
        setTimeout(done, 1500);
        return { canvas, avatar };
      });
      await Promise.all(ready);
      for (const [x, { canvas }] of avatars.entries()) {
        const place = [x * CELL, y * CELL, CELL, CELL];
        const empty = () => !pen.getImageData(...place).data.some((v, i) => i % 4 === 3 && v > 0);
        // A picture can be a few frames late.
        for (let tries = 0; empty() && tries < 300; tries++) {
          await frame();
          pen.drawImage(canvas, ...place);
        }
        if (empty()) throw new Error([state, color, SHAPES[x].id].join(" ") + " came out empty");
      }
      avatars.forEach(({ canvas, avatar }) => { avatar.destroy(); canvas.remove(); });
    }
    await save(sheet, material + "/" + row);
    thin.drawImage(sheet, 0, 0, sheet.width, CELL, 0, row * SMALL, small.width, SMALL);
  }
  if (material === "flat") await save(small, "flat/body");
  await fetch("/done", { method: "POST", body: location.hash.slice(1) });
} catch (error) {
  await fetch("/failed", { method: "POST", body: material + ": " + (error?.stack ?? error) });
}
`;

const work = mkdtempSync(join(tmpdir(), "avatars-"));
await Bun.write(join(work, "page.ts"), page);
const built = await Bun.build({ entrypoints: [join(work, "page.ts")], target: "browser" });
if (!built.success) throw new AggregateError(built.logs, "Bloub didn't build");
const script = await built.outputs[0].text();

const MATERIALS = ["flat", "plush", "sticker", "matrix"];
const waiting = new Set(MATERIALS);
const finished = Promise.withResolvers<void>();
let drawn = 0;
const server = Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  async fetch(request) {
    const { pathname } = new URL(request.url);
    if (request.method === "GET") {
      return pathname === "/page.js"
        ? new Response(script, { headers: { "Content-Type": "text/javascript" } })
        : new Response(`<!doctype html><body><script type="module" src="/page.js"></script>`, { headers: { "Content-Type": "text/html" } });
    }
    if (pathname === "/failed") finished.reject(new Error(await request.text()));
    else if (pathname === "/done") {
      waiting.delete(await request.text());
      if (waiting.size === 0) finished.resolve();
    } else if (/^\/([a-z]+\/[a-z0-9]+\.webp|shapes\.bin)$/.test(pathname)) {
      await Bun.write(join(import.meta.dir, pathname), await request.arrayBuffer());
      if (pathname !== "/shapes.bin") drawn++;
    }
    return new Response();
  },
});
const browsers = [...waiting].map((job) =>
  Bun.spawn(
    [chrome, "--headless=new", `--user-data-dir=${join(work, job)}`, "--no-first-run", "--force-device-scale-factor=2", "--window-size=2600,1200",
      "--disable-extensions", `${server.url.href}#${job}`],
    { stdout: "ignore", stderr: "ignore" },
  ),
);
const timer = setTimeout(() => finished.reject(new Error(`Timed out on ${[...waiting].join(", ")}`)), 480_000);
try {
  await finished.promise;
  console.log(`Drew ${drawn} sheets`);
} finally {
  clearTimeout(timer);
  for (const browser of browsers) browser.kill();
  await Promise.all(browsers.map((b) => b.exited));
  server.stop(true);
  rmSync(work, { recursive: true, force: true });
}
