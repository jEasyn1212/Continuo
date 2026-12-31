import { useState } from "react";
import {
  call,
  Empty,
  ErrorNotice,
  LandingLabel,
  MarkdownView,
  oneLine,
  Panel,
  useShell,
  useTitle,
  visible,
} from "../common";
import { budgetText } from "./Impact";
import { useKept } from "../common/entry/reading";
import type {
  Composed,
  Composition,
  Entry,
  Kind,
  Row,
} from "../common/entry/types";
import { split } from "../common/entry/words";

/** Copies a text of several lines; says whether it worked. */
export function CopyText({ text, label }: { text: string; label: string }) {
  const [result, setResult] = useState("");
  return (
    <span className="library-row-end">
      <span role="status" className="muted">
        {result}
      </span>
      <button
        type="button"
        onClick={() =>
          void Promise.resolve(
            navigator.clipboard?.writeText(text) ?? Promise.reject(),
          )
            .then(() => setResult("已复制"))
            .catch(() => setResult("复制不了，请手动选中"))
        }
      >
        {label}
      </button>
    </span>
  );
}

/** From a landing back to the entries: what its agent reads, piece by piece, in order. */
export function Reads({
  composition,
  entries,
  target,
  when,
  onTarget,
  onOpen,
}: {
  composition: Composition;
  entries: Row[];
  target: string | null;
  when: string;
  onTarget: (target: string) => void;
  onOpen: (kind: Kind, id: string) => void;
}) {
  const title = useTitle();
  const row =
    composition.targets.find((t) => t.target === target) ??
    composition.targets[0];
  if (!row) return <Empty title="这个布局里还没有落点" />;
  return (
    <div className="split">
      <nav className="split-list" aria-label="落点">
        <section>
          <h2>这台电脑上的落点</h2>
          {composition.targets.map((t) => (
            <button
              key={t.target}
              type="button"
              className="row"
              aria-current={t === row ? "true" : undefined}
              onClick={() => onTarget(t.target)}
            >
              {t.error ? (
                <span>{title(t.target)}</span>
              ) : (
                <LandingLabel agent={t.agent} landing={t.target} />
              )}
            </button>
          ))}
        </section>
      </nav>
      <div className="split-detail">
        {row.error ? (
          <Panel title={title(row.target)}>
            <p>这个落点现在算不出内容，所以也不会收到新的改动。</p>
            <details>
              <summary>排查信息</summary>
              <pre>
                {row.error.message} ({row.error.code})
              </pre>
            </details>
          </Panel>
        ) : (
          <Pieces
            key={row.target}
            row={row}
            entries={entries}
            when={when}
            onOpen={onOpen}
          />
        )}
      </div>
    </div>
  );
}

function Pieces({
  row,
  entries,
  when,
  onOpen,
}: {
  row: Composed;
  entries: Row[];
  when: string;
  onOpen: (kind: Kind, id: string) => void;
}) {
  const { sync, openPage } = useShell();
  const texts = useKept(
    `texts ${row.target} ${row.always.join(" ")}`,
    when,
    async () => {
      const found: Entry[] = [];
      for (const id of row.always)
        found.push(await call<Entry>("library.read", { kind: "note", id }));
      return found;
    },
  );
  const titleOf = (kind: Kind, id: string) =>
    oneLine(entries.find((e) => e.kind === kind && e.id === id)?.title ?? id);
  const from = (kind: Kind, id: string) => {
    const source = row.sources.find((s) => s.kind === kind && s.id === id);
    if (!source) return "";
    const set = entries.find((e) => e.kind === "set" && e.id === source.set);
    return source.required_by
      ? `技能 ${titleOf("skill", source.required_by)} 需要它`
      : `来自「${oneLine(set?.title ?? source.set)}」`;
  };
  const open = (kind: Kind, id: string) => (
    <button
      type="button"
      aria-label={`打开「${titleOf(kind, id)}」`}
      onClick={() => onOpen(kind, id)}
    >
      打开这一条
    </button>
  );
  const others: [string, Kind, { id: string; hint?: string }[]][] = [
    [
      "按需：先看到这一行，用到才读全文",
      "note",
      row.on_demand.map((d) => ({
        id: d.id,
        hint: [d.when, d.paths?.length && `只在 ${d.paths.join("、")}`]
          .filter(Boolean)
          .join(" · "),
      })),
    ],
    ["技能", "skill", row.skills],
    ["MCP 连接", "mcp", row.mcp.map((id) => ({ id }))],
  ];
  const behind = !!sync && (sync.applied !== sync.head || !!sync.held.length);
  return (
    <>
      <Panel
        title="每次都会读到的正文"
        aside={<span className="muted">{budgetText(null, row.budget)}</span>}
      >
        {behind && (
          <div className="notice" role="status">
            <p>
              库里有改动还没写进 agent。下面是库里现在的安排，agent
              眼下读到的可能还是旧的。
            </p>
            <button type="button" onClick={() => openPage("sync")}>
              去同步页看
            </button>
          </div>
        )}
        {texts.error !== undefined && (
          <ErrorNotice error={texts.error} retry={texts.reload} />
        )}
        {!texts.data && texts.loading && <p role="status">正在读取…</p>}
        {!row.always.length && <p className="muted">没有常驻的内容。</p>}
        <ol className="library-pieces" aria-label="常驻正文，按顺序">
          {texts.data?.map((entry) => (
            <li key={entry.id}>
              <header>
                <span>
                  <strong>{oneLine(entry.title)}</strong>
                  <small>{from("note", entry.id)}</small>
                </span>
                {open("note", entry.id)}
              </header>
              <MarkdownView text={visible(split(entry.content ?? "").body)} />
            </li>
          ))}
        </ol>
        <p className="muted">
          这里只有 Continuo
          写进去的部分。原生文件里你自己写的内容不在这里，Continuo 也不会动它。
        </p>
      </Panel>
      {others.map(
        ([title, kind, list]) =>
          list.length > 0 && (
            <Panel key={title} title={title}>
              <ul className="rows">
                {list.map(({ id, hint }) => (
                  <li key={id}>
                    <span>
                      <strong>{titleOf(kind, id)}</strong>
                      <small>
                        {[hint && oneLine(hint), from(kind, id)]
                          .filter(Boolean)
                          .join(" · ")}
                      </small>
                    </span>
                    {open(kind, id)}
                  </li>
                ))}
              </ul>
            </Panel>
          ),
      )}
      {row.manual.length > 0 && (
        <Panel title="手动：agent 读不到">
          <p className="muted">
            这些放在组合里只是方便你自己复制，不会写进这个 agent。
          </p>
          <ul className="rows">
            {row.manual.map((id) => (
              <li key={id}>
                <strong>{titleOf("note", id)}</strong>
                {open("note", id)}
              </li>
            ))}
          </ul>
        </Panel>
      )}
    </>
  );
}
