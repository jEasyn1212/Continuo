import { useEffect, useState } from "react";
import {
  call,
  ErrorNotice,
  Effects,
  ServiceError,
  Files,
  Fold,
  Listed,
  nothingToTake,
  NotYet,
  OldLinks,
  oneLine,
  Skipped,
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
  type EditedCopy,
} from "../../common";
import { useChange, type Change } from "../../common/machine/change";
import { Outcome, WritesOff } from "../../common/machine/parts";
import { givenBack } from "../../common/machine/states";
import type { Reverted, RevertPreview } from "../../common/machine/types";
import { useAgents } from "../../common";
import { useMachine, useConfigName, useRefresh } from "../../data";
import {
  Part,
  Setting,
  Reused,
  Button,
  Icon,
  Bones,
  Empty,
  timeText,
} from "../../design";
import { to } from "../../shell/route";
import { FileTree } from "../../common/FileTree";
import { Left } from "../../common/machine/Left";
import { Alerts } from "./Alerts";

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
  round: string;
  change: Change;
}) {
  const { can } = useConnection();
  const title = useConfigName();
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
        <p role="status">没有要换的，agent 的文件已经和库一致。</p>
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
        handover
        plan={data}
        renderFiles={(files) => (
          <FileTree
            name={title}
            files={files}
            targets={data.targets.map((t) => t.id)}
          />
        )}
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
              <Icon name="finger" /> 换过去（{data.targets.length} 份）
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
      <strong>交接完成，写了 {done.written_paths.length} 个文件</strong>
      <p>
        原来的文件备份在 <PathText path={done.backup_path} />
      </p>
      <Listed title="接下来要你自己做" items={done.manual_steps} />
      <Listed title="要重新加载" items={done.reload_required.map(reopen)} />
      <Fold title="交接编号">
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
  onDone,
}: {
  batch: string;
  round: string;
  change: Change;
  /** 还原成了：这一批没有了，别再预览它。 */
  onDone: () => void;
}) {
  const { can } = useConnection();
  const title = useConfigName();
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
    <section className="plan" aria-label="全部还原预览">
      {edited.length > 0 && (
        <fieldset className="machine-choices" disabled={change.busy}>
          <legend>交接以后，这些文件被别的程序改过</legend>
          <p>
            你没选以前，Continuo
            不会覆盖它们。逐个选留哪一份，也可以自己把文件改回交接后的样子再点「重新核对」。
          </p>
          {edited.map(({ path, back }) => (
            <fieldset key={path} className="machine-choices">
              <legend>
                <PathText path={path} />
              </legend>
              {(
                [
                  ["keep", "留现在的"],
                  ["restore", "换回交接前的"],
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
            管，备份仍然留着；换回交接前的，现在的内容也在本机留一份备份。
          </p>
        </fieldset>
      )}
      {locked.length > 0 && (
        <fieldset className="machine-choices" disabled={change.busy}>
          <legend>这些位置现在写不了</legend>
          <p>
            照每一处写的办法处理好，再点「重新核对」。也可以逐个勾选保留现状，其余的照常还原。
          </p>
          {stands}
          <p className="muted">
            保留现状的内容还由 Continuo 记着，处理好以后可以再交接一次。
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
            指向上次还原时留的一份副本。这些文件和那时不一样，改动没有进库：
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
                你确认还原以后，先把它们恢复成那次写入以前的样子，再接着还原。现在只是预览，什么都没动。
              </p>
              <Paths paths={data.taken_back} />
            </>
          )}
          {(restored.length > 0 || !data.fixed_links?.length) && (
            <>
              <Fold title={`换回交接前的样子 · ${restored.length} 个文件`}>
                <Files
                  files={restored.map((path) => ({ path }))}
                  empty="没有文件要恢复。"
                />
              </Fold>
            </>
          )}
          {data.already_restored.length > 0 && (
            <Fold
              title={`${data.already_restored.length} 个已经是交接前的样子`}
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
              还原以后，{data.gives_back.map(title).join("、")}{" "}
              先不自动写，库照常同步。重新写进 agent 或者再交接一次以后才恢复。
            </p>
          )}
          {!!data.read_along?.length && (
            <Fold
              title={`还会影响其他配置读到的内容 · ${data.read_along.length} 处`}
            >
              {data.read_along.map((said) => (
                <p key={said}>
                  <Said text={said} />
                </p>
              ))}
            </Fold>
          )}
          {!!data.fixed_links?.length && (
            <>
              <h3>会改为指向一份固定副本的链接</h3>
              <p className="muted">
                它们原来指向库的文件夹。内容和交接前一样，以后同步也不会改变它。
              </p>
              <Paths paths={data.fixed_links} />
            </>
          )}
          <Effects effects={data.effects} />
          {!data.ready ? (
            <p className="muted">
              上面列出的都处理好或者有了决定，才能全部还原。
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
                      onDone();
                      const waits = (path: string) =>
                        locked.some((row) => row.path === path);
                      const waiting = done.kept_paths.filter(waits);
                      const left = done.kept_paths.filter((p) => !waits(p));
                      return (
                        <>
                          <strong>
                            已全部还原，恢复了 {done.restored_paths.length}{" "}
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
                                当时写不了、保留现状的，处理好以后可以再交接一次：
                              </p>
                              <Paths paths={waiting} />
                            </>
                          )}
                          {done.replaced?.map(({ path, backup }) => (
                            <p key={path}>
                              <PathText path={path} /> 换回了交接前的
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
                              现在归你自己和原来的工具写，Continuo
                              不写。要再交给它，点「再交接一次」。
                            </p>
                          )}
                          {done.apply?.error && (
                            <p>库在这台电脑上还没跟到最新，下次同步会再试。</p>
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
                <Icon name="finger" /> 全部还原到交接之前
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

export function Handover() {
  const machine = useMachine();
  const { layout, layoutsError, loading } = useAgents();
  const { when, refresh } = useRefresh();
  const [round, bump] = useState(0);
  useEffect(() => bump((r) => r + 1), [when]);
  const { can } = useConnection();
  const status = machine.data;
  const takeover = status?.takeover;
  const active = takeover?.active;
  const incomplete = takeover?.revert_incomplete;
  const batch = incomplete?.batch_id ?? active?.batch_id;
  // 刚还原完，手上这份状态还是还原以前读的：不照它说归谁写，也不再预览那一批。
  const [before, setBefore] = useState<typeof status>();
  const settling = !!status && status === before;
  const back = takeover?.given_back ?? [];
  const due = (status?.targets ?? [])
    .filter((row) => row.abandoned || givenBack(status, row.target))
    .map((row) => row.target);
  const title = useConfigName();
  const change = useChange(refresh, status && [takeover]);
  const [opened, setOpened] = useState<string | null>(null);
  const choice = batch ? "more " + batch : "take";
  const toggle = (id: string, label: string) => (
    <Button
      disabled={change.busy}
      aria-expanded={opened === id}
      onClick={() => setOpened(opened === id ? null : id)}
    >
      {opened === id ? "收起" : label}
    </Button>
  );
  const error = layoutsError || machine.error;
  const blocked = !!error || !!status?.interrupted;
  const reverting = !!batch && (!!incomplete || opened === batch);
  const preview = can("local.takeover_preview") === "ready";
  const revert = can("local.takeover_revert_preview") === "ready";
  return (
    <>
      {change.result && (
        <Reused>
          <Outcome change={change} />
        </Reused>
      )}
      {!!error && (
        <Reused>
          <ErrorNotice error={error} retry={refresh} />
        </Reused>
      )}
      {!status &&
        !error &&
        (loading || machine.loading ? (
          <Bones rows={3} />
        ) : !layout ? (
          <Empty
            title="还没选用哪一套"
            actions={
              <a href={to("settings", "plan")} className="btn sec">
                去选一套
              </a>
            }
          />
        ) : (
          <Reused>
            <WritesOff />
          </Reused>
        ))}
      {status?.interrupted && (
        <a className="link" href={to("todo")}>
          上次写到一半停了，先去待处理收好
        </a>
      )}
      {layout && status && !status.interrupted && (
        <>
          <Part title="agent 的配置现在归谁写">
            {takeover?.lost && (
              <p className="mark" role="alert">
                交接记录不见了，所有配置先不写，库照常同步。可以从备份放回状态目录里的
                takeover/state.json，也可以在这里重新交接。
              </p>
            )}
            {takeover && <Alerts takeover={takeover} />}
            {!!takeover?.edited_copies?.length && (
              <div className="notice">
                还原时留下的固定副本改过，只在这台电脑上。要长期留着，请在库里改同一条。
                <Paths
                  paths={takeover.edited_copies.flatMap((c) => [
                    c.link,
                    ...c.files,
                  ])}
                />
              </div>
            )}
            {settling ? (
              !error && <p role="status">正在看现在归谁写…</p>
            ) : incomplete ? (
              <div className="notice" role="alert">
                <strong>上次还原没有做完，两边都先不自动写</strong>
                <p>
                  {timeText(incomplete.recorded_at)}，这些文件没能还原，Continuo
                  没有覆盖它们。逐个决定后再继续。
                </p>
                <Paths paths={incomplete.paths} />
                {incomplete.reason && (
                  <Fold title="当时的原因">
                    <Said text={incomplete.reason} />
                  </Fold>
                )}
              </div>
            ) : (
              <>
                <Setting
                  name={
                    active
                      ? `${active.targets.length} 份归 Continuo 写`
                      : back.length
                        ? "归你自己和原来的工具写"
                        : "把这套配置交给 Continuo"
                  }
                  about={
                    active ? (
                      <>
                        {active.targets.map(title).join("、")}，
                        {timeText(active.created_at)} 交接。那时的备份在{" "}
                        <PathText path={active.backup_path} />
                      </>
                    ) : back.length ? (
                      `${back.map((row) => title(row.target)).join("、")}。已经还原到交接之前，Continuo 不写它们，库照常同步。要再交给 Continuo，可以逐份重新写进 agent，也可以再交接一次。`
                    ) : (
                      "先备份，再替换旧工具写的内容。以后可以一起还原。"
                    )
                  }
                >
                  {!blocked &&
                    preview &&
                    toggle(
                      choice,
                      active || back.length ? "再交接一次" : "看看会怎么变…",
                    )}
                </Setting>
                {!blocked && !preview && (
                  <Reused>
                    <WritesOff />
                  </Reused>
                )}
                {!blocked && opened === choice && preview && (
                  <Reused>
                    {active && (
                      <p>
                        新收进来的配置也会一起换。还原时先还原最近一次，再还原上一次。
                      </p>
                    )}
                    <Preview
                      key={choice}
                      again={!!active}
                      due={due}
                      round={when}
                      change={change}
                    />
                  </Reused>
                )}
              </>
            )}
          </Part>
          {batch && !settling && (
            <Part title="还原到交接之前">
              {!incomplete && active && (
                <Setting
                  name={`把这 ${active.targets.length} 份一起换回去`}
                  about="换回以后 Continuo 不再写它们，你的内容和同步都不受影响。"
                >
                  {!blocked && revert && toggle(batch, "看看会怎么变…")}
                </Setting>
              )}
              {!revert && <NotYet>看过差异后，全部还原到交接之前。</NotYet>}
              {!blocked && revert && reverting && (
                <Reused>
                  <Revert
                    key={batch}
                    batch={batch}
                    round={when}
                    change={change}
                    onDone={() => setBefore(status)}
                  />
                </Reused>
              )}
            </Part>
          )}
          {!blocked && (
            <div className="reused hand-left">
              <Left
                status={status}
                present={layout.targets.map((t) => t.id)}
                round={round}
                reread={refresh}
              />
            </div>
          )}
        </>
      )}
    </>
  );
}
