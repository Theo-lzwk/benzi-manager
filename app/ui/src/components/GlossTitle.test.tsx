import { expect, test, vi } from "vitest";
import { layoutTitle } from "./GlossTitle";

test("跨行注音跟随最宽行，等宽时回到第一行", () => {
  const title = document.createElement("div");
  const word = document.createElement("span");
  const note = document.createElement("span");
  note.className = "gloss-note";
  note.style.fontSize = "10px";
  note.textContent = "example";
  word.append("カタカナテスト", note);
  title.append(word);
  document.body.append(title);
  try {
    title.getBoundingClientRect = () => new DOMRect(10, 10, 120, 60);
    note.getBoundingClientRect = () => new DOMRect(110, 10, 40, 10);
    const first = new DOMRect(110, 20, 20, 16);
    const second = new DOMRect(10, 44, 80, 16);
    const rects = vi.spyOn(word, "getClientRects");
    rects.mockReturnValue([first, second] as unknown as DOMRectList);
    layoutTitle(title);
    expect(note.style.left).toBe("-80px");
    expect(note.style.translate).toBe("0 24px");
    expect(note.style.visibility).not.toBe("hidden");
    rects.mockReturnValue([
      first,
      new DOMRect(10, 44, 20, 16),
    ] as unknown as DOMRectList);
    layoutTitle(title);
    expect(note.style.left).toBe("-20px");
    expect(note.style.translate).toBe("");
    // 卡片里的 inline-block 整体只有一个框，内部文本依然能跨行。
    rects.mockReturnValue([
      new DOMRect(10, 10, 120, 60),
    ] as unknown as DOMRectList);
    const range = document.createRange();
    vi.spyOn(range, "getClientRects").mockReturnValue([
      first,
      second,
    ] as unknown as DOMRectList);
    vi.spyOn(document, "createRange").mockReturnValue(range);
    layoutTitle(title);
    expect(range.startContainer).toBe(word.firstChild);
    expect(note.style.translate).toBe("0 24px");
  } finally {
    vi.restoreAllMocks();
    title.remove();
  }
});
