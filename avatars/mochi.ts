// Draws the mochis: every character in every color, without a face and with one. Needs Chrome.
//   bun avatars/mochi.ts
// `mochi/<n>.webp` has every character in one color, without the face above and with it below.
// `mochi/idle.webp`, for the phone, is every one of them, smaller. `mochi/icon.png` is the app's icon.
// `src/motion.rs` moves the faces, and has the same numbers for where they sit.
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const CELL = 160;
/** How much smaller a mochi is in its cell than it is drawn, and how far up it moves. */
const SCALE = 0.82;
const MIDDLE = 82;

type Paint = { body: string; under: string; tint: string; strong: string; eyes: string; cheeks: string };

const mix = (a: string, b: string, n: number) => {
  const [p, q] = [a, b].map((c) => [1, 3, 5].map((i) => parseInt(c.slice(i, i + 2), 16)));
  return "#" + p.map((v, i) => Math.round(v + (q[i] - v) * n).toString(16).padStart(2, "0")).join("");
};
/** A mochi's paints, from one of the app's own colors. */
const from = (own: string, warm = false): Paint => {
  const body = mix(own, "#ffffff", 0.2);
  return {
    body, under: mix(own, "#20102a", 0.16), tint: mix(body, "#ffffff", 0.52), strong: mix(own, "#20102a", 0.24),
    eyes: mix(own, "#1a0f14", 0.82), cheeks: mix(warm ? "#c3123f" : "#ff5f7a", "#ffffff", 0.1),
  };
};
const amber = { ...from("#f69312"), body: "#ffb52e", under: "#e08a10", tint: "#ffdb9b" };
const ink = { body: "#3c3944", under: "#1f1d25", tint: "#77727f", strong: "#26232c", eyes: "#fff6ea", cheeks: "#e0707c" };
const plain = { body: "#fffaf3", under: "#e6d8c9", tint: "#ffffff", strong: "#cdbba8", eyes: "#3b2b2a", cheeks: "#f7b3a8" };
/** The rows, in the order of `COLORS` in `src/avatar.rs`. The last is ink for a dark window. */
const ROWS: [string, Paint][] = [
  ["ink", ink], ["brown", from("#a16c39")], ["red", from("#fb2c3f", true)], ["orange", from("#fe6a10", true)], ["amber", amber],
  ["green", from("#13c16f")], ["turquoise", from("#15b8a3")], ["blue", from("#1e86fc")], ["purple", from("#905afa")],
  ["pink", from("#f93498", true)], ["gray", plain],
  ["ink", { ...ink, body: "#67626f", under: "#48444f", tint: "#a09baa", strong: "#48444f" }],
];

const DOME = "M80 36C116 36 144 62 144 97C144 123 122 133 80 133C38 133 16 123 16 97C16 62 44 36 80 36Z";
const TALL = "M80 26C112 26 136 58 138 96C139 122 118 134 80 134C42 134 21 122 22 96C24 58 48 26 80 26Z";
const WIDE = "M80 48C120 48 150 70 150 101C150 124 126 133 80 133C34 133 10 124 10 101C10 70 40 48 80 48Z";
const RICE = "M80 20C92 20 98 28 105 41L141 104C150 120 142 134 124 134L36 134C18 134 10 120 19 104L55 41C62 28 68 20 80 20Z";
const SQUARE = "M44 36C64 31 96 31 116 36C130 39 136 46 138 60C141 78 141 96 138 112C136 126 130 131 116 133C96 136 64 136 44 133C30 131 24 126 22 112C19 96 19 78 22 60C24 46 30 39 44 36Z";
const DIAMOND = "M68 26C76 19 84 19 92 26L146 74C153 81 153 89 146 95L94 132C85 138 75 138 66 132L14 95C7 89 7 81 14 74Z";

let clips = 0;
type Set = { inner?: string; lift?: number; shine?: [number, number] | null; edge?: boolean };
/** A soft body: its shape in the lower color, and again a little higher in its own. */
const soft = (shape: string, color: string, under: string, { inner = "", lift = 9, shine = [52, 58], edge = true }: Set = {}) => {
  const id = `c${clips++}`;
  return `<clipPath id="${id}"><path d="${shape}"/></clipPath><g clip-path="url(#${id})"><path d="${shape}" fill="${under}"/><path d="${shape}" fill="${color}" transform="translate(0 -${lift})"/>${inner}${
    shine ? `<ellipse cx="${shine[0]}" cy="${shine[1]}" rx="13" ry="6.5" transform="rotate(-34 ${shine})" fill="#fff" opacity=".62"/>` : ""}${
    edge ? `<path d="${shape}" fill="none" stroke="${under}" stroke-width="3"/>` : ""}</g>`;
};
const cheeks = (y: number, color: string, aside = 36) => [80 - aside, 80 + aside].map((x) => `<ellipse cx="${x}" cy="${y}" rx="8" ry="5" fill="${color}" opacity=".75"/>`).join("");
/** Specks, only a few of them and never on the face. */
const seeds = (at: number[][], color: string, r = 2.2, opacity = 1) =>
  `<g fill="${color}" opacity="${opacity}">${at.map(([x, y]) => `<ellipse cx="${x}" cy="${y}" rx="${r}" ry="${r * 0.7}" transform="rotate(${(x * 7 + y * 3) % 180} ${x} ${y})"/>`).join("")}</g>`;
const fill = (d: string, color: string) => `<path d="${d}" fill="${color}"/>`;
const line = (d: string, color: string, width: number) => `<path d="${d}" fill="none" stroke="${color}" stroke-width="${width}" stroke-linecap="round"/>`;

/** The columns, in the order of `MOCHIS` in `src/avatar.rs`: how high the face sits, and the drawing. */
const KINDS: [string, number, (p: Paint, color: string) => string][] = [
  ["daifuku", 97, (p) => soft(DOME, p.body, p.under) + cheeks(108, p.cheeks)],
  ["sakura", 84, (p) =>
    soft(DOME, p.body, p.under, { inner: fill("M4 118C34 88 60 104 80 122C100 104 126 88 156 118V160H4Z", "#5f9d57") + line("M4 126C34 98 58 112 80 130C102 112 126 98 156 126", "#86bd78", 3) + line("M80 122V140", "#477c42", 3) }) +
    [0, 72, 144, 216, 288].map((r) => `<ellipse cx="100" cy="38" rx="6.4" ry="9" fill="#fff0f4" stroke="#f2b3c6" stroke-width="1.2" transform="rotate(${r} 100 46)"/>`).join("") +
    `<circle cx="100" cy="46" r="4" fill="#f2789c"/>` + cheeks(94, p.cheeks)],
  ["yomogi", 101, (p, color) =>
    soft(WIDE, p.body, p.under, { inner: seeds([[98, 66], [118, 75], [30, 93]], color === "ink" ? p.tint : p.strong, 2.6, 0.55), shine: [52, 68] }) +
    fill("M80 52C80 36 90 24 108 22C108 40 98 50 80 52Z", "#5a9a4c") + fill("M80 52C78 40 68 32 54 32C56 46 66 53 80 52Z", "#74b362") + cheeks(111, p.cheeks)],
  ["kinako", 100, (p, color) =>
    soft(DOME, p.body, p.under, { inner: fill("M10 20H150V74C140 66 134 84 122 78C112 72 106 90 92 82C82 76 74 90 62 82C50 74 42 88 32 78C24 72 18 80 10 76Z", color === "gray" ? "#f3e6d4" : p.tint) + seeds([[76, 49], [96, 56], [114, 62]], p.strong, 2.4, 0.6) }) + cheeks(110, p.cheeks)],
  ["goma", 97, (p, color) => soft(TALL, p.body, p.under, { inner: seeds([[74, 40], [96, 48], [78, 64], [113, 66], [126, 90], [33, 92], [60, 123], [101, 122]], color === "ink" ? "#f1e8da" : "#3a3640", 2.4, 0.8), shine: [50, 60] }) + cheeks(108, p.cheeks)],
  ["ichigo", 102, (p) =>
    fill("M80 12C98 8 112 20 108 38C105 54 92 64 80 66C68 64 55 54 52 38C48 20 62 8 80 12Z", "#ee4a55") + seeds([[66, 29], [94, 29], [80, 36], [61, 43], [99, 43]], "#ffd9a0", 2.3) +
    fill("M80 16C70 16 62 12 60 5C68 4 75 6 80 11C85 6 92 4 100 5C98 12 90 16 80 16Z", "#5b9f4d") + soft(WIDE, p.body, p.under, { shine: [52, 72] }) + cheeks(112, p.cheeks)],
  ["onigiri", 78, (p, color) =>
    soft(RICE, p.body, p.under, { inner: fill("M54 98H106V150H54Z", "#2f3d37") + fill("M54 98H106V103H54Z", "#46584f") + seeds([[90, 44], [36, 114], [125, 116]], color === "gray" ? "#d9d0c0" : p.tint, 3.4, 0.7), shine: [62, 52] }) + cheeks(86, p.cheeks, 33)],
  ["kiri", 92, (p) =>
    `<path d="M50 44C46 22 62 12 80 14C100 10 116 24 110 44Z" fill="${p.tint}" stroke="${p.under}" stroke-width="3"/>` +
    soft(SQUARE, p.body, p.under, { inner: fill("M10 20H150V58C140 68 130 56 118 61C104 67 94 54 80 60C66 66 56 54 42 61C30 66 20 58 10 60Z", "#dc9145") + fill("M10 20H150V45C138 54 128 44 116 48C102 53 92 42 78 47C64 52 54 42 42 48C30 53 20 45 10 47Z", "#b96a26"), shine: null }) + cheeks(103, p.cheeks)],
  ["hishi", 85, (p, color) =>
    soft(DIAMOND, plain.body, p.under, { inner: fill("M0 0H160V68H0Z", color === "gray" ? "#f1e6da" : p.body) + fill("M0 102H160V160H0Z", p.under) + fill("M0 126H160V160H0Z", p.strong), lift: 0, shine: [62, 46], edge: color === "gray" }) + cheeks(94, "#f7a3a5")],
  ["dango", 79, (p) =>
    line("M80 8V153", "#d2a266", 7) + soft("M80 98C104 98 116 109 116 123C116 138 102 147 80 147C58 147 44 138 44 123C44 109 58 98 80 98Z", p.under, p.strong, { lift: 6, shine: null }) +
    soft("M80 12C102 12 113 22 113 35C113 49 100 57 80 57C60 57 47 49 47 35C47 22 58 12 80 12Z", p.tint, p.under, { lift: 5, shine: [62, 26] }) +
    soft("M80 44C110 44 126 58 126 78C126 98 108 109 80 109C52 109 34 98 34 78C34 58 50 44 80 44Z", p.body, p.under, { lift: 6, shine: [54, 60] }) + cheeks(88, p.cheeks, 30)],
  ["kagami", 82, (p) =>
    fill("M80 26C74 14 84 6 98 8C98 18 92 25 80 26Z", "#5b9f4d") + `<circle cx="80" cy="38" r="17" fill="#f6922c"/>` +
    soft("M80 96C126 96 150 106 150 121C150 137 124 144 80 144C36 144 10 137 10 121C10 106 34 96 80 96Z", p.body, p.under, { lift: 7, shine: null }) +
    soft("M80 50C112 50 130 64 130 82C130 100 110 108 80 108C50 108 30 100 30 82C30 64 48 50 80 50Z", p.body, p.under, { lift: 6, shine: [52, 64] }) + cheeks(91, p.cheeks, 32)],
  ["ramune", 90, (p, color) =>
    soft(DOME, p.body, p.under, { inner: fill("M6 116C22 104 32 118 46 112C60 106 70 122 84 114C98 106 110 120 124 112C138 106 146 114 156 110V160H6Z", color === "gray" ? "#dff1ff" : p.tint) +
      [[112, 58, 5], [122, 73, 3]].map(([x, y, r]) => `<circle cx="${x}" cy="${y}" r="${r}" fill="${color === "gray" ? "#dcebf6" : "#fff"}" opacity=".7"/>`).join("") }) + cheeks(100, p.cheeks)],
  ["mitarashi", 103, (p, color) =>
    soft(DOME, "#fff0d6", "#e2c493", { inner: fill("M6 20H154V84C146 98 138 90 134 82C130 74 122 76 120 86C118 100 106 100 104 86C102 74 94 70 86 70C76 70 70 72 66 80C62 92 50 92 48 82C46 74 38 76 36 88C34 104 20 102 18 90L6 84Z", color === "gray" ? "#ffffff" : p.strong) + line("M50 50C62 42 80 41 92 44", color === "gray" ? "#eadfd2" : p.body, 7), shine: null }) + cheeks(113, "#f39c78")],
  ["imo", 97, (p, color) =>
    soft(TALL, p.body, p.under, { inner: line("M80 20C70 44 54 50 30 58M80 20C82 46 100 54 132 60M80 20C76 40 78 50 80 60", color === "gray" ? "#e9dccd" : p.tint, 5), shine: null }) + cheeks(108, p.cheeks)],
];

/** Two of them have a face on a pale part, whatever their color. */
const PALE = ["hishi", "mitarashi"];
const face = (kind: string, y: number, p: Paint) => {
  const eyes = PALE.includes(kind) ? plain.eyes : p.eyes;
  return line(`M61 ${y - 4}v7M99 ${y - 4}v7`, eyes, 9) + line(`M74 ${y + 5}q6 6 12 0`, eyes, 3.4);
};
const sheet = (faces: boolean) => {
  const cells = ROWS.flatMap(([color, paint], row) =>
    KINDS.map(([kind, y, draw], column) => {
      const at = `translate(${column * CELL + CELL / 2} ${row * CELL + CELL / 2}) scale(${SCALE}) translate(-80 -${MIDDLE})`;
      return `<g transform="${at}">${draw(paint, color)}${faces ? face(kind, y, paint) : ""}</g>`;
    }));
  const [w, h] = [KINDS.length * CELL, ROWS.length * CELL];
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}">${cells.join("")}</svg>`;
};

/** The app's icon: a plain mochi that is the whole tile, in the size and place a Mac icon has. It looks up
 * and to the side, so what is farther away on its face is narrower. */
const icon = () => {
  const p = ROWS[10][1], y = 91, far = 0.8;
  // The tile's corners bend slowly, like those of other Mac icons.
  const corner = (n: number) => Array.from({ length: 65 }, (_, i) => {
    const a = (n + i / 64) * Math.PI / 2, bend = (v: number) => Math.sign(v) * Math.abs(v) ** (2 / 5) * 412;
    return `${(512 + bend(Math.cos(a))).toFixed(1)} ${(512 + bend(Math.sin(a))).toFixed(1)}`;
  });
  const tile = `M${[0, 1, 2, 3].flatMap(corner).join("L")}Z`;
  const eye = (x: number, width: number) => line(`M${x} ${y - 6}v11`, p.eyes, width);
  const cheek = (x: number, rx: number) => `<ellipse cx="${x}" cy="${y + 13}" rx="${rx}" ry="5" fill="${p.cheeks}" opacity=".75"/>`;
  const look = eye(62, 10) + eye(64 + 36 * far, 10 * far) + line(`M73 ${y + 8}q${6 * far} 6 ${12 * far} 0`, p.eyes, 3.6) + cheek(47, 8) + cheek(62 + 50 * far, 8 * far * far);
  return `<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024"><defs>
    <linearGradient id="tile" x2="0" y2="1"><stop stop-color="${p.body}"/><stop offset="1" stop-color="#fbefe2"/></linearGradient>
    <clipPath id="edge"><path d="${tile}"/></clipPath>
    <filter id="drop" x="-20%" y="-20%" width="140%" height="140%"><feDropShadow dy="10" stdDeviation="11" flood-opacity=".28"/></filter></defs>
    <path d="${tile}" fill="url(#tile)" filter="url(#drop)"/>
    <g clip-path="url(#edge)"><path d="M100 812Q512 962 924 812V924H100Z" fill="${p.under}"/>
    <g transform="translate(600 470) rotate(-20) scale(9.6) translate(-80 -91)">${look}</g>
    <ellipse cx="230" cy="240" rx="92" ry="46" transform="rotate(-34 230 240)" fill="#fff" opacity=".85"/>
    <path d="${tile}" fill="none" stroke="${p.under}" stroke-width="14"/></g></svg>`;
};

const page = `<!doctype html><body><script type="module">
try {
  const save = async (sheet, name) => fetch("/" + name + ".webp", { method: "POST", body: await sheet.convertToBlob({ type: "image/webp", quality: 0.9 }) });
  const large = ${JSON.stringify(ROWS.map(() => 0))}.map(() => new OffscreenCanvas(${KINDS.length * CELL * 2}, ${CELL * 4}));
  for (const [half, name] of ["body", "idle"].entries()) {
    const image = new Image();
    image.src = "/" + name + ".svg";
    await image.decode();
    const sheet = new OffscreenCanvas(image.width, image.height), pen = sheet.getContext("2d");
    pen.drawImage(image, 0, 0);
    // These are vectors, so a larger one is as sharp.
    large.forEach((to, row) => to.getContext("2d").drawImage(image, 0, row * ${CELL}, image.width, ${CELL}, 0, half * ${CELL * 2}, to.width, ${CELL * 2}));
    if (name === "body") {
      // How far each mochi reaches from the middle of its cell, clockwise from the right, and how
      // far out its face may go. A picture is 3.05 body radii wide.
      const RAYS = 128, unit = ${CELL} / 3.05, all = [];
      for (let column = 0; column < ${KINDS.length}; column++) {
        const { data } = pen.getImageData(column * ${CELL}, 0, ${CELL}, ${CELL});
        const reach = Array.from({ length: RAYS }, (_, n) => {
          const [dx, dy] = [Math.cos(n / RAYS * 2 * Math.PI), Math.sin(n / RAYS * 2 * Math.PI)];
          for (let r = ${CELL} / 2 - 1; r > 0; r -= 0.5) if (data[(Math.floor(${CELL} / 2 + dy * r) * ${CELL} + Math.floor(${CELL} / 2 + dx * r)) * 4 + 3] > 127) return r / unit;
          return 0;
        });
        all.push(...reach, ...reach.map((r) => r * 0.86));
      }
      await fetch("/shapes.bin", { method: "POST", body: new Float32Array(all) });
    }
    if (name === "idle") {
      const small = new OffscreenCanvas(image.width * 1.5, image.height * 1.5);
      small.getContext("2d").drawImage(image, 0, 0, small.width, small.height);
      await save(small, name);
    }
  }
  for (const [row, sheet] of large.entries()) await save(sheet, row);
  const image = new Image();
  image.src = "/icon.svg";
  await image.decode();
  const tile = new OffscreenCanvas(1024, 1024);
  tile.getContext("2d").drawImage(image, 0, 0);
  await fetch("/icon.png", { method: "POST", body: await tile.convertToBlob({ type: "image/png" }) });
  await fetch("/done", { method: "POST" });
} catch (error) { await fetch("/failed", { method: "POST", body: String(error?.stack ?? error) }); }
</script>`;

const finished = Promise.withResolvers<void>();
const server = Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  async fetch(request) {
    const { pathname } = new URL(request.url);
    if (request.method === "GET") {
      const svg = pathname.match(/^\/(body|idle|icon)\.svg$/);
      return svg ? new Response(svg[1] === "icon" ? icon() : sheet(svg[1] === "idle"), { headers: { "Content-Type": "image/svg+xml" } }) : new Response(page, { headers: { "Content-Type": "text/html" } });
    }
    if (pathname === "/done") finished.resolve();
    else if (pathname === "/failed") finished.reject(new Error(await request.text()));
    else if (/^\/((idle|[0-9]+)\.webp|shapes\.bin|icon\.png)$/.test(pathname)) await Bun.write(join(import.meta.dir, "mochi", pathname), await request.arrayBuffer());
    return new Response();
  },
});
const work = mkdtempSync(join(tmpdir(), "mochis-"));
const browser = Bun.spawn([chrome, "--headless=new", `--user-data-dir=${work}`, "--no-first-run", "--disable-extensions", server.url.href], { stdout: "ignore", stderr: "ignore" });
const timer = setTimeout(() => finished.reject(new Error("Timed out")), 60_000);
try {
  await finished.promise;
  console.log(`Drew ${KINDS.length} mochis in ${ROWS.length} rows`);
} finally {
  clearTimeout(timer);
  browser.kill();
  await browser.exited;
  server.stop(true);
  rmSync(work, { recursive: true, force: true });
}
