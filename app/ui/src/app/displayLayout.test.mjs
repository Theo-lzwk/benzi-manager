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

test("正常状态灯与进度沿用在线绿，暂停和故障保留告警色", () => {
  checkStyles(
    `<button class="remote-trigger" data-state="running"><svg></svg></button>
     <div class="top-status" data-state="idle"><span class="idle-dot"></span></div>
     <div class="top-status" data-state="busy">
       <svg class="status-dots"></svg><span class="status-beacon"></span>
       <div class="status-meter-fill"></div>
     </div>
     <div class="top-status" data-state="paused" style="--warn: #da8822"></div>
     <div class="top-status" data-state="failed"></div>`,
    (style) => {
      const online = "#22c55e";
      for (const selector of [".remote-trigger svg", ".status-dots"])
        expect(style(selector).getPropertyValue("--test-color")).toBe(online);
      for (const selector of [
        ".idle-dot",
        ".status-beacon",
        ".status-meter-fill",
      ])
        expect(style(selector).getPropertyValue("--test-background")).toBe(
          online,
        );
      const lamp = (state) =>
        style(`[data-state="${state}"]`).getPropertyValue("--lamp");
      expect(lamp("paused")).toBe("#da8822");
      expect(lamp("failed")).not.toBe(online);
      expect(lamp("failed")).not.toBe(lamp("paused"));
    },
    styles
      .replaceAll("background:", "--test-background:")
      .replaceAll(" color:", " --test-color:"),
  );
});

test("状态弹窗的灯芯和扩散环共用同一张居中蒙版，最大半径不溢出", () => {
  checkStyles(
    '<div class="app-frame"><div class="top-status"><section class="status-popover"><header class="status-popover-header"><span class="status-beacon"></span></header></section></div></div>',
    (style) => {
      const lamp = style(".status-beacon");
      expect(lamp.width).toBe(lamp.height);
      expect(lamp.animation).toContain("status-beacon-ring");
      const mask = lamp.getPropertyValue("--test-mask");
      expect(mask).toContain("radial-gradient(");
      expect(mask).toContain("circle at center");
      const frames = styles
        .split("@keyframes status-beacon-ring")[1]
        .split("@keyframes")[0];
      expect(frames).toContain("--beacon-radius: 5px");
      expect(frames).toContain(
        "--beacon-radius: " + parseFloat(lamp.width) / 2 + "px",
      );
    },
    styles.replaceAll("mask-image:", "--test-mask:"),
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

const mobileStyles = loadCss(
  new FileURL("../mobile/mobile.css", import.meta.url),
);

test("柔化共享黄色语义色板并保留独立评分、书签与警告色", () => {
  const { document, getComputedStyle } = globalThis;
  const sheet = document.createElement("style");
  sheet.textContent = styles;
  document.head.append(sheet);
  try {
    for (const theme of ["dark", "light"]) {
      document.documentElement.dataset.theme = theme;
      const computed = getComputedStyle(document.documentElement);
      const accent = computed.getPropertyValue("--accent").trim().toLowerCase();
      expect(accent).toBeTruthy();
      expect(accent).not.toBe("#ffe100");
      for (const token of [
        "--selected-bg",
        "--selected-bg-hover",
        "--selected-bg-active",
        "--selected-border",
        "--accent-icon",
        "--accent-text",
        "--focus-ring",
      ]) {
        expect(computed.getPropertyValue(token).trim()).toBeTruthy();
      }
      expect(
        computed.getPropertyValue("--rating-color").trim().toLowerCase(),
      ).toBe("#ef4444");
      expect(
        computed.getPropertyValue("--bookmark-color").trim().toLowerCase(),
      ).toBe("#ff9800");
      expect(computed.getPropertyValue("--warn").trim().toLowerCase()).toBe(
        theme === "dark" ? "#ff6a3d" : "#d9481c",
      );
    }
  } finally {
    delete document.documentElement.dataset.theme;
    sheet.remove();
  }
});

test("手机更多菜单连续选中项留缝、柔光渐变不污染阅读画布且卡片不模糊", () => {
  checkStyles(
    '<div class="mobile" data-theme="light" data-surface="gradient"><div class="shelfSurface"><div class="tools"></div></div><div class="searchLayer"><div class="tools"></div></div><section class="authorPage"><div class="pageBar"><div class="tools"></div></div></section><div class="more"><div class="moreItems"><button aria-pressed="true"></button><button aria-pressed="true"></button></div></div><div class="sort"><div role="menu"><button aria-checked="true"></button></div></div><div class="reader"><div class="canvas"></div></div><button class="card"></button></div>',
    (style) => {
      const moreItems = style(".moreItems");
      expect(moreItems.display).toBe("flex");
      expect(moreItems.flexDirection).toBe("column");
      const gap = parseFloat(moreItems.gap);
      expect(gap).toBeGreaterThanOrEqual(4);
      expect(gap).toBeLessThanOrEqual(6);
      expect(style(".moreItems button").flexShrink).toBe("0");
      expect(style('.sort [role="menu"] button').flexShrink).toBe("0");
      expect(style(".mobile").background).toContain("radial-gradient(");
      expect(style(".shelfSurface > .tools").marginInline).toBe("-14px");
      expect(style(".authorPage .tools").marginInline).toBe("");
      expect(style(".searchLayer .tools").marginInline).toBe("");
      expect(
        style(".authorPage .tools").getPropertyValue("backdrop-filter"),
      ).not.toContain("blur(");
      expect(
        style(".searchLayer .tools").getPropertyValue("backdrop-filter"),
      ).not.toContain("blur(");
      expect(style(".canvas").background).not.toContain("radial-gradient(");
      expect(style(".card").getPropertyValue("backdrop-filter")).not.toContain(
        "blur(",
      );
    },
    mobileStyles,
  );
});

test("手机柔光渐变首屏连续无硬切，滚动后浮现毛玻璃且纯色与画布零回归", () => {
  const mirroredMobile = mobileStyles.replace(
    /(\s)background: ([^;{}]+);/g,
    "$& --test-background: $2;",
  );
  const { document, getComputedStyle } = globalThis;
  const root = document.documentElement;
  try {
    for (const theme of ["light", "dark"]) {
      root.dataset.theme = theme;
      root.dataset.surface = "gradient";
      checkStyles(
        `<div class="mobile" data-theme="${theme}" data-surface="gradient">
          <div class="shell innerShell" data-posture="inner-portrait">
            <main class="unscrolledMain">
              <div class="shelfSurface">
                <div class="tools">
                  <div class="searchField"><input type="search"></div>
                  <div class="actions">
                    <div class="sort">
                      <button aria-expanded="false">排序</button>
                      <div role="menu">
                        <button role="menuitemradio" aria-checked="true">入库时间</button>
                        <button role="menuitemradio" aria-checked="false">标题</button>
                      </div>
                    </div>
                    <div class="sort expandedSort"><button aria-expanded="true">排序</button></div>
                    <div class="more">
                      <button class="icon" aria-expanded="true">更多</button>
                      <div class="moreItems">
                        <button aria-pressed="true">多选</button>
                        <button>刷新</button>
                      </div>
                    </div>
                  </div>
                </div>
              </div>
              <div class="favToolbar">
                <div class="sort favSort">
                  <button aria-expanded="false">名称排序</button>
                  <div role="menu">
                    <button role="menuitemradio" aria-checked="true">默认顺序</button>
                    <button role="menuitemradio" aria-checked="false">名称升序</button>
                  </div>
                </div>
              </div>
              <h1 class="pageBar">历史</h1>
              <div class="seriesTitle"><h2>系列</h2></div>
            </main>
            <main class="scrolledMain" data-scrolled="true">
              <div class="shelfSurface"><div class="tools"></div></div>
              <h1 class="pageBar">历史</h1>
              <div class="seriesTitle"><h2>系列</h2></div>
            </main>
            <main class="workPage unscrolledAuthor">
              <section class="authorPage"><div class="pageBar"><div class="tools"></div></div></section>
            </main>
            <main class="workPage scrolledAuthor" data-scrolled="true">
              <section class="authorPage"><div class="pageBar"><div class="tools"></div></div></section>
            </main>
            <main class="homeMain" data-home-shelf style="--shelf-raised: 0.5"><div class="shelfSurface"><div class="tools"></div></div></main>
            <main class="workPage unscrolledDetail">
              <div class="coverBlur"><img></div>
              <header class="detailBar"></header>
            </main>
            <main class="workPage scrolledDetail" data-scrolled="true" style="--raised: 1">
              <header class="detailBar"></header>
            </main>
            <nav class="railNav"><button class="destination" aria-current="page"></button></nav>
          </div>
          <div class="shell outerShell" data-posture="outer-portrait">
            <nav class="pillNav"></nav>
          </div>
          <div class="reader" data-background="black"><div class="canvas"></div></div>
        </div>`,
        (style) => {
          const mobileStyle = style(".mobile");
          const rootStyle = getComputedStyle(root);
          const token = (name) =>
            mobileStyle.getPropertyValue(name).trim() ||
            rootStyle.getPropertyValue(name).trim();
          // 1) 根画布与 body 连续渐变
          expect(getComputedStyle(root).background).toContain(
            "radial-gradient(",
          );
          expect(getComputedStyle(document.body).background).toBe(
            "transparent",
          );

          // 2) 展屏侧栏透明无硬切，手机底栏保留毛玻璃浮胶囊
          expect(
            style(".railNav").getPropertyValue("--test-background").trim(),
          ).toBe("transparent");
          expect(
            style(".railNav").getPropertyValue("backdrop-filter"),
          ).not.toContain("blur(");
          expect(
            style(".pillNav").getPropertyValue("--test-background").trim(),
          ).toBe(token("--glass-nav"));
          expect(
            style(".pillNav").getPropertyValue("backdrop-filter"),
          ).toContain("blur(");

          // 3) 首屏未滚动工具栏/页头/作者页透明，滚动后过渡出毛玻璃底
          for (const sel of [
            ".unscrolledMain .shelfSurface > .tools",
            ".unscrolledMain > .pageBar",
            ".unscrolledMain .seriesTitle",
            ".unscrolledAuthor .authorPage > .pageBar",
          ]) {
            expect(
              style(sel).getPropertyValue("--test-background").trim(),
            ).toBe("transparent");
            expect(
              style(sel).getPropertyValue("backdrop-filter"),
            ).not.toContain("blur(");
          }
          for (const sel of [
            ".scrolledMain .shelfSurface > .tools",
            ".scrolledMain > .pageBar",
            ".scrolledMain .seriesTitle",
            ".scrolledAuthor .authorPage > .pageBar",
          ]) {
            expect(
              style(sel).getPropertyValue("--test-background").trim(),
            ).toBe(token("--glass-bar"));
            expect(style(sel).getPropertyValue("backdrop-filter")).toContain(
              "blur(",
            );
          }

          // 4) 详情和主书架只在滚动后渐入背景，不给操作按钮叠蒙版。
          for (const [selector, fade, color] of [
            [".unscrolledDetail .detailBar", "0", "--glass-detail-bar"],
            [".scrolledDetail .detailBar", "1", "--glass-detail-bar"],
            [".homeMain .tools", "0.5", "--glass-bar"],
          ]) {
            const bar = style(selector);
            expect(bar.getPropertyValue("--test-background").trim()).toBe(
              "transparent",
            );
            expect(bar.getPropertyValue("--bar-color")).toBe(token(color));
            expect(bar.getPropertyValue("--bar-fade")).toBe(fade);
            expect(bar.boxShadow).toBe("none");
            expect(bar.getPropertyValue("backdrop-filter")).toContain("blur(");
          }

          expect(
            style(".scrolledDetail .detailBar").getPropertyValue(
              "--bar-opacity",
            ),
          ).toBe("0.5");
          expect(
            style(".homeMain .tools").getPropertyValue("--bar-opacity"),
          ).toBe("");

          // 5) 搜索框与排序按钮改用半透明玻璃底，展开态保持选中色，嵌套菜单项不被覆盖，阅读画布保持纯黑
          expect(
            style('.searchField input[type="search"]')
              .getPropertyValue("--test-background")
              .trim(),
          ).toBe(token("--glass-control"));
          expect(
            style(".tools .sort:not(.expandedSort) > button:first-child")
              .getPropertyValue("--test-background")
              .trim(),
          ).toBe(token("--glass-control"));
          expect(
            style(".expandedSort > button:first-child")
              .getPropertyValue("--test-background")
              .trim(),
          ).toBe(token("--selected-bg"));
          expect(
            style('.tools .sort [role="menu"] button[aria-checked="true"]')
              .getPropertyValue("--test-background")
              .trim(),
          ).toBe(token("--selected-bg"));
          expect(
            style('.tools .sort [role="menu"] button[aria-checked="false"]')
              .getPropertyValue("--test-background")
              .trim(),
          ).toBe("transparent");
          expect(
            style('.tools .more .moreItems button[aria-pressed="true"]')
              .getPropertyValue("--test-background")
              .trim(),
          ).toBe(token("--selected-bg"));
          expect(
            style(".tools .more .moreItems button:not([aria-pressed])")
              .getPropertyValue("--test-background")
              .trim(),
          ).toBe("transparent");
          expect(
            style(".favToolbar .favSort > button:first-child")
              .getPropertyValue("--test-background")
              .trim(),
          ).toBe(token("--glass-control"));
          expect(
            style(
              '.favToolbar .favSort [role="menu"] button[aria-checked="true"]',
            )
              .getPropertyValue("--test-background")
              .trim(),
          ).toBe(token("--selected-bg"));
          expect(
            style(
              '.favToolbar .favSort [role="menu"] button[aria-checked="false"]',
            )
              .getPropertyValue("--test-background")
              .trim(),
          ).toBe("transparent");
          expect(style(".canvas").background).not.toContain("radial-gradient(");
        },
        mirroredMobile,
      );

      // 6) 减少透明度降级：:root 使用与 .mobile 一致的明确实色，作者页滚动栏关闭模糊
      checkStyles(
        `<div class="mobile" data-theme="${theme}" data-surface="gradient">
          <main class="workPage scrolledAuthor" data-scrolled="true">
            <section class="authorPage"><div class="pageBar"></div></section>
            <header class="detailBar"></header>
          </main>
        </div>`,
        (style) => {
          expect(style(".detailBar").getPropertyValue("backdrop-filter")).toBe(
            "none",
          );
          expect(style(".detailBar").getPropertyValue("--bar-opacity")).toBe(
            "0",
          );
          const expectedSolid = theme === "light" ? "#e9e9e6" : "#1c1d1f";
          expect(
            getComputedStyle(root)
              .getPropertyValue("--test-background")
              .trim()
              .toLowerCase(),
          ).toBe(expectedSolid);
          expect(
            style(".mobile")
              .getPropertyValue("--test-background")
              .trim()
              .toLowerCase(),
          ).toBe(expectedSolid);
          expect(
            style(".scrolledAuthor .authorPage > .pageBar").getPropertyValue(
              "backdrop-filter",
            ),
          ).toBe("none");
        },
        mirroredMobile.replaceAll(
          "@media (prefers-reduced-transparency: reduce)",
          "@media all",
        ),
      );
    }

    // 纯色模式不受影响
    root.dataset.theme = "light";
    root.dataset.surface = "solid";
    checkStyles(
      `<div class="mobile" data-theme="light" data-surface="solid">
        <div class="shell" data-posture="inner-portrait">
          <main>
            <div class="shelfSurface">
              <div class="tools">
                <div class="searchField"><input type="search"></div>
                <div class="sort"><button aria-expanded="false">排序</button></div>
              </div>
            </div>
          </main>
          <main class="workPage"><header class="detailBar"></header></main>
          <nav></nav>
        </div>
      </div>`,
      (style) => {
        const mobileStyle = style(".mobile");
        const token = (name) => mobileStyle.getPropertyValue(name).trim();
        expect(mobileStyle.background).not.toContain("radial-gradient(");
        expect(
          style(".shelfSurface > .tools")
            .getPropertyValue("--test-background")
            .trim(),
        ).toBe(token("--bg"));
        expect(
          style('.searchField input[type="search"]')
            .getPropertyValue("--test-background")
            .trim(),
        ).toBe(token("--panel"));
        expect(
          style(".detailBar").getPropertyValue("--test-background"),
        ).toContain("35%");
        expect(
          style(".detailBar").getPropertyValue("--test-background"),
        ).toContain("31%");
        expect(
          style(".detailBar").getPropertyValue("backdrop-filter"),
        ).toContain("blur(");
      },
      mirroredMobile,
    );
  } finally {
    delete root.dataset.theme;
    delete root.dataset.surface;
  }
});

test("手机信息栏保留无框作者、社团与移除热区，普通标签实线、建议虚线", () => {
  checkStyles(
    `<div class="mobile" data-theme="light" data-surface="gradient">
      <dd class="factValues">
        <span class="confirmedTag"><button class="creditLink">作者</button><button class="icon"><svg></svg></button></span>
        <span class="suggestion">候选</span>
      </dd>
      <div class="tagFlow"><span class="confirmedTag">标签</span></div>
    </div>`,
    (style) => {
      const credit = style(".factValues .confirmedTag");
      expect(credit.getPropertyValue("--test-border")).toBe("0");
      expect(credit.background).toBe("transparent");
      expect(style(".creditLink").fontWeight).toBe("700");
      expect(style(".creditLink").paddingInline).toMatch(/^0(px)?$/);
      expect(style(".factValues .icon").minWidth).toBe("36px");
      expect(style(".factValues .icon svg").width).toBe("13px");
      expect(
        style(".tagFlow .confirmedTag").getPropertyValue("--test-border"),
      ).toContain("solid");
      expect(
        style(".factValues .suggestion").getPropertyValue("--test-border"),
      ).toContain("dashed");
    },
    mobileStyles.replace(/(\s)border: ([^;{}]+);/g, "$& --test-border: $2;"),
  );
});

test("渐变详情栏还原上沿与左侧底色，中部透出模糊内容，减透明关闭底层", () => {
  const html =
    '<div class="mobile" data-surface="gradient"><header class="detailBar" style="--raised: 1"><span class="ambient"></span></header></div>';
  const css = mobileStyles
    .replaceAll(".detailBar::before", ".detailBar > .ambient")
    .replaceAll("mask-image:", "--test-mask:");
  checkStyles(
    html,
    (style) => {
      const layer = style(".ambient");
      const mask = layer.getPropertyValue("--test-mask");
      expect(layer.opacity).toBe("1");
      expect(mask).toContain("to bottom");
      expect(mask).toContain("to right");
      expect(mask).toContain("50%");
    },
    css,
  );
  checkStyles(
    html,
    (style) => {
      expect(style(".ambient").display).toBe("none");
    },
    css.replaceAll(
      "@media (prefers-reduced-transparency: reduce)",
      "@media all",
    ),
  );
});
