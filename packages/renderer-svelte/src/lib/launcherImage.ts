const MAX_IMAGE_BYTES = 8 * 1024 * 1024;

export function isLauncherImage(file: Pick<File, "type">): boolean {
  return file.type === "image/png" || file.type === "image/jpeg";
}

export function isLauncherImageWithinBudget(file: Pick<File, "size">): boolean {
  return file.size > 0 && file.size <= MAX_IMAGE_BYTES;
}

function readDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error("无法读取粘贴的图片"));
    reader.onabort = () => reject(new Error("已取消读取图片"));
    reader.onload = () => {
      if (typeof reader.result === "string") resolve(reader.result);
      else reject(new Error("无法读取粘贴的图片"));
    };
    reader.readAsDataURL(file);
  });
}

export async function encodeLauncherImage(
  file: File,
  isCurrent: () => boolean,
  read: (file: File) => Promise<string> = readDataUrl,
): Promise<string | undefined> {
  if (!isCurrent()) return undefined;
  if (!isLauncherImage(file) || !isLauncherImageWithinBudget(file)) {
    throw new Error("请选择不超过 8 MiB 的 PNG 或 JPEG 图片");
  }
  try {
    const dataUrl = await read(file);
    return isCurrent() ? dataUrl : undefined;
  } catch (error) {
    if (isCurrent()) throw error;
    return undefined;
  }
}

/**
 * Converts an already validated native image payload into the normal image chip input.
 * @example const image = decodeNativeLauncherImage(nativeSelection.dataUrl);
 */
export function decodeNativeLauncherImage(dataUrl: string): File | undefined {
  const separator = dataUrl.indexOf(",");
  const header = dataUrl.slice(0, separator);
  if (header !== "data:image/png;base64" && header !== "data:image/jpeg;base64") return;
  if (dataUrl.length - separator - 1 > Math.ceil(MAX_IMAGE_BYTES / 3) * 4) return;
  try {
    const decoded = atob(dataUrl.slice(separator + 1));
    if (decoded.length === 0 || decoded.length > MAX_IMAGE_BYTES) return;
    const bytes = new Uint8Array(decoded.length);
    for (let index = 0; index < decoded.length; index += 1) bytes[index] = decoded.charCodeAt(index);
    const isPng = header === "data:image/png;base64";
    return new File([bytes], isPng ? "clipboard.png" : "clipboard.jpg", {
      type: isPng ? "image/png" : "image/jpeg",
    });
  } catch {
    return undefined;
  }
}
