import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";

test("待确认页的长标题和长建议可换行，操作按钮保持宽度", () => {
  const { document, getComputedStyle } = globalThis;
  const fixture = document.createElement("article");
  const stylesheet = document.createElement("style");
  // Vitest 默认移除 CSS 导入，直接读取待测样式。
  const source = resolve(
    dirname(fileURLToPath(import.meta.url)),
    "../../App.css",
  );
  stylesheet.textContent = readFileSync(source, "utf8");
  fixture.className = "suggestion-work";
  fixture.innerHTML = `
    <h3><button>${"SyntheticTitle".repeat(100)}</button></h3>
    <ul class="suggestion-tags">
      <li class="tag automatic">
        <span>作者：${"SyntheticLabel".repeat(100)}</span>
        <button>✓</button><button>✕</button>
      </li>
    </ul>`;
  document.head.append(stylesheet);
  document.body.append(fixture);
  try {
    const title = getComputedStyle(fixture.querySelector("h3 button"));
    const tag = getComputedStyle(fixture.querySelector("li"));
    const label = getComputedStyle(fixture.querySelector("span"));

    expect(title.whiteSpace).toBe("normal");
    expect(title.overflowWrap).toBe("anywhere");
    expect(title.maxWidth).toBe("100%");
    expect(tag.maxWidth).toBe("100%");
    expect(label.minWidth).toMatch(/^0(?:px)?$/u);
    expect(label.overflowWrap).toBe("anywhere");
    for (const button of fixture.querySelectorAll("li button")) {
      expect(getComputedStyle(button).flexShrink).toBe("0");
    }
  } finally {
    fixture.remove();
    stylesheet.remove();
  }
});
