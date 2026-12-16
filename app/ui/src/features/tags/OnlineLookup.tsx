import { useEffect, useEffectEvent, useRef, useState } from "react";
import { Modal } from "../../components/Feedback";
import {
  commands,
  toIpcError,
  type GalleryCandidate,
  type WorkCard,
  type WorkId,
} from "../../ipc";
import { useResource } from "../../state/useResource";
import "./lookup.css";

function clean(title: string) {
  return title
    .replace(/\[[^\]]*\]|【[^】]*】|［[^］]*］/gu, " ")
    .replace(/\s+/gu, " ")
    .trim();
}

// 用相邻字符对的 Dice 系数衡量标题相似度。
function similarity(a: string, b: string) {
  const key = (s: string) =>
    clean(s)
      .normalize("NFKC")
      .toLowerCase()
      .replace(/[^\p{L}\p{N}]/gu, "");
  const x = key(a),
    y = key(b);
  if (!x || !y) return 0;
  if (x === y) return 1;
  if (x.length < 2 || y.length < 2) return 0;
  const pairs = new Map<string, number>();
  for (let i = 1; i < x.length; i++) {
    const pair = x.slice(i - 1, i + 1);
    pairs.set(pair, (pairs.get(pair) ?? 0) + 1);
  }
  let common = 0;
  for (let i = 1; i < y.length; i++) {
    const pair = y.slice(i - 1, i + 1),
      n = pairs.get(pair) ?? 0;
    if (n) {
      common++;
      pairs.set(pair, n - 1);
    }
  }
  return (2 * common) / (x.length + y.length - 2);
}

export function rank(
  candidates: GalleryCandidate[],
  card: Pick<WorkCard, "title" | "pageCount">,
) {
  return candidates
    .map((item) => {
      const delta = Math.abs(item.pages - card.pageCount);
      return {
        item,
        tier:
          card.pageCount > 0 && delta === 0
            ? 0
            : card.pageCount > 0 && delta <= 2
              ? 1
              : 2,
        score: similarity(card.title, item.title),
      };
    })
    .sort((a, b) => a.tier - b.tier || b.score - a.score);
}

type Props = { ids: WorkId[]; batch?: boolean; changed?: () => void };

export function OnlineLookup({
  ids,
  batch,
  changed,
  onOpenChange,
}: Props & { onOpenChange?: (open: boolean) => void }) {
  const settings = useResource(commands.onlineSettingsGet);
  const [queue, setQueue] = useState<WorkId[]>();
  if (!settings.value?.enabled) return null;
  return (
    <>
      <button
        type="button"
        onClick={() => {
          onOpenChange?.(true);
          setQueue([...ids]);
        }}
      >
        {batch ? "在线查找标签" : "在线查找"}
      </button>
      {queue && (
        <LookupDialog
          ids={queue}
          batch={batch}
          changed={changed}
          close={() => {
            onOpenChange?.(false);
            setQueue(undefined);
          }}
        />
      )}
    </>
  );
}

function LookupDialog({
  ids,
  batch,
  changed,
  close,
}: Props & { close: () => void }) {
  const stopped = useRef(false);
  const skipAll = useRef(false);
  const [index, setIndex] = useState(0);
  const [card, setCard] = useState<WorkCard>();
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(0);
  const [error, setError] = useState("");
  const [link, setLink] = useState("");
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<ReturnType<typeof rank>>();
  const [selected, setSelected] = useState<GalleryCandidate>();
  const [manual, setManual] = useState(false);
  const [searchMode, setSearchMode] = useState(false);
  const cancel = () => {
    stopped.current = true;
    close();
  };
  const complete = index === ids.length;

  async function advance(from: number) {
    setBusy(true);
    setError("");
    setManual(false);
    try {
      for (let i = from; i < ids.length && !stopped.current; i++) {
        setIndex(i);
        setCard(undefined);
        setLink("");
        setResults(undefined);
        setSelected(undefined);
        setSearchMode(false);
        const workId = ids[i];
        const current = (await commands.workGet({ workId })).card;
        if (stopped.current) return;
        setCard(current);
        setQuery(clean(current.title));
        if (await commands.galleryFetch({ workId, link: null })) {
          if (stopped.current) return;
          changed?.();
          setDone((v) => v + 1);
        } else if (!skipAll.current) {
          setManual(true);
          return;
        }
      }
      setIndex(ids.length);
    } catch (e) {
      setError(toIpcError(e).message);
      setManual(true);
    } finally {
      setBusy(false);
    }
  }
  const begin = useEffectEvent(() => void advance(0));
  useEffect(() => {
    stopped.current = false;
    // 延后到本次挂载稳定，避免严格模式重复发起查询。
    const start = setTimeout(() => begin(), 0);
    return () => {
      clearTimeout(start);
      stopped.current = true;
    };
  }, []);

  async function search() {
    if (!card) return;
    setBusy(true);
    setError("");
    setSelected(undefined);
    setResults(undefined);
    try {
      const list = rank(
        await commands.gallerySearch({ query: query.trim() }),
        card,
      );
      setResults(list);
      if (list.length === 1 && list[0].tier === 0 && list[0].score >= 0.9)
        setSelected(list[0].item);
    } catch (e) {
      const err = toIpcError(e);
      setError(
        err.code === "region_blocked"
          ? "E-Hentai 在你所在的地区不可用（HTTP 451）。可以改用粘贴画廊链接。"
          : (err.code === "parse_failed" ? "" : err.message + "。") +
              "搜索失败，可以改为粘贴画廊链接",
      );
    } finally {
      setBusy(false);
    }
  }
  async function applyGallery() {
    if (!card) return;
    const url =
      searchMode && selected
        ? "https://e-hentai.org/g/" + selected.gid + "/" + selected.token + "/"
        : link.trim();
    setBusy(true);
    setError("");
    try {
      await commands.galleryFetch({ workId: card.id, link: url });
      if (stopped.current) return;
      changed?.();
      setDone((v) => v + 1);
      await advance(index + 1);
    } catch (e) {
      const err = toIpcError(e);
      setError(
        err.code === "invalid_argument"
          ? "画廊链接无效，请检查后重试"
          : err.message,
      );
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal title="在线查找标签" className="gallery-lookup" onClose={cancel}>
      <h2>在线查找标签</h2>
      {batch && (
        <>
          <progress value={index} max={ids.length} />
          <span>
            已处理 {index} / {ids.length}
          </span>
        </>
      )}
      {complete ? (
        <>
          <p role="status">
            已查找 {done} 本，跳过 {ids.length - done} 本
          </p>
          {!batch && (
            <button
              onClick={() => {
                setIndex(0);
                setDone(0);
                setManual(true);
                setLink("");
                setResults(undefined);
                setSelected(undefined);
                setSearchMode(false);
              }}
            >
              换一个画廊
            </button>
          )}
          <div className="dialog-actions">
            <button onClick={cancel}>完成</button>
          </div>
        </>
      ) : (
        <>
          {card && (
            <h3>
              {card.title} · {card.pageCount} 页
            </h3>
          )}
          {busy && <p role="status">正在查找…</p>}
          {error && <p role="alert">{error}</p>}
          {manual && card && (
            <fieldset disabled={busy}>
              <p>仅向 E-Hentai 发送已确认的搜索词或画廊编号和令牌。</p>
              <div>
                {["粘贴链接", "按标题搜索"].map((label, i) => (
                  <button
                    key={label}
                    aria-pressed={searchMode === !!i}
                    onClick={() => {
                      setSearchMode(!!i);
                      setError("");
                    }}
                  >
                    {label}
                  </button>
                ))}
              </div>
              {searchMode ? (
                <>
                  <form
                    onSubmit={(e) => {
                      e.preventDefault();
                      void search();
                    }}
                  >
                    <input
                      aria-label="搜索词"
                      value={query}
                      onChange={(e) => {
                        setQuery(e.target.value);
                        setResults(undefined);
                        setSelected(undefined);
                      }}
                    />
                    <button disabled={!query.trim()}>搜索</button>
                  </form>
                  {results?.length === 0 && <p>没有找到画廊</p>}
                  {results?.map(({ item, tier }) => (
                    <label key={item.gid}>
                      <input
                        type="radio"
                        name="gallery"
                        checked={selected === item}
                        onChange={() => setSelected(item)}
                      />
                      <span title={item.title}>
                        {item.title}
                        <br />
                        <small>
                          {item.pages} 页 {item.language} {item.uploaded}
                        </small>{" "}
                        {tier === 0 && <strong>页数一致</strong>}
                      </span>
                    </label>
                  ))}
                </>
              ) : (
                <input
                  aria-label="画廊链接"
                  placeholder="https://e-hentai.org/g/…"
                  value={link}
                  onChange={(e) => setLink(e.target.value)}
                />
              )}
              <button
                disabled={searchMode ? !selected : !link.trim()}
                onClick={() => void applyGallery()}
              >
                使用
              </button>
            </fieldset>
          )}
          <div className="dialog-actions">
            {batch && !busy && (
              <>
                <button onClick={() => void advance(index + 1)}>跳过</button>
                <button
                  onClick={() => {
                    skipAll.current = true;
                    void advance(index + 1);
                  }}
                >
                  全部跳过需要选择的
                </button>
              </>
            )}
            <button onClick={cancel}>取消</button>
          </div>
        </>
      )}
    </Modal>
  );
}
