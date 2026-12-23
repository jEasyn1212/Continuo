import { useRef, useState } from "react";
import {
  call,
  ErrorNotice,
  KeptPackages,
  LandingLabel,
  Listed,
  Panel,
  PathText,
  patient,
  ServiceError,
  useConnection,
  useLoad,
  useShell,
} from "../common";
import { useChange } from "./change";
import { Receipts } from "./History";
import { WritePlan } from "./LandingDetail";
import { LocalEdit } from "./LocalEdit";
import { keyOf, Outcome } from "./parts";
import type { LeftBehind, MachineStatus, Receipt } from "./types";

/** What stayed in the agents after a landing left the layout or got another folder. */
export function Left({
  status,
  present,
  round,
  reread,
}: {
  status: MachineStatus | undefined;
  /** Landings the layout has: what one of them left goes with its own next write. */
  present: string[];
  round: number;
  reread: () => void;
}) {
  // Kept here: what was removed is no longer listed, and its receipt must not go with it.
  const change = useChange(reread);
  const rows = status?.left ?? [];
  const targets = [...new Set(rows.map((row) => row.target))];
  // Nothing can be written before an unfinished revert is done.
  const stuck = !!status?.takeover?.revert_incomplete;
  // Of landings the layout still has, the writes are listed with the landing.
  const { can } = useConnection();
  const picked = useState<string | null>(null);
  const past = useLoad(
    status &&
      !stuck &&
      can("local.receipts") === "ready" &&
      can("local.rollback_preview") === "ready"
      ? `removed#${round}`
      : null,
    () => patient(() => call<{ receipts: Receipt[] }>("local.receipts")),
  );
  // The last answer stays while it is read again: with nothing left, the whole panel would go.
  const last = useRef<Receipt[]>([]);
  if (past.data) last.current = past.data.receipts;
  const removed = (stuck ? [] : last.current).filter(
    ({ kind, targets, files }) =>
      // Agreeing that a landing leaves is a round, and undone in the records of the sync page.
      kind === "apply" &&
      targets.length > 0 &&
      !targets.some((t) => present.includes(t)) &&
      files.some((f) => f.change !== "unchanged") &&
      !files.some((f) => f.change === "create"),
  );
  if (!rows.length && !removed.length && !change.busy && !change.result)
    return null;
  return (
    <Panel title="离开布局后留下的内容">
      <Outcome change={change} />
      {rows.length > 0 && (
        <p className="muted">
          这些内容是 Continuo
          以前写的，现在的布局不再用它们。没有你确认，不会移除。
        </p>
      )}
      {stuck && rows.length > 0 && (
        <p>上次整批退回没有做完。先在下面的「接管」里做完，再处理这里。</p>
      )}
      {targets.map((target) => {
        const places = rows.filter((row) => row.target === target);
        const removable = places.some((row) => row.removable);
        const inLayout = present.includes(target);
        return (
          <section
            key={target}
            className="machine-left"
            aria-label={`${target} 留下的内容`}
          >
            <h3>
              <LandingLabel agent={places[0].agent} landing={target} />
            </h3>
            {places.map((row) => (
              <Place
                key={row.home}
                row={row}
                round={round}
                change={change}
                stuck={stuck}
              />
            ))}
            {removable && inLayout && (
              <p>
                这个落点换了目录。写入它的时候，旧目录里能移除的会一起移除，写入前会先列给你看。
              </p>
            )}
            {removable && !inLayout && !stuck && (
              <WritePlan
                target={target}
                removing
                settled={false}
                round={round}
                change={change}
              />
            )}
          </section>
        );
      })}
      {!!past.error && <ErrorNotice error={past.error} retry={past.reload} />}
      {removed.length > 0 && (
        <section className="machine-left" aria-label="最近移除的">
          <h3>最近移除的</h3>
          <Receipts
            receipts={removed}
            removed
            picked={picked}
            round={round}
            change={change}
          />
        </section>
      )}
    </Panel>
  );
}

/** One folder a landing left: what is still there, and what a person can do about it. */
function Place({
  row,
  round,
  change,
  stuck,
}: {
  row: LeftBehind;
  round: number;
  change: ReturnType<typeof useChange>;
  stuck: boolean;
}) {
  const { openPage, sync } = useShell();
  // Undone by the person: it waits in the records, not among what is to decide.
  const undone =
    !!sync &&
    row.waiting.length > 0 &&
    !row.waiting.some((item) => sync.held?.includes(item));
  const edits = row.regions.filter((r) => r.actions.length > 0);
  const unclear = row.regions.filter(
    (r) => r.status === "blocked" && !r.actions.length,
  );
  // A folder that only stays for a hand edit is settled with that edit.
  const settled = stuck ? [] : edits.map((r) => r.region.path);
  const kept = (row.kept_packages ?? []).filter(
    (k) => !k.files.length || k.files.some((f) => !settled.includes(f.path)),
  );
  // What is shown with its files is not said again; how to go on is said for this page below.
  const shown = [...(row.kept_packages ?? []).map((k) => k.path), ...settled];
  const steps = row.manual_steps.filter(
    (step) =>
      !step.includes("local.apply") &&
      !shown.some((path) => step.includes(path)),
  );
  return (
    <>
      <p className="muted">
        原来的目录：
        <PathText path={row.home} />
      </p>
      {row.state === "waiting" && (
        <div className="notice">
          <p>
            {undone
              ? "布局里已经没有它了，不过你撤销过这次移除，所以内容都还在用。想移除，到同步页的「记录」里点「恢复跟随」。"
              : `布局里已经没有它了，但移除还在等你决定，一共 ${row.waiting.length} 项。决定之前，内容都还在用。`}
          </p>
          <button
            type="button"
            onClick={() => openPage("sync", undone ? undefined : "waiting")}
          >
            {undone ? "去同步页" : "去同步页决定"}
          </button>
        </div>
      )}
      {row.error && (
        <ErrorNotice
          error={new ServiceError(row.error.code, row.error.message)}
        />
      )}
      {!row.error && unclear.length > 0 && (
        <>
          <h4>这几处现在看不出还在不在，先不动</h4>
          <ul className="bullets">
            {unclear.map(({ region }) => (
              <li key={`${region.path}\0${region.locator}`}>
                {keyOf(region.locator)}
                <PathText path={region.path} />
              </li>
            ))}
          </ul>
        </>
      )}
      {!stuck &&
        edits.map((region) => (
          <LocalEdit
            key={`${region.region.path}\0${region.region.locator}`}
            region={region}
            left={row.state}
            round={round}
            change={change}
          />
        ))}
      <KeptPackages items={kept} />
      <Listed title="还要你自己做" items={steps} />
      {row.state === "left" && kept.length + steps.length > 0 && (
        <p className="muted">
          处理好以后点「刷新」，能移除的会列出来，等你确认。
        </p>
      )}
    </>
  );
}
