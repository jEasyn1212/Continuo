import { useEffect, useRef, useState } from "react";
import {
  Fold,
  LandingLabel,
  PathText,
  separable,
  useAgents,
  useItemName,
  useNames,
  useShell,
  useTitle,
  type CodeChange,
  SAME_COPY,
  type Sorted,
  StandsStill,
} from "../common";
import { Can } from "./change";
import { reasonText, time, type Decision, type Held } from "./model";
import { Changes } from "./Changes";

const SHOWN = 6;

export function LandingName({ id }: { id: string }) {
  const landing = useAgents().layout?.targets.find((t) => t.id === id);
  const title = useTitle();
  return landing ? (
    <LandingLabel agent={landing.agent} landing={id} />
  ) : (
    <span className="muted">{title(id)}</span>
  );
}

/** The card the page was opened for; the list only comes after the page. */
export function useOpenedFor(items: string[]) {
  const { part } = useShell();
  const card = useRef<HTMLElement>(null);
  const wanted = !!part?.item && items.includes(part.item);
  useEffect(() => {
    if (!wanted) return;
    card.current?.scrollIntoView?.({ block: "start" });
    card.current?.focus({ preventScroll: true });
  }, [wanted, part]);
  return card;
}

/**
 * One change of library code with everything it stopped: which files, who loads them and where.
 * Answered once for all of it, or for what is ticked.
 */
export function CodeChangeCard({
  change,
  parked,
  held,
  busy,
  decide,
}: {
  change: CodeChange;
  /** Others load the code too, and stand still. */
  parked: boolean;
  /** The rows of `sync.held`, for what each of them changes and brings along. */
  held: Held[];
  busy: boolean;
  decide: (items: CodeChange["items"], decision: Decision) => void;
}) {
  const [open, setOpen] = useState(false);
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const { items, skills, files } = change;
  const mayPart = separable(change).length > 1;
  const apart = open && mayPart;
  const all = items.map((i) => i.item);
  const rows = held.filter((h) => all.includes(h.item));

  const card = useOpenedFor(all);
  const chosen = apart ? items.filter((i) => picked.has(i.item)) : items;
  const some = apart && chosen.length < items.length;
  // At a place several agents read, one of them is not accepted without the others.
  const along = [
    ...new Set(
      rows
        .filter((h) => chosen.some((i) => i.item === h.item))
        .flatMap((h) => h.with ?? []),
    ),
  ].filter((item) => !chosen.some((i) => i.item === item));
  // The same script is written to every agent: shown once for each skill.
  const texts = skills.flatMap((id) => {
    const row = rows.find(
      (h) => h.key.slot === "skill" && h.key.id === id && h.changes?.length,
    );
    return row?.changes ?? [];
  });
  const since = Math.min(...rows.map((h) => h.since));
  const button = (
    decision: Decision,
    whole: string,
    part: string,
    look?: string,
  ) => (
    <button
      type="button"
      className={look}
      disabled={busy || !chosen.length}
      onClick={() => decide(chosen, decision)}
    >
      {apart ? part : whole}
    </button>
  );
  return (
    <article
      ref={card}
      tabIndex={-1}
      className="sync-card"
      aria-label="同一处代码变化"
    >
      <header>
        <strong>知识库里的一处代码变了</strong>
        {rows.length > 0 && <span className="muted">{time(since)} 起</span>}
      </header>
      <p>
        下面的连接和技能会用到这些代码。新代码会在你的电脑上运行，所以要你看过再换；决定之前，它们都用原来的代码。
      </p>
      <About change={change} />
      {parked && (
        <p className="muted">
          别处也有用到这些代码的，现在换不了，列在下面，先不用管。
        </p>
      )}
      {texts.length > 0 ? (
        <Fold title="看看代码改了什么" open={files.total <= SHOWN}>
          <Changes changes={texts} missing="" />
        </Fold>
      ) : (
        <p className="muted">
          这里看不到改了哪些字。请到知识库里打开这些文件，看过再决定。
        </p>
      )}
      <Besides
        rows={rows.filter((h) =>
          items.some((i) => i.more && i.item === h.item),
        )}
      />
      <Can method="sync.decide" quiet>
        {apart && (
          <Pick
            change={change}
            picked={picked}
            busy={busy}
            onPick={setPicked}
          />
        )}
        {along.length > 0 && (
          <p>
            接受选中的，还会一起接受另外 {along.length}{" "}
            项：它们写在同一处，只能一起换。
          </p>
        )}
        {some && chosen.length > 0 && (
          <p className="muted">没选的继续用旧代码，还会留在这里等你决定。</p>
        )}
        <div className="actions">
          {mayPart && (
            <button
              type="button"
              aria-expanded={apart}
              disabled={busy}
              onClick={() => setOpen(!open)}
            >
              {apart ? "还是一起决定" : "分开处理…"}
            </button>
          )}
          {button("defer", "先不决定", "选中的先不决定")}
          {button("revoke", "都不要", "不要选中的", "danger")}
          {button(
            "accept",
            "看过了，全部接受",
            `接受选中的 ${chosen.length} 项`,
            "primary",
          )}
        </div>
      </Can>
    </article>
  );
}

/** The same for entries nobody can decide now: what they are, and what holds them up. */
export function StillCode({
  change,
  rows,
  stopped,
}: {
  change: CodeChange;
  rows: Sorted<Held>[];
  stopped?: { target: string }[];
}) {
  const card = useOpenedFor(rows.map((h) => h.item));
  return (
    <article
      ref={card}
      tabIndex={-1}
      className="sync-card"
      aria-label="先不换的一处代码"
    >
      <header>
        <strong>知识库里的一处代码变了，先不换</strong>
        <span className="muted">
          {time(Math.min(...rows.map((h) => h.since)))} 起
        </span>
      </header>
      <p>
        <strong>先停着，现在不用你决定。</strong>
      </p>
      <About change={change} />
      <div>
        <h3>为什么停着</h3>
        <StandsStill rows={rows} stopped={stopped} />
        <p>{SAME_COPY}</p>
      </div>
    </article>
  );
}

/** Which files, who loads them and where. */
export function About({ change }: { change: CodeChange }) {
  const nameOf = useNames();
  const { connections, skills, targets, files } = change;
  const names = (slot: string, ids: string[]) =>
    ids.map((id) => nameOf(slot, id)).join("、");
  return (
    <>
      <div>
        <h3>变了 {files.total} 个文件</h3>
        <Paths paths={files.paths} total={files.total} />
      </div>
      <dl className="facts">
        {connections.length > 0 && (
          <div>
            <dt>会用到的连接</dt>
            <dd>{names("mcp", connections)}</dd>
          </div>
        )}
        {skills.length > 0 && (
          <div>
            <dt>会用到的技能</dt>
            <dd>{names("skill", skills)}</dd>
          </div>
        )}
        <div>
          <dt>在这 {targets.length} 个落点上</dt>
          <dd className="sync-item">
            {targets.map((id) => (
              <LandingName key={id} id={id} />
            ))}
          </dd>
        </div>
      </dl>
    </>
  );
}

/** What else is accepted with the code: these have changes of their own. */
function Besides({ rows }: { rows: Held[] }) {
  const itemName = useItemName();
  const title = useTitle();
  // Mostly the same at every landing: said once.
  const kinds = new Map<string, Held[]>();
  for (const row of rows) {
    const { slot, id } = row.key;
    const kind = JSON.stringify([slot, id, row.reasons, row.changes]);
    kinds.set(kind, [...(kinds.get(kind) ?? []), row]);
  }
  return [...kinds].map(([kind, [row, ...more]]) => (
    <div key={kind} className="inset">
      <strong>{itemName(row.item).name} 除了代码，还有别的要看</strong>
      <p className="muted">
        {[row, ...more].map((h) => title(h.key.target)).join("、")}
      </p>
      <ul className="sync-lines">
        {row.reasons.map((reason, index) => (
          <li key={index}>{reasonText(reason)}</li>
        ))}
      </ul>
      <Changes
        changes={row.changes}
        missing="从现在的版本到新版本改了哪些字，"
      />
    </div>
  ));
}

function Paths({ paths, total }: { paths: string[]; total: number }) {
  const line = (path: string) => (
    <li key={path}>
      <PathText path={path} />
    </li>
  );
  const rest = paths.slice(SHOWN);
  return (
    <>
      <ul className="sync-paths">{paths.slice(0, SHOWN).map(line)}</ul>
      {total > SHOWN && (
        <Fold title={`还有 ${total - SHOWN} 个`}>
          <ul className="sync-paths">{rest.map(line)}</ul>
          {total > paths.length && (
            <p className="muted">
              太多了，这里只列前 {paths.length} 个。其余的在知识库里看。
            </p>
          )}
        </Fold>
      )}
    </>
  );
}

/**
 * What runs the same copy of the code is one box. Every other entry has its own, put together by
 * what it is, with one for a whole connection or skill.
 */
function Pick({
  change,
  picked,
  busy,
  onPick,
}: {
  change: CodeChange;
  picked: ReadonlySet<string>;
  busy: boolean;
  onPick: (picked: ReadonlySet<string>) => void;
}) {
  const itemName = useItemName();
  const title = useTitle();
  const kinds = new Map<string, string[]>();
  const tied = change.together.flat();
  for (const { item } of change.items) {
    if (tied.includes(item)) continue;
    const { slot, name } = itemName(item);
    const kind = `${slot} ${name}`;
    kinds.set(kind, [...(kinds.get(kind) ?? []), item]);
  }
  const set = (some: string[], on: boolean) => {
    const next = new Set(picked);
    for (const item of some)
      if (on) next.add(item);
      else next.delete(item);
    onPick(next);
  };
  return (
    <div className="inset" role="group" aria-label="逐条选">
      {change.together.map((group) => {
        const on = group.every((item) => picked.has(item));
        const of = group.map(itemName);
        const names = [...new Set(of.map(({ name }) => name))];
        const places = [...new Set(of.map(({ target }) => target ?? ""))];
        return (
          <fieldset key={group[0]} className="sync-pick" disabled={busy}>
            <legend>
              <label>
                <input
                  type="checkbox"
                  checked={on}
                  onChange={() => set(group, !on)}
                />{" "}
                <strong>
                  {of[0].slot} {names.join("、")}
                </strong>
              </label>
            </legend>
            <div>
              {group.length > 1 && (
                <span>它们用的是同一份代码，只能一起决定。</span>
              )}
              <span className="muted">{places.map(title).join("、")}</span>
            </div>
          </fieldset>
        );
      })}
      {[...kinds].map(([kind, some]) => {
        const on = some.filter((item) => picked.has(item)).length;
        return (
          <fieldset key={kind} className="sync-pick" disabled={busy}>
            <legend>
              <label>
                <input
                  type="checkbox"
                  checked={on === some.length}
                  ref={(box) => {
                    if (box) box.indeterminate = on > 0 && on < some.length;
                  }}
                  onChange={() => set(some, on < some.length)}
                />{" "}
                <strong>{kind}</strong>
              </label>
            </legend>
            <div>
              {some.map((item) => (
                <label key={item}>
                  <input
                    type="checkbox"
                    checked={picked.has(item)}
                    onChange={() => set([item], !picked.has(item))}
                  />{" "}
                  {title(itemName(item).target ?? "")}
                </label>
              ))}
            </div>
          </fieldset>
        );
      })}
    </div>
  );
}
