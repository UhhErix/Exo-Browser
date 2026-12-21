import assert from 'node:assert/strict';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';

const kit = resolve(import.meta.dirname, '..');
const workspace = resolve(kit, '../..');
const browser = existsSync(join(workspace, 'crates/exo-browser'));
const root = browser ? workspace : dirname(workspace);
const product = browser ? 'browser' : existsSync(join(root, 'ExoLauncher')) ? 'launcher' : 'cinema';
const require = createRequire(join(root, 'tools/package.json'));
const CK = await require('canvaskit-wasm')();
const check = process.argv.includes('--check');
const sizes = [16, 20, 24, 28, 32, 36, 40, 44, 48, 56, 60, 64, 72, 80, 96, 120, 128, 144, 160, 192, 256];
const slant = Math.tan(11 * Math.PI / 180);
const n = (v) => Number(v.toFixed(3));
const point = (x, y) => `${n(x + (32 - y) * slant)} ${n(y)}`;

function plate(inset) {
  const r = 32 - inset;
  const corners = [[0.47, 1, 0.61, 1, 0.76, 0.92], [0.83, 0.883, 0.883, 0.83, 0.92, 0.76], [1, 0.61, 1, 0.47, 1, 0]];
  let d = `M32 ${n(inset)}`;
  for (let q = 0; q < 4; q++) {
    for (const c of corners) {
      d += 'C' + [0, 2, 4].map((i) => {
        const x = c[i] * r, y = c[i + 1] * r;
        return `${n(32 + [x, y, -x, -y][q])} ${n(32 + [-y, x, y, -x][q])}`;
      }).join(' ');
    }
  }
  return d + 'Z';
}

function slab(x, y, w, h, r, notch = 0) {
  const p = (u, v) => point(x + u, y + v);
  const right = notch ? `L${p(w, h / 2 - notch)}C${p(w - 1.32 * notch, h / 2 - notch)} ${p(w - 1.32 * notch, h / 2 + notch)} ${p(w, h / 2 + notch)}` : '';
  const left = notch ? `L${p(0, h / 2 + notch)}C${p(1.32 * notch, h / 2 + notch)} ${p(1.32 * notch, h / 2 - notch)} ${p(0, h / 2 - notch)}` : '';
  return `M${p(r, 0)}L${p(w - r, 0)}Q${p(w, 0)} ${p(w, r)}${right}L${p(w, h - r)}Q${p(w, h)} ${p(w - r, h)}L${p(r, h)}Q${p(0, h)} ${p(0, h - r)}${left}L${p(0, r)}Q${p(0, 0)} ${p(r, 0)}Z`;
}

function bars(size) {
  const px = 64 / size;
  const [outer, inner, gap] = size < 64
    ? ({ 16: [2, 2, 2], 20: [3, 2, 2], 24: [4, 4, 2], 28: [4, 4, 3], 32: [5, 4, 3],
         36: [5, 6, 3], 40: [6, 6, 3], 44: [7, 6, 4], 48: [7, 8, 4], 56: [9, 8, 4], 60: [9, 10, 5] })[size].map((v) => v * px)
    : [10, 10, 5];
  const w = ({ 16: 43, 20: 40, 24: 36, 28: 39 })[size] ?? 38;
  const short = w * 0.66;
  const x = 32 - w / 2 + (w - short) / 2 * short * inner / (2 * outer * w + inner * short);
  const pitch = gap + (outer + inner) / 2;
  return [[-pitch, w, outer], [0, short, inner], [pitch, w, outer]].map(([dy, width, h]) =>
    slab(x, 32 + dy - h / 2, width, h, Math.min(2.4, h * 0.24)));
}

function panes(size) {
  const px = 64 / size;
  const h = size < 64 ? 2 * Math.round(size * 0.235) * px : 30;
  const w = size === 36 ? 43 : size <= 24 || size === 40 || size === 44 ? 42 : 41;
  const gap = Math.max(4.5, 1.4 * px);
  const x = 32 - w / 2 - 1.05;
  const y = 32 - h / 2;
  const side = size <= 20 ? 9.5 : 9;
  const page = x + side + gap;
  const line = size < 64 ? Math.round(size * 0.08) * px : 5;
  const top = size < 64 ? Math.round(size * 0.095) * px : 6;
  const width = w - side - gap;
  const r = size <= 20 ? 2 : 2.6;
  return [
    slab(x, y, side, h, r),
    slab(page, y, width, top, Math.min(r, top * 0.38)) + slab(page, y + top + line, width, h - top - line, r),
  ];
}

function ticket(size, pad = 0) {
  const px = 64 / size;
  const h = size < 64 ? Math.round(size * 0.235) * 2 * px : 30;
  const w = size <= 20 ? 44 : size <= 32 ? 42 : size <= 40 ? 44 : 43;
  const count = size < 24 ? 0 : size < 32 ? 2 : size < 48 ? 3 : 5;
  const x = count ? 27 : 31;
  const scale = count ? 1 : 1.18;
  const p = (u, v) => point(x + u * scale, 32 + v * scale);
  const play = `M${p(-4, -6)}Q${p(-4, -8.4)} ${p(-2, -7.2)}L${p(8.5, -1.2)}Q${p(10.6, 0)} ${p(8.5, 1.2)}L${p(-2, 7.2)}Q${p(-4, 8.4)} ${p(-4, 6)}Z`;
  const pitch = (h - 4) / Math.max(1, count);
  const pw = Math.max(2.45, px * 1.1) + 2 * pad;
  const ph = pitch * 0.57 + 2 * pad;
  const punches = Array.from({ length: count }, (_, i) => slab(43 - pw / 2, 32 + (i - (count - 1) / 2) * pitch - ph / 2, pw, ph, 0.55));
  return [slab(32 - w / 2, 32 - h / 2, w, h, 2.6, 4.65) + play, ...punches];
}

const marks = { launcher: bars, browser: panes, cinema: ticket };
const mark = (app, size) => marks[app](size).join('');
const white = '#ffffff';
const tile = (app, size) => [
  [size <= 32 ? '#47474a' : '#363639', plate(0)],
  ['#000000', plate(Math.max(0.72, 54 / size))],
  [white, mark(app, size)],
];

function svg(layers, size = 64) {
  const paths = layers.map(([color, d]) => `<path fill="${color}" fill-rule="evenodd" d="${d}"/>`);
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 64 64">\n${paths.join('\n')}\n</svg>\n`;
}

function render(layers, size, source = size, x = 0, y = 0) {
  const ss = size <= 64 ? 12 : size <= 256 ? 4 : 2;
  const dim = size * ss;
  const surface = CK.MakeSurface(dim, dim);
  const canvas = surface.getCanvas();
  const paint = new CK.Paint();
  paint.setAntiAlias(true);
  canvas.clear(CK.TRANSPARENT);
  canvas.translate(-x * ss, -y * ss);
  canvas.scale(source * ss / 64, source * ss / 64);
  for (const [color, path, scale = 1] of layers) {
    const shape = CK.Path.MakeFromSVGString(path);
    shape.setFillType(CK.FillType.EvenOdd);
    paint.setColor(CK.parseColorString(color));
    canvas.save();
    canvas.translate(32 * (1 - scale), 32 * (1 - scale));
    canvas.scale(scale, scale);
    canvas.drawPath(shape, paint);
    canvas.restore();
    shape.delete();
  }
  const info = { width: dim, height: dim, alphaType: CK.AlphaType.Premul, colorType: CK.ColorType.RGBA_8888, colorSpace: CK.ColorSpace.SRGB };
  const src = canvas.readPixels(0, 0, info);
  paint.delete();
  surface.dispose();
  const data = new Uint8Array(size * size * 4);
  for (let i = 0; i < size * size; i++) {
    const offset = (Math.floor(i / size) * dim + i % size) * ss * 4;
    let r = 0, g = 0, b = 0, a = 0;
    for (let y = 0; y < ss; y++) {
      let k = offset + y * dim * 4;
      for (let x = 0; x < ss; x++, k += 4) {
        r += src[k]; g += src[k + 1]; b += src[k + 2]; a += src[k + 3];
      }
    }
    const j = i * 4;
    if (Math.round(a / (ss * ss))) {
      data[j] = Math.round(255 * r / a);
      data[j + 1] = Math.round(255 * g / a);
      data[j + 2] = Math.round(255 * b / a);
      data[j + 3] = Math.round(a / (ss * ss));
    }
  }
  const image = CK.MakeImage({ ...info, width: size, height: size, alphaType: CK.AlphaType.Unpremul }, data, size * 4);
  const png = Buffer.from(image.encodeToBytes(CK.ImageFormat.PNG, 100));
  image.delete();
  return { size, png, data };
}

function ico(frames) {
  const dir = Buffer.alloc(6 + frames.length * 16);
  dir.writeUInt16LE(1, 2);
  dir.writeUInt16LE(frames.length, 4);
  let offset = dir.length;
  frames.forEach(({ size, png }, i) => {
    const k = 6 + i * 16;
    dir[k] = dir[k + 1] = size === 256 ? 0 : size;
    dir.writeUInt16LE(1, k + 4);
    dir.writeUInt16LE(32, k + 6);
    dir.writeUInt32LE(png.length, k + 8);
    dir.writeUInt32LE(offset, k + 12);
    offset += png.length;
  });
  return Buffer.concat([dir, ...frames.map((f) => f.png)]);
}

function bmp({ size, data }) {
  const stride = (size + 3) & ~3;
  const off = 54 + 256 * 4;
  const buf = Buffer.alloc(off + size * stride);
  buf.write('BM');
  buf.writeUInt32LE(buf.length, 2);
  buf.writeUInt32LE(off, 10);
  buf.writeUInt32LE(40, 14);
  buf.writeUInt32LE(size, 18);
  buf.writeUInt32LE(size, 22);
  buf.writeUInt16LE(1, 26);
  buf.writeUInt16LE(8, 28);
  buf.writeUInt32LE(stride * size, 34);
  for (let i = 0; i < 256; i++) buf.fill(i, 54 + 4 * i, 57 + 4 * i);
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const i = 4 * (y * size + x);
      buf[off + (size - 1 - y) * stride + x] = Math.round(data[i] * data[i + 3] / 255);
    }
  }
  return buf;
}

function countShapes(data, size, white) {
  const seen = new Uint8Array(size * size);
  let count = 0;
  for (let i = 0; i < seen.length; i++) {
    if (seen[i] || (data[4 * i] >= 128) !== white) continue;
    const pending = [i];
    seen[i] = 1;
    count++;
    const visit = (j) => {
      if (seen[j] || (data[4 * j] >= 128) !== white) return;
      seen[j] = 1;
      pending.push(j);
    };
    while (pending.length) {
      const j = pending.pop();
      if (j % size) visit(j - 1);
      if ((j + 1) % size) visit(j + 1);
      if (j >= size) visit(j - size);
      if (j + size < seen.length) visit(j + size);
    }
  }
  return count;
}

function inspect({ size, data }) {
  const pixel = (x, y, c = 0) => data[(size * y + x) * 4 + c];
  assert.equal(pixel(0, 0, 3), 0);
  assert.equal(pixel(size / 2, size / 2, 3), 255);
  let area = 0, dx = 0, dy = 0;
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const ink = Math.max(0, (pixel(x, y) - 80) / 175);
      if (!ink) continue;
      assert.equal(pixel(x, y, 3), 255);
      area += ink;
      dx += ink * (x + 0.5 - size / 2);
      dy += ink * (y + 0.5 - size / 2);
    }
  }
  const ratio = area / (size * size);
  const centre = Math.hypot(dx, dy) / area / size;
  const at = `${product} at ${size}px`;
  assert.equal(countShapes(data, size, true), product === 'cinema' ? 1 : 3, `${at}: disconnected or merged strokes`);
  assert.equal(countShapes(data, size, false) - 1, product === 'cinema' ? ticket(size).length : 0, `${at}: lost counter`);
  assert(ratio > 0.205 && ratio < 0.275 && centre < 0.04, `${at}: area ${ratio}, centre ${centre}`);
  return ratio;
}

function sheet(frames) {
  const width = frames.reduce((sum, f) => sum + f.size + 16, 16);
  const surface = CK.MakeSurface(width, 576);
  const canvas = surface.getCanvas();
  const paint = new CK.Paint();
  canvas.clear(CK.BLACK);
  paint.setColor(CK.parseColorString('#f5f5f7'));
  canvas.drawRect(CK.XYWHRect(0, 288, width, 288), paint);
  let x = 16;
  for (const { size, png } of frames) {
    const image = CK.MakeImageFromEncoded(png);
    for (const y of [144, 432]) canvas.drawImage(image, x, y - size / 2, paint);
    image.delete();
    x += size + 16;
  }
  const image = surface.makeImageSnapshot();
  const png = Buffer.from(image.encodeToBytes(CK.ImageFormat.PNG, 100));
  image.delete();
  paint.delete();
  surface.dispose();
  return png;
}

function avatar() {
  const circle = (r) => `M32 ${32 - r}a${r} ${r} 0 1 0 0 ${2*r}a${r} ${r} 0 1 0 0 ${-2*r}Z`;
  return render([['#363639', circle(32)], ['#000000', circle(31.3)], [white, mark(product, 64), 0.84]], 1024).png;
}

function vectors() {
  const lines = ['use rune::Icon;', ''];
  const icon = (name, d) => `Icon { name: "exo-${name}", view: 64.0, body: r#"<path fill="currentColor" fill-rule="evenodd" d="${d}"/>"# }`;
  const cuts = sizes.filter((px) => px <= 64);
  lines.push(`pub(super) const CUTS: [u32; ${cuts.length}] = [${cuts.join(', ')}];`, '');
  for (const app of Object.keys(marks)) {
    lines.push(`pub(super) static ${app.toUpperCase()}: [Icon; ${cuts.length}] = [`);
    for (const px of cuts) lines.push(`    ${icon(`${app}-mark-${px}`, mark(app, px))},`);
    lines.push('];', '');
  }
  const [side, page] = panes(64);
  lines.push(`pub static BROWSER_SIDEBAR: Icon = ${icon('browser-sidebar', side)};`);
  lines.push(`pub static BROWSER_PAGE: Icon = ${icon('browser-page', page)};`);
  return lines.join('\n') + '\n';
}

let count = 0;
function output(file, value) {
  const path = resolve(root, file);
  const text = typeof value === 'string';
  if (check) {
    const actual = text ? readFileSync(path, 'utf8').replaceAll('\r\n', '\n') : readFileSync(path);
    assert(text ? actual === value : value.equals(actual), `out of date: ${file}`);
  } else {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, text && !browser ? value.replaceAll('\n', '\r\n') : value);
  }
  count++;
}

const frames = sizes.map((s) => render(tile(product, s), s));
const weights = frames.map(inspect);
for (let i = 1; i < weights.length; i++) {
  assert(Math.abs(weights[i] - weights[i - 1]) < 0.025, `${product}: inconsistent weight at ${sizes[i]}px`);
}
const app = join(workspace, 'crates', browser ? 'exo-browser' : product === 'launcher' ? 'exo-ui' : 'exo-cinema-ui', 'assets');
const png = frames.at(-1).png;
const pack = ico(frames);
const big = svg(tile(product, 64));
const intro = (file, d) => output(join(app, 'intro', file + '.png'), render([[white, d]], 384).png);
if (product === 'launcher' || check) output(join(kit, 'src/icons/marks.rs'), vectors());
if (product === 'launcher') {
  output('.github/discord/exo-launcher-avatar.png', avatar());
  output('ExoLauncher/Assets/ExoLauncher.ico', pack);
  output('brand/exo-mark.svg', big);
  output('docs/media/logo.png', png);
  output(join(app, 'tray.png'), frames.find((f) => f.size === 32).png);
  output('.github/discord/exo-launcher-icon.png', render(tile(product, 1024), 1024).png);
  bars(64).forEach((d, i) => intro(`bar-${i}`, d));
  for (const scale of [100, 125, 150, 175, 200, 250, 300]) {
    const px = Math.round(72 * scale / 100);
    output(`tools/installer/ui/mark-${scale}.bmp`, bmp(render(tile(product, px), px)));
  }
} else if (browser) {
  output(join(app, 'exo-browser.ico'), pack);
  output(join(app, 'exo-browser.svg'), big);
  output(join(app, 'exo-browser-small.svg'), svg(tile(product, 16), 16));
  output(join(app, 'exo-browser-256.png'), png);
} else {
  output('src/ExoCinema/Assets/ExoCinema.ico', pack);
  output('brand/exo-cinema.svg', big);
  output('brand/discord/exo-cinema-avatar.png', avatar());
  output('tools/logo-sizes.png', sheet(frames));
  output('docs/media/logo.png', png);
  output('brand/exo-cinema-256.png', png);
  output('brand/discord/exo-cinema-icon.png', render(tile(product, 512), 512).png);
  output(join(kit, 'assets/brand/logo.svg'), big);
  output(join(kit, 'assets/brand/logo.png'), png);
  output(join(kit, 'assets/brand/mark.svg'), svg([[white, mark(product, 20)]], 20));
  const [, ...holes] = ticket(64, 0.38);
  intro('ticket', mark(product, 64));
  holes.forEach((d, i) => {
    const dy = (i - 2) * 5.2;
    const x = Math.round((43 - dy * slant) * 6);
    const y = Math.round((32 + dy) * 6);
    const cut = render([[white, d]], 24, 384, x - 12, y - 12);
    output(join(app, 'intro', `punch-${i}.png`), cut.png);
  });
}
output(join(app, 'intro/plate.png'), render(tile(product, 64).slice(0, 2), 384).png);
console.log(`${product}: ${check ? 'verified' : 'generated'} ${count} files, ${sizes.length} icon sizes (16–256), ${pack.length} bytes`);
