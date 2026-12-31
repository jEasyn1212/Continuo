import { useState } from "react";
import {
  changesOf,
  Empty,
  ErrorNotice,
  Fold,
  Panel,
  StillOld,
  useItemName,
} from "../common";
import { Can, Outcome, useChange } from "../common/sync/change";
import {
  time,
  type ApplyRecord,
  type HeldList,
  type Pin,
  type Status,
} from "../common/sync/model";
import { Changes } from "./Changes";
import { LandingName } from "../pages/sync/About";
import { ItemLabel } from "./Waiting";

export function Records({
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
  return (
    <>
      <Notices status={status} reread={reread} />
      {error ? (
        <ErrorNotice error={error} />
      ) : !held ? (
        <Can method="sync.held">
          <p role="status">正在读取…</p>
        </Can>
      ) : (
        <>
          <Pins
            // Answered for a whole change of code: on the page of what waits.
            pins={held.pins.filter(
              ({ item }) =>
                !changesOf(held.declined, [item]).length &&
                !changesOf(held.code_changes, [item]).length,
            )}
            reread={reread}
          />
          <StillOld changes={held.declined} together />
          <History
            records={held.records}
            unseen={status.notices.map((n) => n.record)}
            loading={loading}
            reread={reread}
          />
        </>
      )}
    </>
  );
}

function Notices({ status, reread }: { status: Status; reread: () => void }) {
  const { notices } = status;
  const change = useChange(reread, notices);
  if (!notices.length) return <Outcome of={change} />;
  return (
    <Panel
      title="自动应用了，你还没看过"
      aside={<span className="muted">{notices.length} 次</span>}
    >
      <ul className="rows">
        {notices.map((notice) => (
          <li key={notice.record}>
            <ItemList items={notice.entries} />
            <span className="muted">{time(notice.at)}</span>
          </li>
        ))}
      </ul>
      <Can method="sync.acknowledge">
        <div className="actions">
          <button
            type="button"
            disabled={change.busy}
            onClick={() =>
              void change.change(
                () => change.run("sync.acknowledge", { kind: "notices" }),
                "记下了。记录还在下面，随时可以撤回。",
              )
            }
          >
            知道了
          </button>
        </div>
      </Can>
      <Outcome of={change} />
    </Panel>
  );
}

/** One row for all entries of the same landings: a change of code reaches many of both at once. */
function ItemList({ items }: { items: string[] }) {
  const itemName = useItemName();
  const landings = new Map<string, string[]>();
  for (const item of items) {
    const { target } = itemName(item);
    const entry = target ? item.slice(target.length + 1) : item;
    landings.set(entry, [
      ...(landings.get(entry) ?? []),
      ...(target ? [target] : []),
    ]);
  }
  const rows = new Map<string, { entries: string[]; targets: string[] }>();
  for (const [entry, targets] of landings) {
    const key = [...targets].sort().join("\0");
    const row = rows.get(key) ?? { entries: [], targets };
    row.entries.push(entry);
    rows.set(key, row);
  }
  return (
    <ul className="sync-items">
      {[...rows.values()].map(({ entries, targets }) => {
        const names = entries.map((entry) => {
          const { name, slot } = itemName(entry);
          return (
            <span key={entry} className="sync-item">
              <strong>{name}</strong>
              <span className="tag">{slot}</span>
            </span>
          );
        });
        const places = targets.map((id) => <LandingName key={id} id={id} />);
        return (
          <li key={entries[0]}>
            {targets.length > 1 ? (
              <Fold
                title={
                  <span className="sync-item">
                    {names}
                    <span>{targets.length} 个落点</span>
                  </span>
                }
              >
                <span className="sync-item">{places}</span>
              </Fold>
            ) : (
              <span className="sync-item">
                {names}
                {places}
              </span>
            )}
          </li>
        );
      })}
    </ul>
  );
}

function Pins({ pins, reread }: { pins: Pin[]; reread: () => void }) {
  const change = useChange(reread, pins);
  if (!pins.length) return <Outcome of={change} />;
  return (
    <Panel
      title="本机保持不变的项"
      aside={<span className="muted">{pins.length} 项</span>}
    >
      <p>
        这些是你撤回过，或者说过不要的。它们停在原来的版本，有新改动会先问你，不会自动应用。
      </p>
      <Can method="sync.unpin" />
      <ul className="rows">
        {pins.map((pin) => (
          <li key={pin.item}>
            <span>
              <ItemLabel item={pin.item} />
              <small>
                {time(pin.at)} {pin.record ? "撤回" : "不要那次改动"}
              </small>
            </span>
            <Can method="sync.unpin" quiet>
              <button
                type="button"
                disabled={change.busy}
                onClick={() =>
                  void change.change(
                    () => change.run("sync.unpin", { item: pin.item }),
                    "恢复跟随了。下次同步会重新判断它要不要应用。",
                  )
                }
              >
                恢复跟随
              </button>
            </Can>
          </li>
        ))}
      </ul>
      <Outcome of={change} />
    </Panel>
  );
}

const KINDS = { auto: "自动应用", confirmed: "你确认后应用", undo: "撤回" };
const kindOf = (r: ApplyRecord) => (r.batch ? "接管" : KINDS[r.kind]);

function History({
  records,
  unseen,
  loading,
  reread,
}: {
  records: ApplyRecord[];
  unseen: string[];
  loading: boolean;
  reread: () => void;
}) {
  const change = useChange(reread, records);
  const [asking, setAsking] = useState<string | null>(null);
  const undo = async (record: string, everywhere: boolean) => {
    const outcome = await change.change(
      () =>
        change.run("sync.undo_apply", {
          record,
          ...(everywhere && { revert_repository: true }),
        }),
      everywhere
        ? "本机退回去了，知识库里也退回了。点「立即同步」推上去之后，别的电脑同步时才会跟着退回。"
        : "本机退回到应用之前的内容了。这几项会保持不变，直到你恢复跟随。",
    );
    if (outcome && outcome.status !== "cancelled") setAsking(null);
  };
  if (!records.length)
    return (
      <>
        <Outcome of={change} />
        {!loading && (
          <Empty title="还没有应用记录">
            <p>同步把改动写进本机的 agent 后，会记在这里，可以撤回。</p>
          </Empty>
        )}
      </>
    );
  return (
    <Panel
      title="最近的应用记录"
      aside={<span className="muted">{records.length} 次</span>}
    >
      <Can method="sync.undo_apply" />
      <Outcome of={change} />
      {records.map((record) => (
        <article
          key={record.id}
          className="sync-card"
          aria-label={`${kindOf(record)} ${time(record.at)}`}
        >
          <header>
            <span>
              <strong>{kindOf(record)}</strong>{" "}
              <span className="muted">{time(record.at)}</span>
            </span>
            {record.kind !== "undo" &&
              (record.undo ? (
                <span className="tag">已撤回</span>
              ) : (
                unseen.includes(record.id) && (
                  <span className="tag warn">还没看过</span>
                )
              ))}
          </header>
          <ItemList items={record.entries} />
          <details>
            <summary>改了什么</summary>
            <Changes changes={record.changes} missing="当时改了哪些字，" />
          </details>
          {record.batch && !record.undo && (
            <p className="muted">
              接管写的只能整批退回，在本机应用页的「接管」里。
            </p>
          )}
          {record.expired && !record.undo && !record.batch && (
            <p className="muted">
              这次应用包含加密条目，满 30 天后不能再撤回。
            </p>
          )}
          {record.kind !== "undo" &&
            !record.undo &&
            !record.batch &&
            !record.expired && (
              <Can method="sync.undo_apply" quiet>
                {asking === record.id ? (
                  <div className="inset" role="group" aria-label="撤回这次应用">
                    <p>
                      <strong>只撤回本机</strong>
                      ：这台电脑退回到应用之前，知识库和别的电脑不变。
                    </p>
                    <p>
                      <strong>连仓库一起退回</strong>
                      ：知识库也退回去，推送后别的电脑同步时也会跟着退回。
                    </p>
                    <p>
                      之后又改过的内容不会被冲掉。撤回只改文件：agent
                      在这期间按新内容已经做过的事，撤不回来。
                    </p>
                    <div className="actions">
                      <button type="button" onClick={() => setAsking(null)}>
                        取消
                      </button>
                      <button
                        type="button"
                        className="danger"
                        disabled={change.busy}
                        onClick={() => void undo(record.id, true)}
                      >
                        连仓库一起退回
                      </button>
                      <button
                        type="button"
                        className="primary"
                        disabled={change.busy}
                        onClick={() => void undo(record.id, false)}
                      >
                        只撤回本机
                      </button>
                    </div>
                  </div>
                ) : (
                  <div className="actions">
                    <button
                      type="button"
                      disabled={change.busy}
                      onClick={() => setAsking(record.id)}
                    >
                      撤回…
                    </button>
                  </div>
                )}
              </Can>
            )}
        </article>
      ))}
    </Panel>
  );
}
