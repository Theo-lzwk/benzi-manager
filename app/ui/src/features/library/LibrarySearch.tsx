import { useState, useEffect } from "react";
import { commands, type SearchAssist } from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { Icon } from "../../components/Icon";
import { TagCombobox } from "../detail/TagCombobox";
import { normalizeTag, splitTagInput } from "../detail/tagNames";

export function useSearchAssist(text: string, refresh: number) {
  const [result, setResult] = useState<{
    text: string;
    refresh: number;
    data: SearchAssist;
  }>();
  const { report } = useFeedback();
  useEffect(() => {
    if (!text.trim()) return;
    let current = true;
    const timer = setTimeout(() => {
      void commands.searchAssist({ text, limit: 8 }).then(
        (data) => {
          if (current) setResult({ text, refresh, data });
        },
        (error: unknown) => {
          if (current) report(error);
        },
      );
    }, 150);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [text, refresh, report]);
  return result?.text === text && result.refresh === refresh
    ? result.data
    : undefined;
}

export function LibrarySearch({
  assist,
  value,
  onChange,
}: {
  assist?: SearchAssist;
  value: string;
  onChange: (text: string) => void;
}) {
  // 补全正在输入的最后一个词，保留之前的查询和词前的排除符。
  const word = Array.from(value.matchAll(/(?:[^\s"]|"[^"]*("|$))+/gu)).at(-1);
  const token =
    word && word.index + word[0].length === value.length ? word[0] : "";
  const negative = token.startsWith("-");
  const term = (negative ? token.slice(1) : token).replaceAll('"', "");
  const separator = term.search(/[:：]/u);
  const head = separator < 0 ? "" : normalizeTag(term.slice(0, separator));
  const anyTag = head === "tag";
  const nonTag = head === "title" || head === "series";
  const lookup =
    !term || nonTag
      ? null
      : anyTag
        ? { namespace: null, prefix: term.slice(separator + 1).trim() }
        : splitTagInput(term);

  return (
    <div className="search-box">
      <Icon name="search" />
      <TagCombobox
        label="搜索作品"
        placeholder="搜索标题、Tag… 例如 author:名字"
        search
        assist={assist}
        value={value}
        onChange={onChange}
        lookup={lookup}
        onPick={(tag) => {
          const name = /[\s:：]/u.test(tag.name)
            ? '"' + tag.name + '"'
            : tag.name;
          onChange(
            value.slice(0, value.length - token.length) +
              (negative ? "-" : "") +
              (anyTag ? "tag" : tag.namespace) +
              ":" +
              name,
          );
        }}
        hint={
          <>
            空格分隔关键词，双引号保留短语，<code>-</code> 排除。用{" "}
            <code>author:</code>、<code>tag:</code>、<code>title:</code> 或{" "}
            <code>series:</code> 限定范围。
          </>
        }
      />
    </div>
  );
}
