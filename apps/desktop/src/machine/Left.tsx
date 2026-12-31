import { useRef, useState } from "react";
import {
  AgentStops,
  call,
  Effects,
  ErrorNotice,
  KeptPackages,
  LandingLabel,
  Listed,
  Panel,
  PathText,
  patient,
  Said,
  ServiceError,
  useConnection,
  useLoad,
  useShell,
  visible,
} from "../common";
import { useChange } from "./change";
import { Receipts } from "./History";
import { WritePlan } from "./LandingDetail";
import { ACTIONS, LocalEdit, ReclaimReceipt } from "./LocalEdit";
import { keyOf, Outcome, WritesOff } from "./parts";
import { unfinished } from "./states";
import type {
  LeftBehind,
  MachineStatus,
  Plan,
  Receipt,
  Reclaimed,
  ReclaimPreview,
  Region,
} from "./types";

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
  const change = useChange(reread, status && [status.left]);
  const rows = status?.left ?? [];
  const targets = [...new Set(rows.map((row) => row.target))];
  const stuck = unfinished(status);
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
  const damaged =
    status?.unavailable.filter((u) => u.error.details?.abandon) ?? [];
  if (
    !rows.length &&
    !damaged.length &&
    !removed.length &&
    !change.busy &&
    !change.result
  )
    return null;
  return (
    <Panel title="离开布局后留下的内容">
      <Outcome change={change} />
      {!stuck &&
        damaged.map(({ target }) => (
          <Abandon key={target} target={target} change={change} round={round} />
        ))}
      {rows.length > 0 && (
        <p className="muted">
          这些内容是 Continuo
          以前写的，现在的布局不再用它们。没有你确认，不会移除。
        </p>
      )}
      {stuck && rows.length > 0 && <p>{stuck}</p>}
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
                stuck={!!stuck}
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

function Abandon({
  target,
  change,
  round,
}: {
  target: string;
  change: ReturnType<typeof useChange>;
  round: number;
}) {
  const { can } = useConnection();
  const args = { target, action: "abandon" };
  const { data, error, reload } = useLoad(
    can("local.plan") === "ready" ? `abandon:${target}#${round}` : null,
    () => patient(() => call<Plan>("local.plan", args)),
  );
  return (
    <section className="inset">
      <h3>{target} 已移出布局，落点记录丢失或损坏</h3>
      {!!error && <ErrorNotice error={error} retry={reload} />}
      {data && <Listed title="放弃记录后的影响" items={data.manual_steps} />}
      {can("local.apply") === "ready" ? (
        <button
          type="button"
          disabled={!data || change.busy}
          onClick={() =>
            data &&
            void change.run(
              "local.apply",
              { ...args, plan: data.binding },
              () => (
                <p>
                  已放弃 {target}{" "}
                  的损坏记录，文件和放行记录都保留了。请再同步一次。
                </p>
              ),
            )
          }
        >
          放弃损坏记录
        </button>
      ) : (
        <WritesOff />
      )}
    </section>
  );
}

const settles = (r: Region) => r.actions.includes("unmanage");
/** Settled with `top`: a whole folder or file takes what is in it along. */
const under = (r: Region, top: Region) =>
  r !== top &&
  settles(top) &&
  settles(r) &&
  top.region.locator === null &&
  (r.region.path === top.region.path ||
    r.region.path.startsWith(`${top.region.path}/`));
const tops = (all: Region[]) =>
  all.filter((r) => !all.some((top) => under(r, top)));

/** Why a place cannot be judged now, as core's step says it; the path in front is the place. */
const UNSEEN = /^(.+?) 现在(是一个链接|看不到|是空的|读不到)/;
type Step = [path: string, why: string];
const stepOf = (step: string): Step | null => {
  const [, path, why] = UNSEEN.exec(step) ?? [];
  return path ? [path, why] : null;
};
const inside = (path: string, folder: string) =>
  path === folder || path.startsWith(`${folder}/`);
function reasonOf([path, why]: Step, within: boolean, may: boolean): string {
  const what = /[^/]\.\w+$/.test(path) ? "文件" : "文件夹";
  const here = within ? "里面有一处" : "这里";
  const drop = may ? "；不要了就点「不再管理这一处」" : "";
  switch (why) {
    case "是一个链接":
      return `${here}现在是一个链接，指到别的地方。把原来的${what}放回来就能继续清理${drop}。`;
    case "看不到":
      return `${here}现在不在，可能是外接盘没接上，或者 agent 正在重装。等它回来就能继续清理${drop}。`;
    case "是空的":
      return `${here}现在是空的，可能有程序正在写它。等内容回来就能继续清理${drop}。`;
    default:
      return `${here}现在读不到，或者内容读不懂。先让它能正常打开，再点「刷新」${drop}。`;
  }
}

/** One place nobody can see now. It may be let go of, which only drops Continuo's record. */
function Unseen({
  region: { region, actions },
  step,
  below,
  round,
  change,
  stuck,
}: {
  region: Region;
  /** What core said about it. */
  step?: Step;
  below: number;
  round: number;
  change: ReturnType<typeof useChange>;
  stuck: boolean;
}) {
  const { can } = useConnection();
  const [open, setOpen] = useState(false);
  const params = {
    target: region.target,
    path: region.path,
    ...(region.locator ? { locator: region.locator } : {}),
    action: "unmanage",
  };
  const { data, error, loading, reload } = useLoad(
    open ? `unseen#${round}` : null,
    () => patient(() => call<ReclaimPreview>("local.reclaim_preview", params)),
  );
  const { name, go, done: what } = ACTIONS.unmanage;
  const may =
    !stuck &&
    actions.includes("unmanage") &&
    can("local.reclaim_preview") === "ready";
  return (
    <li>
      <span>
        {keyOf(region.locator)}
        <PathText path={region.path} />
        {below > 0 && <small>连同里面的 {below} 处</small>}
        {step && (
          <small>{reasonOf(step, !inside(region.path, step[0]), may)}</small>
        )}
      </span>
      {may && (
        <span className="actions">
          <button
            type="button"
            aria-expanded={open}
            disabled={change.busy}
            onClick={() => setOpen(!open)}
          >
            {open ? "收起" : name}
          </button>
        </span>
      )}
      {open && (
        <div className="inset machine-wide">
          <p>
            Continuo
            只去掉自己的记录，本机的文件和链接都不动。这个落点以后换回来，也不会再写这里。
          </p>
          {loading && <p role="status">正在预览…</p>}
          {!!error && (
            <ErrorNotice error={error} retry={reload} retryLabel="重新预览" />
          )}
          {data && <Effects effects={data.effects} />}
          {data &&
            (can("local.reclaim") === "ready" ? (
              <div className="actions">
                <button
                  type="button"
                  className="primary"
                  disabled={change.busy}
                  onClick={() =>
                    void change.run<Reclaimed>(
                      "local.reclaim",
                      { ...params, plan: data.binding },
                      (done) => <ReclaimReceipt done={done} what={what} />,
                    )
                  }
                >
                  {go}
                </button>
              </div>
            ) : (
              <WritesOff />
            ))}
        </div>
      )}
    </li>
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
  // The version of its agent first; somebody is asked after that.
  const stopped = undone ? undefined : row.stopped;
  const unseen = row.regions.filter((r) => r.status === "blocked");
  const edits = row.regions.filter(
    (r) => r.status !== "blocked" && r.actions.length > 0,
  );
  // A folder that only stays for a hand edit is settled with that edit.
  const settled = stuck ? [] : edits.map((r) => r.region.path);
  const kept = (row.kept_packages ?? []).filter(
    (k) => !k.files.length || k.files.some((f) => !settled.includes(f.path)),
  );
  // What is shown with its files is not said again; how to go on is said for this page below.
  const shown = [...(row.kept_packages ?? []).map((k) => k.path), ...settled];
  // Why a place cannot be seen is said in its own line, with the button that settles it.
  const about = (r: Region) => (step: string) => {
    const [path] = stepOf(step) ?? [];
    return (
      !!path && (inside(r.region.path, path) || inside(path, r.region.path))
    );
  };
  const listed = (row.error ? unseen.some(settles) : unseen.length > 0)
    ? tops(unseen)
    : [];
  // Always said: a secret stays in a file, and what is offered here does not name it.
  const released = row.manual_steps.filter((s) => s.includes("secret.revoke"));
  const steps = row.manual_steps.filter(
    (step) =>
      !released.includes(step) &&
      !step.includes("local.apply") &&
      !shown.some((path) => step.includes(path)) &&
      !listed.some((r) => about(r)(step)),
  );
  return (
    <>
      <p className="muted">
        原来的目录：
        <PathText path={row.home} />
      </p>
      {stopped?.reason === "asking" && <AgentStops items={[stopped]} />}
      {stopped && stopped.reason !== "asking" && (
        <div className="notice warn">
          <strong>{visible(stopped.what)}，所以现在还不能移除</strong>
          <p>
            布局里已经没有它了，一共 {row.waiting.length}{" "}
            项要移除，现在不用你决定。{visible(stopped.next)}
            改好以后再同步一次，会先问你。在那之前，内容都还在用。
          </p>
        </div>
      )}
      {row.state === "waiting" && !stopped && (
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
      {listed.length > 0 && (
        <>
          <h4>这几处现在看不到，不知道还在不在，先不动</h4>
          <ul className="rows" aria-label="现在看不到的">
            {listed.map((r) => (
              <Unseen
                key={`${r.region.path}\0${r.region.locator}`}
                region={r}
                step={
                  stepOf(row.manual_steps.find(about(r)) ?? "") ?? undefined
                }
                below={unseen.filter((other) => under(other, r)).length}
                round={round}
                change={change}
                stuck={stuck}
              />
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
      {released.length > 0 && (
        <div className="notice">
          <strong>文件里可能还有放行过的密钥</strong>
          <ul className="bullets">
            {released.map((step) => (
              <li key={step}>
                <Said text={step} />
              </li>
            ))}
          </ul>
          <p>收回要到「设置」的「密钥」里点「收回」。</p>
          <button type="button" onClick={() => openPage("sync", "secrets")}>
            去密钥
          </button>
        </div>
      )}
      <Listed title="还要你自己做" items={steps} />
      {row.state === "left" && kept.length + steps.length > 0 && (
        <p className="muted">
          处理好以后点「刷新」，能移除的会列出来，等你确认。
        </p>
      )}
    </>
  );
}
