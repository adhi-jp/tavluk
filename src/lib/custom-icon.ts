export const iconSize = 32;
export const maxGlyphOffset = 50; // Percent of the icon box.
export const minGlyphScale = 50;
export const defaultGlyphAdjustment = { x: 0, y: 0, scale: 100 } as const;
type GlyphAdjustment = { x: number; y: number; scale: number };
const pixelBytes = iconSize * iconSize * 4;
const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" });

const invalidText = /[\p{Cc}\p{Cs}\p{Bidi_Control}]/u;

export function validIconFont(font: string) {
  return font.length <= 256 && !invalidText.test(font);
}

function validGlyph(symbol: string, font: string) {
  return symbol.trim() && symbol.length <= 64 && validIconFont(font) && !invalidText.test(symbol) &&
    graphemes.segment(symbol).containing(0)?.segment === symbol;
}

function validOffset(value: number) {
  return Number.isInteger(value) && Math.abs(value) <= maxGlyphOffset;
}

function validAdjustment({ x, y, scale }: GlyphAdjustment) {
  return validOffset(x) && validOffset(y) && Number.isInteger(scale) && scale >= minGlyphScale && scale <= 100;
}

export function glyphIcon(input: string, family: string, adjustment: GlyphAdjustment = defaultGlyphAdjustment) {
  const code = /^U\+([\da-f]{1,6})$/i.exec(input.trim());
  const point = code && parseInt(code[1]!, 16);
  if (point !== null && point > 0x10ffff) return;
  const symbol = point === null ? input.trim() : String.fromCodePoint(point);
  const font = family.trim();
  if (!validGlyph(symbol, font) || !validAdjustment(adjustment)) return;
  const { x, y, scale } = adjustment;
  return "glyph:" + JSON.stringify(x || y || scale !== 100 ? [symbol, font, x, y, scale] : [symbol, font]);
}

export type Artwork =
  | { symbol: string; font: string; adjustment?: GlyphAdjustment }
  | { pixels: Uint8ClampedArray<ArrayBuffer> };

export function readIcon(value?: string): Artwork | undefined {
  if (!value) return;
  try {
    if (value.startsWith("glyph:") && value.length <= 2048) {
      const fields: unknown = JSON.parse(value.slice(6));
      if (!Array.isArray(fields)) return;
      const [symbol, font, x, y, scale] = fields;
      if (typeof symbol !== "string" || typeof font !== "string" || !validGlyph(symbol, font)) return;
      if (fields.length === 2) return { symbol, font };
      const adjustment = { x, y, scale };
      if (fields.length === 5 && validAdjustment(adjustment)) return { symbol, font, adjustment };
    } else if (value.startsWith("rgba:") && value.length === 5 + Math.ceil(pixelBytes / 3) * 4) {
      const bytes = atob(value.slice(5));
      if (bytes.length === pixelBytes) return { pixels: Uint8ClampedArray.from(bytes, c => c.charCodeAt(0)) };
    }
  } catch {
    // A bad icon in a hand-edited file leaves the name and status visible.
  }
}

// Decode SVG only as an image. Keep pixels, never markup, a filename or a URL.
export async function importIcon(file: File) {
  // Match the image pane's file and pixel limits.
  if (file.size > 64 * 1024 * 1024) throw new Error();
  const url = URL.createObjectURL(file);
  try {
    const image = new Image();
    await new Promise<void>((resolve, reject) => {
      image.onload = () => resolve();
      image.onerror = reject;
      image.src = url;
    });
    const width = image.naturalWidth;
    const height = image.naturalHeight;
    if (!width || !height || width * height > 100_000_000) throw new Error();
    const scale = iconSize / Math.max(width, height);
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = iconSize;
    const context = canvas.getContext("2d")!;
    context.imageSmoothingQuality = "high";
    context.drawImage(image, (iconSize - width * scale) / 2, (iconSize - height * scale) / 2, width * scale, height * scale);
    return "rgba:" + btoa(String.fromCharCode(...context.getImageData(0, 0, iconSize, iconSize).data));
  } finally {
    URL.revokeObjectURL(url);
  }
}
