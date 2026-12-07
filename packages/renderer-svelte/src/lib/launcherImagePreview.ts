import { isLauncherImage, isLauncherImageWithinBudget } from "./launcherImage";

const MAX_SIDE = 4096;
const MAX_PIXELS = 8_000_000;
const PNG_HEADER_BYTES = 33;
const MAX_JPEG_HEADER_BYTES = 256 * 1024;

type Dimensions = { width: number; height: number };

function withinBudget({ width, height }: Dimensions): boolean {
  return width > 0 && height > 0 &&
    width <= MAX_SIDE && height <= MAX_SIDE && width * height <= MAX_PIXELS;
}

function pngDimensions(header: DataView): Dimensions | undefined {
  // Only the leading signature and IHDR are needed to bound the decoder.
  if (header.byteLength < PNG_HEADER_BYTES ||
      header.getUint32(0) !== 0x89504e47 || header.getUint32(4) !== 0x0d0a1a0a ||
      header.getUint32(8) !== 13 || header.getUint32(12) !== 0x49484452) return;
  return { width: header.getUint32(16), height: header.getUint32(20) };
}

function jpegDimensions(header: DataView): Dimensions | undefined {
  const end = header.byteLength;
  if (end < 2 || header.getUint16(0) !== 0xffd8) return;

  let offset = 2;
  while (offset < end && header.getUint8(offset) === 0xff) {
    // JPEG permits fill bytes ahead of a marker.
    while (offset < end && header.getUint8(offset) === 0xff) offset += 1;
    if (offset + 3 > end) return;
    const marker = header.getUint8(offset++);
    if (marker === 0xd9 || marker === 0xda) return;
    const length = header.getUint16(offset);
    if (length < 2 || offset + length > end) return;

    // SOF markers carry the frame dimensions. DHT, JPG, and DAC share the range.
    if (marker >= 0xc0 && marker <= 0xcf && marker !== 0xc4 && marker !== 0xc8 && marker !== 0xcc) {
      if (length < 8) return;
      return { width: header.getUint16(offset + 5), height: header.getUint16(offset + 3) };
    }
    offset += length;
  }
}

export async function paintClipboardImagePreview(
  image: File,
  canvas: HTMLCanvasElement,
  isCurrent: () => boolean,
): Promise<boolean> {
  if (!isCurrent() || !isLauncherImage(image) || !isLauncherImageWithinBudget(image) ||
      typeof createImageBitmap !== "function") return false;

  let bitmap: ImageBitmap | undefined;
  try {
    const isPng = image.type === "image/png";
    const headLength = isPng ? PNG_HEADER_BYTES : MAX_JPEG_HEADER_BYTES;
    const header = new DataView(await image.slice(0, headLength).arrayBuffer());
    const dimensions = isPng ? pngDimensions(header) : jpegDimensions(header);
    if (!isCurrent() || !dimensions || !withinBudget(dimensions)) return false;

    const context = canvas.getContext("2d");
    if (!context) return false;
    bitmap = await createImageBitmap(image);
    if (!isCurrent() || !withinBudget(bitmap)) return false;

    const scale = Math.min(canvas.width / bitmap.width, canvas.height / bitmap.height);
    const width = bitmap.width * scale;
    const height = bitmap.height * scale;
    context.clearRect(0, 0, canvas.width, canvas.height);
    context.drawImage(bitmap, (canvas.width - width) / 2, (canvas.height - height) / 2, width, height);
    return true;
  } catch {
    return false;
  } finally {
    bitmap?.close();
  }
}
