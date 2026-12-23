import { useState } from "react";
import { call, ErrorNotice, Panel } from "../common";
import { Receipt, useActing, type Done } from "./acting";
import { LandingLabel, useTitle } from "./Impact";
import { Proposal } from "./Proposal";
import { useKept } from "./reading";
import type { Composition, Entry, Kind, Row, Use, Written } from "./types";
import { oneLine } from "./visible";
import { including, setFile, USES, without, type SetFields } from "./words";

/** How each landing of this machine gets one entry. */
export function readers(composition: Composition, kind: Kind, id: string) {
  return composition.targets.flatMap((row) => {
    if (row.error) return [];
    const source = row.sources.find((s) => s.kind === kind && s.id === id);
    if (!source) return [];
    const use: Use =
      kind !== "note"
        ? kind
        : row.always.includes(id)
          ? "always"
          : row.manual.includes(id)
            ? "manual"
            : "on_demand";
    return [{ target: row.target, agent: row.agent, use }];
  });
}

/** Where an entry is used: sets, which can be changed here, and the landings they lead to. */
export function Uses({
  row,
  sets,
  composition,
  when,
  locked,
  editable,
  reread,
  onRead,
}: {
  row: Row & { kind: Kind };
  sets: Row[];
  composition: Composition | undefined;
  when: string;
  /** Text is being edited; one thing at a time. */
  locked: boolean;
  editable: boolean;
  reread: () => void;
  onRead: (target: string) => void;
}) {
  const [change, setChange] = useState<{
    set: string;
    use: Use | null;
  } | null>(null);
  const [done, setDone] = useState<Done | null>(null);
  const landingTitle = useTitle();
  const title = (id: string) => sets.find((s) => s.id === id)?.title ?? id;
  const landings = composition ? readers(composition, row.kind, row.id) : [];
  const first: Use = row.kind === "note" ? "always" : row.kind;
  return (
    <Panel
      title="用在哪"
      aside={
        editable &&
        !change && (
          <button
            type="button"
            disabled={locked || !sets.length}
            onClick={() => {
              setDone(null);
              const free = sets.find(
                (s) => !row.sets.some((used) => used.id === s.id),
              );
              setChange({ set: (free ?? sets[0]).id, use: first });
            }}
          >
            放进组合
          </button>
        )
      }
    >
      {row.sets.length ? (
        <ul className="rows" aria-label="所在的组合">
          {row.sets.map((used) => (
            <li key={used.id}>
              <span>
                <strong>{oneLine(title(used.id))}</strong>
                {used.when && <small>{oneLine(used.when)}</small>}
              </span>
              <span className="library-row-end">
                <span className="tag">{USES[used.use]}</span>
                {editable && !change && (
                  <button
                    type="button"
                    disabled={locked}
                    aria-label={`从「${title(used.id)}」移出`}
                    onClick={() => {
                      setDone(null);
                      setChange({ set: used.id, use: null });
                    }}
                  >
                    移出
                  </button>
                )}
              </span>
            </li>
          ))}
        </ul>
      ) : (
        <p className="muted">
          {row.required_by?.length
            ? `没有直接放进组合，因为技能 ${row.required_by.join("、")} 需要它才装上。`
            : "没有放进任何组合，所以没有 agent 会读到它。"}
        </p>
      )}
      {landings.length > 0 && (
        <ul className="rows" aria-label="会读到它的落点">
          {landings.map((landing) => (
            <li key={landing.target}>
              <LandingLabel agent={landing.agent} target={landing.target} />
              <span className="library-row-end">
                <span className="tag">{USES[landing.use]}</span>
                {landing.use !== "manual" && (
                  <button
                    type="button"
                    aria-label={`看「${landingTitle(landing.target)}」读到的全部内容`}
                    onClick={() => onRead(landing.target)}
                  >
                    看它读到的全部
                  </button>
                )}
              </span>
            </li>
          ))}
        </ul>
      )}
      {row.sets.some((s) => s.use === "manual") && (
        <p className="muted">
          「手动」的内容不会写进任何 agent，要用的时候在这里复制。
        </p>
      )}
      {change && (
        <SetChange
          key={change.set}
          row={row}
          sets={sets}
          change={change}
          when={when}
          reread={reread}
          onChange={setChange}
          onDone={(receipt) => {
            setChange(null);
            setDone(receipt);
          }}
        />
      )}
      {done && <Receipt done={done} onClose={() => setDone(null)} />}
    </Panel>
  );
}

function SetChange({
  row,
  sets,
  change: { set, use },
  when,
  reread,
  onChange,
  onDone,
}: {
  row: Row & { kind: Kind };
  sets: Row[];
  change: { set: string; use: Use | null };
  when: string;
  reread: () => void;
  onChange: (change: { set: string; use: Use | null } | null) => void;
  onDone: (done: Done) => void;
}) {
  const acting = useActing(reread);
  const [hint, setHint] = useState("");
  const read = useKept<Entry>(`set/${set}`, when, () =>
    call<Entry>("library.read", { kind: "set", id: set }),
  );
  const title = sets.find((s) => s.id === set)?.title ?? set;
  const fields = read.data?.fields as SetFields | undefined;
  const content =
    fields &&
    setFile(
      use
        ? including(fields, row.kind, row.id, use, hint)
        : without(fields, row.kind, row.id),
    );
  const write = { kind: "set", id: set, content };
  return (
    <Proposal
      edit={
        read.data && content
          ? { action: "write", ...write, expected: read.data.version }
          : null
      }
      when={when}
      delay={400}
      acting={acting}
      confirm={use ? `放进「${title}」` : `从「${title}」移出`}
      onCancel={() => onChange(null)}
      onConfirm={async (preview) => {
        const outcome = await acting.run<Written>("library.write", {
          ...write,
          expected: read.data!.version,
          plan: preview.plan,
        });
        if (outcome.status === "done")
          onDone({
            what: use
              ? `「${row.title}」放进了「${title}」`
              : `「${row.title}」从「${title}」移出了`,
            written: outcome.data,
            preview,
          });
      }}
    >
      {use ? (
        <div className="library-form">
          <label className="library-field">
            <span>组合</span>
            <select
              value={set}
              disabled={acting.busy}
              onChange={(e) => onChange({ set: e.target.value, use })}
            >
              {sets.map((s) => (
                <option key={s.id} value={s.id}>
                  {oneLine(s.title)}
                </option>
              ))}
            </select>
          </label>
          {row.kind === "note" && (
            <label className="library-field">
              <span>怎么用</span>
              <select
                value={use}
                disabled={acting.busy}
                onChange={(e) => onChange({ set, use: e.target.value as Use })}
              >
                <option value="always">常驻：每次都读全文</option>
                <option value="on_demand">按需：先看一行提示，用到再读</option>
                <option value="manual">手动：不给 agent，自己复制</option>
              </select>
            </label>
          )}
          {use === "on_demand" && (
            <label className="library-field">
              <span>什么时候读</span>
              <input
                value={hint}
                disabled={acting.busy}
                placeholder="例如：写图注时。不填就用它自己的说明"
                onChange={(e) => setHint(e.target.value)}
              />
            </label>
          )}
        </div>
      ) : (
        <p>
          只是从「{oneLine(title)}」里拿掉，「{oneLine(row.title)}
          」还留在知识库里。
        </p>
      )}
      {!read.data && read.loading && <p role="status">正在读取这个组合…</p>}
      {read.error !== undefined && !read.data && (
        <ErrorNotice error={read.error} retry={read.reload} />
      )}
    </Proposal>
  );
}
