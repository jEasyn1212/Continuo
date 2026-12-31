import { useEffect, useRef, useState } from "react";
import { call, ErrorNotice, oneLine, useShell, useAgents } from "../../common";
import {
  configsIn,
  givenCells,
  useConfigs,
  useHeld,
  useLibrary,
  useMachine,
  useRefresh,
  useAllowed,
  useSecrets,
  useTodos,
  type Item,
} from "../../data";
import {
  Bones,
  Button,
  Empty,
  Group,
  Icon,
  More,
  Reach,
  Reused,
  Search,
  Split,
  Title,
  useToast,
} from "../../design";
import { readLater } from "../../data/order";
import { useKept } from "../../common/entry/reading";
import type { Entry } from "../../common/entry/types";
import { useEditable } from "../../common/entry/acting";
import { toForm, destination } from "../../common/entry/connection";
import { to, useGo, useRoute } from "../../shell/route";
import { Locked, marksOf, type After } from "../entry";
import { Connection } from "./Connection";
import { NewConnection } from "./New";
import { Access } from "./Access";
import "./connections.css";
export const ready = true;
const NEW = "+new";
const READING = 7;
/** 上次每条在哪一组。没读全以前先照它摆，读到了多半一样，行不会跳。 */
const WHERE = "continuo.connections";
function lastWhere(): Record<string, number> {
  try {
    return Object(JSON.parse(localStorage.getItem(WHERE) ?? "{}"));
  } catch {
    return {};
  }
}
let last: string | undefined;
export const READ_ONLY =
  "这里只能看。要保存，请到 App 里，或用 --allow-writes 和 --allow-admin 启动本机网页。";

type Summary = {
  http: boolean;
  where: string;
  description: string;
  exclude: string[];
};
/** 列表只有名字，按版本逐个读出网址、命令和明确排除的 agent。 */
function useSummaries(rows: Item[]) {
  const { when } = useRefresh();
  const cache = useRef(
    new Map<string, { version: string; value: Summary | null; when: string }>(),
  ).current;
  const [, paint] = useState(0);
  const next = rows.find((r) => {
    if (r.encrypted || r.unreadable) return false;
    const saved = cache.get(r.id);
    return (
      saved?.version !== r.version || (!saved.value && saved.when !== when)
    );
  });
  const { data, error, loading } = useKept(
    next ? next.id + "@" + next.version : null,
    when,
    () =>
      readLater(() =>
        call<Entry>("library.read", { kind: "mcp", id: next!.id }),
      ),
  );
  useEffect(() => {
    if (!next || loading || (!data && !error)) return;
    const f = toForm(data?.fields ?? {});
    const value =
      data?.fields && data.content !== null
        ? {
            http: f.transport === "http",
            where: destination(f),
            description: f.description,
            exclude: f.exclude,
          }
        : null;
    cache.set(next.id, { version: next.version, value, when });
    paint((n) => n + 1);
  }, [next, data, error, loading, when, cache]);
  return {
    getting: !!next,
    of: (row: Item) => {
      const s = cache.get(row.id);
      return s?.version === row.version ? s.value : undefined;
    },
  };
}
const groups = [
  "要先允许用密钥",
  "有改动等你决定",
  "写进去了",
  "只写进一部分",
  "还没写进去",
  "没给 agent",
  "现在读不到",
  "正在读取…",
];
export function Page() {
  const {
    path: [said, sub],
  } = useRoute();
  const { connections, ready, error, reload } = useLibrary();
  const { grid, outline, known } = useConfigs();
  const before = useState(lastWhere)[0];
  const { busy } = useRefresh();
  const { openEntry } = useShell();
  const go = useGo(),
    tell = useToast();
  const editable = useEditable();
  const [q, search] = useState("");
  const [done, setDone] = useState<{ id: string; after: After } | null>(null);
  const [removed, remove] = useState<string | null>(null);
  const all = connections.filter((r) => r.id !== removed);
  const summaries = useSummaries(all);
  const agents = useAgents();
  const { items, count } = useTodos(),
    machine = useMachine(),
    keys = useSecrets(),
    allowed = useAllowed(),
    held = useHeld();
  const rows = all
    .map((row) => {
      const { id } = row;
      const info = summaries.of(row);
      const change = items.find(
        (t) =>
          (t.kind === "change" &&
            t.rows.some((r) => r.key.slot === "mcp" && r.key.id === id)) ||
          (t.kind === "conflict" && t.entries.includes("mcp/" + id)) ||
          (t.kind === "edited" &&
            t.region.candidates?.some((c) => c.kind === "mcp" && c.id === id)),
      );
      const needs =
        items.some(
          (t) =>
            t.kind === "keys" &&
            t.rows.some((r) => r.entry === id && r.group !== "unsure"),
        ) ||
        keys.data?.uses?.some((u) => u.entry === id && u.status === "lapsed");
      const given = grid
        ? marksOf(grid, row).filter((g) => !info?.exclude.includes(g.agent))
        : [];
      const targets = grid
        ? configsIn(grid, givenCells(grid, row)).filter((t) =>
            grid.cells.some(
              (c) => c.configs.includes(t) && !info?.exclude.includes(c.agent),
            ),
          )
        : [];
      const written = targets.filter((t) =>
        machine.data?.targets
          ?.find((m) => m.target === t)
          ?.regions.some(
            (r) =>
              r.candidates?.some((c) => c.kind === "mcp" && c.id === id) &&
              ["clean", "converged"].includes(r.status),
          ),
      );
      const unknown = !!(
        machine.error ||
        machine.data?.interrupted ||
        agents.layoutsError ||
        keys.data?.uses?.some(
          (u) =>
            u.entry === id && u.status === "unknown" && !allowed(u.target, id),
        ) ||
        keys.error ||
        held.error ||
        error ||
        row.unreadable ||
        info === null
      );
      const state =
        needs && !keys.error
          ? 0
          : change
            ? 1
            : unknown
              ? 6
              : !known ||
                  count === null ||
                  (!row.encrypted && info === undefined)
                ? READING
                : !grid || !targets.length
                  ? 5
                  : !machine.data || !keys.data || !held.data
                    ? machine.loading || keys.loading || held.loading
                      ? READING
                      : 6
                    : written.length === targets.length
                      ? 2
                      : written.length
                        ? 3
                        : 4;
      return { row, state, info, given, change, needs, targets, written };
    })
    .map((r) => ({
      ...r,
      group: r.state === READING ? (before[r.row.id] ?? READING) : r.state,
    }));
  // 第一次打开，还不知道谁在哪一组：都读到了再一起分，不一条一条地搬。
  const settled = rows.every((r) => r.state !== READING);
  if (!settled && !Object.keys(before).length)
    for (const r of rows) r.group = READING;
  rows.sort((a, b) => a.group - b.group);
  const where =
    settled && rows.length
      ? JSON.stringify(Object.fromEntries(rows.map((r) => [r.row.id, r.state])))
      : "";
  useEffect(() => {
    try {
      if (where) localStorage.setItem(WHERE, where);
    } catch {
      /* 记不住就算了，下次读完再分组。 */
    }
  }, [where]);
  const find = (id?: string) => rows.find((r) => r.row.id === id);
  // 只在首次载入时按优先级选。后台重排或移除连接不能带走正在写的草稿。
  const initial = useRef<string | undefined>(undefined);
  if (!said && !initial.current)
    initial.current = find(last)?.row.id ?? rows[0]?.row.id;
  const id = said ?? initial.current;
  const selected = find(id);
  const prev = useRef<typeof selected>(undefined);
  if (selected) {
    prev.current = selected;
    last = id;
  }
  const active =
    selected ?? (prev.current?.row.id === id ? prev.current : undefined);
  const row = active?.row;
  const words = q.trim().toLowerCase();
  const hit = rows.filter(({ row, info }) =>
    [row.id, row.title, row.description, info?.description, info?.where]
      .join(" ")
      .toLowerCase()
      .includes(words),
  );
  const first = done?.id === id ? (done?.after ?? null) : null;
  function show(id: string, after: After) {
    setDone({ id, after });
    remove(null);
    void go(to("connections", id), { replace: true, asked: true });
  }
  const make = () => void go(to("connections", NEW));
  const bring = () => openEntry("import_more");
  const access = sub === "allow" || sub === "revoke";
  const orphan = keys.data?.uses?.some(
    (u) => u.status !== "pending" && (!u.entry || !find(u.entry)),
  );
  const fail = (
    <Reused>
      <ErrorNotice error={error} retry={reload} />
    </Reused>
  );
  const detail =
    id === NEW ? (
      editable ? (
        <NewConnection
          onDone={show}
          onStop={() => void go(to("connections"), { replace: true })}
        />
      ) : (
        <Empty title="这里不能新建">{READ_ONLY}</Empty>
      )
    ) : !ready ? (
      <div className="body scroll pad">
        {error ? fail : <Bones cols rows={6} />}
      </div>
    ) : id === "+left" ? (
      <Access mode="revoke" />
    ) : !row ? (
      busy || first || (!id && all.length > 0) ? (
        <Bones cols rows={6} />
      ) : !all.length ? (
        <Empty
          title="还没有 MCP 连接"
          actions={
            <>
              {editable && (
                <Button kind="pri" onClick={make}>
                  新建连接
                </Button>
              )}
              <Button onClick={bring}>从这台电脑收进来</Button>
            </>
          }
        >
          MCP 连接让 agent 用上外面的工具，比如查文档、看任务单。
        </Empty>
      ) : (
        <Empty title="没有这条连接">
          可能在别处删掉或改名了。在左边选一条接着看。
        </Empty>
      )
    ) : access ? (
      <Access
        key={row.id + sub}
        row={row}
        mode={sub}
        changeId={active?.change?.id}
      />
    ) : row.encrypted ? (
      <Locked
        key={row.id}
        row={row}
        editable={editable}
        back={
          keys.data?.uses?.some((u) => u.entry === row.id) && (
            <div className="line wrap">
              <a href={to("connections", row.id, "allow")} className="link">
                查看密钥去向
              </a>
              {keys.data.uses.some(
                (u) => u.entry === row.id && u.status !== "pending",
              ) && (
                <a href={to("connections", row.id, "revoke")} className="link">
                  不再允许用密钥
                </a>
              )}
            </div>
          )
        }
        after={first}
        say={(after) => setDone({ id: row.id, after })}
      />
    ) : (
      <Connection
        key={row.id}
        row={row}
        editable={editable}
        first={first}
        needs={!!active?.needs}
        changeId={active?.change?.id}
        known={known && active?.info !== undefined}
        unreadable={active?.info === null}
        targets={active?.targets ?? []}
        written={active?.written ?? []}
        onRenamed={(after, id) => show(id, after)}
        onEncrypted={(after) => setDone({ id: row.id, after })}
        onRemoved={(what) => {
          tell(what);
          remove(row.id);
          prev.current = undefined;
          initial.current = undefined;
          void go(to("connections"), { asked: true, replace: true });
        }}
      />
    );
  return (
    <Split
      wide
      label="MCP 连接"
      detailLabel="连接设置"
      head={
        <>
          <Title
            count={ready ? all.length : undefined}
            end={
              <>
                {editable && (
                  <Button
                    kind="txt"
                    icon="plus"
                    aria-label="新建连接"
                    title="新建"
                    onClick={make}
                  />
                )}
                <More
                  label="连接列表的更多操作"
                  items={[
                    { text: "从这台电脑收进来…", onSelect: bring },
                    orphan && {
                      text: "收回已移除连接的密钥…",
                      onSelect: () => void go(to("connections", "+left")),
                    },
                  ]}
                />
              </>
            }
          >
            MCP 连接
          </Title>
          <Search label="找名字、用途或网址" value={q} onChange={search} />
          {ready && !!error && fail}
        </>
      }
      list={
        !ready ? (
          !error && <Bones />
        ) : (
          <>
            {groups.map((title, i) => {
              const part = hit.filter((r) => r.group === i);
              return part.length ? (
                <Group
                  key={title}
                  title={title}
                  count={part.length}
                  due={i < 2}
                >
                  <ul>
                    {part.map(({ row, info, given }) => {
                      const description = oneLine(
                        info?.description || row.description || "",
                      );
                      const where = row.encrypted
                        ? "整份加密"
                        : row.unreadable
                          ? "这个版本读不了"
                          : info === null
                            ? "现在读不到"
                            : info
                              ? oneLine(info.where)
                              : "正在读取…";
                      return (
                        <li key={row.id}>
                          <a
                            className="row two"
                            data-row
                            href={to("connections", row.id)}
                            aria-current={id === row.id ? "true" : undefined}
                          >
                            <span className="grow">
                              <span className="line mcp-name">
                                <span
                                  className="t clip"
                                  title={oneLine(row.id)}
                                >
                                  {oneLine(row.id)}
                                </span>
                                {description && (
                                  <span
                                    className="sub clip small"
                                    title={description}
                                  >
                                    {description}
                                  </span>
                                )}
                              </span>
                              <span className="line sub small">
                                {!!info && (
                                  <>
                                    <Icon
                                      name={info.http ? "web" : "run"}
                                      size="s"
                                    />
                                    <span className="vh">
                                      {info.http ? "网址" : "命令"}
                                    </span>
                                  </>
                                )}
                                <span className="clip" title={where}>
                                  {where}
                                </span>
                              </span>
                            </span>
                            {(grid ?? outline) && (
                              <Reach
                                agents={(grid ?? outline)!.agents}
                                given={grid && given}
                                due={i < 2}
                              />
                            )}
                          </a>
                        </li>
                      );
                    })}
                  </ul>
                </Group>
              ) : null;
            })}
            {words && !hit.length && (
              <p className="sub" role="status">
                {summaries.getting
                  ? "正在找网址和命令…"
                  : rows.some((r) => r.info === null)
                    ? "有些连接没读到，已读的里面没有找到。"
                    : `没有找到「${q.trim()}」。`}
              </p>
            )}
          </>
        )
      }
      detail={detail}
    />
  );
}
