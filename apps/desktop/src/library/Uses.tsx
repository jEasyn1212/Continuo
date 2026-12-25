import { useState, type ReactNode } from "react";
import {
  agentName,
  call,
  ErrorNotice,
  LandingLabel,
  oneLine,
  Panel,
  useAgents,
  useNames,
  useTitle,
} from "../common";
import { Receipt, useActing, type Done } from "./acting";
import { Proposal } from "./Proposal";
import { useKept } from "./reading";
import type { Composition, Entry, Kind, Row, Use, Written } from "./types";
import { including, limited, USES, without, type SetFields } from "./words";

const names = (agents: string[]) => agents.map(agentName).join("、");
/** Put it in a set to be used this way, or take it out of one. */
interface Place {
  set: string;
  use: Use | null;
}
/** What every form below hands on. */
interface Common {
  row: Row & { kind: Kind };
  title: string;
  when: string;
  reread: () => void;
  onCancel: () => void;
  onDone: (done: Done) => void;
}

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
  const [change, setChange] = useState<Place | null>(null);
  const [scope, setScope] = useState<string | null>(null);
  const idle = editable && !change && scope === null;
  const [done, setDone] = useState<Done | null>(null);
  const landingTitle = useTitle();
  const nameOf = useNames();
  const title = (id: string) => sets.find((s) => s.id === id)?.title ?? id;
  const landings = composition ? readers(composition, row.kind, row.id) : [];
  const close = () => {
    setChange(null);
    setScope(null);
  };
  const form = (set: string): Common => ({
    row,
    title: title(set),
    when,
    reread,
    onCancel: close,
    onDone: (receipt) => {
      close();
      setDone(receipt);
    },
  });
  const first: Use = row.kind === "note" ? "always" : row.kind;
  return (
    <Panel
      title="用在哪"
      aside={
        idle && (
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
                {used.only && (
                  <span className="tag">只给 {names(used.only)}</span>
                )}
                {idle && used.use !== "manual" && (
                  <button
                    type="button"
                    disabled={locked}
                    aria-label={`改「${title(used.id)}」把它给哪些 agent`}
                    onClick={() => {
                      setDone(null);
                      setScope(used.id);
                    }}
                  >
                    给谁用
                  </button>
                )}
                {idle && (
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
            ? `没有直接放进组合，因为技能 ${row.required_by.map((id) => nameOf("skill", id)).join("、")} 需要它才装上。`
            : "没有放进任何组合，所以没有 agent 会读到它。"}
        </p>
      )}
      {landings.length > 0 && (
        <ul className="rows" aria-label="会读到它的落点">
          {landings.map((landing) => (
            <li key={landing.target}>
              <LandingLabel agent={landing.agent} landing={landing.target} />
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
          {...form(change.set)}
          key={change.set}
          sets={sets}
          change={change}
          onChange={setChange}
        />
      )}
      {scope !== null && (
        <Scope
          {...form(scope)}
          set={scope}
          now={row.sets.find((used) => used.id === scope)?.only}
        />
      )}
      {done && <Receipt done={done} onClose={() => setDone(null)} />}
    </Panel>
  );
}

/** One edit of a set: what it would reach, then the button that saves it. */
function SetEdit({
  set,
  title,
  edit,
  when,
  reread,
  confirm,
  what,
  onCancel,
  onDone,
  children,
}: {
  set: string;
  title: string;
  /** The set afterwards; `null` while the form is not complete. */
  edit: (fields: SetFields) => SetFields | null;
  when: string;
  reread: () => void;
  confirm: string;
  /** What was done, for the receipt. */
  what: string;
  onCancel: () => void;
  onDone: (done: Done) => void;
  children: (busy: boolean) => ReactNode;
}) {
  const read = useKept<Entry>(`set/${set}`, when, () =>
    call<Entry>("library.read", { kind: "set", id: set }),
  );
  const acting = useActing(reread, read.data?.version);
  const fields = read.data && edit(read.data.fields as SetFields);
  const write = fields && {
    kind: "set",
    id: set,
    fields,
    expected: read.data!.version,
  };
  return (
    <Proposal
      edit={write ? { action: "write", ...write } : null}
      when={when}
      delay={400}
      acting={acting}
      confirm={confirm}
      onCancel={onCancel}
      onConfirm={async (preview) => {
        const outcome = await acting.run<Written>("library.write", {
          ...write,
          plan: preview.plan,
        });
        if (outcome.status === "done")
          onDone({ what, written: outcome.data, preview });
      }}
    >
      {children(acting.busy)}
      {!read.data && read.loading && (
        <p role="status">正在读取组合「{oneLine(title)}」…</p>
      )}
      {read.error !== undefined && !read.data && (
        <ErrorNotice error={read.error} retry={read.reload} />
      )}
    </Proposal>
  );
}

/** Put the entry in a set, change how the set uses it, or take it out. */
function SetChange({
  row,
  sets,
  title,
  change: { set, use },
  onChange,
  ...edit
}: Common & {
  sets: Row[];
  change: Place;
  onChange: (change: Place) => void;
}) {
  const [hint, setHint] = useState("");
  return (
    <SetEdit
      {...edit}
      set={set}
      title={title}
      edit={(fields) =>
        use
          ? including(fields, row.kind, row.id, use, hint)
          : without(fields, row.kind, row.id)
      }
      confirm={use ? `放进「${title}」` : `从「${title}」移出`}
      what={
        use
          ? `「${row.title}」放进了「${title}」`
          : `「${row.title}」从「${title}」移出了`
      }
    >
      {(busy) =>
        use ? (
          <div className="library-form">
            <label className="library-field">
              <span>组合</span>
              <select
                value={set}
                disabled={busy}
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
                  disabled={busy}
                  onChange={(e) =>
                    onChange({ set, use: e.target.value as Use })
                  }
                >
                  <option value="always">常驻：每次都读全文</option>
                  <option value="on_demand">
                    按需：先看一行提示，用到再读
                  </option>
                  <option value="manual">手动：不给 agent，自己复制</option>
                </select>
              </label>
            )}
            {use === "on_demand" && (
              <label className="library-field">
                <span>什么时候读</span>
                <input
                  value={hint}
                  disabled={busy}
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
        )
      }
    </SetEdit>
  );
}

/** Which agents a set gives the entry to. */
function Scope({
  row,
  set,
  title,
  now,
  ...edit
}: Common & {
  set: string;
  /** `undefined`: every agent. */
  now: string[] | undefined;
}) {
  const known = useAgents().agents;
  const agents = [...new Set([...known, ...(now ?? [])])];
  const [all, setAll] = useState(!now);
  const [picked, setPicked] = useState(now ?? []);
  // In the order of the list, so that ticking back and forth is no change.
  const chosen = agents.filter((agent) => picked.includes(agent));
  return (
    <SetEdit
      {...edit}
      set={set}
      title={title}
      edit={(fields) =>
        all || chosen.length
          ? limited(fields, row.kind, row.id, all ? null : chosen)
          : null
      }
      confirm="保存范围"
      what={
        all
          ? `「${title}」现在把「${row.title}」给所有 agent`
          : `「${title}」现在只把「${row.title}」给 ${names(chosen)}`
      }
    >
      {(busy) => (
        <fieldset className="library-scope" disabled={busy}>
          <legend>
            「{oneLine(title)}」把「{oneLine(row.title)}」给谁用
          </legend>
          <label>
            <input type="radio" checked={all} onChange={() => setAll(true)} />
            <span>
              <strong>所有 agent</strong>
              <small>以后新接上的也会有</small>
            </span>
          </label>
          <label>
            <input type="radio" checked={!all} onChange={() => setAll(false)} />
            <span>
              <strong>只给选中的 agent</strong>
              <small>以后新接上的不会自动有，要回到这里加</small>
            </span>
          </label>
          {!all && (
            <div className="library-agents">
              {agents.map((agent) => (
                <label key={agent}>
                  <input
                    type="checkbox"
                    checked={picked.includes(agent)}
                    onChange={(e) =>
                      setPicked(
                        e.target.checked
                          ? [...picked, agent]
                          : picked.filter((other) => other !== agent),
                      )
                    }
                  />
                  <span>{agentName(agent)}</span>
                </label>
              ))}
            </div>
          )}
          {!all && !chosen.length && (
            <p className="warn-text">
              至少选一个。哪个 agent 都不想给，就用「移出」。
            </p>
          )}
        </fieldset>
      )}
    </SetEdit>
  );
}
