import type { EditionId } from "./bindings";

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
  return `${protocolOrigin()}/cover/${editionId}?v=${rev}`;
}

export function pageUrl(
  editionId: EditionId,
  index: number,
  rev: string,
): string {
  validateNonNegativeInteger(editionId, "editionId");
  validateNonNegativeInteger(index, "index");
  validateRev(rev);
  return `${protocolOrigin()}/page/${editionId}/${index}?v=${rev}`;
}
