import { styles } from "../../styles/loadCss.mjs";
import { expect, test } from "vitest";

test("待确认页的长标题和长建议可换行，操作按钮保持宽度", () => {
  const { document, getComputedStyle } = globalThis;
  const fixture = document.createElement("article");
  const stylesheet = document.createElement("style");
  stylesheet.textContent = styles;
  fixture.className = "suggestions-page";
  fixture.innerHTML = `
    <article class="suggestion-work"><h3><button>${"SyntheticTitle".repeat(100)}</button></h3>
    <ul class="suggestion-tags">
      <li class="tag automatic">
        <span>作者：${"SyntheticLabel".repeat(100)}</span>
        <button>✓</button><button>✕</button>
      </li>
    </ul></article>`;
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
