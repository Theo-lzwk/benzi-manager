import { Icon } from "../../components/Icon";
import { displaySize, formatLabels } from "../../components/displays";
import { EmptyState, errorMessage } from "../../components/Feedback";
import {
  commands,
  type EditionId,
  type StatsDay,
  type TagDto,
} from "../../ipc";
import { useResource } from "../../state/useResource";
import { tagNames } from "../detail/tagNames";

const number = new Intl.NumberFormat("zh-CN");

function count(value: number) {
  return number.format(value);
}

function duration(ms: number) {
  const seconds = Math.floor(ms / 1000);
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const remainder = seconds % 60;
  return hours
    ? `${count(hours)} 小时 ${minutes} 分 ${remainder} 秒`
    : minutes
      ? `${minutes} 分 ${remainder} 秒`
      : `${seconds} 秒`;
}

async function fetchStats() {
  const today = new Date();
  const data = await commands.statsOverview({
    utcOffsetMinutes: -today.getTimezoneOffset(),
  });
  return { data, today };
}

function readingDays(days: StatsDay[], today: Date) {
  const recorded = new Map(days.map((day) => [day.date, day]));
  return Array.from({ length: 90 }, (_, index) => {
    // 用 UTC 日历运算生成本地日期标签，跨夏令时时仍逐日递进。
    const date = new Date(
      Date.UTC(
        today.getFullYear(),
        today.getMonth(),
        today.getDate() - 89 + index,
      ),
    )
      .toISOString()
      .slice(0, 10);
    return recorded.get(date) ?? { date, ms: 0, pagesTurned: 0 };
  });
}

type Bar = { label: string; value: number; detail: string; axisLabel?: string };

function BarChart({
  title,
  bars,
  summarize = count,
  categorical = false,
}: {
  title: string;
  bars: Bar[];
  summarize?: (value: number) => string;
  categorical?: boolean;
}) {
  const peak = bars.reduce<Bar | undefined>(
    (peak, bar) => (!peak || bar.value > peak.value ? bar : peak),
    undefined,
  );
  const total = bars.reduce((sum, bar) => sum + bar.value, 0);
  const max = peak?.value || 1;
  const axisCount = Math.min(bars.length, 8);
  const axis = new Set(
    Array.from({ length: axisCount }, (_, index) =>
      Math.round((index * (bars.length - 1)) / Math.max(axisCount - 1, 1)),
    ),
  );
  return (
    <section className="stats-panel">
      <h3>{title}</h3>
      {peak && total > 0 ? (
        <div
          className={categorical ? "stats-category-scroll" : "stats-plot"}
          role="img"
          aria-label={`${title}，合计 ${summarize(total)}，最高 ${peak.label} ${summarize(peak.value)}`}
        >
          {categorical ? (
            <div className="stats-category-plot">
              {bars.map(({ label, value, detail }) => (
                <div key={label} title={`${label} · ${detail}`}>
                  <div className="stats-category-track">
                    <span className="stats-category-value">{count(value)}</span>
                    <div
                      className="stats-bar"
                      style={{ height: `${(value / max) * 112}px` }}
                    />
                  </div>
                  <span className="stats-category-label">{label}</span>
                </div>
              ))}
            </div>
          ) : (
            bars.map(({ label, value, detail, axisLabel }, index) => (
              <div
                className="stats-bar-slot"
                key={label}
                title={`${label} · ${detail}`}
              >
                <div
                  className="stats-bar"
                  style={{ height: `${(value / max) * 100}%` }}
                />
                {axis.has(index) && (
                  <span className="stats-axis-label">{axisLabel ?? label}</span>
                )}
              </div>
            ))
          )}
        </div>
      ) : (
        <p className="muted" role="img" aria-label={title + "，暂无数据"}>
          暂无数据
        </p>
      )}
    </section>
  );
}

function Metrics({ values }: { values: [string, number | string][] }) {
  return (
    <dl className="stats-metrics">
      {values.map(([label, value]) => (
        <div key={label}>
          <dt>{label}</dt>
          <dd>{typeof value === "number" ? count(value) : value}</dd>
        </div>
      ))}
    </dl>
  );
}

export function StatsPage({
  filterTag,
  openViewer,
}: {
  filterTag: (tag: TagDto) => void;
  openViewer: (id: EditionId, title: string) => void;
}) {
  const resource = useResource(fetchStats);
  const data = resource.value?.data;
  const today = resource.value?.today;
  const isEmpty =
    data &&
    !data.works &&
    !data.editions &&
    !data.missingEditions &&
    !data.reading.sessions;
  return (
    <section className="content-page stats-page">
      <div className="page-heading">
        <h2>数据统计</h2>
        <button
          className="icon-action"
          aria-label="刷新"
          title="刷新"
          type="button"
          onClick={resource.reload}
        >
          <Icon name="refresh" />
        </button>
      </div>
      {resource.error && <p role="alert">{errorMessage(resource.error)}</p>}
      {!resource.error && !data && <p role="status">正在读取数据统计…</p>}
      {isEmpty && <EmptyState title="资料库暂无统计数据" />}
      {data && today && !isEmpty && (
        <>
          <Metrics
            values={[
              ["作品", data.works],
              ["版本", data.editions],
              ["页数", data.pages],
              ["占用空间", displaySize(data.bytes)],
              ["失效版本", data.missingEditions],
            ]}
          />
          <div className="stats-charts">
            <BarChart
              title="格式分布"
              categorical
              bars={data.formats.map(({ format, editions, bytes }) => ({
                label: formatLabels[format],
                value: editions,
                detail: `${count(editions)} 个版本 · ${displaySize(bytes)}`,
              }))}
            />
            <BarChart
              title="评分分布"
              categorical
              bars={data.ratings.map(({ rating, works }) => ({
                label: rating === null ? "未评分" : `${rating} 分`,
                value: works,
                detail: `${count(works)} 部作品`,
              }))}
            />
          </div>
          <BarChart
            title="按月入库"
            bars={data.addedByMonth.map(({ month, works }) => ({
              label: month,
              value: works,
              detail: `${count(works)} 部作品`,
            }))}
          />
          <section className="stats-panel">
            <h3>热门标签</h3>
            {!data.tags.length && <p className="muted">暂无标签</p>}
            {data.tags.map(({ namespace, total, top }) => (
              <div className="stats-tag-group" key={namespace}>
                <h4>
                  {tagNames[namespace]}{" "}
                  <span className="muted">（{count(total)}）</span>
                </h4>
                <ul>
                  {top.map(({ tag, count: works }) => (
                    <li key={tag.id}>
                      <button type="button" onClick={() => filterTag(tag)}>
                        {tag.name} <span className="muted">{count(works)}</span>
                      </button>
                    </li>
                  ))}
                </ul>
              </div>
            ))}
          </section>
          <section className="stats-reading">
            <h3>阅读</h3>
            <Metrics
              values={[
                ["总时长", duration(data.reading.totalMs)],
                ["会话数", data.reading.sessions],
                ["翻页数", data.reading.pagesTurned],
              ]}
            />
            <BarChart
              title="最近 90 天阅读时长"
              summarize={duration}
              bars={readingDays(data.reading.days, today).map(
                ({ date, ms, pagesTurned }) => ({
                  label: date,
                  axisLabel: date.slice(5),
                  value: ms,
                  detail: `${duration(ms)} · 翻页 ${count(pagesTurned)} 次`,
                }),
              )}
            />
            <section className="stats-panel">
              <h3>最常读的本</h3>
              {!data.reading.topWorks.length && (
                <p className="muted">暂无阅读记录</p>
              )}
              <ol className="stats-top-works">
                {data.reading.topWorks.map(
                  ({ workId, editionId, title, ms, sessions }) => (
                    <li key={workId}>
                      <button
                        type="button"
                        onClick={() => openViewer(editionId, title)}
                      >
                        {title}
                      </button>
                      <span className="muted">
                        {duration(ms)} · {count(sessions)} 次会话
                      </span>
                    </li>
                  ),
                )}
              </ol>
            </section>
          </section>
        </>
      )}
    </section>
  );
}
