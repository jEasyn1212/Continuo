import { useMemo, useState } from "react";
import {
  Empty,
  ErrorNotice,
  isMove,
  isSameText,
  KeptPackages,
  AgentStops,
  agentText,
  changesOf,
  byWaiting,
  decisions,
  ServiceError,
  RightAgain,
  rightNow,
  SyncAgain,
  type CodeChange,
  declinedText,
  GOES_ON,
  type Declined,
  type LocalOutcome,
  Panel,
  PathText,
  Said,
  useItemName,
  useNames,
  useShell,
  useTitle,
  Versions,
  visible,
  waitsForAgent,
  type Sorted,
  within,
} from "../common";
import { Can, Outcome, Unseen, useChange } from "../common/sync/change";
import {
  duration,
  mayBeRead,
  useEntryName,
  readHeld,
  reasonText,
  time,
  UNAVAILABLE,
  type Conflict,
  type Decision,
  type Held,
  type HeldList,
  type RunReport,
  type SetName,
  type Side,
  type Status,
} from "../common/sync/model";
import { Changes } from "./Changes";
import { CodeChangeCard, StillCode, useOpenedFor } from "./CodeChange";
import { About, LandingName } from "../pages/sync/About";
import { compare } from "../pages/todo/lines";
import { runText } from "../common/sync/runText";

export function Waiting({
  status,
  held,
  error,
  loading,
  reread,
}: {
  status: Status;
  held?: HeldList;
  error: unknown;
  loading: boolean;
  reread: () => void;
}) {
  const nothing =
    !status.summary && !status.conflicts.length && !held?.held.length;
  return (
    <>
      <SummaryPanel status={status} reread={reread} />
      <Conflicts status={status} contents={held?.conflicts} reread={reread} />
      {error ? (
        <ErrorNotice error={error} />
      ) : (
        <>
          <HeldPanel held={held} waits={!!status.held.length} reread={reread} />
          <VersionPanel held={held} />
          <ParkedPanel held={held} />
        </>
      )}
      {nothing && !error && !status.held.length && !loading && (
        <Empty title="没有要你处理的改动">
          <p>有改动需要确认，或者两台电脑改到同一处时，会出现在这里。</p>
        </Empty>
      )}
      {!error && <TurnedDown changes={held?.declined ?? []} reread={reread} />}
    </>
  );
}

/** Not among what waits: it was answered, and can be asked again. */
function TurnedDown({
  changes,
  reread,
}: {
  changes: Declined[];
  reread: () => void;
}) {
  const change = useChange(reread);
  if (!changes.length) return <Outcome of={change} />;
  return (
    <Panel title="还在用旧代码">
      <Can method="sync.unpin" />
      <Outcome of={change} />
      {changes.map((declined) => (
        <TurnedDownCard
          key={declined.items[0].item}
          change={declined}
          busy={change.busy}
          ask={() =>
            void change.change(
              async () =>
                moved(
                  await change.run<{ code_changes?: unknown } | null>(
                    "sync.unpin",
                    { items: declined.items },
                  ),
                ),
              (data) =>
                data?.code_changes
                  ? "回到「等你确认」里了，看过再决定。在那之前还是用旧代码。"
                  : "记下了，还在用旧代码。到「概览」点「立即同步」，它才会回到「等你确认」里。",
            )
          }
        />
      ))}
    </Panel>
  );
}
function TurnedDownCard({
  change,
  busy,
  ask,
}: {
  change: Declined;
  busy: boolean;
  ask: () => void;
}) {
  const card = useOpenedFor(change.items.map((i) => i.item));
  return (
    <article
      ref={card}
      tabIndex={-1}
      className="sync-card"
      aria-label="还在用旧代码的一处"
    >
      <header>
        <strong>{declinedText(change)}</strong>
        <span className="muted">{time(change.at)}</span>
      </header>
      <About change={change} />
      <Can method="sync.unpin" quiet>
        <div className="actions">
          <button type="button" disabled={busy} onClick={ask}>
            重新决定
          </button>
        </div>
      </Can>
    </article>
  );
}

/** One of them got another change, or was decided elsewhere, while this was read. */
const moved = <T,>(outcome: LocalOutcome<T>): LocalOutcome<T> =>
  outcome.status === "failed" &&
  outcome.error instanceof ServiceError &&
  [outcome.error.details.items, outcome.error.details.missing].some(
    Array.isArray,
  )
    ? { status: "stale" }
    : outcome;

/** `target:slot:id` on screen: what it is, and which agent it goes to. */
export function ItemLabel({
  item,
  also = [],
}: {
  item: string;
  /** Other landings it is the same for. */
  also?: string[];
}) {
  const { name, slot, target } = useItemName()(item);
  return (
    <span className="sync-item">
      <strong>{name}</strong>
      <span className="tag">{slot}</span>
      {target &&
        [target, ...also].map((id) => <LandingName key={id} id={id} />)}
    </span>
  );
}

function SummaryPanel({
  status: { summary },
  reread,
}: {
  status: Status;
  reread: () => void;
}) {
  const change = useChange(reread, [summary]);
  if (!summary) return <Outcome of={change} />;
  return (
    <Panel
      title="离线期间积下的改动"
      aside={
        <span className="muted">
          离线 {duration(summary.offline)}，{time(summary.at)} 取回
        </span>
      }
    >
      <p>
        一次来了 {summary.entries.length}{" "}
        项，所以先不自动应用，等你看过。看过之后，下次同步会逐项判断：普通文字自动应用，其他的仍然逐项问你。
      </p>
      <ul className="sync-items">
        {summary.entries.map((entry) => (
          <li key={entry}>
            <ItemLabel item={entry} />
          </li>
        ))}
      </ul>
      <Can method="sync.acknowledge">
        <div className="actions">
          <button
            type="button"
            className="primary"
            disabled={change.busy}
            onClick={() =>
              void change.change(
                () => change.run("sync.acknowledge", { kind: "summary" }),
                "记下了。点「立即同步」会重新判断这些改动。",
              )
            }
          >
            看过了
          </button>
        </div>
      </Can>
      <Outcome of={change} />
    </Panel>
  );
}

type Choice = "local" | "remote";

/** Both sides of every entry that changed on both; nothing is sent until all are chosen. */
function Conflicts({
  status,
  contents,
  reread,
}: {
  status: Status;
  contents?: Conflict[];
  reread: () => void;
}) {
  const change = useChange(reread, status.conflicts);
  const entryName = useEntryName();
  const [chosen, setChosen] = useState<
    Record<string, { side: Choice; seen: string }>
  >({});
  /** Entries shown in full. */
  const [whole, setWhole] = useState<ReadonlySet<string>>(new Set());
  const entries = status.conflicts;
  if (!entries.length) return <Outcome of={change} />;
  const stamp = JSON.stringify(status.source?.stamp ?? null);
  // A choice only counts for exactly what was on screen when it was made.
  const seenOf = (entry: string) =>
    stamp + JSON.stringify(contents?.find((c) => c.entry === entry) ?? null);
  const sideOf = (entry: string) =>
    chosen[entry]?.seen === seenOf(entry) ? chosen[entry].side : undefined;
  const left = entries.filter((entry) => !sideOf(entry)).length;
  const submit = () => {
    const [first, ...rest] = entries;
    const version = contents?.find((c) => c.entry === first)?.version;
    return change.change(
      () =>
        change.run<RunReport>("sync.resolve", {
          entry: first,
          choice: sideOf(first),
          ...(rest.length && {
            others: Object.fromEntries(rest.map((e) => [e, sideOf(e)])),
          }),
          ...(version && { version }),
        }),
      (report) => `按你选的合好了。${runText(report)}`,
    );
  };
  return (
    <Panel
      title="两边都改了"
      aside={<span className="tag warn">{entries.length} 项</span>}
    >
      <p>
        这台电脑和私有仓里都改过同一项。逐项选好留哪一边，再一起提交；没选的那一边仍然留在
        Git 历史里。
      </p>
      {entries.map((entry) => {
        const conflict = contents?.find((c) => c.entry === entry);
        const { name, layer } = entryName(entry);
        return (
          <fieldset key={entry} className="sync-conflict">
            <legend>
              {name} {layer && <span className="tag">{layer}</span>}
            </legend>
            {conflict ? (
              <>
                <div className="sync-sides">
                  {(["local", "remote"] as const).map((side) => (
                    <div key={side} className="inset">
                      <label className="sync-radio">
                        <input
                          type="radio"
                          name={`side-${entry}`}
                          checked={sideOf(entry) === side}
                          disabled={change.busy}
                          onChange={() =>
                            setChosen((old) => ({
                              ...old,
                              [entry]: { side, seen: seenOf(entry) },
                            }))
                          }
                        />
                        {side === "local" ? "留这台电脑的" : "留私有仓的"}
                      </label>
                      <SideView
                        conflict={conflict}
                        side={side}
                        whole={whole.has(entry)}
                      />
                      <Sets
                        conflict={conflict}
                        side={side}
                        stays={(set) => sideOf(`sets/${set}`) === side}
                      />
                    </div>
                  ))}
                </div>
                {conflict.local.files.some((f) =>
                  comparable(
                    f,
                    conflict.remote.files.find((r) => r.path === f.path),
                  ),
                ) && (
                  <div className="sync-line">
                    <span className="muted">
                      {whole.has(entry)
                        ? "不同的行标了颜色。"
                        : "只列出不同的地方，不同的行标了颜色。"}
                    </span>
                    <button
                      type="button"
                      aria-expanded={whole.has(entry)}
                      onClick={() =>
                        setWhole((old) => {
                          const next = new Set(old);
                          if (!next.delete(entry)) next.add(entry);
                          return next;
                        })
                      }
                    >
                      {whole.has(entry) ? "只看不同的地方" : "展开看全文"}
                    </button>
                  </div>
                )}
              </>
            ) : (
              <Unseen>两边各写了什么，</Unseen>
            )}
          </fieldset>
        );
      })}
      {contents ? (
        <Can method="sync.resolve">
          <div className="actions">
            {left > 0 && <span className="muted">还有 {left} 项没选</span>}
            <button
              type="button"
              className="primary"
              disabled={left > 0 || change.busy}
              onClick={() => void submit()}
            >
              按选好的合并
            </button>
          </div>
        </Can>
      ) : (
        <p className="muted">
          看不到内容就不能放心选，所以先不提供选择。在这之前，这几项会停在原来的版本，不会丢。
        </p>
      )}
      <Outcome of={change} />
    </Panel>
  );
}

/** Lines around a difference that tell where it is. */
const AROUND = 2;

type SideFile = Side["files"][number];
const other = (side: Choice): Choice => (side === "local" ? "remote" : "local");
/** Whether both sides have this text, so that only what differs needs to be shown. */
const comparable = (mine: SideFile, theirs?: SideFile) =>
  mine.text !== undefined && theirs?.text !== undefined;

function SideView({
  conflict,
  side,
  whole,
}: {
  conflict: Conflict;
  side: Choice;
  whole: boolean;
}) {
  if (conflict[side].deleted)
    return <p className="warn-text">这一边把它删掉了。</p>;
  const against = conflict[other(side)];
  return conflict[side].files.map((file) => {
    const theirs = against.files.find((f) => f.path === file.path);
    return (
      <div key={file.path} className="sync-file">
        <PathText path={file.path} />
        {!theirs && !against.deleted && (
          <p className="warn-text">只有这一边有这个文件。</p>
        )}
        {file.text !== undefined &&
          (!comparable(file, theirs) ? (
            <pre className="sync-text" tabIndex={0}>
              {visible(file.text)}
            </pre>
          ) : file.text === theirs!.text && !whole ? (
            <p className="muted">这个文件两边一样。</p>
          ) : (
            <Compared
              local={(side === "local" ? file : theirs!).text!}
              remote={(side === "local" ? theirs! : file).text!}
              side={side}
              whole={whole}
            />
          ))}
        {file.unavailable && (
          <p className="warn-text">{UNAVAILABLE[file.unavailable]}</p>
        )}
      </div>
    );
  });
}

/** One side of a text, with the lines the other side does not have marked. */
function Compared({
  local,
  remote,
  side,
  whole,
}: {
  local: string;
  remote: string;
  side: Choice;
  whole: boolean;
}) {
  const blocks = useMemo(() => compare(local, remote), [local, remote]);
  const line = (text: string, key: string) => (
    <span key={key}>{visible(text) || " "}</span>
  );
  return (
    <pre className="sync-text sync-compared" tabIndex={0}>
      {blocks.map((block, index) => {
        if ("local" in block)
          return block[side].length ? (
            block[side].map((text, at) => (
              <mark key={`${index}.${at}`}>{visible(text) || " "}</mark>
            ))
          ) : (
            <span key={index} className="sync-gap">
              {`这里比另一边少 ${block[other(side)].length} 行`}
            </span>
          );
        const { same } = block;
        const head = index ? AROUND : 0;
        const tail = index < blocks.length - 1 ? AROUND : 0;
        const hidden = same.length - head - tail;
        // One line takes no more room than saying that it is left out.
        if (whole || hidden < 2)
          return same.map((text, at) => line(text, `${index}.${at}`));
        return [
          ...same
            .slice(0, head)
            .map((text, at) => line(text, `${index}.${at}`)),
          <span key={index} className="sync-gap">
            {`⋯ ${hidden} 行两边一样`}
          </span>,
          ...same
            .slice(same.length - tail)
            .map((text, at) => line(text, `${index}.-${at}`)),
        ];
      })}
    </pre>
  );
}

const named = (sets: SetName[]) =>
  sets.map(({ title }) => `「${visible(title)}」`).join("、");
/**
 * The sets that use an entry on one side. Where the other side deleted it, what choosing this
 * one does to them, by the rules the confirmation is written with.
 */
function Sets({
  conflict: { entry, keep, ...sides },
  side,
  stays,
}: {
  conflict: Conflict;
  side: Choice;
  /** Whether a set only this side has is kept by another choice on this page. */
  stays: (set: string) => boolean;
}) {
  const nameOf = useNames();
  const { sets } = sides[side];
  // An older service does not tell; sets and layouts are not in a set themselves.
  if (!sets || !/^(notes|skills|mcp)\//.test(entry)) return null;
  const using = sets.length
    ? `现在用在这些组合里：${named(sets)}。`
    : "现在没有组合在用它。";
  if (!keep) return <p className="muted">{using}</p>;
  if (sides[side].deleted) {
    const out = sides[side === "local" ? "remote" : "local"].sets ?? [];
    return (
      <p>
        选这一边：删掉它
        {out.length > 0 && `，并从这些组合里去掉：${named(out)}`}。
      </p>
    );
  }
  const gone = keep.gone.filter((set) => !stays(set.id));
  const none = !keep.back.length && !keep.gone.length && !keep.replaced.length;
  return (
    <>
      <p className="muted">{using}</p>
      <div>
        选这一边：留下它。
        <ul className="bullets">
          {keep.back.length > 0 && <li>放回这些组合：{named(keep.back)}</li>}
          {gone.length > 0 && (
            <li>
              原来还在这些组合里，组合现在没有了，要用就自己加到别的组合：
              {named(gone)}
            </li>
          )}
          {keep.replaced.map((set) => (
            <li key={set.id}>
              组合{named([set])}里已经改用「
              {nameOf(entry.split("/")[0], set.by)}
              」，这一条不放回去
            </li>
          ))}
          {none && <li>没有组合用过它，要用就自己加到组合里</li>}
        </ul>
      </div>
    </>
  );
}

const DECIDED = {
  defer: "先放着。本机继续用原来的版本，它还会留在这里。",
  revoke:
    "不要这次改动了，本机继续用原来的版本。想反悔，到「记录」里点「恢复跟随」。",
};

function HeldPanel({
  held: list,
  waits,
  reread,
}: {
  held?: HeldList;
  /** Something does, whatever for: only the list says. */
  waits: boolean;
  reread: () => void;
}) {
  const change = useChange(reread, list?.held);
  const title = useTitle();
  const itemName = useItemName();
  if (!list)
    return waits ? (
      <Panel title="没有自动写入的改动">
        <p>有改动还没有写进 agent，本机还在用原来的版本。</p>
        <Can method="sync.held">
          <p role="status">正在读取…</p>
        </Can>
      </Panel>
    ) : null;
  const { decide: entries } = byWaiting(list.held, list.code_changes);
  if (!entries.length) return <Outcome of={change} />;

  const decide = (item: Held, decision: Decision) =>
    change.change(
      async (): Promise<LocalOutcome<unknown>> => {
        // Without a version the service cannot tell that it moved, so look again first.
        if (!item.version) {
          try {
            const now = (await readHeld()).held.find(
              (h) => h.item === item.item,
            );
            if (!now || fingerprint(now) !== fingerprint(item))
              return { status: "stale" };
          } catch (error) {
            return { status: "failed", error };
          }
        }
        return change.run("sync.decide", {
          item: item.item,
          decision,
          ...(item.version && { version: item.version }),
        });
      },
      (data) => {
        if (decision !== "accept") return DECIDED[decision];
        const done = data as { applied?: unknown[]; with?: string[] } | null;
        const others = byLanding(done?.with ?? [], itemName).map(
          ([id, names]) => `${title(id)} 的${brief(names)}`,
        );
        return [
          done?.applied?.length ? accepted(item) : "接受了，本机的文件不用改。",
          others.length ? `一起接受的还有：${others.join("；")}。` : "",
        ].join("");
      },
    );

  const waiting = entries.map((h) => h.item);
  const groups = changesOf(list.code_changes, waiting).map((whole) => {
    const change = within(whole, waiting);
    return { change, parked: whole.items.length > change.items.length };
  });
  const grouped = new Set(
    groups.flatMap((g) => g.change.items.map((i) => i.item)),
  );
  const times = decisions(entries, list.code_changes);
  const decideAll = (
    group: CodeChange,
    items: CodeChange["items"],
    decision: Decision,
  ) =>
    change.change(
      async () =>
        moved(
          await change.run<unknown>("sync.decide", {
            items: items.map(({ item, version }) => ({ item, version })),
            decision,
          }),
        ),
      (data) => {
        const done = data as { with?: string[] } | null;
        const left =
          group.items.length - items.length - (done?.with?.length ?? 0);
        const rest =
          left > 0 ? `其余 ${left} 项继续用旧代码，还在等你决定。` : "";
        if (decision === "defer") return DECIDED.defer;
        if (decision === "revoke")
          return `没有换，继续用旧代码。想反悔，在下面的「还在用旧代码」里点「重新决定」。${rest}`;
        return `${rest ? `接受了 ${group.items.length - left} 项` : "都接受了"}，已经换成新代码。agent 里要开新会话才会用上。${rest}`;
      },
    );

  return (
    <Panel
      title="等你确认"
      aside={
        <span className="muted">
          {times < entries.length
            ? `要决定 ${times} 次，共 ${entries.length} 项`
            : `${times} 项`}
        </span>
      }
    >
      <p>
        {mayBeRead(entries)
          ? "你决定之前，Continuo 不写这些改动。可能有 agent 自己就读得到，是不是已经读到，写在那一项的「具体影响」里。"
          : "本机还在用原来的版本。你决定之前，这些改动不会写到 agent 里。"}
      </p>
      <Can method="sync.decide" />
      <Outcome of={change} />
      {groups.map(({ change: group, parked }) => (
        <CodeChangeCard
          key={group.items.map((i) => i.item).join()}
          change={group}
          parked={parked}
          held={list.held}
          busy={change.busy}
          decide={(items, decision) => void decideAll(group, items, decision)}
        />
      ))}
      {entries
        .filter((h) => !grouped.has(h.item))
        .map((item) => (
          <HeldCard
            key={item.item}
            item={item}
            others={
              item.with ??
              entries
                .filter(
                  (h) =>
                    h !== item &&
                    isLayout(item) &&
                    isLayout(h) &&
                    h.key.target === item.key.target,
                )
                .map((h) => h.item)
            }
            busy={change.busy}
            decide={(decision) => void decide(item, decision)}
          />
        ))}
    </Panel>
  );
}
/** The same change that stands still for the same reason, whichever landing it is for. */
const alike = (h: Held, right: boolean) =>
  JSON.stringify([
    [h.key.slot, h.key.id, h.base === null, h.candidate === null, right],
    [isLayout(h), isSameText(h)],
    // The card says one or the other.
    h.unreachable
      ? [h.unreachable.path, h.unreachable.reason]
      : h.reasons.map(reasonText),
    // Its digest is another one for each landing; without the text it is all there is.
    [h.changes ?? h.candidate, h.kept_packages],
  ]);
/**
 * Entries without a decision: one card for a change of code that holds several, and one for each
 * other change, with every landing it stands still for.
 */
function StillCards({ rows, list }: { rows: Sorted<Held>[]; list?: HeldList }) {
  const { code_changes: changes, stopped } = list ?? {};
  const groups = changesOf(
    changes,
    rows.filter((h) => h.tied).map((h) => h.item),
  ).map((whole) =>
    within(
      whole,
      rows.map((h) => h.item),
    ),
  );
  const of = (group: CodeChange) =>
    rows.filter((h) => group.items.some((i) => i.item === h.item));
  const grouped = new Set(groups.flatMap(of));
  const cards = new Map<string, Held[]>();
  for (const h of rows.filter((h) => !grouped.has(h))) {
    const key = alike(h, rightNow(h.item, stopped));
    cards.set(key, [...(cards.get(key) ?? []), h]);
  }
  return (
    <>
      {groups.map((group) => (
        <StillCode
          key={group.items[0].item}
          change={group}
          rows={of(group)}
          stopped={stopped}
        />
      ))}
      {[...cards.values()].map(([item, ...also]) => (
        <HeldCard
          key={item.item}
          item={item}
          also={also}
          right={rightNow(item.item, stopped)}
          others={[]}
          busy
        />
      ))}
    </>
  );
}
/** Nothing to decide: they go on by themselves once the place is right again. */
function ParkedPanel({ held: list }: { held?: HeldList }) {
  const { parked } = byWaiting(list?.held, list?.code_changes);
  if (!parked.length) return null;
  return (
    <Panel
      title="先停着"
      aside={<span className="muted">{parked.length} 项，不用你确认</span>}
    >
      <StillCards rows={parked} list={list} />
    </Panel>
  );
}
/** What waits for the version of its agent: nothing to decide, so no buttons and no count. */
function VersionPanel({ held: list }: { held?: HeldList }) {
  const { version } = byWaiting(list?.held, list?.code_changes);
  const stopped = list?.stopped?.filter(
    (s) => version.length > 0 || s.reason !== "asking",
  );
  if (!version.length && !stopped?.length) return null;
  const right = [
    ...new Set(
      version
        .map((h) => (h.tied ?? h).item)
        .filter((item) => rightNow(item, list?.stopped))
        .map((item) => item.split(":")[0]),
    ),
  ];
  return (
    <Panel
      title="因为版本，先不写"
      aside={
        version.length > 0 && (
          <span className="muted">{version.length} 项，不用你确认</span>
        )
      }
    >
      <AgentStops items={stopped} />
      {right.length > 0 ? (
        <RightAgain targets={right} />
      ) : (
        version.length > 0 && (
          <div className="actions">
            <SyncAgain />
          </div>
        )
      )}
      <StillCards rows={version} list={list} />
    </Panel>
  );
}
const fingerprint = (h: Held) =>
  JSON.stringify([h.base, h.candidate, h.commits, h.class, h.version]);

const isLayout = (h: Held) => h.reasons.some((r) => r.reason === "layout");
/** Its text has to be corrected in the library; there is nothing to accept. */
const isUnreadable = (h: Held) =>
  h.reasons.some((r) => r.reason === "unreadable");
/** Something of the agent's own is where it goes. */
const isOwn = (h: Held) => h.reasons.some((r) => r.reason === "own");
/** It cannot be replaced as it is: the effects say what to do about it first. */
const isStuck = (h: Held) =>
  h.reasons.some((r) => r.reason === "own" && r.stuck);
/** The landing left the layout; the library still has the entry. */
const leaves = (h: Held) => h.candidate === null && isLayout(h);

/** What accepting does to the files here, in one sentence or two. */
function outcome(item: Held): string {
  if (isUnreadable(item))
    return item.base === null
      ? "只有它先停着，还没有写进 agent。其他内容照常。"
      : "只有它先停着。agent 里现有的那份不动，也不会删。";
  const stays = !!item.kept_packages?.length;
  if (isMove(item))
    return [
      isSameText(item) ? "换了位置，内容没变。" : "换了位置，内容也有新版本。",
      "接受后会写到新的目录，",
      stays ? "原来的文件夹留着。" : "原来那里的会移除。",
    ].join("");
  if (item.candidate === null)
    return [
      stays
        ? "这一项不再给这个 agent 用，但接受后文件夹整个留在本机，不会移除。"
        : leaves(item)
          ? "接受后会从这个 agent 里移除。"
          : "接受后会从本机删掉这一项。",
      leaves(item) ? "知识库不受影响。" : "",
    ].join("");
  if (isStuck(item))
    return "先停着，别的照常更新。照「具体影响」里说的处理好，再同步一次。";
  if (isOwn(item)) return "接受后先备份 agent 自己的那份，再换成知识库里的。";
  return item.base === null
    ? "接受后会在本机新增这一项。"
    : onlyOrder(item)
      ? "接受后，同一个文件里的几篇文字换成新的先后，内容不变。"
      : "接受后会换成新版本。";
}
function accepted(item: Held): string {
  const what =
    item.candidate === null
      ? item.kept_packages?.length
        ? "文件夹整个留在本机，没有移除"
        : "已经从本机移除"
      : isMove(item)
        ? "已经写到新的目录"
        : onlyOrder(item)
          ? "几篇文字已经换成新的先后"
          : "新版本已经写到本机";
  return `接受了，${what}。agent 里要开新会话才会用上。`;
}

/** What `with` names, landing by landing. */
function byLanding(
  items: string[],
  itemName: ReturnType<typeof useItemName>,
): [landing: string, names: string[]][] {
  const found = new Map<string, string[]>();
  for (const item of items) {
    const { target = "", name } = itemName(item);
    found.set(target, [...(found.get(target) ?? []), name]);
  }
  return [...found];
}
/** A whole landing may be dozens of entries; each has its own card. */
const brief = (names: string[]) =>
  names.length > 4
    ? `「${names.slice(0, 3).join("」「")}」等 ${names.length} 项`
    : `「${names.join("」「")}」`;

function HeldCard({
  item,
  also = [],
  right,
  others,
  busy,
  decide,
}: {
  item: Held;
  /** The same for other landings, where there is nothing to decide. */
  also?: Held[];
  /** It waited for the version of its agent, which is right by now. */
  right?: boolean;
  /** The other items that accepting this one accepts. */
  others: string[];
  busy: boolean;
  /** Absent where there is nothing to decide. */
  decide?: (decision: Decision) => void;
}) {
  const { openPage } = useShell();
  const all = [item, ...also];
  const card = useOpenedFor(all.map((h) => h.item));
  const unreadable = isUnreadable(item);
  const edited = item.reasons.some((r) => r.reason === "hand_edit");
  const paused = item.class === "pause";
  // Nothing is wrong with the entry, so there is nothing to turn down or to put off either.
  const { unreachable: barred } = item;
  const waits = !!barred || waitsForAgent(item);
  const sharers = all
    .map((h) => h.key.target)
    .filter((target) => target !== barred?.target);
  // Each landing says it for its own files; what is the same is said once.
  const effects = [
    ...new Map(
      all.flatMap((h) => h.effects).map((e) => [JSON.stringify(e), e]),
    ).values(),
  ];
  const title = useTitle();
  const itemName = useItemName();
  const { name } = itemName(item.item);
  // The folder stays, so nothing here may say that it goes.
  const stays = item.candidate === null && !!item.kept_packages?.length;
  const reasons = item.reasons.filter(
    (r) => !(stays && r.reason === "effect" && r.kind === "deletion"),
  );
  return (
    <article ref={card} tabIndex={-1} className="sync-card" aria-label={name}>
      <header>
        <ItemLabel item={item.item} also={also.map((h) => h.key.target)} />
        <span className="muted">
          {time(Math.min(...all.map((h) => h.since)))} 起
        </span>
      </header>
      <p>
        <strong>
          {barred
            ? "先停着，现在不用你决定。"
            : waits
              ? agentText(item, right)
              : outcome(item)}
        </strong>
      </p>
      {!waits && !unreadable && others.length > 0 && (
        <div className="inset">
          <strong>接受这一项，会一起接受另外 {others.length} 项</strong>
          <ul className="sync-items">
            {byLanding(others, itemName).map(([id, names]) => (
              <li key={id} className="sync-item">
                <LandingName id={id} />
                <span>{brief(names)}</span>
              </li>
            ))}
          </ul>
          <p className="muted">
            它们写在同一处，或者属于同一次布局变化，只能一起换。「暂缓」和「不要这次改动」只管这一项。
          </p>
        </div>
      )}
      <KeptPackages items={item.kept_packages} />
      <div>
        <h3>{waits || unreadable ? "为什么停着" : "为什么要你确认"}</h3>
        <ul className="sync-lines">
          {barred ? (
            <li>
              {sharers.length > 0 &&
                `${also.length ? `${sharers.map(title).join("、")} ` : ""}和 ${title(barred.target)} 用同一个位置，一起停着：`}
              <PathText path={barred.path} /> {visible(barred.reason)}。
            </li>
          ) : unreadable ? (
            // The service names the skill and the line.
            item.effects.map((effect, index) => (
              <li key={index}>{visible(effect.detail)}</li>
            ))
          ) : (
            reasons.map((reason, index) => (
              <li key={index}>{reasonText(reason)}</li>
            ))
          )}
        </ul>
        {barred && <p>{GOES_ON}</p>}
        {unreadable && (
          <Versions
            kind={item.key.slot === "skill" ? "skill" : "note"}
            id={item.key.id}
            broken={item.broken}
            kept={item.kept}
          />
        )}
      </div>
      {!barred && !unreadable && effects.length > 0 && (
        <details open={isStuck(item)}>
          <summary>具体影响 {effects.length} 处</summary>
          <ul className="sync-lines">
            {effects.map((effect, index) => (
              <li key={index}>
                <Said text={effect.detail} />
                {(effect.path || effect.entry) && (
                  <div>
                    <PathText path={effect.path ?? effect.entry ?? ""} />
                  </div>
                )}
              </li>
            ))}
          </ul>
        </details>
      )}
      {leaves(item) && item.changes ? (
        <details>
          <summary>{stays ? "看看里面的内容" : "看看要移除的内容"}</summary>
          <Changes changes={item.changes} missing="" />
        </details>
      ) : (
        !isSameText(item) && (
          <Changes
            changes={item.changes}
            missing="从现在的版本到新版本改了哪些字，"
          />
        )
      )}
      {!waits && (
        <Can method="sync.decide" quiet>
          <div className="actions">
            {edited ? (
              <>
                <span className="muted">先处理本机的手工改动，才能接受</span>
                <button type="button" onClick={() => openPage("machine")}>
                  去本机应用
                </button>
              </>
            ) : (
              paused &&
              !unreadable && (
                <span className="muted">
                  现在判断不了安不安全，所以不能接受。等它有新版本再看。
                </span>
              )
            )}
            <button
              type="button"
              className="danger"
              disabled={busy}
              onClick={() => decide?.("revoke")}
            >
              不要这次改动
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => decide?.("defer")}
            >
              暂缓
            </button>
            {unreadable && (
              <button
                type="button"
                className="primary"
                onClick={() => openPage("library")}
              >
                去知识库改
              </button>
            )}
            {!edited && !paused && !isStuck(item) && (
              <button
                type="button"
                className="primary"
                disabled={busy}
                onClick={() => decide?.("accept")}
              >
                接受
              </button>
            )}
          </div>
        </Can>
      )}
    </article>
  );
}

/** The text stays, but it and the others of its file change places: only the layout differs. */
const onlyOrder = ({ reasons, changes }: Held) =>
  reasons.some((r) => r.reason === "order") &&
  !!changes?.every((file) => !file.path.startsWith("notes/"));
