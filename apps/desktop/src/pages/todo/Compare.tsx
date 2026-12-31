import { useState } from "react";
import { oneLine, useNames, visible } from "../../common";
import { Button, Choice, PathText, TextButton } from "../../design";
import { compare } from "./lines";
import {
  UNAVAILABLE,
  useEntryName,
  type Conflict,
  type RunReport,
  type SetName,
  type Side,
  type Status,
} from "../../common/sync/model";
import { runText } from "../../common/sync/runText";
import { Actions, Body, type Item, useDesk } from "./desk";

type Picked = "local" | "remote";
const named = (sets: SetName[]) =>
  sets.map((s) => `「${oneLine(s.title)}」`).join("、");

function References({
  conflict,
  side,
  of,
}: {
  conflict: Conflict;
  side: Picked;
  of: (id: string) => Picked | undefined;
}) {
  const name = useNames();
  const { entry, keep } = conflict,
    { sets, deleted } = conflict[side];
  if (!sets || !/^(notes|skills|mcp)\//.test(entry)) return null;
  const other = conflict[side === "local" ? "remote" : "local"].sets ?? [];
  if (deleted)
    return <p>删掉它{other.length > 0 && `，也从 ${named(other)} 去掉`}。</p>;
  const gone = keep?.gone.filter((s) => of(`sets/${s.id}`) !== side) ?? [];
  return (
    <div className="small">
      <p>{sets.length ? `用在 ${named(sets)}` : "还没有分组在用"}</p>
      {!!keep?.back.length && <p>会放回 {named(keep.back)}。</p>}
      {!!gone.length && <p>{named(gone)} 也删了，放不回去。</p>}
      {keep?.replaced.map((s) => (
        <p key={s.id}>
          {oneLine(s.title)} 里已经换成 {name(entry.split("/")[0], s.by)}
          ，不再放回。
        </p>
      ))}
      {keep &&
        !keep.back.length &&
        !keep.gone.length &&
        !keep.replaced.length && <p>只留在库里。</p>}
    </div>
  );
}
type File = Side["files"][number];
function Lines({
  mine,
  other,
  side,
  full,
}: {
  mine?: File;
  other?: File;
  side: Picked;
  full: boolean;
}) {
  if (!mine) return <p>这一边没有这个文件</p>;
  if (mine.text === undefined)
    return (
      <p>
        {mine.unavailable ? UNAVAILABLE[mine.unavailable] : "读不到文件内容"}
      </p>
    );
  // 只给了开头一段的，不能让人以为看全了。
  const part = mine.unavailable && <p>{UNAVAILABLE[mine.unavailable]}</p>;
  if (other?.text === undefined)
    return (
      <>
        <p className="diffs">{visible(mine.text) || "空文件"}</p>
        {part}
      </>
    );
  const blocks =
    side === "local"
      ? compare(mine.text, other.text)
      : compare(other.text, mine.text);
  return (
    <>
      {blocks.map((b, i) => {
        if (!("same" in b))
          return (
            <div key={i}>
              {Array.from(
                { length: Math.max(b.local.length, b.remote.length) },
                (_, j) => (
                  <p className="diffs" key={j}>
                    {visible(b[side][j] ?? "")}
                  </p>
                ),
              )}
            </div>
          );
        const head = i ? 2 : 0,
          tail = i < blocks.length - 1 ? 2 : 0,
          n = b.same.length - head - tail;
        const show =
          full || n < 2
            ? b.same
            : [
                ...b.same.slice(0, head),
                `⋯ ${n} 行两边一样`,
                ...b.same.slice(head + n),
              ];
        return <p key={i}>{visible(show.join("\n"))}</p>;
      })}
      {part}
    </>
  );
}
export function Compare({
  item: { entries, contents },
}: {
  item: Item<"conflict">;
}) {
  const { busy, sync, change, refresh } = useDesk();
  const name = useEntryName();
  const [picked, pick] = useState<
    Record<string, { seen: string; side: Picked }>
  >({});
  const [full, toggle] = useState<Record<string, boolean>>({});
  const find = (entry: string) => contents?.find((c) => c.entry === entry);
  const seen = (entry: string) =>
    JSON.stringify([(sync as Status)?.source?.stamp, find(entry)]);
  const of = (entry: string) =>
    picked[entry]?.seen === seen(entry) ? picked[entry].side : undefined;
  const left = entries.filter((e) => !of(e)).length;
  const submit = () => {
    const [entry, ...rest] = entries;
    const version = find(entry)?.version;
    return change.change(
      () =>
        change.run<RunReport>("sync.resolve", {
          entry,
          choice: of(entry),
          ...(rest.length && {
            others: Object.fromEntries(rest.map((e) => [e, of(e)])),
          }),
          ...(version && { version }),
        }),
      (report) => `按你选的合好了。${runText(report)}`,
    );
  };
  return (
    <>
      <Body wide>
        <p>选好留哪一份，再一起提交。没选的还在 Git 历史里。</p>
        {entries.map((e) => {
          const conflict = find(e);
          if (!conflict)
            return (
              <section className="block" key={e}>
                <p>{name(e).name} 两边的内容没读到，先不选。</p>
                <Button onClick={refresh}>再读一次</Button>
              </section>
            );
          const { local, remote } = conflict;
          const paths = [
            ...new Set([...local.files, ...remote.files].map((f) => f.path)),
          ];
          const comparable = local.files.some(
            (f) =>
              f.text !== undefined &&
              remote.files.some(
                (r) => r.path === f.path && r.text !== undefined,
              ),
          );
          return (
            <section className="block" key={e}>
              <div className="line">
                <h2 className="grow">{name(e).name}</h2>
                {comparable && (
                  <TextButton
                    aria-expanded={!!full[e]}
                    onClick={() => toggle({ ...full, [e]: !full[e] })}
                  >
                    {full[e] ? "只看不同的地方" : "展开看全文"}
                  </TextButton>
                )}
              </div>
              <div className="both">
                {(["local", "remote"] as const).map((side) => {
                  const mine = conflict[side],
                    other = side === "local" ? remote : local;
                  return (
                    <div key={side}>
                      <Choice
                        title={
                          side === "local" ? "留这台电脑的" : "留私有仓库的"
                        }
                        name={e}
                        checked={of(e) === side}
                        disabled={busy}
                        onChange={() =>
                          pick({ ...picked, [e]: { side, seen: seen(e) } })
                        }
                      />
                      <div className={of(e) && of(e) !== side ? "off" : ""}>
                        {mine.deleted ? (
                          <p>这一边删掉了</p>
                        ) : (
                          paths.map((path) => (
                            <section key={path}>
                              <PathText path={path} />
                              <Lines
                                mine={mine.files.find((f) => f.path === path)}
                                other={other.files.find((f) => f.path === path)}
                                side={side}
                                full={full[e]}
                              />
                            </section>
                          ))
                        )}
                        <References conflict={conflict} side={side} of={of} />
                      </div>
                    </div>
                  );
                })}
              </div>
            </section>
          );
        })}
      </Body>
      <Actions
        method="sync.resolve"
        note={left ? `还有 ${left} 项没选` : "选好了，同步会接着走"}
      >
        <Button kind="pri" disabled={busy || !!left} onClick={submit}>
          {entries.length > 1 ? "按选好的合并" : "就用这一份"}
        </Button>
      </Actions>
    </>
  );
}
