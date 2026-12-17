import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { SearchingSettings } from "../components/SettingsCards";

function fold(text: string) {
  return text.normalize("NFKC").toLowerCase();
}

// NFKC 可能合并半角假名和浊音符，或将一个字符展开成多个字符。
// Range 的偏移量必须落在原文对应的字素边界上。
function matchRange(node: Text, start: number, end: number) {
  const range = new Range();
  if (
    node.data === node.data.normalize("NFKC") &&
    node.length === fold(node.data).length
  ) {
    range.setStart(node, start);
    range.setEnd(node, end);
    return range;
  }
  let offset = 0;
  for (const { segment, index } of new Intl.Segmenter().segment(node.data)) {
    const next = offset + fold(segment).length;
    if (offset <= start && start < next) range.setStart(node, index);
    if (end <= next) {
      range.setEnd(node, index + segment.length);
      break;
    }
    offset = next;
  }
  return range;
}

// 搜索实际渲染的文案，包含动态选项。用 Range 高亮，避免改写 React 管理的文本节点。
function filter(root: HTMLElement, query: string) {
  const ranges: Range[] = [];
  function matches(row: HTMLElement) {
    const iconButtons = row.querySelectorAll("button.icon-action[aria-label]");
    let match =
      fold(row.dataset.keywords ?? "").includes(query) ||
      Array.from(iconButtons).some((button) =>
        fold(button.getAttribute("aria-label") ?? "").includes(query),
      );
    const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
    const options: string[] = [];
    while (walker.nextNode()) {
      const node = walker.currentNode as Text;
      const text = fold(node.data);
      let index = text.indexOf(query);
      if (index < 0) continue;
      match = true;
      if (node.parentElement?.closest("option")) {
        options.push(node.data);
        continue;
      }
      while (index >= 0) {
        ranges.push(matchRange(node, index, index + query.length));
        index = text.indexOf(query, index + query.length);
      }
    }
    const control = row.querySelector<HTMLElement>(
      ":scope > .settings-field-control",
    );
    if (control) {
      if (options.length) control.dataset.matchedOptions = options.join("、");
      else delete control.dataset.matchedOptions;
    }
    return match;
  }
  for (const group of root.querySelectorAll<HTMLElement>(".settings-group")) {
    const heading = group.querySelector<HTMLElement>(".settings-group-toggle");
    const wholeGroup = heading ? matches(heading) : false;
    let found = wholeGroup;
    for (const row of group.querySelectorAll<HTMLElement>(".settings-field")) {
      if (row.closest(".settings-subgroup")) continue;
      const match = matches(row);
      row.hidden = !wholeGroup && !match;
      found ||= match;
    }
    for (const subgroup of group.querySelectorAll<HTMLElement>(
      ".settings-subgroup",
    )) {
      const parent = subgroup.querySelector<HTMLElement>(
        ":scope > .settings-parent > .settings-field",
      );
      const parentMatch = parent ? matches(parent) : false;
      let visible = wholeGroup || parentMatch;
      for (const child of subgroup.querySelectorAll<HTMLElement>(
        ".settings-sublist > :is(.settings-field,.plugin-editor,button)",
      )) {
        const match = matches(child);
        child.hidden = !wholeGroup && !parentMatch && !match;
        visible ||= match;
      }
      subgroup.hidden = !visible;
      found ||= visible;
    }
    group.hidden = !found;
  }
  if (typeof Highlight !== "undefined")
    CSS.highlights.set("settings-match", new Highlight(...ranges));
}

export function SettingsSearch({ children }: { children: ReactNode }) {
  const [empty, setEmpty] = useState(false);
  const [value, setValue] = useState("");
  const query = fold(value.trim());
  const input = useRef<HTMLInputElement>(null);
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (
        e.defaultPrevented ||
        e.isComposing ||
        document.querySelector("dialog[open]")
      )
        return;
      if (e.ctrlKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        input.current?.select();
        input.current?.focus();
      } else if (e.key === "Escape" && input.current?.value) {
        e.preventDefault();
        setValue("");
      }
    }
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, []);
  useLayoutEffect(() => {
    if (!query) return;
    const el = root.current!;
    const update = () => {
      filter(el, query);
      setEmpty(!el.querySelector(".settings-group:not([hidden])"));
    };
    update();
    const observer = new MutationObserver(update);
    observer.observe(el, {
      subtree: true,
      childList: true,
      characterData: true,
    });
    return () => {
      observer.disconnect();
      if (typeof Highlight !== "undefined")
        CSS.highlights.delete("settings-match");
      for (const item of el.querySelectorAll<HTMLElement>(
        ".settings-group,.settings-field,.settings-subgroup,.settings-sublist > :is(.plugin-editor,button),[data-matched-options]",
      )) {
        item.hidden = false;
        delete item.dataset.matchedOptions;
      }
    };
  }, [query]);
  return (
    <SearchingSettings.Provider value={!!query}>
      <div className="page-heading">
        <h2>设置</h2>
        <input
          type="search"
          ref={input}
          aria-label="搜索设置"
          placeholder="搜索设置"
          value={value}
          onChange={(e) => setValue(e.currentTarget.value)}
        />
      </div>
      <div ref={root} className="settings-results">
        {children}
      </div>
      {query && empty && (
        <p className="settings-empty" role="status">
          没有找到「{value.trim()}」相关的设置
        </p>
      )}
    </SearchingSettings.Provider>
  );
}
