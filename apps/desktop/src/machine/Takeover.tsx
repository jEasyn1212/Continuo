import { useEffect, useRef, useState } from "react";
import {
  call,
  Effects,
  ErrorNotice,
  ServiceError,
  Files,
  Fold,
  Listed,
  nothingToTake,
  NotYet,
  OldLinks,
  oneLine,
  Skipped,
  Panel,
  PathText,
  patient,
  Said,
  skipParams,
  type TakenOver,
  TakeoverPlan,
  type TakeoverPreview,
  useConnection,
  useLinkChoice,
  useLoad,
  useReopen,
  useTitle,
  type EditedCopy,
} from "../common";
import { useChange, type Change } from "./change";
import { Outcome, time, WritesOff } from "./parts";
import { givenBack } from "./states";
import type {
  MachineStatus,
  Reverted,
  RevertPreview,
  TakeoverStatus,
} from "./types";

/** What an old tool left: the start and end marker of one block are one thing. */
const traceOf = (marker: string) =>
  /^<!--\s*(.+?)(?::(?:start|end))?\s*-->$/.exec(marker)?.[1] ?? marker;

/** An old tool wrote into a file Continuo took over: shown before everything else. */
export function Alerts({ takeover }: { takeover: Partial<TakeoverStatus> }) {
  const { can } = useConnection();
  const title = useTitle();
  // One row per file, however often and by however many markers it was noticed.
  const files = new Map<string, Set<string>>();
  const tools = new Map<string, string>();
  for (const { path, marker, tool, stop } of takeover.alerts ?? []) {
    files.set(path, (files.get(path) ?? new Set()).add(traceOf(marker)));
    if (tool && stop) tools.set(tool, stop);
  }
  if (!files.size) return null;
  const paused = takeover.paused_targets ?? [];
  return (
    <section className="notice error" role="alert" aria-label="旧工具写回">
      <strong>旧工具又写了 Continuo 接管的文件</strong>
      {paused.length > 0 && (
        <p>
          为了不和它来回覆盖，这些落点先不自动写：
          {paused.map(title).join("、")}。别的落点照常。
        </p>
      )}
      <ul className="files">
        {[...files].map(([path, traces]) => (
          <li key={path}>
            <PathText path={path} />
            <small>又出现了 {[...traces].map(oneLine).join("、")}</small>
          </li>
        ))}
      </ul>
      {tools.size > 0 && (
        <ul className="bullets">
          {[...tools].map(([tool, stop]) => (
            <li key={tool}>
              写它的是 {tool}：{stop}。
            </li>
          ))}
        </ul>
      )}
      <p>
        先停掉写它的旧工具，再从文件里删掉它写的那一段，然后同步一次，就会继续自动写。
        {can("local.takeover_revert_preview") === "ready" &&
          "也可以在下面整批退回接管前。"}
      </p>
    </section>
  );
}

/** 一起接管: one complete plan for every agent, and taking the whole batch back. */
export function Takeover({
  status,
  round,
  reread,
  wanted,
}: {
  status: MachineStatus | undefined;
  round: number;
  reread: () => void;
  /** Goes up when a landing above asks for the takeover plan. */
  wanted: number;
}) {
  const { can } = useConnection();
  const title = useTitle();
  const takeover = status?.takeover;
  const change = useChange(reread, status && [takeover]);
  const incomplete = takeover?.revert_incomplete;
  const active = takeover?.active;
  // The record stays after a batch was taken back: only a batch in force means taken over.
  const batch = incomplete?.batch_id ?? active?.batch_id;
  // Which preview is open: finishing one must not open the opposite one.
  const which = batch ?? "takeover";
  const [opened, setOpened] = useState<string | null>(null);
  const open = opened === which;
  // A later import may have brought in what an agent still has as files of its own.
  const more = `more ${which}`;
  const back = takeover?.given_back ?? [];
  // Not written until they are taken over, also where the files are the library's already.
  const due = (status?.targets ?? [])
    .filter((row) => row.abandoned || givenBack(status, row.target))
    .map((row) => row.target);
  const panel = useRef<HTMLDivElement>(null);
  const plan = active ? more : which;
  const asked = useRef(wanted);
  useEffect(() => {
    if (asked.current === wanted) return;
    asked.current = wanted;
    setOpened(plan);
    panel.current?.scrollIntoView?.({ block: "start" });
  }, [wanted, plan]);
  const revertable = can("local.takeover_revert_preview") === "ready";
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
    <div ref={panel}>
      <Panel
        title="接管"
        aside={
          incomplete ? (
            <span className="tag warn">退回没有做完</span>
          ) : active ? (
            <span className="tag done">已接管</span>
          ) : (
            back.length > 0 && <span className="tag">已退回</span>
          )
        }
      >
        <Outcome change={change} />
        {takeover?.lost && (
          <div className="notice error" role="alert">
            <strong>这台电脑的接管记录不见了，先不写任何落点</strong>
            <p>
              这里接管过，但分不清哪些落点你已经退回，所以同步照常，agent
              的文件一个都不动。可以从备份放回状态目录里的
              takeover/state.json，也可以在这里重新接管。
            </p>
          </div>
        )}
        {!!takeover?.edited_copies?.length && (
          <div className="notice" role="group" aria-label="被改过的固定副本">
            <strong>这些链接指向的固定副本被改过，改动没有进知识库</strong>
            <p>
              退回接管时，指向知识库的链接改成指向一份固定副本。在那里改的内容只在这台电脑上，不会同步。要长期留着，到知识库页改同一条内容。
            </p>
            <Paths
              paths={takeover.edited_copies.flatMap((c) => [
                c.link,
                ...c.files,
              ])}
            />
          </div>
        )}
        {incomplete ? (
          <div className="notice error">
            <strong>上次退回没有做完，两边的自动写入都停着</strong>
            <p>
              {time(incomplete.recorded_at)}
              ，下面的文件没能退回去，Continuo
              没有覆盖它们。逐个决定以后，就能把剩下的退完。
            </p>
            <Paths paths={incomplete.paths} />
            {incomplete.reason && (
              <Fold title="当时的原因">
                <p>
                  <Said text={incomplete.reason} />
                </p>
              </Fold>
            )}
          </div>
        ) : active ? (
          <>
            <p>
              {time(active.created_at)} 接管了{" "}
              {active.targets.map(title).join("、")}
              ，现在由 Continuo 写它们的配置。
            </p>
            <p className="muted">
              接管前的文件备份在 <PathText path={active.backup_path} />
            </p>
          </>
        ) : back.length > 0 ? (
          <p>
            你退回了接管。{back.map((row) => title(row.target)).join("、")}{" "}
            先不自动写，知识库照常同步。要恢复，在上面逐个重新应用，或者在这里重新接管。
          </p>
        ) : (
          <p>
            把这个布局里的 agent 一次交给
            Continuo：替换旧工具写的内容，先备份，以后可以整批退回。
          </p>
        )}
        {batch ? (
          revertable ? (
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
            {toggle(back.length > 0 ? "预览重新接管" : "预览接管")}
            {open && <Preview due={due} round={round} change={change} />}
          </>
        ) : (
          <WritesOff />
        )}
        {active && !incomplete && can("local.takeover_preview") === "ready" && (
          <>
            <p className="muted">
              后来又导入过 agent 里原有的内容，或者新接了
              agent：再接管一次，把原来的那份换成知识库里的。退回时先退最近一次，再退上一次。
            </p>
            <div className="actions">
              <button
                type="button"
                aria-expanded={opened === more}
                onClick={() => setOpened(opened === more ? null : more)}
              >
                {opened === more ? "收起接管计划" : "再接管一次"}
              </button>
            </div>
            {opened === more && (
              <Preview again due={due} round={round} change={change} />
            )}
          </>
        )}
      </Panel>
    </div>
  );
}

const Paths = ({ paths }: { paths: string[] }) => (
  <ul className="files">
    {paths.map((path) => (
      <li key={path}>
        <PathText path={path} />
      </li>
    ))}
  </ul>
);

function Preview({
  again,
  due,
  round,
  change,
}: {
  again?: boolean;
  /** The landings nothing is written to until they are taken over. */
  due: string[];
  round: number;
  change: Change;
}) {
  const { can } = useConnection();
  const title = useTitle();
  const [agents, setAgents] = useState<string[]>([]);
  const skip = { agents, set: setAgents };
  const choice = useLinkChoice();
  const params = { ...skipParams(skip), ...choice.params };
  const { data, error, loading, reload } = useLoad(
    `takeover#${round}#${JSON.stringify(params)}`,
    () =>
      patient(() => call<TakeoverPreview>("local.takeover_preview", params)),
  );
  const links = (
    <OldLinks choice={choice} plan={data} busy={change.busy} again={reload} />
  );
  if (loading || !choice.settled)
    return (
      <>
        {links}
        <p role="status">正在核对所有 agent…</p>
      </>
    );
  if (error)
    return (
      <>
        {links}
        <ErrorNotice error={error} retry={reload} retryLabel="重新预览" />
      </>
    );
  if (!data) return null;
  const same = nothingToTake(data);
  const resumed = data.targets.filter((t) => due.includes(t.id));
  if (again && same && !resumed.length)
    return (
      <>
        <p role="status">没有要换的，agent 的文件已经和知识库一致。</p>
        <Skipped plan={data} skip={skip} />
      </>
    );
  return (
    <>
      {links}
      {same && resumed.length > 0 && (
        <p role="status">
          {resumed.map((t) => title(t.id)).join("、")}{" "}
          的文件不用改，只是重新开始由 Continuo 管。
        </p>
      )}
      <TakeoverPlan
        plan={data}
        skip={skip}
        retry={
          <button type="button" onClick={reload}>
            重新预览
          </button>
        }
      />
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
                  { ...params, plan: data.plan },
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
    </>
  );
}

function TakenOverReceipt({ done }: { done: TakenOver }) {
  const reopen = useReopen();
  return (
    <>
      <strong>接管完成，写了 {done.written_paths.length} 个文件</strong>
      <p>
        原来的文件备份在 <PathText path={done.backup_path} />
      </p>
      <Listed title="接下来要你自己做" items={done.manual_steps} />
      <Listed title="要重新加载" items={done.reload_required.map(reopen)} />
      <Fold title="接管编号">
        <code>{done.batch_id}</code>
      </Fold>
    </>
  );
}

/**
 * The whole batch back to before the takeover. A file something else changed since is never
 * overwritten: the person either puts it back, or says for that one file that it stays. The same
 * for a place that cannot be written now, which is not called changed.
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
  const title = useTitle();
  const [fates, setFates] = useState<Record<string, "keep" | "restore">>({});
  // A changed choice is a new preview; the files stay listed while it loads.
  const [seen, setSeen] = useState<
    { path: string; back: boolean; reason?: string }[]
  >([]);
  const [copies, setCopies] = useState<Record<string, "edited" | "original">>(
    {},
  );
  const [touched, setTouched] = useState<EditedCopy[]>([]);
  // Only what the last preview still asks about: anything else would be refused.
  const decided = (fate: "keep" | "restore") =>
    seen
      .filter(({ path }) => fates[path] === fate)
      .map(({ path }) => path)
      .sort();
  const kept = decided("keep");
  const back = decided("restore");
  const chosen = Object.fromEntries(
    touched.flatMap(({ link }) =>
      copies[link] ? [[link, copies[link]] as const] : [],
    ),
  );
  const params = {
    batch,
    ...(kept.length ? { keep: kept } : {}),
    ...(back.length ? { restore: back } : {}),
    ...(Object.keys(chosen).length ? { copies: chosen } : {}),
  };
  const { data, error, loading, reload } = useLoad(
    `${JSON.stringify(params)}#${round}`,
    async () => {
      const preview = await patient(() =>
        call<RevertPreview>("local.takeover_revert_preview", params),
      ).catch((failed) => {
        // A chosen file was put back by hand: there is nothing to choose for it any more.
        if (failed instanceof ServiceError && failed.code === "invalid_params")
          setFates({});
        throw failed;
      });
      const reasonOf = (
        rows: { path: string; reason?: string }[] = [],
        path = "",
      ) => rows.find((row) => row.path === path)?.reason;
      setSeen((old) =>
        preview.external_conflicts.map((path) => ({
          path,
          back: !!preview.restorable?.includes(path),
          reason:
            reasonOf(preview.unwritable, path) ??
            // Once it is kept nothing is in its way any more.
            (kept.includes(path) ? reasonOf(old, path) : undefined),
        })),
      );
      setTouched(preview.edited_copies ?? []);
      return preview;
    },
  );
  const locked = seen.filter(({ reason }) => reason);
  const edited = seen.filter(({ reason }) => !reason);
  const stands = locked.map(({ path, reason = "" }) => (
    <label key={path}>
      <input
        type="checkbox"
        checked={fates[path] === "keep"}
        onChange={(event) => {
          const { [path]: _, ...others } = fates;
          setFates(
            event.target.checked ? { ...others, [path]: "keep" } : others,
          );
        }}
      />
      <span>
        保留现状 <PathText path={path} />
        <small>
          <Said text={reason} />
        </small>
      </span>
    </label>
  ));
  const stopped = data?.legacy_entries_to_restore ?? [];
  const byHand = data?.legacy_entries_manual ?? [];
  // Besides the chosen files: directories that something else has put files into.
  const stays = data?.kept.filter((path) => !kept.includes(path)) ?? [];
  // A link that will point at a fixed copy is listed there, not as put back.
  const restored =
    data?.restore_paths.filter((path) => !data.fixed_links?.includes(path)) ??
    [];
  return (
    <section className="plan" aria-label="整批退回预览">
      {edited.length > 0 && (
        <fieldset className="machine-choices" disabled={change.busy}>
          <legend>接管以后，这些文件被别的程序改过</legend>
          <p>
            你没选以前，Continuo
            不会覆盖它们。逐个选留哪一份，也可以自己把文件改回接管后的样子再点「重新核对」。
          </p>
          {edited.map(({ path, back }) => (
            <fieldset key={path} className="machine-choices">
              <legend>
                <PathText path={path} />
              </legend>
              {(
                [
                  ["keep", "留现在的"],
                  ["restore", "换回接管前的"],
                ] as const
              ).map(
                ([fate, label]) =>
                  (fate === "keep" || back) && (
                    <label key={fate}>
                      <input
                        type="radio"
                        name={`fate ${path}`}
                        checked={fates[path] === fate}
                        onChange={() => setFates({ ...fates, [path]: fate })}
                      />
                      <span>{label}</span>
                    </label>
                  ),
              )}
              {!back && (
                <p className="muted">
                  这一处不能直接换回去，只能留着，或者自己改回去。
                </p>
              )}
            </fieldset>
          ))}
          <p className="muted">
            留现在的，以后不归 Continuo
            管，备份仍然留着；换回接管前的，现在的内容也在本机留一份备份。
          </p>
        </fieldset>
      )}
      {locked.length > 0 && (
        <fieldset className="machine-choices" disabled={change.busy}>
          <legend>这些位置现在写不了</legend>
          <p>
            照每一处写的办法处理好，再点「重新核对」。也可以逐个勾选保留现状，其余的照常退回。
          </p>
          {stands}
          <p className="muted">
            保留现状的内容还由 Continuo 记着，处理好以后可以重新接管。
          </p>
        </fieldset>
      )}
      {seen.length > 0 && (
        <div className="actions">
          <button type="button" disabled={change.busy} onClick={reload}>
            重新核对
          </button>
        </div>
      )}
      {touched.map((one) => (
        <fieldset
          key={one.link}
          className="machine-choices"
          disabled={change.busy}
        >
          <legend>这个链接的固定副本被改过</legend>
          <p>
            <PathText path={one.link} />{" "}
            指向上次退回时留的一份副本。这些文件和那时不一样，改动没有进知识库：
          </p>
          <Paths paths={one.files} />
          {(
            [
              ["edited", "留着现在的内容"],
              ["original", "换回原来的内容，改过的那份留在原处"],
            ] as const
          ).map(([value, label]) => (
            <label key={value}>
              <input
                type="radio"
                name={`copy ${one.link}`}
                checked={copies[one.link] === value}
                onChange={() => setCopies({ ...copies, [one.link]: value })}
              />
              <span>{label}</span>
            </label>
          ))}
        </fieldset>
      ))}
      {loading && <p role="status">正在预览…</p>}
      {!!error && (
        <ErrorNotice error={error} retry={reload} retryLabel="重新预览" />
      )}
      {data && (
        <>
          {!!data.taken_back?.length && (
            <>
              <h3>上次写到一半停了，要先恢复这些文件</h3>
              <p className="muted">
                你确认退回以后，先把它们恢复成那次写入以前的样子，再接着退回。现在只是预览，什么都没动。
              </p>
              <Paths paths={data.taken_back} />
            </>
          )}
          {(restored.length > 0 || !data.fixed_links?.length) && (
            <>
              <h3>会恢复成接管前的文件</h3>
              <Files
                files={restored.map((path) => ({ path }))}
                empty="没有文件要恢复。"
              />
            </>
          )}
          {data.already_restored.length > 0 && (
            <Fold
              title={`${data.already_restored.length} 个已经是接管前的样子`}
            >
              <Paths paths={data.already_restored} />
            </Fold>
          )}
          {stays.length > 0 && (
            <>
              <h3>里面有别的内容，会留着的文件夹</h3>
              <Paths paths={stays} />
            </>
          )}
          {stopped.length > 0 && (
            <p>会重新启用：{stopped.map((e) => oneLine(e.name)).join("、")}</p>
          )}
          {byHand.length > 0 && (
            <p className="muted">
              {`${byHand.map((e) => oneLine(e.name)).join("、")} 要你自己运行，Continuo 不会替你运行它们。`}
            </p>
          )}
          {!!data.gives_back?.length && (
            <p>
              退回以后，{data.gives_back.map(title).join("、")}{" "}
              先不自动写，知识库照常同步。重新应用或者重新接管以后才恢复。
            </p>
          )}
          {data.read_along?.map((said) => (
            <p key={said} className="warn-text">
              <Said text={said} />
            </p>
          ))}
          {!!data.fixed_links?.length && (
            <>
              <h3>会改为指向一份固定副本的链接</h3>
              <p className="muted">
                它们原来指向知识库的文件夹。内容和接管前一样，以后同步也不会改变它。
              </p>
              <Paths paths={data.fixed_links} />
            </>
          )}
          <Effects effects={data.effects} />
          {!data.ready ? (
            <p className="muted">
              上面列出的都处理好或者有了决定，才能整批退回。
            </p>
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
                    (done) => {
                      const waits = (path: string) =>
                        locked.some((row) => row.path === path);
                      const waiting = done.kept_paths.filter(waits);
                      const left = done.kept_paths.filter((p) => !waits(p));
                      return (
                        <>
                          <strong>
                            已整批退回，恢复了 {done.restored_paths.length}{" "}
                            个文件
                          </strong>
                          {left.length > 0 && (
                            <>
                              <p>保留现状、以后不归 Continuo 管：</p>
                              <Paths paths={left} />
                            </>
                          )}
                          {waiting.length > 0 && (
                            <>
                              <p>
                                当时写不了、保留现状的，处理好以后可以重新接管：
                              </p>
                              <Paths paths={waiting} />
                            </>
                          )}
                          {done.replaced?.map(({ path, backup }) => (
                            <p key={path}>
                              <PathText path={path} /> 换回了接管前的
                              {backup && (
                                <>
                                  ，换掉的内容在 <PathText path={backup} />
                                </>
                              )}
                            </p>
                          ))}
                          {!!data.gives_back?.length && (
                            <p>
                              {data.gives_back.map(title).join("、")}{" "}
                              先不自动写。要恢复，重新应用或者重新接管。
                            </p>
                          )}
                          {done.apply?.error && (
                            <p>
                              知识库在这台电脑上还没跟到最新，下次同步会再试。
                            </p>
                          )}
                          <p>
                            备份还在 <PathText path={done.backup_preserved} />
                          </p>
                        </>
                      );
                    },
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
