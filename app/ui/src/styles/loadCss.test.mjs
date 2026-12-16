import { URL as FileURL } from "node:url";
import { expect, test, vi } from "vitest";
import { loadCss } from "./loadCss.mjs";

vi.mock("node:fs", async (importOriginal) => {
  const fs = await importOriginal();
  const sources = new Map([
    [
      "file:///fixture/main.css",
      'A@import "./nested/part.css";B@import "./nested/part.css";C',
    ],
    ["file:///fixture/nested/part.css", "D@import '../main.css';E"],
  ]);
  return {
    ...fs,
    readFileSync: (url, encoding) =>
      sources.get(url.href) ?? fs.readFileSync(url, encoding),
  };
});

test("按出现顺序展开相对导入，只阻断当前循环，保留后续重复导入", () => {
  expect(loadCss(new FileURL("file:///fixture/main.css"))).toBe("ADEBDEC");
});
