import { Fragment, type ReactNode } from "react";
import { type TagCandidate, type TagDto, type LocalTerm } from "../../ipc";
import { displayTagName, tagNames } from "../detail/tagNames";
import { Icon } from "../../components/Icon";
import { categories } from "./ImportRules";

export function candidateKey(tag: TagDto) {
  return JSON.stringify([tag.id, tag.namespace, tag.name]);
}

export function Separated({
  words,
  render,
}: {
  words: string[];
  render?: (word: string) => ReactNode;
}) {
  return words.length
    ? words.map((word, index) => (
        <Fragment key={word}>
          {index > 0 && (
            <span className="word-divider" aria-hidden="true">
              {" "}
              |{" "}
            </span>
          )}
          {render ? render(word) : word}
        </Fragment>
      ))
    : null;
}

export function Sources({
  words,
  render,
  preserveSource = false,
}: {
  words: string[];
  render?: (word: string, text: string) => ReactNode;
  preserveSource?: boolean;
}) {
  const groups = new Map<string, string[]>();
  for (const word of words) {
    const separator = word.indexOf(":");
    const source = separator > 0 ? word.slice(0, separator) : "";
    const group = groups.get(source) ?? [];
    group.push(word);
    groups.set(source, group);
  }
  return [...groups].map(([source, items]) => (
    <span className="tag-source" key={source}>
      {source && (
        <small title={source}>
          {!preserveSource && source === "parody" && !groups.has("ip")
            ? "ip"
            : source}
        </small>
      )}
      <Separated
        words={items}
        render={(word) => {
          const text = source ? word.slice(source.length + 1) : word;
          return render ? render(word, text) : text;
        }}
      />
    </span>
  ));
}

export function NameToggle({
  name,
  label,
  expanded,
  toggle,
  summary,
}: {
  name: string;
  label: string;
  expanded: boolean;
  toggle: () => void;
  summary: string[] | string;
}) {
  const line =
    typeof summary === "string"
      ? summary
      : [...new Set(summary)].filter((word) => word !== name).join(" | ");
  return (
    <button
      type="button"
      className="formal-name"
      aria-label={label}
      aria-expanded={expanded}
      onClick={toggle}
    >
      <Icon name="chevron" />
      <span className="tag-lines">
        <strong title={name}>{name}</strong>
        <small title={line}>{line}</small>
      </span>
    </button>
  );
}

// 只按显示写法去重。原词的来源键和别名的编辑入口仍各自保留。
function distinctNames(words: string[], excluded: string[]) {
  const seen = new Set(excluded.map((name) => name.toLowerCase()));
  return words.filter((word) => {
    const key = word.toLowerCase();
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

function rawNames(candidate: TagCandidate) {
  return candidate.rawTags.map((raw) => raw.slice(raw.indexOf(":") + 1));
}

export function CandidateName({
  candidate,
  expanded,
  toggle,
}: {
  candidate: TagCandidate;
  expanded: boolean;
  toggle: () => void;
}) {
  const { tag, aliases, otherNames } = candidate.usage;
  const name = displayTagName(tag.namespace, tag.name);
  const summary = distinctNames(
    [
      ...rawNames(candidate).map((word) => displayTagName(tag.namespace, word)),
      ...aliases.map(({ pattern }) => pattern),
      ...otherNames.map((word) => displayTagName(tag.namespace, word)),
    ],
    [name],
  );
  return (
    <NameToggle
      name={name}
      label={tagNames[tag.namespace] + "：" + name + " 的写法"}
      expanded={expanded}
      toggle={toggle}
      summary={summary}
    />
  );
}

export function MatchHint({ candidate }: { candidate: TagCandidate }) {
  const { matchedAliases, matchedRawTags, matchedTranslations, usage } =
    candidate;
  const patterns = new Set(usage.aliases.map(({ pattern }) => pattern));
  const hits = [
    ...matchedAliases.map(
      (name) => (patterns.has(name) ? "模糊关键词" : "其他名字") + " · " + name,
    ),
    ...matchedRawTags.map((name) => "原词 · " + name),
    ...matchedTranslations.map((name) => "译名 · " + name),
  ];
  if (!hits.length) return null;
  return (
    <span className="tag-match-hint" title={hits.join(" | ")}>
      匹配{hits[0]}
      {hits.length > 1 && ` 等 ${hits.length} 项`}
    </span>
  );
}

export function CandidateNames({
  candidate,
  rows,
  openNameView,
  addRaw,
  addAlias,
}: {
  candidate: TagCandidate;
  rows?: LocalTerm[];
  openNameView: (view: "名称对照表" | "别名", query: string) => void;
  addRaw?: () => void;
  addAlias: () => void;
}) {
  const {
    usage: { tag, aliases, otherNames },
    rawTags,
    matchedTranslations,
  } = candidate;
  const patterns = new Set(aliases.map(({ pattern }) => pattern));
  const names = distinctNames(
    [...otherNames, ...matchedTranslations],
    [tag.name, ...rawNames(candidate), ...patterns],
  );
  const blocked = new Set(
    rows
      ?.filter(
        (row) =>
          row.status === "blocked" &&
          row.target &&
          candidateKey(row.target) === candidateKey(tag),
      )
      .map((row) => row.rawTag),
  );
  const allowed = categories.some(([ns]) => ns === tag.namespace);
  const name = displayTagName(tag.namespace, tag.name);
  const caption = tagNames[tag.namespace] + " · " + name;
  return (
    <dl className="tag-spellings">
      <dt>次级 Tag</dt>
      <dd>
        <Sources
          words={rawTags}
          render={(raw, text) => (
            <button
              type="button"
              className="library-link"
              title={raw + " · 修改次级 Tag 或屏蔽"}
              aria-label={blocked.has(raw) ? raw + " · 已屏蔽" : raw}
              onClick={() => openNameView("名称对照表", raw)}
            >
              {displayTagName(tag.namespace, text)}
              {blocked.has(raw) && <small>已屏蔽</small>}
            </button>
          )}
        />
        {names.length > 0 && (
          <span className="tag-source">
            <small>其他名字</small>
            <Separated
              words={names}
              render={(word) => displayTagName(tag.namespace, word)}
            />
          </span>
        )}
        {allowed ? (
          <button
            type="button"
            disabled={!addRaw}
            title="增加次级 Tag"
            aria-label={"增加次级 Tag " + caption}
            onClick={addRaw}
          >
            <Icon name="plus" />
          </button>
        ) : (
          <>
            <button
              disabled
              aria-label={"增加次级 Tag " + caption}
              title="此分类不支持增加次级 Tag"
            >
              <Icon name="plus" />
            </button>
            <small>此分类不支持增加次级 Tag</small>
          </>
        )}
      </dd>
      <dt>模糊关键词</dt>
      <dd>
        <Separated
          words={[...patterns]}
          render={(name) => (
            <button
              type="button"
              className="library-link"
              onClick={() => openNameView("别名", name)}
            >
              {name}
            </button>
          )}
        />
        <button
          type="button"
          title="增加模糊关键词"
          aria-label={"增加模糊关键词 " + name}
          onClick={addAlias}
        >
          <Icon name="plus" />
        </button>
      </dd>
    </dl>
  );
}
