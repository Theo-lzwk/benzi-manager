import { useMemo, useState, useEffect, useRef } from "react";
import { commands, type SearchAssist } from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { Icon } from "../../components/Icon";
import { TagCombobox } from "../detail/TagCombobox";
import { normalizeTag, splitTagInput } from "../detail/tagNames";
import type { LibraryFilters, SearchBase } from "./useLibraryFilters";

function useSearchAssist(text: string, refresh: number, enabled = true) {
  const request = useMemo(() => ({ text, refresh }), [text, refresh]);
  const [result, setResult] = useState<{
    request: typeof request;
    data: SearchAssist;
  }>();
  // 切换原词模式时复用同一轮的原文请求。改词或刷新后旧结果不再适用。
  const pending = useRef<{
    request: typeof request;
    promise: Promise<SearchAssist>;
  }>(undefined);
  const data = result?.request === request ? result.data : undefined;
  const { report } = useFeedback();
  useEffect(() => {
    if (!enabled || data || !text.trim()) return;
    let current = true;
    const timer = setTimeout(() => {
      if (pending.current?.request !== request) {
        pending.current = {
          request,
          promise: commands.searchAssist({ text, limit: 8 }),
        };
      }
      void pending.current.promise.then(
        (data) => {
          if (current) setResult({ request, data });
        },
        (error: unknown) => {
          if (pending.current?.request === request) pending.current = undefined;
          if (current) report(error);
        },
      );
    }, 150);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [text, request, report, enabled, data]);
  return data;
}

function SearchSyntax() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button
        type="button"
        className="search-help"
        aria-label="搜索语法"
        title="搜索语法"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <Icon name="info" />
      </button>
      {open && (
        <span>
          空格分隔关键词，双引号保留短语，<code>-</code> 排除。用{" "}
          <code>author:</code>、<code>tag:</code>、<code>title:</code> 或{" "}
          <code>series:</code> 限定范围。
        </span>
      )}
    </>
  );
}

// 只有引号外的冒号才能分隔分类。若首个冒号在引号内，它属于名称，
// 再往后的冒号前也必然含有这个字面冒号，不可能是已知分类名。
function translateScope(term: string, namespace: string) {
  let quoted = false;
  for (let i = 0; i < term.length; i++) {
    const ch = term[i];
    if (ch === '"') quoted = !quoted;
    if (ch !== ":" && ch !== "：") continue;
    if (quoted) break;
    return namespace + ":" + term.slice(i + 1);
  }
  return term;
}

// 与核心 char.is_whitespace 一致，U+0085 分词，U+FEFF 属于原词。
function trimSearchEnd(text: string) {
  let end = text.length;
  while (end && /\p{White_Space}/u.test(text[end - 1])) end--;
  return text.slice(0, end);
}

function lastTerm(value: string) {
  // 补全正在输入的最后一个词，保留之前的查询和词前的排除符。
  const word = Array.from(
    value.matchAll(/(?:[^\p{White_Space}"]|"[^"]*("|$))+/gu),
  ).at(-1);
  const token =
    word && word.index + word[0].length === value.length ? word[0] : "";
  const negative = token.startsWith("-");
  const raw = negative ? token.slice(1) : token;
  const term = raw.replaceAll('"', "");
  const separator = term.search(/[:：]/u);
  const scope = separator < 0 ? "" : term.slice(0, separator);
  const head = normalizeTag(scope);
  const anyTag = head === "tag";
  const nonTag = head === "title" || head === "series";
  const lookup =
    !term || nonTag
      ? null
      : anyTag
        ? { namespace: null, prefix: term.slice(separator + 1).trim() }
        : splitTagInput(term);

  const before = value.slice(0, value.length - token.length);
  // 兼容原筛选框的中文分类前缀。只改建议的查找词，不改提交给检索器的原文。
  const assistText =
    lookup?.namespace && head !== lookup.namespace && !scope.includes("\uFEFF")
      ? before + (negative ? "-" : "") + translateScope(raw, lookup.namespace)
      : value;
  return { before, negative, anyTag, lookup, assistText };
}

// 独立查找 Tag 时整框是一个名称，保留名称内的空白、冒号和短横线。
function tagLookupText(value: string) {
  if (!value.trim()) return "";
  const { namespace, prefix } = splitTagInput(value);
  // 核心先解析双引号语法，再做 NFKC。用全角形式传递名称中的字面双引号。
  const literal = prefix.replaceAll('"', "＂");
  const name = /[\p{White_Space}:：]/u.test(literal)
    ? '"' + literal + '"'
    : literal;
  return (namespace ?? "tag") + ":" + name;
}

export function LibrarySearch({
  refresh = 0,
  value,
  onChange,
  defaultExpand,
  override,
  setOverride,
  setTag,
}: {
  refresh?: number;
  defaultExpand: boolean;
  override?: boolean;
  setOverride: (expand: boolean | undefined) => void;
  value: string;
  onChange: (text: string) => void;
  setTag?: LibraryFilters["setTag"];
}) {
  const [temporary, setTemporary] = useState<string>();
  const [composition, setComposition] = useState<string>();
  const [previous, setPrevious] = useState<SearchBase>();
  const choosing = temporary !== undefined;
  const { before, negative, anyTag, lookup, assistText } = lastTerm(value);
  const expanded = override ?? defaultExpand;
  // 中文分类仅用于找候选。已包括的名称只能来自实际检索串。
  const original = useSearchAssist(
    value === assistText ? "" : value,
    refresh,
    expanded,
  );
  const regular = useSearchAssist(assistText, refresh);
  const related = (value === assistText ? regular : original)?.related;
  const temporaryText = tagLookupText(temporary ?? "");
  const extra = useSearchAssist(
    temporaryText === assistText ? "" : temporaryText,
    refresh,
  );
  const candidate = choosing && temporaryText !== assistText ? extra : regular;
  // TagCombobox 用对象身份核对键盘选项。同串可复用请求，进出叠加时须重新选择。
  const assist = useMemo(
    () =>
      candidate && {
        suggestions: candidate.suggestions,
        related: choosing ? [] : candidate.related,
      },
    [candidate, choosing],
  );
  function change(next: string) {
    if (choosing) {
      setTemporary(next);
      return;
    }
    // 即使末词已超过防抖时间，转为精确标签后也应恢复前面文字的原词选择。
    const text = trimSearchEnd(lastTerm(next).before);
    // 外部清空后粘贴同一段文字，应当按新搜索处理。
    if (text !== previous?.text || text !== trimSearchEnd(before)) {
      setPrevious(
        text && text === trimSearchEnd(value)
          ? { text, aliasOverride: override }
          : undefined,
      );
    }
    onChange(next);
  }
  function exact(
    tag: Parameters<LibraryFilters["setTag"]>[0],
    mode: "include" | "exclude",
  ) {
    const text = trimSearchEnd(before);
    const base =
      previous?.text === text
        ? previous
        : { text, aliasOverride: text ? override : undefined };
    setTag?.(tag, mode, choosing ? undefined : base);
    setPrevious(undefined);
  }

  const defaultSelected = override === undefined || (override && defaultExpand);
  function selectMode(next: false | undefined) {
    const selected = next === false ? override === false : defaultSelected;
    // 输入末词后默认按钮可能已经亮起。再次明确选择也要覆盖暂存的前词模式。
    const text = trimSearchEnd(before);
    if (text) setPrevious({ text, aliasOverride: selected ? override : next });
    if (!selected) setOverride(next);
  }
  return (
    <div className="library-search">
      <div className="search-box">
        <Icon name="search" />
        <TagCombobox
          label="搜索作品"
          placeholder={
            choosing
              ? "查找已有 Tag，例如 作者:名字"
              : "搜索标题、Tag… 例如 author:名字"
          }
          search
          assist={composition === undefined ? assist : undefined}
          value={composition ?? temporary ?? value}
          onChange={(text) => {
            if (composition !== undefined) setComposition(text);
            else change(text);
          }}
          searchActions={{
            choosing,
            composing: composition !== undefined,
            exact,
            dismiss: () => {
              setTemporary(undefined);
              setComposition(undefined);
            },
            start: setComposition,
            finish(text) {
              setComposition(undefined);
              change(text);
            },
          }}
          lookup={lookup}
          onPick={(tag) => {
            if (choosing) return exact(tag, "include");
            const name = /[\p{White_Space}:：]/u.test(tag.name)
              ? '"' + tag.name + '"'
              : tag.name;
            onChange(
              before +
                (negative ? "-" : "") +
                (anyTag ? "tag" : tag.namespace) +
                ":" +
                name,
            );
          }}
          hint={
            choosing ? (
              <div className="search-modes">
                <span className="lookup-hint" title={value}>
                  保留原搜索，选择包含或排除
                </span>
                <button
                  type="button"
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={(event) => {
                    event.currentTarget
                      .closest(".tag-input")
                      ?.querySelector("input")
                      ?.focus();
                    setTemporary(undefined);
                    setComposition(undefined);
                  }}
                >
                  取消
                </button>
              </div>
            ) : (
              <>
                <div
                  className="search-modes"
                  role="group"
                  aria-label="本次搜索"
                  onMouseDown={(event) => event.preventDefault()}
                >
                  <button
                    type="button"
                    aria-pressed={defaultSelected}
                    title={
                      defaultExpand
                        ? "按本库设置扩展同义词、模糊关键词和次级 Tag"
                        : "本库默认只搜原词"
                    }
                    onClick={() => selectMode(undefined)}
                  >
                    <Icon name="search" width={16} height={16} />
                    默认搜索
                  </button>
                  <button
                    type="button"
                    aria-pressed={override === false}
                    title="本次不扩展同义词、模糊关键词和次级 Tag"
                    onClick={() => selectMode(false)}
                  >
                    <Icon name="article" width={16} height={16} />
                    只搜原词
                  </button>
                  {setTag && (
                    <button
                      type="button"
                      title="保留当前搜索，在这里查找已有 Tag"
                      onClick={(event) => {
                        event.currentTarget
                          .closest(".tag-input")
                          ?.querySelector("input")
                          ?.focus();
                        setTemporary("");
                      }}
                    >
                      叠加 Tag
                    </button>
                  )}
                  <SearchSyntax />
                </div>
                {override && !defaultExpand && <div>合集指定扩展</div>}
                {expanded && composition === undefined && !!related?.length && (
                  <div>已包括：{related.join("、")}</div>
                )}
              </>
            )
          }
        />
        {value.trim() && !expanded && (
          <small className="search-original">原词</small>
        )}
      </div>
    </div>
  );
}
