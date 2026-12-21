import { URL as FileURL } from "node:url";
import { loadCss, styles } from "../styles/loadCss.mjs";
import { expect, test } from "vitest";

const duplicateStyles = loadCss(
  new FileURL("../features/duplicates/duplicates.css", import.meta.url),
);
const viewerStyles = loadCss(
  new FileURL("../features/viewer/viewer.css", import.meta.url),
);

test("开关仅移动滑块，减少动态效果时关闭过渡", () => {
  expect(styles).toMatch(
    /\.settings-switch\[aria-checked="true"\] \.settings-switch-track::before \{[^}]*transform: translateX\(14px\)/,
  );
  expect(styles).toMatch(
    /\.settings-switch-track \{[^}]*width: 34px;[^}]*height: 14px/,
  );
  expect(styles).toMatch(
    /\.settings-switch:hover:enabled \{\s*background: transparent/,
  );
  expect(styles).toMatch(
    /\.settings-field:hover:not\(:has\(\.settings-switch:hover:enabled\)\)/,
  );
  expect(styles).toMatch(
    /@media \(prefers-reduced-motion: reduce\)\s*\{[^}]*settings-switch-track::before\s*\{\s*transition: none/,
  );
});

test("深浅主题的单选、复选与开关共用强调色，开启时圆钮为白色", () => {
  const { document, getComputedStyle } = globalThis;
  const sheet = document.createElement("style");
  sheet.textContent = styles;
  const group = document.createElement("div");
  group.innerHTML =
    '<input type="radio" checked><input type="checkbox" checked><button class="settings-switch" aria-checked="true"><span class="settings-switch-track"></span></button>';
  document.head.append(sheet);
  document.body.append(group);
  try {
    for (const theme of ["dark", "light"]) {
      document.documentElement.dataset.theme = theme;
      const accent = getComputedStyle(
        document.documentElement,
      ).getPropertyValue("--accent");
      expect(accent).toBeTruthy();
      for (const input of group.querySelectorAll("input")) {
        expect(getComputedStyle(input).getPropertyValue("accent-color")).toBe(
          accent,
        );
      }
      expect(styles).toContain("var(--accent) 48%");
    }
    expect(styles).toMatch(
      /\.settings-switch\[aria-checked="true"\] \.settings-switch-track::before \{[^}]*background: var\(--accent\)/,
    );
    expect(styles).toMatch(
      /\.settings-switch-track::before \{[^}]*background: #fff/,
    );
  } finally {
    delete document.documentElement.dataset.theme;
    group.remove();
    sheet.remove();
  }
});

test("完整标题的封面墙和列表分别限制为六行和三行", () => {
  expect(styles).not.toMatch(
    /min-height:\s*calc\(6\s*\*\s*var\(--title-line\)/,
  );
  // happy-dom 不返回厂商前缀属性，直接核对限定完整标题模式的规则。
  expect(styles).toMatch(/\.tile-title \{[^}]*-webkit-line-clamp: 2/);
  expect(styles).toMatch(
    /\[data-full-titles="true"\]\s+\.tile-title \{[^}]*-webkit-line-clamp: 6/,
  );
  expect(styles).toMatch(
    /\[data-full-titles="true"\] \.row-title \{[^}]*-webkit-line-clamp: 3/,
  );
});

test("主页的进度样式不覆盖卡片标题，注音标题共用资料库行距", () => {
  expect(styles).not.toMatch(/\.recent-grid\s+p\s*\{/);
  expect(styles).toMatch(/\.recent-grid \.recent-progress\s*\{/);
  expect(styles).toContain(
    ":is(.library-page, .home-page, .series-page) .tile-title {",
  );
});

test("虚拟网格的测量子项保持自然高度，内容容器撑满父行", () => {
  const contentRule = styles.match(/\.tile-content\s*\{[^}]*\}/g)?.join("\n");
  expect(contentRule).toContain("flex: 1");
  expect(contentRule).toContain("min-height: 0");
  expect(contentRule).not.toMatch(/(?:min-)?height:\s*100%/);
  expect(styles).toMatch(
    /\.cover-tile \.cover-image,\s*\.tile-title,\s*\.tile-meta\s*\{[^}]*flex-shrink:\s*0/,
  );
  expect(styles).toMatch(/\.tile-meta\s*\{[^}]*margin-top:\s*auto/);
});

test("重复作品列表与对比栏固定封面尺寸，图片按容器裁剪", () => {
  expect(duplicateStyles).toMatch(
    /\.duplicate-cover \{[^}]*width: 72px;[^}]*aspect-ratio: 3 \/ 4;[^}]*align-self: start/,
  );
  expect(duplicateStyles).toMatch(
    /\.comparison \.duplicate-cover \{[^}]*width: 68px/,
  );
  expect(duplicateStyles).toMatch(
    /\.duplicate-cover img \{[^}]*display: block;[^}]*width: 100%;[^}]*height: 100%;[^}]*object-fit: cover/,
  );
});

test("仅注音词占上方空间，阅读器的标题、页名和页码基线对齐", () => {
  expect(styles).not.toMatch(
    /(?:\.tile-title|\.row-title|\.detail-overview h3):has\(\.title-gloss\)/,
  );
  expect(styles).toMatch(
    /\.detail-overview h3\) \.title-gloss \{[^}]*display: inline-block;[^}]*vertical-align: baseline;[^}]*padding-top: max\(9px, 0.6em\)/,
  );
  expect(styles).toMatch(
    /\.detail-overview h3\) \.gloss-note \{[^}]*top: 0;[^}]*bottom: auto/,
  );
  expect(viewerStyles).toMatch(
    /\.viewer-toolbar h2:has\(\.title-gloss\) \{[^}]*align-items: baseline/,
  );
});

function checkStyles(html, check, stylesheet = styles) {
  const { document, getComputedStyle } = globalThis;
  const sheet = document.createElement("style");
  sheet.textContent = stylesheet;
  const fixture = document.createElement("div");
  fixture.innerHTML = html;
  document.head.append(sheet);
  document.body.append(fixture);
  try {
    check((selector) => getComputedStyle(fixture.querySelector(selector)));
  } finally {
    fixture.remove();
    sheet.remove();
  }
}

test("正在筛选与热门标签共用小圆角，移除按钮独占固定宽度", () => {
  checkStyles(
    '<div class="library-page"><div class="filter-chips active-filters"><span class="filter-chip"><button>条件</button><button><span class="filter-close"></span></button></span></div><div class="popular-tags"><button>热门</button></div></div>',
    (style) => {
      expect(style(".active-filters button:first-child").textOverflow).toBe(
        "ellipsis",
      );
      for (const group of [".active-filters", ".popular-tags"])
        expect(style(group).gap).toBe("8px");
      for (const item of [".active-filters > span", ".popular-tags button"])
        expect(style(item).borderRadius).toBe("4px");
      const remove = style(".active-filters button:last-child");
      expect(remove.flexBasis).toBe("30px");
      expect(remove.minHeight).toBe("26px");
      expect(style(".filter-close").width).toBe("18px");
      expect(style(".popular-tags button").minHeight).toBe("28px");
      expect(style(".popular-tags button").flexBasis).not.toBe("30px");
    },
  );
});

test("摘要和详情的标签列表可换行，标签操作尺寸一致", () => {
  checkStyles(
    '<div class="detail-page"><div class="tag-group"><ul><li class="tag"><button class="tag-filter-link">标签</button></li></ul></div></div><div class="detail-drawer"><dl class="summary-tags"><dd><button class="tag library-link">标签</button></dd></dl></div>' +
      ["detail-page", "detail-drawer"]
        .map(
          (name) =>
            '<div class="' +
            name +
            '"><ul class="suggestion-tags"><li class="tag automatic"><span>建议</span><button>接受</button></li></ul></div>',
        )
        .join(""),
    (style) => {
      for (const list of [
        ".tag-group ul",
        ".summary-tags dd",
        ".detail-page .suggestion-tags",
        ".detail-drawer .suggestion-tags",
      ]) {
        expect(style(list).gap).toBe("4px 6px");
        expect(style(list).flexWrap).toBe("wrap");
        expect(style(list + " .tag").maxWidth).toBe("100%");
      }
      for (const page of [".detail-page", ".detail-drawer"]) {
        expect(style(page).getPropertyValue("scrollbar-gutter")).toBe("stable");
        const action = style(page + " .suggestion-tags button");
        expect(action.minHeight).toBe("18px");
        expect(action.width).toBe("auto");
        expect(action.flexShrink).toBe("0");
      }
      for (const label of [".tag-filter-link", ".summary-tags button"])
        expect(style(label).whiteSpace).toBe("normal");
    },
  );
});

test("设置标题靠左，主页标题两端对齐", () => {
  checkStyles(
    '<div class="settings-page"><header class="page-heading"></header></div><div class="home-page"><header class="page-heading"></header></div>',
    (style) => {
      expect(style(".settings-page .page-heading").justifyContent).toBe(
        "flex-start",
      );
      expect(style(".home-page .page-heading").justifyContent).toBe(
        "space-between",
      );
    },
  );
});

test("深浅主题使用玻璃材质，虚拟化卡片和文字行不单独模糊", () => {
  for (const theme of ["light", "dark"]) {
    const block = styles
      .split(`:root[data-theme="${theme}"] {`)[1]
      .split("}")[0];
    for (const token of [
      "bg",
      "bg-strong",
      "surface",
      "border",
      "highlight",
      "shadow",
      "blur",
    ])
      expect(block).toContain("--glass-" + token + ":");
  }
  expect(styles).toMatch(/--glass-bg:\s*rgb/);
  expect(styles).toContain(
    "backdrop-filter: blur(var(--glass-blur)) saturate(140%)",
  );
  expect(styles).toContain("prefers-reduced-transparency: reduce");
  expect(styles).toContain("prefers-reduced-motion: reduce");
  expect(styles).not.toMatch(
    /\.(?:cover-tile|work-row|tile)\b[^{}]*\{[^}]*backdrop-filter:/,
  );
});

test.each(["dark", "light"])(
  "%s 主题仅成功启用亚克力或云母时透出系统背景，纯色使用实底",
  (theme) => {
    const { document, getComputedStyle } = globalThis;
    const root = document.documentElement;
    try {
      root.dataset.theme = theme;
      for (const surface of ["acrylic", "mica", "gradient", "solid"]) {
        root.dataset.surface = surface;
        for (const applied of surface === "gradient"
          ? ["false"]
          : ["true", "false"]) {
          root.dataset.nativeBackdrop = applied;
          checkStyles(
            '<div class="app-frame"><header class="top-bar"></header><aside class="sidebar"><button class="sidebar-edge-toggle"></button></aside><dialog class="viewer" open></dialog></div>',
            (style) => {
              const html = getComputedStyle(root);
              const body = getComputedStyle(document.body);
              const frame = style(".app-frame");
              const top = style(".top-bar");
              const dark = theme === "dark";
              expect(style(".viewer").borderRadius).toMatch(/^0(px)?$/);
              expect(style(".viewer").background).toBe(
                html.getPropertyValue("--reader-bg"),
              );
              if (surface === "solid") {
                expect(top.background).toBe(html.getPropertyValue("--panel"));
                for (const layer of [html, body, frame])
                  expect(layer.background).toBe(html.getPropertyValue("--bg"));
              } else if (surface !== "gradient" && applied === "true") {
                expect(html.background).toBe("transparent");
                expect(body.background).toBe("transparent");
                const veil =
                  surface === "acrylic"
                    ? dark
                      ? "rgb(24 24 26 / 66%)"
                      : "rgb(245 245 247 / 66%)"
                    : dark
                      ? "rgb(32 32 34 / 18%)"
                      : "rgb(245 245 247 / 18%)";
                expect(html.getPropertyValue("--backdrop-veil")).toBe(veil);
                expect(frame.getPropertyValue("--test-background")).toBe(veil);
                for (const bar of [top, style(".sidebar")]) {
                  expect(bar.getPropertyValue("--test-background")).toBe(
                    dark ? "rgb(255 255 255 / 2%)" : "rgb(255 255 255 / 24%)",
                  );
                  expect(bar.getPropertyValue("backdrop-filter")).toBe("none");
                  expect(bar.boxShadow).toBe("none");
                }
                const edgeToggle = style(".sidebar-edge-toggle");
                expect(edgeToggle.getPropertyValue("--test-background")).toBe(
                  html.getPropertyValue("--glass-bg"),
                );
                expect(edgeToggle.getPropertyValue("backdrop-filter")).toBe(
                  "none",
                );
                expect(edgeToggle.boxShadow).toBe("none");
              } else {
                expect(body.background).toContain("radial-gradient(");
                expect(
                  top
                    .getPropertyValue("--test-background")
                    .replace(/\s+/g, " "),
                ).toContain(
                  dark
                    ? "linear-gradient( 180deg, #1f242e 0%, rgb(31 36 46 / 74%) 100%"
                    : "linear-gradient( 180deg, #f2f5fa 0%, rgb(242 245 250 / 72%) 100%",
                );
                expect(top.boxShadow).toBe(
                  html.getPropertyValue("--glass-shadow"),
                );
              }
            },
            // happy-dom 无法解析含百分比透明度的现代 rgb 背景，镜像声明以验证层叠与变量解析。
            styles.replace(
              /(\s)background: ([^;{}]+);/g,
              "$& --test-background: $2;",
            ) + viewerStyles,
          );
        }
      }
    } finally {
      delete root.dataset.theme;
      delete root.dataset.surface;
      delete root.dataset.nativeBackdrop;
    }
  },
);

test.each(["dark", "light"])(
  "%s 主题减少透明度时覆盖原生色罩和渐变",
  (theme) => {
    const { document, getComputedStyle } = globalThis;
    const root = document.documentElement;
    try {
      root.dataset.theme = theme;
      for (const [surface, applied] of [
        [undefined, undefined],
        ["acrylic", "true"],
        ["mica", "true"],
        ["gradient", "false"],
        ["acrylic", "false"],
        ["mica", "false"],
      ]) {
        if (surface !== undefined) root.dataset.surface = surface;
        if (applied !== undefined) root.dataset.nativeBackdrop = applied;
        checkStyles(
          '<div class="app-frame"><header class="top-bar"></header><aside class="sidebar"></aside></div>',
          (style) => {
            const html = getComputedStyle(root);
            const token = (name) => html.getPropertyValue("--" + name);
            for (const layer of [
              html,
              getComputedStyle(document.body),
              style(".app-frame"),
            ])
              expect(layer.background).toBe(token("bg"));
            expect(style(".sidebar").background).toBe(token("panel"));
            if (applied === "true")
              expect(style(".top-bar").background).toBe(token("panel"));
            expect(token("backdrop-veil")).toBe(token("bg"));
            for (const name of [
              "glass-bg",
              "gradient-top",
              "gradient-top-fade",
            ])
              expect(token(name)).toBe(token("panel"));
            expect(token("glass-active")).toBe(token("raised"));
          },
          styles.replaceAll(
            "@media (prefers-reduced-transparency: reduce)",
            "@media all",
          ),
        );
      }
    } finally {
      delete root.dataset.theme;
      delete root.dataset.surface;
      delete root.dataset.nativeBackdrop;
    }
  },
);

test("设置各区居中，文字按钮留白且状态入口保持原间距", () => {
  checkStyles(
    '<div class="settings-page"><div class="page-heading"></div><div class="settings-results"><div class="settings-group"><div class="pref-options"><label>选项</label></div></div></div><p class="settings-empty"></p><button>恢复</button></div><div class="home-page"><button class="history-link">查看全部</button></div><div class="top-status"><button>继续</button><button class="status-trigger"></button></div><form class="root-form"></form>',
    (style) => {
      for (const selector of [
        ".page-heading",
        ".settings-results",
        ".settings-group",
        ".settings-empty",
        ".settings-page > button",
      ]) {
        expect(style(selector).maxWidth).toBe("920px");
        expect(style(selector).marginInline).toBe("auto");
      }
      expect(style(".settings-page > button").paddingLeft).toBe("14px");
      expect(style(".history-link").paddingRight).toBe("14px");
      expect(style(".history-link").minHeight).toBe("32px");
      expect(style(".top-status button").paddingInline).toBe("12px");
      expect(style(".status-trigger").paddingInline).toBe("8px");
      expect(style(".pref-options label").paddingLeft).toBe("6px");
      expect(style(".history-link").boxShadow).toBe("none");
      expect(style(".root-form").borderRadius).toBe("10px");
    },
  );
  expect(styles).toMatch(
    /\.pref-options label \{[^}]*border: 0;[^}]*background: transparent/,
  );
  expect(styles).toMatch(
    /\.pref-options label:has\(:checked\) \{\s*color: var\(--text\);\s*font-weight: 500;\s*\}/,
  );
  expect(styles).toMatch(
    /--raised: color-mix\(in srgb, var\(--panel\) 94%, var\(--text\)\)/,
  );
  expect(styles).toMatch(
    /\.home-page \.history-link:hover:enabled \{\s*background: var\(--raised\);\s*color: var\(--text\);\s*\}/,
  );
});

test("设置搜索框与标题底对齐，框高略小于标题字号", () => {
  checkStyles(
    '<div class="settings-page"><div class="page-heading"><h2>设置</h2><input type="search"></div></div>',
    (style) => {
      expect(style(".page-heading").alignItems).toBe("flex-end");
      expect(style("input").borderRadius).toBe("4px");
      expect(style("input").marginBottom).toBe("3px");
      expect(style("input").height).toBe("28px");
      expect(style("input").minHeight).toBe("28px");
      expect(style("input").width).toBe("200px");
      expect(style("input").fontSize).toBe("13px");
      expect(style("h2").fontSize).toBe("29px");
    },
  );
});

test("信号灯、浮层与进度动效随减少动态效果关闭", () => {
  const html =
    '<div class="top-status"><span class="idle-dot"></span><section class="status-popover"><header class="status-popover-header"><span class="status-beacon"></span></header><div class="status-meter" data-state="indeterminate"><div class="status-meter-fill"></div></div></section></div>';
  const animations = {
    ".idle-dot": "status-lamp-pulse",
    ".status-popover": "status-popover-in",
    ".status-popover-header": "status-item-in",
    ".status-meter-fill": "status-meter-indeterminate",
  };
  checkStyles(html, (style) => {
    for (const [selector, name] of Object.entries(animations)) {
      expect(styles).toContain("@keyframes " + name);
      expect(style(selector).animation).toContain(name);
    }
    expect(style(".status-meter-fill").transition).toContain("width");
  });
  for (const name of ["status-beacon-ring", "status-meter-shimmer"]) {
    expect(styles).toContain("@keyframes " + name);
    expect(styles).toContain("animation: " + name);
  }
  expect(styles).toMatch(
    /\.top-status \*::after\s*\{\s*animation: none !important/,
  );
  checkStyles(
    html,
    (style) => {
      for (const selector of Object.keys(animations))
        expect(style(selector).animation).toBe("none");
      expect(style(".status-meter-fill").transition).toBe("none");
    },
    styles.replaceAll("@media (prefers-reduced-motion: reduce)", "@media all"),
  );
});
test("纯色和减少透明度都关闭状态浮层模糊", () => {
  const panel = '<section class="status-popover"></section>';
  const check = (style) =>
    expect(style(".status-popover").getPropertyValue("backdrop-filter")).toBe(
      "none",
    );
  checkStyles('<div data-surface="solid">' + panel + "</div>", check);
  checkStyles(
    panel,
    check,
    styles.replaceAll(
      "@media (prefers-reduced-transparency: reduce)",
      "@media all",
    ),
  );
});

test("全局直角覆盖主题半径与单选框", () => {
  const { document, getComputedStyle } = globalThis;
  const root = document.documentElement;
  root.dataset.sharpCorners = "true";
  try {
    checkStyles(
      '<input type="radio" checked><header class="top-bar"></header>',
      (style) => {
        for (const token of ["--radius", "--radius-sm", "--radius-lg"])
          expect(getComputedStyle(root).getPropertyValue(token)).toBe("0px");
        expect(style("input").borderRadius).toMatch(/^0(px)?$/);
        expect(style("input").boxShadow).toContain("inset");
        expect(style(".top-bar").flexBasis).toBe("50px");
      },
    );
  } finally {
    delete root.dataset.sharpCorners;
  }
});
