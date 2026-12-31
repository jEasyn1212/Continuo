import { useRef, useState } from "react";
import { ErrorNotice, oneLine, useShell } from "../../common";
import {
  givenCells,
  groupsOf,
  useConfigs,
  useLibrary,
  useRefresh,
  useTexts,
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
import { useEditable } from "../../library/EntryView";
import { to, useGo, useRoute } from "../../shell/route";
import { Locked, marksOf, placedOf, type After } from "../entry";
import { NewPrompt } from "./New";
import { Prompt } from "./Prompt";
import "./prompts.css";

export const ready = true;

/** 新建时的地址。英文名里不会有加号，和哪一条都不重名。 */
const NEW = "+new";
/** 上次看的那一条：换到别的页再回来，还是它。 */
let last: string | undefined;

/** 用到再读的，什么时候读；每次都读的是空的。 */
function later(row: Item): string {
  const { use, when } = placedOf(null, row);
  return use === "on_demand" ? when || "用到再读" : "";
}

export function Page() {
  const { path } = useRoute();
  const go = useGo();
  const tell = useToast();
  const { openEntry } = useShell();
  const { grid, outline } = useConfigs();
  const { refresh, busy } = useRefresh();
  const { notes, ready, error, reload } = useLibrary();
  /** 知道怎么分组了，列表才画，免得画了又换先后。 */
  const grouped = outline !== undefined;
  const editable = useEditable();
  const [query, setQuery] = useState("");
  /** 刚新建、改名、加密的那一条，打开时先说到哪一步了。 */
  const [done, setDone] = useState<{ id: string; after: After } | null>(null);
  /** 刚删掉的。列表重读以前还有它，先不显示。 */
  const [removed, setRemoved] = useState<string | null>(null);

  const all = notes.filter((n) => n.id !== removed);
  const words = query.trim().toLowerCase();
  const texts = useTexts(all, !!words);
  const hit = all.filter(
    (row) =>
      !words ||
      [
        row.encrypted ? "" : row.title,
        row.id,
        row.description ?? "",
        later(row),
        texts.textOf(row),
      ].some((text) => text.toLowerCase().includes(words)),
  );
  const sorted = (rows: Item[]) => {
    const order = [...rows].sort(
      (a, b) =>
        Number(!!later(a)) - Number(!!later(b)) ||
        a.title.localeCompare(b.title, "zh"),
    );
    return !grouped ? [] : groupsOf(outline, order);
  };

  const [said] = path;
  const has = (id?: string) => all.some((n) => n.id === id);
  const id =
    said ?? (has(last) ? last : sorted(all).flatMap((g) => g.rows)[0]?.id);
  if (id && id !== NEW) last = id;
  // 开着的时候别处把它删了，写到一半的还在。
  const kept = useRef<Item>(undefined);
  const found = notes.find((n) => n.id === id);
  if (found) kept.current = found;
  const row = found ?? (kept.current?.id === id ? kept.current : undefined);
  const first = done && done.id === id ? done.after : null;

  function show(next: string, after: After) {
    setDone({ id: next, after });
    setRemoved(null);
    void go(to("prompts", next), { replace: true, asked: true });
  }
  const bring = () => openEntry("import_more");
  const make = () => void go(to("prompts", NEW));

  const list =
    !ready || !grouped ? (
      !error && <Bones rows={16} label="正在读提示词" />
    ) : (
      <>
        {sorted(hit).map(({ id: group, title, rows }) => {
          const from = rows.findIndex((r) => later(r));
          return (
            <Group key={group} title={title} count={rows.length}>
              <ul>
                {rows.map((r, index) => (
                  <li key={r.id}>
                    <a
                      className={`row prompt-row ${index === from && index ? "first-later" : ""}`}
                      data-row
                      href={to("prompts", r.id)}
                      aria-current={r.id === id ? "true" : undefined}
                    >
                      {r.encrypted ? (
                        <span className="line grow">
                          <span className="mono clip">{r.id}</span>
                          <Icon name="lock" />
                          <span className="vh">加密过</span>
                        </span>
                      ) : (
                        <span className="fit">
                          <span className="t clip">{oneLine(r.title)}</span>
                          {later(r) && (
                            <span className="hint">{oneLine(later(r))}</span>
                          )}
                        </span>
                      )}
                      {grid && givenCells(grid, r).size > 0 && (
                        <Reach agents={grid.agents} given={marksOf(grid, r)} />
                      )}
                    </a>
                  </li>
                ))}
              </ul>
            </Group>
          );
        })}
        {words && !hit.length && (
          <p className="sub none-hit" role="status">
            {texts.ready ? `没有找到「${query.trim()}」。` : "正在找正文…"}
          </p>
        )}
      </>
    );

  const detail =
    id === NEW ? (
      editable ? (
        <NewPrompt
          onDone={show}
          onStop={() => void go(to("prompts"), { replace: true })}
        />
      ) : (
        <Empty title="这里不能新建">{READ_ONLY}</Empty>
      )
    ) : !ready || (!id && !grouped) ? (
      error ? (
        <div className="body scroll pad">
          <Reused>
            <ErrorNotice error={error} retry={reload} />
          </Reused>
        </div>
      ) : (
        <div className="body pad">
          <Bones rows={6} cols />
        </div>
      )
    ) : !all.length && !row ? (
      <Empty
        title="还没有提示词"
        actions={
          <>
            <Button kind="pri" onClick={bring}>
              从这台电脑收进来
            </Button>
            {editable && <Button onClick={make}>自己写一条</Button>}
          </>
        }
      >
        提示词是你写给 agent 的规矩和资料。写一次，给哪几个 agent 用都行。
      </Empty>
    ) : !row ? (
      first || busy ? (
        <div className="body pad">
          <Bones rows={6} cols />
        </div>
      ) : (
        <Empty title="没有这一条提示词">
          {id} 可能在别处删掉或改名了。在左边选一条接着看。
        </Empty>
      )
    ) : row.encrypted ? (
      <Locked
        key={row.id}
        row={row}
        editable={editable}
        after={first}
        say={(after) => setDone({ id: row.id, after })}
      />
    ) : (
      <Prompt
        key={row.id}
        row={row}
        editable={editable}
        first={first}
        onRenamed={(after, next) => show(next, after)}
        onEncrypted={(after) => setDone({ id: row.id, after })}
        onRemoved={(what) => {
          tell(what);
          setRemoved(row.id);
          kept.current = undefined;
          void go(to("prompts"), { replace: true, asked: true });
        }}
      />
    );

  return (
    <Split
      label="提示词"
      detailLabel="正文"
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
                    aria-label="新建提示词"
                    title="新建"
                    onClick={make}
                  />
                )}
                <More
                  items={[
                    { text: "从这台电脑收进来…", onSelect: bring },
                    { text: "重新读一遍", onSelect: refresh },
                  ]}
                />
              </>
            }
          >
            提示词
          </Title>
          <Search value={query} onChange={setQuery} label="找标题或正文" />
          {ready && error !== undefined && (
            <p className="sub small" role="status">
              没读到最新的，下面是上次读到的。
            </p>
          )}
        </>
      }
      list={list}
      detail={detail}
    />
  );
}

export const READ_ONLY =
  "网页没开保存的权限，这里只能看。重启 Continuo Web 并加上 --allow-writes --allow-admin 就能改。";
