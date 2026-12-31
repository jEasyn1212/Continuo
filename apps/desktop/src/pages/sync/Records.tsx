import { useState } from "react";
import {
  changesOf,
  declinedText,
  ErrorNotice,
  ServiceError,
  useAgents,
  useItemName,
  visible,
  type Declined,
  type LocalOutcome,
} from "../../common";
import { useConfigName, useConfigs, useHeld, useRefresh } from "../../data";
import {
  Bones,
  Button,
  clockText,
  dayText,
  Diff,
  Empty,
  Icon,
  PathText,
  Reach,
  ReachHead,
  Reused,
  Segmented,
  Table,
  TextButton,
} from "../../design";
import { to } from "../../shell/route";
import { Can, Outcome, useChange, type Change } from "../../common/sync/change";
import {
  CHANGES,
  UNAVAILABLE,
  type ApplyRecord,
  type Status,
  type Pin,
} from "../../common/sync/model";
import { About } from "./About";

const kinds = { auto: "自动", confirmed: "你同意的", undo: "撤回" };

/** 同步记录里的条目 `target:slot:id` 或 `slot:id` 对应库里哪一类路径。 */
function parseEntry(entry: string): { slot: string; id: string } {
  const parts = entry.split(":");
  const slots = ["always", "on_demand", "skill", "mcp"];
  const at = slots.includes(parts[0]) && parts.length < 3 ? 0 : 1;
  return { slot: parts[at] ?? "", id: parts.slice(at + 1).join(":") };
}
function entryMatchesPath(entry: string, path: string): boolean {
  const { slot, id } = parseEntry(entry);
  if (!id) return false;
  if (slot === "skill")
    return (
      path.startsWith(`skills/${id}/`) ||
      path.startsWith(`vendor/${id}/`) ||
      path === `skills.d/${id}.toml`
    );
  if (slot === "mcp")
    return path === `mcp/${id}.toml` || path === `mcp/${id}.toml.age`;
  if (slot === "always" || slot === "on_demand")
    return path === `notes/${id}.md` || path === `notes/${id}.md.age`;
  return false;
}
type Row = {
  id: string;
  at: number;
  entries: string[];
  record?: ApplyRecord;
  pins: Pin[];
  groups: Declined[];
};

function days(rows: Row[]) {
  const result = new Map<string, Row[]>();
  for (const row of rows) {
    const day = dayText(row.at);
    const batch = result.get(day) ?? [];
    batch.push(row);
    result.set(day, batch);
  }
  return [...result];
}

export function Records({ status }: { status: Status | null }) {
  const { refresh } = useRefresh();
  const held = useHeld();
  const { data, error, loading } = held;
  const { agents } = useAgents();
  const change = useChange(refresh, [
    status?.notices,
    data?.records,
    data?.pins,
  ]);
  const [only, setOnly] = useState("all");
  const [open, setOpen] = useState<string | null>(null);
  const notices = status?.notices ?? [];
  const fresh = new Set(notices.map((n) => n.record));
  const records = data?.records ?? [];
  const groups = data?.declined ?? [];
  // 只撤回过的和说过不要的也要有入口，哪怕原记录已不在最近的列表里。
  const rows: Row[] = records.map((record) => ({
    ...record,
    record,
    pins: [],
    groups: [],
  }));
  for (const n of notices)
    if (!rows.some((r) => r.id === n.record))
      rows.push({
        at: n.at,
        entries: n.entries,
        id: n.record,
        pins: [],
        groups: [],
      });
  const find = (record: string | null) =>
    record
      ? (rows.find((r) => r.id === record) ??
        rows.find((r) => r.record?.undo === record))
      : undefined;
  for (const group of groups) {
    const row = find(group.record);
    if (row) row.groups.push(group);
    else
      rows.push({
        id: "code-" + group.items[0].item,
        at: group.at,
        entries: group.items.map((i) => i.item),
        groups: [group],
        pins: [],
      });
  }
  for (const pin of data?.pins ?? []) {
    if (
      changesOf(groups, [pin.item]).length ||
      changesOf(data?.code_changes, [pin.item]).length
    )
      continue;
    const row = find(pin.record);
    if (row) row.pins.push(pin);
    else
      rows.push({
        id: "pin-" + pin.item,
        at: pin.at,
        entries: [pin.item],
        pins: [pin],
        groups: [],
      });
  }
  const filtered =
    only === "fresh" && status ? rows.filter((r) => fresh.has(r.id)) : rows;
  return (
    <section>
      <div className="line record-heading">
        <h2 className="h">写进 agent 的改动</h2>
        {status && (
          <Segmented
            label="看哪些"
            value={only}
            options={[
              { id: "all", text: "全部" },
              { id: "fresh", text: "没看过", count: fresh.size || undefined },
            ]}
            onChange={setOnly}
          />
        )}
        {!!fresh.size && (
          <Can method="sync.acknowledge">
            <TextButton
              className="sub"
              disabled={change.busy}
              onClick={() =>
                void change.change(
                  () => change.run("sync.acknowledge", { kind: "notices" }),
                  "都标成看过了，记录还在这里。",
                )
              }
            >
              都看过了
            </TextButton>
          </Can>
        )}
      </div>
      {change.result && (
        <Reused>
          <Outcome of={change} />
        </Reused>
      )}
      {!!error && (
        <Reused>
          <p>记录读不出来，不影响同步本身。{data && "下面是上次读到的。"}</p>
          <ErrorNotice error={error} retry={held.reload} />
        </Reused>
      )}
      {!data && !error && (
        <Can method="sync.held">
          <Bones rows={8} cols />
        </Can>
      )}
      {data && <Can method="sync.undo_apply" />}
      {data && !filtered.length && !error && !loading && (
        <Empty
          title={only === "fresh" && status ? "都看过了" : "还没有同步记录"}
        >
          改动写进 agent 以后，会记在这里。
        </Empty>
      )}
      {!!filtered.length && (data || !!error || !loading) && (
        <Table
          className="records"
          head={
            <>
              <span>时间</span>
              <span>怎么写进的</span>
              <span>改了什么</span>
              <ReachHead agents={agents} />
              <span />
            </>
          }
        >
          {days(filtered).map(([day, list]) => (
            <div key={day}>
              <h3 className="group">
                {day}
                <span className="n">{list.length}</span>
              </h3>
              {list.map((row) => (
                <RecordRow
                  key={row.id}
                  row={row}
                  fresh={fresh.has(row.id)}
                  stale={!!error || loading}
                  change={change}
                  open={row.id === open}
                  toggle={() => setOpen(row.id === open ? null : row.id)}
                />
              ))}
            </div>
          ))}
        </Table>
      )}
    </section>
  );
}

function RecordRow({
  row,
  fresh,
  stale,
  change,
  open,
  toggle,
}: {
  row: Row;
  fresh: boolean;
  stale: boolean;
  change: Change;
  open: boolean;
  toggle: () => void;
}) {
  const { id, entries, record, pins, groups } = row;
  const { agents } = useAgents();
  const { configs } = useConfigs();
  const title = useConfigName();
  const name = useItemName();
  const changedPaths = [
    ...(record?.changes?.map((c) => c.path) ?? []),
    ...groups.flatMap((g) => g.files.paths),
  ];
  const matched = changedPaths.length
    ? entries.filter((e) => changedPaths.some((p) => entryMatchesPath(e, p)))
    : [];
  const primaryEntries = matched.length ? matched : entries;
  const followedEntries = matched.length
    ? entries.filter((e) => !matched.includes(e))
    : [];
  const orderedEntries = [...primaryEntries, ...followedEntries];
  const items = orderedEntries.map(name);
  const primaryItems = primaryEntries.map(name);
  const followedItems = followedEntries.map(name);
  const targets = new Set(items.map((i) => i.target).filter(Boolean));
  const given = agents.flatMap((agent) => {
    const matches = configs.filter(
      (c) => c.agent === agent && targets.has(c.id),
    );
    return matches.length
      ? [{ agent, uses: matches.map((c) => c.use).filter(Boolean) }]
      : [];
  });
  const primaryNames = [...new Set(primaryItems.map((i) => i.name))];
  const followedNames = [...new Set(followedItems.map((i) => i.name))];
  const followSuffix = followedNames.length
    ? `（另有 ${followedNames.length} ${followedEntries.every((e) => parseEntry(e).slot === "mcp") ? "条连接" : "条"}一起换）`
    : "";
  const names = record?.batch
    ? targets.size
      ? `交接了 ${targets.size} 份配置`
      : "整批交接"
    : primaryNames.length
      ? primaryNames.join("、") + followSuffix
      : "这次改动没有条目明细";
  const kind = record?.batch
    ? "交接"
    : record
      ? kinds[record.kind]
      : fresh
        ? "自动"
        : "还用旧的";
  const undone = record?.kind !== "undo" && !!record?.undo;
  const follow = !!(pins.length || groups.length);
  const busy = stale || change.busy;
  const groupDetails = (list: typeof items) => {
    const map = new Map<string, Set<string>>();
    for (const item of list) {
      const label = [item.name, item.slot].filter(Boolean).join(" · ");
      const set = map.get(label) ?? new Set();
      if (item.target) set.add(title(item.target));
      map.set(label, set);
    }
    return [...map];
  };
  const primaryDetails = groupDetails(primaryItems);
  const followedDetails = groupDetails(followedItems);
  return (
    <div>
      <button
        type="button"
        className="tr"
        data-row
        aria-expanded={open}
        onClick={toggle}
      >
        <span className="num mid">{clockText(row.at)}</span>
        <span className={kind === "自动" ? "sub" : "mid"}>{kind}</span>
        <span
          className={"clip " + (undone ? "undone" : fresh ? "strong" : "")}
          title={names}
        >
          {names}
          {fresh && <span className="vh">还没看过</span>}
        </span>
        {given.length ? (
          <Reach agents={agents} given={given} />
        ) : (
          <span title="不在当前这套配置里">—</span>
        )}
        <span className="sub r">
          {undone ? "撤回过" : <Icon name={open ? "down" : "right"} />}
        </span>
      </button>
      {open && (
        <div className="record-detail block">
          {primaryDetails.map(([label, places]) => (
            <p key={label}>
              {label} <span className="mid">{[...places].join("、")}</span>
            </p>
          ))}
          {followedDetails.length > 0 && (
            <div className="tight">
              <p className="sub small">
                另有 {followedNames.length}{" "}
                {followedEntries.every((e) => parseEntry(e).slot === "mcp")
                  ? "条连接"
                  : "条"}
                也从库里取代码，一起换了：
              </p>
              {followedDetails.map(([label, places]) => (
                <p key={label} className="mid">
                  {label} <span className="sub">{[...places].join("、")}</span>
                </p>
              ))}
            </div>
          )}
          {record && !record.changes?.length && (
            <p className="sub">当时改了哪些字，这里看不到。</p>
          )}
          {!record && fresh && (
            <p className="sub">没有读到对应的记录，暂时看不到改动。</p>
          )}
          {record?.changes?.map((file, i) => (
            <div key={i} className="block">
              <p>
                {CHANGES[file.change]} <PathText path={file.path} />
              </p>
              {file.diff && (
                <Diff
                  code={!file.path.startsWith("notes/")}
                  diff={visible(file.diff)}
                />
              )}
              {file.unavailable ? (
                <p>{UNAVAILABLE[file.unavailable]}</p>
              ) : (
                !file.diff && <p className="sub">这个文件的内容这里不显示。</p>
              )}
            </div>
          ))}
          {record?.batch && !undone && (
            <p>
              交接写的配置只能一起还原。
              <a className="link" href={to("settings", "handover")}>
                去交接和还原
              </a>
            </p>
          )}
          {record?.expired && !undone && !record.batch && (
            <p>这次写进了加密条目，满 30 天后不能再撤回。</p>
          )}
          {record &&
            record.kind !== "undo" &&
            !undone &&
            !record.batch &&
            !record.expired && (
              <Can method="sync.undo_apply" quiet>
                <Undo id={id} change={change} busy={busy} />
              </Can>
            )}
          {follow && <Can method="sync.unpin" />}
          {pins.map((pin) => (
            <div className="line" key={pin.item}>
              <p className="grow">
                {name(pin.item).name} ·{" "}
                {title(name(pin.item).target ?? pin.item)}{" "}
                还在用旧的，有改动会先问你。
              </p>
              <Can method="sync.unpin" quiet>
                <Button
                  disabled={busy}
                  onClick={() =>
                    void change.change(
                      () => change.run("sync.unpin", { item: pin.item }),
                      "重新跟着更新了。下次同步会再判断要不要写进 agent。",
                    )
                  }
                >
                  重新跟着更新
                </Button>
              </Can>
            </div>
          ))}
          {groups.map((group) => (
            <Reused key={group.items[0].item}>
              <p>
                {declinedText(group)}。
                {group.items.length > 1 && "这几项要一起重新决定。"}
              </p>
              <About change={group} />
              <Can method="sync.unpin" quiet>
                <Button
                  disabled={busy}
                  onClick={() =>
                    void change.change(
                      async () =>
                        moved(
                          await change.run<{ code_changes?: unknown } | null>(
                            "sync.unpin",
                            { items: group.items },
                          ),
                        ),
                      (done) =>
                        done?.code_changes
                          ? "回到待处理了。你决定之前还用旧代码。"
                          : "还在用旧代码。点「立即同步」，它才会回到待处理。",
                    )
                  }
                >
                  重新决定
                </Button>
              </Can>
            </Reused>
          ))}
        </div>
      )}
    </div>
  );
}

function Undo({
  id,
  change,
  busy,
}: {
  id: string;
  change: Change;
  busy: boolean;
}) {
  const [scope, select] = useState("here");
  const everywhere = scope === "all";
  async function undo() {
    await change.change(
      () =>
        change.run("sync.undo_apply", {
          record: id,
          ...(everywhere && { revert_repository: true }),
        }),
      everywhere
        ? "这台电脑和库都撤回了。点「立即同步」推上去后，别的电脑同步时才会跟着撤回。"
        : "这台电脑已撤回。这几项先不跟着更新，可以在记录里重新开启。",
    );
  }
  return (
    <div className="tight">
      <div className="line apart">
        <Segmented
          label="撤回到哪"
          value={scope}
          disabled={busy}
          onChange={select}
          options={[
            { id: "here", text: "只撤回这台电脑" },
            { id: "all", text: "仓库也撤回" },
          ]}
        />
        <span className="sub grow">
          {everywhere
            ? "推上去以后，别的电脑同步时也会跟着撤回。"
            : "库和别的电脑不变。这几项有新改动会先问你。"}
        </span>
        <Button
          icon={everywhere ? "finger" : "undo"}
          disabled={busy}
          onClick={() => void undo()}
        >
          撤回…
        </Button>
      </div>
      <p className="sub">
        之后又改过的内容不会被覆盖。撤回只改文件，agent 已经做过的事撤不回来。
      </p>
    </div>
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
