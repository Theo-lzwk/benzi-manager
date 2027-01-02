import type { EditionId } from "./bindings";
import { boundLibrary } from "./desktop";

function query(rev: string) {
  // 三个字段在绑定窗口时已校验为小写十六进制及规范十进制。
  const { libraryUid, dataGeneration, selectionEpoch } = boundLibrary();
  return `?v=${rev}&libraryUid=${libraryUid}&dataGeneration=${dataGeneration}&selectionEpoch=${selectionEpoch}`;
}

function protocolOrigin(): string {
  return /\bWindows\b/u.test(navigator.userAgent)
    ? "http://benzi.localhost"
    : "benzi://localhost";
}

function validateNonNegativeInteger(value: number, name: string): void {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new RangeError(`${name} 必须是非负安全整数`);
  }
}

function validateRev(rev: string): void {
  if (typeof rev !== "string" || !/^[0-9a-f]{1,32}$/u.test(rev)) {
    throw new TypeError("rev 必须是 1–32 位小写十六进制");
  }
}

export function coverUrl(editionId: EditionId, rev: string): string {
  validateNonNegativeInteger(editionId, "editionId");
  validateRev(rev);
  return `${protocolOrigin()}/cover/${editionId}${query(rev)}`;
}

export function pageUrl(
  editionId: EditionId,
  index: number,
  rev: string,
): string {
  validateNonNegativeInteger(editionId, "editionId");
  validateNonNegativeInteger(index, "index");
  validateRev(rev);
  return `${protocolOrigin()}/page/${editionId}/${index}${query(rev)}`;
}

export const pageThumbWidths = [128, 192, 256, 384, 512] as const;

export function pickThumbWidth(
  cssWidth: number,
  dpr = 1,
): (typeof pageThumbWidths)[number] {
  if (
    !Number.isFinite(cssWidth) ||
    cssWidth <= 0 ||
    !Number.isFinite(dpr) ||
    dpr <= 0
  ) {
    throw new RangeError("显示宽度和像素比必须是有限正数");
  }
  return pageThumbWidths.find((width) => width >= cssWidth * dpr) ?? 512;
}

export function pageThumbUrl(
  editionId: EditionId,
  index: number,
  rev: string,
  width: number,
): string {
  validateNonNegativeInteger(editionId, "editionId");
  validateNonNegativeInteger(index, "index");
  validateRev(rev);
  if (index > 0xffffffff || !pageThumbWidths.some((value) => value === width)) {
    throw new RangeError("页码或缩略图宽度无效");
  }
  return `${protocolOrigin()}/thumb/${editionId}/${index}/${width}${query(rev)}`;
}
