import { useCallback, useRef, useState } from "react";
import {
  call,
  Empty,
  ErrorNotice,
  Icon,
  oneLine,
  Page,
  Reload,
  Tabs,
  useAgents,
  useLeave,
  useShell,
  useTitle,
} from "../common";
import { Receipt, type Done } from "./acting";
import { EntryView } from "./EntryView";
import { useEditable } from "../common/entry/acting";
import { FromLink } from "./FromLink";
import "./library.css";
import { NewEntry } from "./New";
import { useKept } from "../common/entry/reading";
import { Reads } from "./Reads";
import type { Composition, Kind, Listing, Row } from "../common/entry/types";
import { isEntry, KINDS } from "../common/entry/words";

type Item = Row & { kind: Kind };
interface Group {
  key: string;
  title: string;
  /** No layout uses this set. */
  idle?: boolean;
  items: Item[];
}
/** By set, the shared one first, then what no set brings in. */
function group(sets: Row[], items: Item[]): Group[] {
  const groups: Group[] = sets.map((set) => ({
    key: set.id,
    title: oneLine(set.title),
    idle: !set.layouts.length,
    items: items.filter((item) => item.sets.some((s) => s.id === set.id)),
  }));
  const loose = items.filter((item) => !item.sets.length);
  groups.push(
    {
      key: "+required",
      title: "别的技能需要的",
      items: loose.filter((item) => item.required_by?.length),
    },
    {
      key: "+unused",
      title: "没放进任何组合",
      items: loose.filter((item) => !item.required_by?.length),
    },
  );
  return groups.filter((g) => g.items.length);
}

const LAST = "continuo.library.open";
function remembered(): string | null {
  try {
    return localStorage.getItem(LAST);
  } catch {
    return null;
  }
}
const keyOf = (kind: string, id: string) => `${kind}/${id}`;

/** 知识库: find an entry, change it with its impact in view, save it. */
export function LibraryPage() {
  const { sync, refresh, refreshing, openEntry, openPage } = useShell();
  const { layout, layouts, layoutsError, loading } = useAgents();
  const title = useTitle();
  const leave = useLeave();
  const editable = useEditable();
  const [round, setRound] = useState(0);
  const [tab, setTab] = useState<"entries" | "reads">("entries");
  const [selected, setSelected] = useState(remembered);
  const [target, setTarget] = useState<string | null>(null);
  const [creating, setCreating] = useState<"new" | "link" | null>(null);
  const [done, setDone] = useState<Done | null>(null);
  /** Deleted or renamed here; the list may still name it until it is read again. */
  const [removed, setRemoved] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<Kind | "">("");
  const detail = useRef<HTMLDivElement>(null);

  // Everything is read again when the library moves, or when a change may have moved it.
  const when = `${sync?.head ?? ""}#${round}`;
  const list = useKept("list", when, () => call<Listing>("library.list"));
  const composition = useKept(layout?.id ?? null, when, () =>
    call<Composition>("compose.preview"),
  );
  const reread = useCallback(() => {
    setRound((n) => n + 1);
    refresh();
  }, [refresh]);

  const entries = list.data?.entries ?? [];
  // The shared set first, then as the layout brings them in, then the rest.
  const order = [
    ...entries.filter((e) => e.common).map((e) => e.id),
    ...(composition.data?.targets.flatMap((t) =>
      t.error ? [] : t.sources.map((source) => source.set),
    ) ?? []),
  ];
  const rank = (set: Row) => (order.indexOf(set.id) + 1 || Infinity) - 1;
  const sets = entries
    .filter((e) => e.kind === "set")
    .sort((a, b) => (rank(a) === rank(b) ? 0 : rank(a) - rank(b)));
  const items = entries
    .filter(isEntry)
    .filter((e) => keyOf(e.kind, e.id) !== removed);
  const words = query.trim().toLowerCase();
  const shown = items.filter(
    (e) =>
      (!kind || e.kind === kind) &&
      [e.title, e.id, e.description ?? ""].some((text) =>
        text.toLowerCase().includes(words),
      ),
  );
  const groups = group(sets, shown);
  const at = (key: string | null) =>
    items.find((e) => keyOf(e.kind, e.id) === key);
  // What is open stays open, also when it vanished: its text may still be being edited.
  const open = useRef<Item | null>(null);
  const openKey = open.current && keyOf(open.current.kind, open.current.id);
  const kept =
    openKey === removed ? null : (at(openKey) ?? open.current ?? null);
  const found = at(selected);
  // Just created or renamed: the list does not have it yet.
  const awaited = !!done && !!selected && !found && openKey !== selected;
  const entry = awaited
    ? undefined
    : (found ?? kept ?? group(sets, items)[0]?.items[0]);
  open.current = entry ?? null;
  const unknown = composition.data?.targets.filter((t) => t.error) ?? [];

  function show(next: Kind, id: string) {
    const key = keyOf(next, id);
    setSelected(key);
    setCreating(null);
    try {
      localStorage.setItem(LAST, key);
    } catch {
      /* App storage may be unavailable. */
    }
    detail.current?.scrollIntoView?.({ block: "nearest" });
  }
  const go = async (then: () => void) => {
    if (!(await leave())) return;
    setDone(null);
    then();
  };
  const current = entry && keyOf(entry.kind, entry.id);

  return (
    <Page
      title="知识库"
      help="你写给 agent 的规矩、资料、技能和 MCP 连接，都存在自己的私有仓库里。改一条，会写到所有用它的地方。"
      actions={
        <>
          {editable && items.length > 0 && (
            <button
              type="button"
              title="把这台电脑上新装的技能、新接的 agent 收进来"
              onClick={() => openEntry("import_more")}
            >
              <Icon name="device" size={14} />
              再导入
            </button>
          )}
          {editable && (
            <button
              type="button"
              disabled={creating === "new"}
              onClick={() =>
                void go(() => {
                  setTab("entries");
                  setCreating("new");
                })
              }
            >
              <Icon name="plus" size={14} />
              新建
            </button>
          )}
          {editable && (
            <button
              type="button"
              title="贴一个 GitHub 地址，把别人写的技能加进来"
              disabled={creating === "link"}
              onClick={() =>
                void go(() => {
                  setTab("entries");
                  setCreating("link");
                })
              }
            >
              <Icon name="skill" size={14} />
              从链接添加
            </button>
          )}
          <Reload
            loading={refreshing || loading || list.loading}
            onClick={reread}
          />
        </>
      }
      tabs={
        <Tabs
          label="知识库的两种看法"
          items={[
            { value: "entries", label: "内容" },
            { value: "reads", label: "每个 agent 读到什么" },
          ]}
          value={tab}
          onChange={(next) => next !== tab && void go(() => setTab(next))}
        />
      }
    >
      {list.error !== undefined && (
        <ErrorNotice error={list.error} retry={reread} />
      )}
      {layoutsError ? (
        <ErrorNotice error={layoutsError} />
      ) : (
        !loading &&
        !layout &&
        layouts.length > 0 && (
          <div className="notice">
            <p>
              这台电脑还没选布局，所以这里的改动只进知识库，不会写给 agent。
            </p>
            <button type="button" onClick={() => openPage("machine")}>
              去选布局
            </button>
          </div>
        )
      )}
      {composition.error !== undefined && (
        <ErrorNotice error={composition.error} retry={composition.reload} />
      )}
      {unknown.length > 0 && (
        <div className="notice error" role="status">
          <strong>
            有 {unknown.length} 个落点现在算不出内容，先不会收到新的改动
          </strong>
          <p>
            {unknown.map((t) => title(t.target)).join("、")}
            。原因在「每个 agent 读到什么」里。
          </p>
        </div>
      )}
      {tab === "reads" ? (
        !layout ? (
          <Empty title="选好布局以后，这里会列出每个 agent 读到的内容" />
        ) : !composition.data ? (
          composition.loading && <p role="status">正在读取…</p>
        ) : (
          <Reads
            composition={composition.data}
            entries={entries}
            target={target}
            when={when}
            onTarget={setTarget}
            onOpen={(next, id) => {
              setTab("entries");
              show(next, id);
            }}
          />
        )
      ) : !list.data ? (
        list.loading && <p role="status">正在读取…</p>
      ) : !items.length && !creating ? (
        <>
          {done && <Receipt done={done} onClose={() => setDone(null)} />}
          <Empty title="知识库里还没有内容">
            <p>可以把这台电脑上已有的 agent 配置收进来。</p>
            <button
              type="button"
              className="primary"
              onClick={() => openEntry("import")}
            >
              从这台电脑导入
            </button>
          </Empty>
        </>
      ) : (
        <div className="split">
          <div className="library-side">
            <div className="library-find">
              <input
                type="search"
                aria-label="搜索条目"
                placeholder="搜索条目"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
              />
              <select
                aria-label="只看哪一类"
                value={kind}
                onChange={(e) => setKind(e.target.value as Kind | "")}
              >
                <option value="">全部</option>
                {(Object.keys(KINDS) as Kind[]).map((k) => (
                  <option key={k} value={k}>
                    {KINDS[k].name}
                  </option>
                ))}
              </select>
            </div>
            <nav className="split-list" aria-label="条目">
              {groups.map((g) => (
                <section key={g.key} aria-label={g.title}>
                  <h2>
                    {g.title}
                    {g.idle && <span> · 没有布局在用</span>}
                  </h2>
                  {g.items.map((e) => {
                    const key = keyOf(e.kind, e.id);
                    const here = !creating && key === current;
                    return (
                      <button
                        key={key}
                        type="button"
                        className="row"
                        aria-current={here ? "true" : undefined}
                        onClick={() =>
                          !here && void go(() => show(e.kind, e.id))
                        }
                      >
                        <Icon name={KINDS[e.kind].icon} size={16} />
                        <span>{oneLine(e.title)}</span>
                        {e.vendor && <span className="tag">第三方</span>}
                        {e.encrypted && <span className="tag">加密</span>}
                        {e.unreadable && (
                          <span className="tag warn">读不了</span>
                        )}
                      </button>
                    );
                  })}
                </section>
              ))}
              {!groups.length && (
                <p className="muted">没有找到，换个词试试。</p>
              )}
            </nav>
          </div>
          <div className="split-detail" ref={detail}>
            {done && <Receipt done={done} onClose={() => setDone(null)} />}
            {creating === "link" ? (
              <FromLink
                entries={entries}
                sets={sets}
                when={when}
                reread={reread}
                onOpen={(id) => void go(() => show("skill", id))}
                onCancel={() => void go(() => setCreating(null))}
                onDone={(receipt, id) => {
                  setDone(receipt);
                  show("skill", id);
                }}
              />
            ) : creating ? (
              <NewEntry
                entries={entries}
                when={when}
                reread={reread}
                onCancel={() => void go(() => setCreating(null))}
                onDone={(receipt, next, id) => {
                  setDone(receipt);
                  show(next, id);
                }}
              />
            ) : awaited ? (
              <p role="status">正在读取…</p>
            ) : (
              entry && (
                <EntryView
                  key={current}
                  row={entry}
                  entries={entries}
                  sets={sets}
                  composition={composition.data}
                  when={when}
                  reread={reread}
                  onRead={(next) =>
                    void go(() => {
                      setTarget(next);
                      setTab("reads");
                    })
                  }
                  onDone={(receipt, id) => {
                    setDone(receipt);
                    if (id !== entry.id) setRemoved(current!);
                    if (id) show(entry.kind, id);
                    else setSelected(null);
                  }}
                />
              )
            )}
          </div>
        </div>
      )}
    </Page>
  );
}
