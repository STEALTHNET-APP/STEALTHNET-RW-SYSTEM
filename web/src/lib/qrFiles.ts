import { encode } from 'uqr';

export type QrEcc = 'L' | 'M' | 'Q' | 'H';
export type QrModules = { size: number; data: boolean[][] };
export type QrKind = 'site' | 'bot' | 'print';
export type TextSpot = { x: number; y: number; size: number; width: number };
export type SheetBox = { x: number; y: number; side: number };
export type SheetLayout = { width: number; height: number; title: TextSpot; boxes: SheetBox[]; labels: TextSpot[]; footer: TextSpot };
export type SheetItem = { label: string; url: string };
export type Sheet = { brand: string; footer: string; items: SheetItem[] };

export const FILE_ECC: QrEcc = 'M';
export const FILE_BORDER = 4;
export const PNG_SIDE = 1024;
export const PRINT_DPI = 300;
export const SHEET_WIDTH = 2480;
export const SHEET_HEIGHT = 1754;

const SHEET_MARGIN = 160;
const SHEET_QR = 960;
const SHEET_GAP = 240;
const SHEET_QR_TOP = 360;
const PNG_SIGNATURE = [137, 80, 78, 71, 13, 10, 26, 10];
const FALLBACK_FONT = 'system-ui, -apple-system, "Segoe UI", Roboto, Arial, sans-serif';

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[n] = c >>> 0;
  }
  return table;
})();

export function qrModules(text: string, border = FILE_BORDER, ecc: QrEcc = FILE_ECC): QrModules {
  const code = encode(text, { ecc, border });
  return { size: code.size, data: code.data };
}

export function qrPath(code: QrModules): string {
  const parts: string[] = [];
  code.data.forEach((row, y) => {
    row.forEach((dark, x) => {
      if (dark) {
        parts.push(`M${x} ${y}h1v1h-1z`);
      }
    });
  });
  return parts.join('');
}

export function cellSize(modules: number, side = PNG_SIDE): number {
  return Math.max(1, Math.ceil(side / modules));
}

export function qrSvg(text: string): string {
  const code = qrModules(text);
  const side = cellSize(code.size) * code.size;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${side}" height="${side}" viewBox="0 0 ${code.size} ${code.size}" shape-rendering="crispEdges"><rect width="${code.size}" height="${code.size}" fill="#ffffff"/><path d="${qrPath(code)}" fill="#000000"/></svg>\n`;
}

export function refFileName(code: string, kind: QrKind, ext: 'png' | 'svg'): string {
  const clean = code.replace(/[^0-9A-Za-z_-]/g, '').slice(0, 40);
  return `${clean ? `ref-${clean}` : 'ref'}-${kind}.${ext}`;
}

export function sheetLayout(count: number): SheetLayout {
  const n = count >= 2 ? 2 : 1;
  const row = n * SHEET_QR + (n - 1) * SHEET_GAP;
  const left = (SHEET_WIDTH - row) / 2;
  const boxes = Array.from({ length: n }, (_, i) => ({ x: left + i * (SHEET_QR + SHEET_GAP), y: SHEET_QR_TOP, side: SHEET_QR }));
  return {
    width: SHEET_WIDTH,
    height: SHEET_HEIGHT,
    title: { x: SHEET_WIDTH / 2, y: 220, size: 120, width: SHEET_WIDTH - 2 * SHEET_MARGIN },
    boxes,
    labels: boxes.map((box) => ({ x: box.x + box.side / 2, y: box.y + box.side + 90, size: 80, width: box.side })),
    footer: { x: SHEET_WIDTH / 2, y: SHEET_HEIGHT - 150, size: 64, width: SHEET_WIDTH - 2 * SHEET_MARGIN },
  };
}

export function crc32(bytes: Uint8Array): number {
  let c = 0xffffffff;
  for (const b of bytes) {
    c = (CRC_TABLE[(c ^ b) & 0xff] ?? 0) ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function chunkType(png: Uint8Array, at: number): string {
  return String.fromCharCode(...png.subarray(at + 4, at + 8));
}

function hasPhys(png: Uint8Array): boolean {
  const view = new DataView(png.buffer, png.byteOffset, png.byteLength);
  let at = 8;
  while (at + 8 <= png.length) {
    const type = chunkType(png, at);
    if (type === 'pHYs') {
      return true;
    }
    if (type === 'IDAT') {
      return false;
    }
    at += 12 + view.getUint32(at);
  }
  return false;
}

export function withDpi(png: Uint8Array, dpi = PRINT_DPI): Uint8Array {
  const ihdrEnd = 33;
  const valid = png.length > ihdrEnd && PNG_SIGNATURE.every((b, i) => png[i] === b) && chunkType(png, 8) === 'IHDR';
  if (!valid || hasPhys(png)) {
    return png;
  }
  const perMeter = Math.round(dpi / 0.0254);
  const chunk = new Uint8Array(21);
  const view = new DataView(chunk.buffer);
  view.setUint32(0, 9);
  chunk.set([112, 72, 89, 115], 4);
  view.setUint32(8, perMeter);
  view.setUint32(12, perMeter);
  chunk[16] = 1;
  view.setUint32(17, crc32(chunk.subarray(4, 17)));
  const out = new Uint8Array(png.length + chunk.length);
  out.set(png.subarray(0, ihdrEnd), 0);
  out.set(chunk, ihdrEnd);
  out.set(png.subarray(ihdrEnd), ihdrEnd + chunk.length);
  return out;
}

export function saveBlob(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = name;
  link.rel = 'noopener';
  document.body.append(link);
  link.click();
  link.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 2000);
}

function canvasOf(width: number, height: number): [HTMLCanvasElement, CanvasRenderingContext2D] {
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext('2d');
  if (!ctx) {
    throw new Error('canvas');
  }
  ctx.fillStyle = '#ffffff';
  ctx.fillRect(0, 0, width, height);
  return [canvas, ctx];
}

function drawModules(ctx: CanvasRenderingContext2D, code: QrModules, x0: number, y0: number, cell: number) {
  ctx.fillStyle = '#000000';
  code.data.forEach((row, y) => {
    row.forEach((dark, x) => {
      if (dark) {
        ctx.fillRect(x0 + x * cell, y0 + y * cell, cell, cell);
      }
    });
  });
}

async function pngOf(canvas: HTMLCanvasElement): Promise<Blob> {
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'));
  if (!blob) {
    throw new Error('png');
  }
  const bytes = withDpi(new Uint8Array(await blob.arrayBuffer()));
  return new Blob([bytes as BlobPart], { type: 'image/png' });
}

function pageFont(): string {
  return getComputedStyle(document.body).fontFamily || FALLBACK_FONT;
}

function fitText(ctx: CanvasRenderingContext2D, text: string, weight: number, spot: TextSpot, family: string) {
  let size = spot.size;
  ctx.font = `${weight} ${size}px ${family}`;
  while (size > 24 && ctx.measureText(text).width > spot.width) {
    size -= 4;
    ctx.font = `${weight} ${size}px ${family}`;
  }
  ctx.fillText(text, spot.x, spot.y, spot.width);
}

export function saveQrSvg(text: string, name: string) {
  saveBlob(new Blob([qrSvg(text)], { type: 'image/svg+xml' }), name);
}

export async function qrPng(text: string): Promise<Blob> {
  const code = qrModules(text);
  const cell = cellSize(code.size);
  const [canvas, ctx] = canvasOf(cell * code.size, cell * code.size);
  drawModules(ctx, code, 0, 0, cell);
  return pngOf(canvas);
}

export async function saveQrPng(text: string, name: string) {
  saveBlob(await qrPng(text), name);
}

export async function sheetPng(sheet: Sheet): Promise<Blob> {
  const items = sheet.items.slice(0, 2);
  if (!items.length) {
    throw new Error('sheet');
  }
  const layout = sheetLayout(items.length);
  const [canvas, ctx] = canvasOf(layout.width, layout.height);
  await document.fonts?.ready;
  const family = pageFont();
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  ctx.fillStyle = '#111111';
  fitText(ctx, sheet.brand, 800, layout.title, family);
  layout.boxes.forEach((box, i) => {
    const item = items[i];
    const label = layout.labels[i];
    if (!item || !label) {
      return;
    }
    const code = qrModules(item.url);
    const cell = Math.floor(box.side / code.size);
    const offset = Math.round((box.side - cell * code.size) / 2);
    drawModules(ctx, code, box.x + offset, box.y + offset, cell);
    ctx.fillStyle = '#111111';
    fitText(ctx, item.label, 700, label, family);
  });
  ctx.fillStyle = '#444444';
  fitText(ctx, sheet.footer, 600, layout.footer, family);
  return pngOf(canvas);
}

export async function saveSheet(sheet: Sheet, name: string) {
  saveBlob(await sheetPng(sheet), name);
}
