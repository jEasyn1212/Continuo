import { useState } from "react";
import {
  agentName,
  call,
  ErrorNotice,
  NotYet,
  Panel,
  useConnection,
  useLoad,
} from "../common";
import { useChange, type Change } from "./change";
import {
  Degradations,
  Effects,
  Files,
  Fold,
  Outcome,
  Steps,
  time,
  WritesOff,
} from "./parts";
import { REVERT_PREVIEW, useOffered } from "./pending";
import { patient } from "./patient";
import type {
  LegacyEntry,
  MachineStatus,
  Reverted,
  RevertPreview,
  TakenOver,
  TakeoverPreview,
  TakeoverStatus,
} from "./types";
import { oneLine, place } from "./visible";

/** What an old tool left: the start and end marker of one block are one thing. */
const traceOf = (marker: string) =>
  /^<!--\s*(.+?)(?::(?:start|end))?\s*-->$/.exec(marker)?.[1] ?? marker;

/** An old tool wrote into a file Continuo took over: shown before everything else. */
export function Alerts({ takeover }: { takeover: Partial<TakeoverStatus> }) {
  const offered = useOffered();
  // One row per file, however often and by however many markers it was noticed.
  const files = new Map<string, Set<string>>();
  for (const { path, marker } of takeover.alerts ?? [])
    files.set(path, (files.get(path) ?? new Set()).add(traceOf(marker)));
  if (!files.size) return null;
  const paused = takeover.paused_targets ?? [];
  return (
    <section className="notice error" role="alert" aria-label="旧工具写回">
      <strong>旧工具又写了 Continuo 接管的文件</strong>
      {paused.length > 0 && (
        <p>为了不和它来回覆盖，已经暂停写入：{paused.join("、")}。</p>
      )}
      <ul className="machine-files">
        {[...files].map(([path, traces]) => (
          <li key={path}>
            <code>{place(path)}</code>
            <small>又出现了 {[...traces].map(oneLine).join("、")}</small>
          </li>
        ))}
      </ul>
      <p>
        先停掉写它的旧工具，再从文件里删掉它写的那一段，然后点「刷新」。
        {offered(REVERT_PREVIEW) === "ready" && "也可以在下面整批退回接管前。"}
      </p>
    </section>
  );
}

/** 一起接管: one complete plan for every agent, and taking the whole batch back. */
export function Takeover({
  status,
  round,
  reread,
}: {
  status: MachineStatus | undefined;
  round: number;
  reread: () => void;
}) {
  const { can } = useConnection();
  const offered = useOffered();
  const change = useChange(reread);
  const takeover = status?.takeover;
  const incomplete = takeover?.revert_incomplete;
  const active = takeover?.active;
  const batch = incomplete?.batch_id ?? active?.batch_id;
  // Which preview is open: finishing one must not open the opposite one.
  const which = batch ?? "takeover";
  const [opened, setOpened] = useState<string | null>(null);
  const open = opened === which;
  const revertable = offered(REVERT_PREVIEW) === "ready";
  const toggle = (label: string) => (
    <div className="actions">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpened(open ? null : which)}
      >
        {open ? "收起" : label}
      </button>
    </div>
  );
  // Unread, or unreadable now: nobody can say whether it is taken over.
  if (!status)
    return change.busy || change.result ? (
      <Panel title="接管">
        <Outcome change={change} />
      </Panel>
    ) : null;
  return (
    <Panel
      title="接管"
      aside={
        incomplete ? (
          <span className="tag warn">退回没有做完</span>
        ) : (
          takeover?.alerts && <span className="tag done">已接管</span>
        )
      }
    >
      <Outcome change={change} />
      {incomplete ? (
        <div className="notice error">
          <strong>上次退回没有做完，两边的自动写入都停着</strong>
          <p>
            {time(incomplete.recorded_at)}
            ，退回时发现下面的文件被别的程序改过，Continuo
            没有覆盖它们。逐个决定以后，就能把剩下的退完。
          </p>
          <Paths paths={incomplete.paths} />
          {incomplete.reason && (
            <Fold title="当时的原因">
              <p>{oneLine(incomplete.reason)}</p>
            </Fold>
          )}
        </div>
      ) : active ? (
        <>
          <p>
            {time(active.created_at)} 接管了 {active.targets.join("、")}
            ，现在由 Continuo 写它们的配置。
          </p>
          <p className="muted">
            接管前的文件备份在 <code>{place(active.backup_path)}</code>
          </p>
        </>
      ) : takeover ? (
        <p>已经接管，现在由 Continuo 写这些 agent 的配置。</p>
      ) : (
        <p>
          把这个布局里的 agent 一次交给
          Continuo：替换旧工具写的内容，先备份，以后可以整批退回。
        </p>
      )}
      {takeover ? (
        revertable && batch ? (
          <>
            {(!incomplete || open) && toggle("预览整批退回")}
            {(incomplete || open) && (
              <Revert batch={batch} round={round} change={change} />
            )}
          </>
        ) : (
          <NotYet>看过差异以后，把所有 agent 整批退回接管前。</NotYet>
        )
      ) : can("local.takeover_preview") === "ready" ? (
        <>
          {toggle("预览接管")}
          {open && <Preview round={round} change={change} />}
        </>
      ) : (
        <WritesOff />
      )}
    </Panel>
  );
}

const Paths = ({ paths }: { paths: string[] }) => (
  <ul className="machine-files">
    {paths.map((path) => (
      <li key={path}>
        <code>{place(path)}</code>
      </li>
    ))}
  </ul>
);

const LEGACY: Record<LegacyEntry["state"], string> = {
  manual_only: "要你自己停用",
  active: "接管时会暂停",
  writing: "正在写，等它结束",
  paused: "已经停了",
  unknown: "看不出停没停",
};

/** Which old content of a file the managed text takes the place of. */
const replacedIn = (r: TakeoverPreview["resources"][number]) =>
  [
    ...r.legacy_blocks_replaced.map((b) => `${oneLine(b.tool)} 写的一段`),
    ...(r.imported_duplicates_removed
      ? [`${r.imported_duplicates_removed} 段已经导入知识库的原文`]
      : []),
  ].join("、");

function Preview({ round, change }: { round: number; change: Change }) {
  const { can } = useConnection();
  const { data, error, loading, reload } = useLoad(`takeover#${round}`, () =>
    patient(() => call<TakeoverPreview>("local.takeover_preview")),
  );
  if (loading) return <p role="status">正在核对所有 agent…</p>;
  if (error)
    return <ErrorNotice error={error} retry={reload} retryLabel="重新预览" />;
  if (!data) return null;
  const files = data.resources
    .filter((r) => r.before_sha256 !== r.after_sha256)
    .map((r) => ({
      ...r,
      change: !r.before_sha256
        ? "create"
        : !r.after_sha256
          ? "remove"
          : "modify",
      note: replacedIn(r),
    }));
  // The same instructions come again among the steps; they belong to the tool.
  const steps = data.manual_steps.filter(
    (step) =>
      !data.legacy_entries.some((e) => step.includes(e.stop_instructions)),
  );
  return (
    <section className="machine-plan" aria-label="接管预览">
      {!data.ready && (
        <div className="notice error">
          <strong>还不能接管，先解决这 {data.blockers.length} 处</strong>
          <ul className="machine-steps">
            {data.blockers.map((blocker, index) => (
              <li key={index}>
                {oneLine(blocker.detail)}
                {blocker.path && <code>{place(blocker.path)}</code>}
              </li>
            ))}
          </ul>
          <button type="button" onClick={reload}>
            重新预览
          </button>
        </div>
      )}
      <h3>一起接管 {data.targets.length} 个</h3>
      <ul className="rows">
        {data.targets.map((target) => (
          <li key={target.id}>
            <span>
              <strong>{agentName(target.agent)}</strong>
              <small>{place(target.home)}</small>
            </span>
            <span className="muted">
              {[
                [target.always_notes, "条常驻"],
                [target.on_demand_notes, "条按需"],
                [[...target.skills, ...target.vendor_skills], "个技能"],
                [target.mcp, "个 MCP"],
              ]
                .filter(([list]) => list.length)
                .map(([list, unit]) => `${list.length} ${unit}`)
                .join(" · ") || "没有内容"}
            </span>
          </li>
        ))}
      </ul>
      <h3>会改这些文件</h3>
      <Files files={files} />
      {data.links.length > 0 && (
        <Fold title={`${data.links.length} 个链接会改指向`}>
          <ul className="machine-files">
            {data.links.map((link) => (
              <li key={link.path}>
                <code>{place(link.path)}</code>
                <small>
                  {link.original_target
                    ? `原来指向 ${place(link.original_target)}`
                    : "原来没有"}
                  {link.new_target
                    ? `，以后指向 ${place(link.new_target)}`
                    : "，以后是普通文件"}
                </small>
              </li>
            ))}
          </ul>
        </Fold>
      )}
      <Effects effects={data.effects} />
      <Degradations items={data.targets.flatMap((t) => t.degradations)} />
      <h3>备份在哪</h3>
      <p>
        {data.backup_root ? (
          <>
            原来的文件会先备份到 <code>{place(data.backup_root)}</code>
          </>
        ) : (
          "原来的文件会先备份，确认后显示具体位置。"
        )}
      </p>
      {data.legacy_entries.length > 0 && (
        <>
          <h3>哪些旧工具要停用</h3>
          <p className="muted">
            Continuo 不会动旧工具的仓库和服务。它们再写回来时，这里会报警。
          </p>
          <ul className="rows">
            {data.legacy_entries.map((entry) => (
              <li key={entry.id}>
                <span>
                  <strong>{oneLine(entry.name)}</strong>
                  <small>{oneLine(entry.stop_instructions)}</small>
                </span>
                <span
                  className={entry.state === "paused" ? "tag done" : "tag warn"}
                >
                  {LEGACY[entry.state]}
                </span>
              </li>
            ))}
          </ul>
        </>
      )}
      <Steps title="还要你自己做" items={steps} />
      <Steps title="接管后要重新加载" items={data.reload_required} />
      {data.unverified_native_capabilities.length > 0 && (
        <Fold title="还没有在真实 agent 上验证过的地方">
          <ul className="machine-steps">
            {data.unverified_native_capabilities.map((u, index) => (
              <li key={index}>{oneLine(u.reason)}</li>
            ))}
          </ul>
        </Fold>
      )}
      {data.ready &&
        (can("local.takeover") === "ready" ? (
          <div className="actions">
            <button
              type="button"
              className="primary"
              disabled={change.busy}
              onClick={() =>
                void change.run<TakenOver>(
                  "local.takeover",
                  { plan: data.plan },
                  (done) => <TakenOverReceipt done={done} />,
                )
              }
            >
              接管这 {data.targets.length} 个
            </button>
          </div>
        ) : (
          <WritesOff />
        ))}
    </section>
  );
}

function TakenOverReceipt({ done }: { done: TakenOver }) {
  return (
    <>
      <strong>接管完成，写了 {done.written_paths.length} 个文件</strong>
      <p>
        原来的文件备份在 <code>{place(done.backup_path)}</code>
      </p>
      <Steps title="接下来要你自己做" items={done.manual_steps} />
      <Steps title="要重新加载" items={done.reload_required} />
      <Fold title="接管编号">
        <code>{done.batch_id}</code>
      </Fold>
    </>
  );
}

/**
 * The whole batch back to before the takeover. A file something else changed since is never
 * overwritten: the person either puts it back, or says for that one file that it stays.
 */
function Revert({
  batch,
  round,
  change,
}: {
  batch: string;
  round: number;
  change: Change;
}) {
  const { can } = useConnection();
  const [keep, setKeep] = useState<string[]>([]);
  // A changed choice is a new preview; the files stay listed while it loads.
  const [seen, setSeen] = useState<string[]>([]);
  const kept = [...keep].sort();
  const params = { batch, ...(kept.length ? { keep: kept } : {}) };
  const { data, error, loading, reload } = useLoad(
    `${JSON.stringify(params)}#${round}`,
    async () => {
      const preview = await patient(() =>
        call<RevertPreview>(REVERT_PREVIEW, params),
      );
      setSeen((old) => [
        ...new Set([
          ...old.filter((path) => kept.includes(path)),
          ...preview.external_conflicts,
        ]),
      ]);
      return preview;
    },
  );
  return (
    <section className="machine-plan" aria-label="整批退回预览">
      {seen.length > 0 && (
        <fieldset className="machine-choices" disabled={change.busy}>
          <legend>接管以后，这些文件被别的程序改过</legend>
          <p>
            Continuo
            不会覆盖它们。可以把文件改回接管后的样子再点「重新核对」，也可以逐个勾选保留现状。
          </p>
          {seen.map((path) => (
            <label key={path}>
              <input
                type="checkbox"
                checked={keep.includes(path)}
                onChange={(event) =>
                  setKeep(
                    event.target.checked
                      ? [...keep, path]
                      : keep.filter((p) => p !== path),
                  )
                }
              />
              <span>
                保留现状 <code>{place(path)}</code>
              </span>
            </label>
          ))}
          <p className="muted">
            保留现状的文件以后不归 Continuo 管，备份仍然留着。
          </p>
          <div className="actions">
            <button type="button" onClick={reload}>
              重新核对
            </button>
          </div>
        </fieldset>
      )}
      {loading && <p role="status">正在预览…</p>}
      {!!error && (
        <ErrorNotice error={error} retry={reload} retryLabel="重新预览" />
      )}
      {data && (
        <>
          <h3>会恢复成接管前的文件</h3>
          <Files files={data.restore_paths.map((path) => ({ path }))} />
          {data.legacy_entries_to_restore.length > 0 && (
            <p>
              会重新启用：
              {data.legacy_entries_to_restore
                .map((e) => oneLine(e.name))
                .join("、")}
            </p>
          )}
          <Effects effects={data.effects} />
          {!data.ready ? (
            <p className="muted">上面被改过的文件都有了决定，才能整批退回。</p>
          ) : can("local.takeover_revert") === "ready" ? (
            <div className="actions">
              <button
                type="button"
                className="primary"
                disabled={change.busy}
                onClick={() =>
                  void change.run<Reverted>(
                    "local.takeover_revert",
                    { ...params, plan: data.plan },
                    (done) => (
                      <>
                        <strong>
                          已整批退回，恢复了 {done.restored_paths.length} 个文件
                        </strong>
                        {kept.length > 0 && (
                          <p>
                            保留现状、以后不归 Continuo 管：
                            {kept.map(place).join("、")}
                          </p>
                        )}
                        <p>
                          备份还在 <code>{place(done.backup_preserved)}</code>
                        </p>
                      </>
                    ),
                  )
                }
              >
                整批退回接管前
              </button>
            </div>
          ) : (
            <WritesOff />
          )}
        </>
      )}
    </section>
  );
}
