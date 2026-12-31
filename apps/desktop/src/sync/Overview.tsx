import { useState, type FormEvent } from "react";
import {
  Damaged,
  type Beside,
  besideStep,
  besideText,
  byWaiting,
  call,
  countsOf,
  cutShort,
  describeError,
  ErrorNotice,
  mergedText,
  oneLine,
  outcomeUnknown,
  Unknown,
  NotYet,
  Panel,
  PathText,
  Said,
  patient,
  rightNow,
  SaveStates,
  StillOld,
  saveStates,
  ServiceError,
  SYNCS_ITSELF,
  useConnection,
  useShell,
  visible,
  type LastCheck,
  type LocalStatus,
  LinksInTheWay,
  UnreachedLandings,
} from "../common";
import { Can, Outcome, useChange, type Change } from "../common/sync/change";
import {
  duration,
  mayBeRead,
  useEntryName,
  findingsOf,
  ruleText,
  time,
  type DeviceList,
  type Finding,
  type HeldList,
  type RepairAction,
  type RunReport,
  type Settled,
  type Status,
  type Unfinished,
  waitingCounts,
} from "../common/sync/model";
import { NotSkipped, Slips } from "../pages/sync/history";
import { runText, settledText } from "../common/sync/runText";

export type TabId = "overview" | "waiting" | "records" | "devices";

export function Overview({
  status,
  local,
  held,
  loading,
  devices,
  last,
  openTab,
  reread,
}: {
  status: Status;
  local?: LocalStatus;
  held?: HeldList;
  /** `held` is still being read. */
  loading: boolean;
  devices?: DeviceList;
  /** The last look the App took by itself. */
  last: LastCheck | null;
  openTab: (tab: TabId) => void;
  reread: () => void;
}) {
  const sync = useChange(reread);
  const [report, setReport] = useState<RunReport | null>(null);
  const failure = sync.result?.kind === "failed" ? sync.result.error : null;
  // Only an answer of the service says there is no remote; not having pushed yet does not.
  const noRemote =
    status.remote_configured === false ||
    (status.remote_configured === undefined &&
      report !== null &&
      report.remote === null);

  const start = async () => {
    setReport(null);
    const outcome = await sync.change(async () => {
      const outcome = await sync.run<RunReport>("sync.run");
      return outcome.status === "failed"
        ? { ...outcome, error: await located(outcome.error) }
        : outcome;
    }, runText);
    if (outcome?.status === "done") setReport(outcome.data);
  };
  const check = () => {
    setReport(null);
    // Reads only, but it ends the same ways a sync does.
    return sync.change(
      () =>
        call("sync.check").then(
          (data) => ({ status: "done" as const, data }),
          (error: unknown) => ({ status: "failed" as const, error }),
        ),
      "检查通过，没有不该进仓库的内容。",
    );
  };

  const waits = held?.held ?? (status.held.length ? undefined : []);
  // Why the last round wrote nothing, unless an answer below says it already.
  const whole =
    !status.last_error?.landings.length &&
    !failure &&
    !last?.error &&
    !report?.apply.error &&
    status.last_error;
  return (
    <>
      <SaveStates states={saveStates(status, local, waits)} />
      <Todos
        status={status}
        held={held}
        loading={loading}
        devices={devices}
        openTab={openTab}
        failure={failure}
        told={!!whole}
        start={() => void start()}
      />
      <StillOld changes={status.declined} />
      <UnreachedLandings items={status.last_error?.landings} held={waits} />
      <LinksInTheWay status={local} />
      {whole && <WholeRound error={whole} />}
      <Panel title="备份到私有仓">
        <Facts status={status} noRemote={noRemote} />
        {last?.error && !sync.result && (
          <Unattended at={last.at} error={last.error} openTab={openTab} />
        )}
        <Can method="sync.run" />
        <div className="actions">
          <Can method="sync.check" quiet>
            <button
              type="button"
              disabled={sync.busy}
              onClick={() => void check()}
            >
              只检查，不推送
            </button>
          </Can>
          <Can method="sync.run" quiet>
            <button
              type="button"
              className="primary"
              disabled={sync.busy}
              onClick={() => void start()}
            >
              {sync.busy ? "处理中…" : "立即同步"}
            </button>
          </Can>
        </div>
        <Outcome
          of={sync}
          explain={(error) => <Stopped error={error} openTab={openTab} />}
        />
        {report && <After report={report} openTab={openTab} />}
        <Remote status={status} noRemote={noRemote} reread={reread} />
      </Panel>
      <Disclosure
        lines={status.disclosure ?? report?.apply.disclosure}
        settled={status.disclosure === null}
        reread={() => {
          setReport(null);
          reread();
        }}
      />
      <Repair
        status={status}
        failure={failure}
        unattended={sync.result ? null : last?.error}
        reread={() => {
          sync.clear();
          reread();
        }}
      />
    </>
  );
}

/**
 * While merging, the service only says that something was refused, because names in a fetched
 * history may themselves hold secrets. The check of this machine's own content names the files.
 */
async function located(error: unknown): Promise<unknown> {
  if (
    !(error instanceof ServiceError) ||
    error.code !== "scan_rejected" ||
    error.details.reason ||
    findingsOf(error).length
  )
    return error;
  try {
    await patient(() => call("sync.check"));
  } catch (found) {
    return findingsOf(found).length ? found : error;
  }
  return new ServiceError(
    error.code,
    error.message,
    { from: "remote" },
    error.method,
  );
}

/** What a finished round left to do: pushing and applying succeed or fail separately. */
function After({
  report: { apply, takeover },
  openTab,
}: {
  report: RunReport;
  openTab: (tab: TabId) => void;
}) {
  const { openPage } = useShell();
  const { times, decide } = countsOf(apply.held ?? [], apply.code_changes);
  return (
    <>
      {apply.error && (
        <>
          <p className="warn-text">
            写入本机的 agent 时停下了，这和有没有推到私有仓是两回事：
          </p>
          <ErrorNotice
            error={
              new ServiceError(
                apply.error.code,
                apply.error.message,
                (apply.error.details ?? {}) as Record<string, unknown>,
              )
            }
          />
        </>
      )}
      {decide > 0 && (
        <Todo
          text={
            times < decide
              ? `有 ${times} 处改动没有自动应用（共 ${decide} 项），等你决定`
              : `${decide} 项改动没有自动应用，等你确认`
          }
          action="去看看"
          onClick={() => openTab("waiting")}
        />
      )}
      {!!apply.left?.length && (
        <Todo
          text="有落点离开布局以后，还留着一些内容没有移除"
          action="去本机应用"
          onClick={() => openPage("machine")}
        />
      )}
      {(!!takeover?.alerts?.length || !!takeover?.error) && (
        <Todo
          text={
            takeover.error
              ? "没能检查旧的配置工具有没有又写回文件"
              : "旧工具又写了 agent 的文件，那几个落点先不自动写"
          }
          action="去本机应用"
          onClick={() => openPage("machine")}
        />
      )}
    </>
  );
}

function Todo({
  text,
  action,
  onClick,
}: {
  text: string;
  action: string;
  /** None where it may not be done here; the page says why below. */
  onClick?: () => void;
}) {
  return (
    <div className="sync-todo">
      <span>{text}</span>
      {onClick && (
        <button type="button" onClick={onClick}>
          {action}
        </button>
      )}
    </div>
  );
}

/** Everything that waits for the person, each with the place where it is handled. */
function Todos({
  status,
  held,
  loading,
  devices,
  openTab,
  failure,
  told,
  start,
}: {
  status: Status;
  held?: HeldList;
  loading: boolean;
  devices?: DeviceList;
  openTab: (tab: TabId) => void;
  failure: unknown;
  /** Why nothing was written stands below. */
  told: boolean;
  /** Sync now: what failed twice is only tried again when the person asks. */
  start: () => void;
}) {
  const counts = waitingCounts(status, held);
  const { times = 0, decide = 0, version = 0 } = counts ?? {};
  const { can } = useConnection();
  const { openPage } = useShell();
  const rows: [text: string, action: string, go?: () => void][] = [];
  // Every other write waits for it.
  if (status.interrupted) {
    const { method, changed } = status.interrupted;
    rows.push([
      `${cutShort(method)}，${
        changed
          ? `有 ${changed} 个文件后来又被改过，要你看过再决定`
          : "下次同步会先把它收好，也可以现在就处理"
      }`,
      "去本机应用",
      () => openPage("machine"),
    ]);
  }
  if (status.conflicts.length)
    rows.push([
      `${status.conflicts.length} 项两边都改了，选完才能继续同步`,
      "去选",
      () => openTab("waiting"),
    ]);
  if (status.summary)
    rows.push([
      `离线了 ${duration(status.summary.offline)}，积下 ${status.summary.entries.length} 项改动要先看一遍`,
      "去看汇总",
      () => openTab("waiting"),
    ]);
  const old = mayBeRead(held?.held ?? []) ? "" : "，本机还在用原来的版本";
  if (decide)
    rows.push([
      times < decide
        ? `有 ${times} 处改动等你决定（共 ${decide} 项）${old}`
        : `${decide} 项改动等你确认${old}`,
      "去确认",
      () => openTab("waiting"),
    ]);
  if (!counts && !loading)
    rows.push([
      "有改动还没有写进 agent，是什么原因现在读不到",
      "去看看",
      () => openTab("waiting"),
    ]);
  const right =
    !!held &&
    byWaiting(held.held, held.code_changes).version.every((h) =>
      rightNow((h.tied ?? h).item, held.stopped),
    );
  if (version)
    rows.push([
      right
        ? `${version} 项改动还没写：agent 的版本已经可以用了，再同步一次就会接着写或者来问你`
        : `${version} 项改动因为 agent 的版本先不写，不用你确认`,
      right ? "去看看" : "看怎么处理",
      () => openTab("waiting"),
    ]);
  if (devices?.review)
    rows.push([
      "能解开密钥的设备名单变了，核对之前密钥不会更新",
      "去核对",
      () => openTab("devices"),
    ]);
  if (devices?.pending?.length)
    rows.push([
      `${devices.pending.length} 台新设备申请加入`,
      "去核对",
      () => openTab("devices"),
    ]);
  if (status.cleanup)
    rows.push([status.cleanup, "去本机应用", () => openPage("machine")]);
  if (status.notices.length)
    rows.push([
      `自动应用了 ${status.notices.length} 次改动，你还没看过`,
      "去看记录",
      () => openTab("records"),
    ]);
  if (status.failure && !failure) {
    const { error } = status.failure;
    rows.push([
      error && !told
        ? describeError(
            new ServiceError(error.code, error.message, error.details),
          ).title
        : "上次写入本机没有写成，已经退回原样",
      "立即同步",
      can("sync.run") === "ready" ? start : undefined,
    ]);
  }
  const apart = status.disagreeing ?? [];
  const { damaged } = status;
  if (!damaged && !rows.length && !status.external_changes && !apart.length)
    return null;
  return (
    <Panel title="等你处理">
      {/* As a write that stopped halfway: every other write waits for it. */}
      {damaged && (
        <div role="group" aria-label="读不了的记录">
          <Damaged damaged={damaged} />
        </div>
      )}
      {rows.map(([text, action, go]) => (
        <Todo key={text} text={text} action={action} onClick={go} />
      ))}
      {apart.length > 0 && (
        <div role="group" aria-label="对不上的落点">
          <p className="warn-text">
            有落点共用同一个文件，要的内容却不一样。文件现在是其中一个的样子，对上之前
            Continuo 不会动它：
          </p>
          <ul className="rows">
            {apart.map((one, index) => (
              <li key={index}>
                <span>
                  <PathText path={one.path} />
                  <small>{besideText(one)}。</small>
                </span>
                <Step of={one} openTab={openTab} />
              </li>
            ))}
          </ul>
        </div>
      )}
      {status.external_changes > 0 && (
        <div>
          <p>
            知识库文件夹里有 {status.external_changes}{" "}
            处改动不是从这里保存的，不会一起备份。
          </p>
          {status.external_paths ? (
            <ul className="sync-paths">
              {status.external_paths.map((path) => (
                <li key={path}>
                  <PathText path={path} />
                </li>
              ))}
            </ul>
          ) : (
            <p className="muted">是哪些文件，这一版还看不到。</p>
          )}
          <p className="muted">不想要的话，在原来的编辑器里改回去就行。</p>
          <NotYet>在这里逐项看过，再把它们存进知识库。</NotYet>
        </div>
      )}
    </Panel>
  );
}

/** The first thing to do about one of them; a plain sync has its own button below. */
function Step({ of, openTab }: { of: Beside; openTab: (tab: TabId) => void }) {
  const { openPage } = useShell();
  const step = besideStep([of]);
  if (step === "overview") return null;
  return step === null ? (
    <button type="button" onClick={() => openPage("library")}>
      去知识库
    </button>
  ) : (
    <button
      type="button"
      onClick={() => openTab(step === "records" ? "records" : "waiting")}
    >
      {step === "records" ? "去记录" : "去确认"}
    </button>
  );
}

function Facts({ status, noRemote }: { status: Status; noRemote: boolean }) {
  const backup = noRemote
    ? "还没有备份：内容只在这台电脑上"
    : status.remote === null
      ? "还没有成功推送过"
      : status.unpushed
        ? "有一部分还没推上去"
        : "已经推到私有仓";
  const facts: [string, string, boolean?][] = [
    ["备份", backup, noRemote || status.remote === null || !!status.unpushed],
  ];
  if (status.unpushed)
    facts.push([
      "最早没推送的改动",
      status.oldest
        ? `${time(status.oldest)}，已经积压 ${duration(Math.max(0, Date.now() / 1000 - status.oldest))}`
        : "时间读不出来",
    ]);
  facts.push(["上次取回私有仓的改动", time(status.fetched_at)]);
  if (status.paused) facts.push(["自动应用", oneLine(status.paused), true]);
  return (
    <dl className="facts">
      {facts.map(([name, value, warn]) => (
        <div key={name}>
          <dt>{name}</dt>
          <dd className={warn ? "warn-text" : undefined}>{value}</dd>
        </div>
      ))}
    </dl>
  );
}

function Remote({
  status,
  noRemote,
  reread,
}: {
  status: Status;
  noRemote: boolean;
  reread: () => void;
}) {
  const change = useChange(reread, [status.remote, status.remote_configured]);
  const [remote, setRemote] = useState("");
  const [open, setOpen] = useState(false);
  const known = status.remote !== null || status.remote_configured === true;
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const outcome = await change.change(
      () => change.run("repo.remote", { remote: remote.trim() }),
      "私有仓设置好了。点「立即同步」，成功后才算有备份。",
    );
    if (outcome?.status === "done") {
      setRemote("");
      setOpen(false);
    }
  };
  return (
    <>
      {noRemote || open ? (
        <Can method="repo.remote">
          <form className="inset" onSubmit={(event) => void submit(event)}>
            <label>
              私有仓地址
              <input
                value={remote}
                placeholder="git@github.com:名字/仓库.git"
                spellCheck={false}
                autoComplete="off"
                onChange={(event) => setRemote(event.target.value)}
              />
            </label>
            <p className="muted">
              先在 GitHub
              上建一个空的私有仓库。除了密钥，内容都是明文存放，所以一定要设成私有。
              {known && "换掉地址后，别的电脑也要跟着换。"}
            </p>
            <div className="actions">
              {open && !noRemote && (
                <button type="button" onClick={() => setOpen(false)}>
                  取消
                </button>
              )}
              <button
                className="primary"
                disabled={!remote.trim() || change.busy}
              >
                核对这个地址
              </button>
            </div>
          </form>
        </Can>
      ) : (
        <button
          type="button"
          className="text-button"
          onClick={() => setOpen(true)}
        >
          {known ? "更换私有仓…" : "填写私有仓地址…"}
        </button>
      )}
      <Outcome of={change} />
    </>
  );
}

function Disclosure({
  lines,
  settled,
  reread,
}: {
  lines?: string[] | null;
  settled: boolean;
  reread: () => void;
}) {
  const change = useChange(reread, [lines, settled]);
  const { connection } = useConnection();
  if (!lines?.length || settled)
    return change.result ? <Outcome of={change} /> : null;
  return (
    <div data-part="disclosure" tabIndex={-1}>
      <Panel title="自动应用是怎么回事">
        <ul className="sync-lines">
          {lines.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
        {connection.mode === "app" && <p className="muted">{SYNCS_ITSELF}</p>}
        <Can method="sync.acknowledge">
          <div className="actions">
            <button
              type="button"
              disabled={change.busy}
              onClick={() =>
                void change.change(
                  () => change.run("sync.acknowledge", { kind: "disclosure" }),
                  "记下了，不会再提醒。",
                )
              }
            >
              知道了
            </button>
          </div>
        </Can>
        <Outcome of={change} />
      </Panel>
    </div>
  );
}

/** The last look the App took by itself did not work out. Nobody was watching, so it is said here. */
function Unattended({
  at,
  error,
  openTab,
}: {
  at: number;
  error: ServiceError;
  openTab: (tab: TabId) => void;
}) {
  const listed = (name: string) => {
    const list = error.details[name];
    return Array.isArray(list) && list.length > 0;
  };
  // Conflicts are under 等你处理 for as long as they are open; unsaved files in the way are not.
  if (listed("conflicts") && !listed("drafts")) return null;
  return (
    <section className="sync-last" aria-label="最近一次自动同步">
      <p>
        <strong>最近一次自动同步没有成功</strong>（{time(at)}
        ）。App 会自己再试，也可以点「立即同步」。
      </p>
      {outcomeUnknown(error) ? (
        <Unknown error={error} />
      ) : (
        <Stopped error={error} openTab={openTab} />
      )}
    </section>
  );
}

/** The last round wrote nothing here, for a reason that is not of one landing. */
function WholeRound({ error }: { error: NonNullable<Status["last_error"]> }) {
  return (
    <section className="sync-last" aria-label="上一轮没有写进 agent">
      <p>
        <strong>上一轮同步没有写进这台电脑的 agent</strong>（{time(error.at)}{" "}
        起）。处理好以后再同步一次。
      </p>
      <ErrorNotice
        error={new ServiceError(error.code, error.message, error.details ?? {})}
      />
    </section>
  );
}

interface Stop {
  error: unknown;
  openTab: (tab: TabId) => void;
}
function Stopped(stop: Stop) {
  const settled =
    stop.error instanceof ServiceError && stop.error.details.settled;
  return (
    <>
      {settled && <p>{settledText(settled as Settled)}</p>}
      <Reason {...stop} />
    </>
  );
}

/** Why a check or a sync stopped: which entry, and what to do about it. */
function Reason({ error, openTab }: Stop) {
  const details = error instanceof ServiceError ? error.details : {};
  const code = error instanceof ServiceError ? error.code : "";
  const findings = findingsOf(error);
  if (Array.isArray(details.slips))
    return <Slips error={error as ServiceError} />;
  if (Array.isArray(details.refused))
    return <NotSkipped error={error as ServiceError} />;
  if (findings.length)
    return (
      <div className="notice error" role="alert">
        <strong>有内容不该进仓库，已经拦下，没有推送</strong>
        {details.reason === "note_head" && (
          <p>
            <Said text={(error as Error).message} />。
          </p>
        )}
        <Findings findings={findings} />
        <p>处理完后，点「只检查，不推送」再看一次。</p>
      </div>
    );
  if (code === "scan_rejected" && details.from === "remote")
    return (
      <div className="notice error" role="alert">
        <strong>从私有仓取回来的内容没有通过检查，没有合进来</strong>
        <p>
          这台电脑上的内容没有问题，问题在别的电脑推上去的改动里。到最近推送过的那台电脑上打开这个页面，点「只检查，不推送」，看是哪个文件。
        </p>
      </div>
    );
  const drafts = Array.isArray(details.drafts)
    ? (details.drafts as string[])
    : [];
  if (drafts.length)
    return (
      <div className="notice error" role="alert">
        <strong>你在知识库文件夹里没存好的改动，和取回来的内容撞上了</strong>
        <ul>
          {drafts.map((draft) => (
            <li key={draft}>
              <EntryText entry={draft} />
            </li>
          ))}
        </ul>
        <p>先把你的改动另存一份，在原来的编辑器里改回去，同步完再改一次。</p>
      </div>
    );
  if (Array.isArray(details.conflicts) && details.conflicts.length)
    return (
      <div className="notice error" role="alert">
        <strong>
          有 {details.conflicts.length} 项两边都改了，同步先停在这里
        </strong>
        <p>
          这次取回的改动还没有合进来，也没有推送。逐项选好留哪一边就能继续。
        </p>
        <button type="button" onClick={() => openTab("waiting")}>
          去选
        </button>
      </div>
    );
  if (
    details.reason === "recipient_confirmation" ||
    details.reason === "not_recipient"
  )
    return (
      <div className="notice error" role="alert">
        <strong>
          {details.reason === "not_recipient"
            ? "这台电脑还不能解开密钥，同步先停下"
            : "能解开密钥的设备名单变了，要你先核对"}
        </strong>
        <p>
          本机的改动都还在。
          {details.reason === "not_recipient" ? "加入" : "核对"}
          之后再同步一次就行。
        </p>
        <button type="button" onClick={() => openTab("devices")}>
          去「设备与密钥」
        </button>
      </div>
    );
  // The part that did happen comes first: the reason alone would read as if nothing had.
  const { publication, sent } = details;
  const { detail } = describeError(error);
  const merged = mergedText(details);
  if (publication === "published")
    return (
      <div className="notice error" role="alert">
        <strong>
          已经推到私有仓{sent ? `，推了 ${sent} 次提交` : ""}，但本机没能记下来
        </strong>
        <p>
          {merged}
          不用重新推送。先按排查信息里的原因处理，再同步一次就会补记，在那之前页面上没推的次数会偏多。
        </p>
        <details>
          <summary>排查信息</summary>
          <pre>{detail}</pre>
        </details>
      </div>
    );
  if (code === "cancelled" && publication === "not_published")
    return (
      <div className="notice error" role="alert">
        <strong>已取消，没有推送</strong>
        <p>{merged}本机的改动都还在，需要时再同步一次。</p>
      </div>
    );
  return (
    <>
      <ErrorNotice error={error} />
      {code === "push_rejected" && (
        <p className="muted">
          本机的改动都还在。再同步一次还是这样的话，可能是私有仓的历史被人改写或换掉了，先去
          GitHub 上确认，不要强行推送。
        </p>
      )}
      {code !== "push_rejected" &&
        (code === "git_failed" || publication === "not_published") && (
          <p className="muted">没有推送上去，本机的改动都还在。</p>
        )}
      {merged && <p className="muted">{merged}</p>}
    </>
  );
}

/** The entry a file of the library belongs to: `skills/x/SKILL.md` → `skills/x`. */
const entryOf = (path: string) => {
  const [layer, name] = path.split("/");
  return name ? `${layer}/${name.replace(/\.(md|toml)(\.age)?$/, "")}` : path;
};
function EntryText({ entry }: { entry: string }) {
  const { name, layer } = useEntryName()(entry);
  return (
    <>
      {layer && <span className="muted">{layer} </span>}
      <strong>{name}</strong>
    </>
  );
}
function Findings({ findings }: { findings: Finding[] }) {
  return (
    <ul className="sync-findings">
      {findings.map(({ path, rule, commit }, index) => {
        const [what, fix] = ruleText(rule);
        const message = path === "(commit message)";
        return (
          <li key={index}>
            <p>
              {message ? (
                <strong>一次提交的说明文字</strong>
              ) : (
                <EntryText entry={entryOf(path)} />
              )}
              ：{what}。
            </p>
            {!message && <PathText path={path} />}
            <p>
              {commit
                ? "它已经存进还没推送的历史里，光改文件不够，要用下面的「从私有仓重建」。"
                : fix}
            </p>
          </li>
        );
      })}
    </ul>
  );
}

const REPAIRS: Record<
  "review_main" | "resume_import" | "normalize_paths" | "skip_history",
  { title: string; what: string; button: string; done: string }
> = {
  review_main: {
    title: "有改动不是 Continuo 存的",
    what: "本机的知识库里有提交来路不明，可能是你直接用 Git 改过。继续的话，会先检查这些内容，通过后当成正常改动收下。",
    button: "检查并收下",
    done: "收下了。再点一次「立即同步」。",
  },
  resume_import: {
    title: "上次导入没有做完",
    what: "内容已经存进知识库，但本机这边没有收尾，所以同步先停着。用同样的选项再导入一次，就会接着做完。导入时说对不上，就先点「核对那次导入」，它会退回到能接着做的状态。",
    button: "核对那次导入",
    done: "核对好了。现在用同样的选项再导入一次，就会接着做完。",
  },
  normalize_paths: {
    title: "有文件名在别的系统上会对不上",
    what: "文件名里的字有两种存法，换台电脑可能认不出来。继续的话，会把它们改成统一的存法，并在本机留一份备份；内容不变。",
    button: "统一文件名",
    done: "文件名改好了。再点一次「立即同步」。",
  },
  skip_history: {
    title: "历史里有写坏过、已经改好的内容",
    what: "确认以后，这台电脑同步时跳过列出来的那几处，别的照样检查。不改写仓库的历史，本机的内容也不变。以后又出现新的，或者有人改写了仓库的历史，会重新问你。别的电脑要各自确认一次。",
    button: "跳过这几处",
    done: "记下了。再点一次「立即同步」。",
  },
};

/** Repairs that throw nothing of this machine away: there is nothing to give up instead. */
const GIVES_UP = (action: RepairAction | null) =>
  action !== "normalize_paths" && action !== "skip_history";

/** What a person can do about an operation whose push was interrupted, by why it waits. */
const UNFINISHED: Record<
  "built_on" | "taken_back" | "replaced" | "open",
  { title: (title: string) => string; what: string }
> = {
  open: {
    title: (title) => `上次的「${title}」还不知道有没有推上去`,
    what: "联网后点「立即同步」，会先核对它，没推上去的接着推。不想做了，可以放弃，回到做它之前。",
  },
  built_on: {
    title: (title) => `上次的「${title}」没有推上去`,
    what: "私有仓已经有别的改动，它推不上去了，本机后来又在它上面保存过内容。放弃这次操作才能继续：后来保存的内容会留下，这次操作需要的话再做一次。",
  },
  taken_back: {
    title: (title) => `上次的「${title}」推上去过，后来被退回了`,
    what: "有人把私有仓退回到这次操作之前。先弄清是不是你或你信任的人退回的，再选：放弃这次操作，还是把同样的内容再推一次。",
  },
  replaced: {
    title: (title) => `上次的「${title}」推上去过，现在私有仓里没有它`,
    what: "私有仓后来被人换成了别的内容。这台电脑没有收尾，原文和草稿都还在。先弄清是谁改的：放错了就放回去，再同步一次；没放错就放弃这次操作，同步以后需要的话再做一次。",
  },
};

/** Which repair the service asks for; from its status, or from why the last sync stopped. */
function repairOf(status: Status, failure: unknown): RepairAction | null {
  if (status.repair) return status.repair.action;
  if (!(failure instanceof ServiceError)) return null;
  const { code, details } = failure;
  if (details.next === "sync.repair")
    return (details.action as RepairAction | undefined) ?? "review_main";
  // An import that was committed and not finished names its commit and nothing else.
  return code === "blocked" && Object.keys(details).join() === "commit"
    ? "resume_import"
    : null;
}

/** An operation whose push was interrupted: a sync settles it, or the person decides. */
function GiveUp({
  of: { title, stop },
  change,
}: {
  of: Unfinished;
  change: Change;
}) {
  type Done = { kept: number; certain: boolean };
  const text = UNFINISHED[stop ?? "open"];
  return (
    <Can method="sync.repair">
      <div className="inset">
        <h3>{text.title(title)}</h3>
        <p>{text.what}</p>
        <div className="actions">
          <button
            type="button"
            className="danger"
            disabled={change.busy}
            onClick={() =>
              void change.change(
                () => change.run<Done>("sync.repair", { action: "give_up" }),
                ({ kept, certain }) =>
                  `放弃了，已经回到「${title}」之前。${kept ? `后来保存的 ${kept} 个文件都留下了。` : ""}${certain ? "" : "还不能确定它有没有推上去，万一已经到了，下次同步会告诉你。"}`,
              )
            }
          >
            放弃这次操作
          </button>
          {stop === "taken_back" && (
            <button
              type="button"
              disabled={change.busy}
              onClick={() =>
                void change.change(
                  () =>
                    change.run<{ settled: Settled }>("sync.repair", {
                      action: "publish_again",
                    }),
                  ({ settled }) => settledText(settled),
                )
              }
            >
              再推一次
            </button>
          )}
        </div>
      </div>
    </Can>
  );
}

/** The file with what this machine approved and left unfinished cannot be read. */
function Record({ change }: { change: Change }) {
  type Done = { damaged_copy: string };
  return (
    <Can method="sync.repair">
      <div className="inset">
        <h3>本机的加密和设备记录坏了</h3>
        <p>
          同步、密钥和设备都要用它，所以先停着。重建以后，坏的那份会改名留在原处；没发布的密钥要重新填，能解开密钥的设备要重新核对一次。知识库里的内容不受影响。
        </p>
        <div className="actions">
          <button
            type="button"
            className="primary"
            disabled={change.busy}
            onClick={() =>
              void change.change(
                () =>
                  change.run<Done>("sync.repair", { action: "rebuild_record" }),
                ({ damaged_copy }) =>
                  `重建好了，坏的那份留着，叫 ${damaged_copy}。再点一次「立即同步」，按提示核对设备。要是停在一份没加密的原文上，说明那次加密其实已经推上去了：核对后把原文挪到别处，再同步一次。`,
              )
            }
          >
            重建这份记录
          </button>
        </div>
      </div>
    </Can>
  );
}

/** Shown only while the service reports something to repair. */
function Repair({
  status,
  failure,
  unattended,
  reread,
}: {
  status: Status;
  failure: unknown;
  /** Why the last look the App took by itself stopped. */
  unattended: unknown;
  reread: () => void;
}) {
  const { openEntry } = useShell();
  const asked = repairOf(status, failure ?? unattended);
  const stuck = findingsOf(failure).filter((finding) => finding.commit);
  const backups = status.path_backups ?? [];
  const unfinished = status.publication;
  const change = useChange(reread, [asked, unfinished, stuck, backups]);
  // That a look stopped stays known until the next one.
  const over = change.result?.kind === "done" && !status.repair && !failure;
  const action = over ? null : asked;
  if (!action && !unfinished && !stuck.length && !backups.length)
    return change.result ? <Outcome of={change} /> : null;
  const repair =
    action && action in REPAIRS
      ? REPAIRS[action as keyof typeof REPAIRS]
      : null;
  return (
    <Panel title="需要修复">
      <Outcome of={change} />
      {unfinished && <GiveUp of={unfinished} change={change} />}
      {action === "rebuild_record" && <Record change={change} />}
      {(repair || action === "abandon") && (
        <Can method="sync.repair">
          <div className="inset">
            {repair && (
              <>
                <h3>{repair.title}</h3>
                <p>{repair.what}</p>
              </>
            )}
            {GIVES_UP(action) && (
              <p>
                {repair ? "不想要这些内容，可以放弃" : "可以放弃这些内容"}
                ：它们会移到本机的隔离区，不再使用也不推送；已经推到私有仓的内容不受影响。
              </p>
            )}
            <div className="actions">
              {GIVES_UP(action) && (
                <button
                  type="button"
                  className="danger"
                  disabled={change.busy}
                  onClick={() =>
                    void change.change(
                      () => change.run("sync.repair", { action: "abandon" }),
                      "已经放弃，那些内容留在本机的隔离区。",
                    )
                  }
                >
                  放弃这些内容
                </button>
              )}
              {action === "resume_import" && (
                <button type="button" onClick={() => openEntry("import_more")}>
                  再导入一次
                </button>
              )}
              {repair && (
                <button
                  type="button"
                  className="primary"
                  disabled={change.busy}
                  onClick={() =>
                    void change.change(
                      () => change.run("sync.repair", { action }),
                      repair.done,
                    )
                  }
                >
                  {repair.button}
                </button>
              )}
            </div>
          </div>
        </Can>
      )}
      {stuck.length > 0 && (
        <Rebuild
          // Other files, other choices.
          key={stuck.map((finding) => finding.path).join("\n")}
          status={status}
          stuck={stuck}
          change={change}
        />
      )}
      {backups.length > 0 && (
        <Can method="sync.remove_path_backup">
          <h3>统一文件名时留下的备份</h3>
          <p className="muted">确认内容都在之后就可以删掉，只删这份备份。</p>
          <ul className="rows">
            {backups.map((backup) => (
              <li key={backup.commit}>
                <span>
                  <code>{visible(backup.name)}</code>
                </span>
                <button
                  type="button"
                  className="danger"
                  disabled={change.busy}
                  onClick={() =>
                    void change.change(
                      () =>
                        change.run("sync.remove_path_backup", {
                          commit: backup.commit,
                        }),
                      "备份删掉了。",
                    )
                  }
                >
                  删除备份
                </button>
              </li>
            ))}
          </ul>
        </Can>
      )}
    </Panel>
  );
}

function Rebuild({
  status,
  stuck,
  change,
}: {
  status: Status;
  stuck: Finding[];
  change: Change;
}) {
  const [text, setText] = useState("");
  const paths = [
    ...new Set(
      text
        .split("\n")
        .map((line) => line.trim())
        .filter(Boolean),
    ),
  ];
  if (status.remote === null)
    return (
      <div className="inset">
        <h3>没推送的历史里有不该进仓库的内容</h3>
        <p>
          还没有成功推送过，所以没有干净的版本可以用来重建，这一版还不能自动处理。内容都还在这台电脑上，也没有推送出去。
        </p>
      </div>
    );
  return (
    <Can method="sync.rebuild">
      <div className="inset">
        <h3>从私有仓重建</h3>
        <p>
          本机的知识库会回到私有仓里最后一个干净的版本。还没推送的{" "}
          {status.unpushed}{" "}
          次提交会移到本机的隔离区，不会删除，也不会推送。之后再同步一次，没带回来的文件就会从知识库文件夹里消失。
        </p>
        <label>
          要带回来的文件，每行一个
          <textarea
            rows={3}
            spellCheck={false}
            value={text}
            placeholder="notes/例子.md"
            onChange={(event) => setText(event.target.value)}
          />
        </label>
        <p className="muted">
          {paths.length
            ? `会带回 ${paths.length} 个文件，其他没推送的改动都不带回来。`
            : "不填就一个都不带回来。"}
          带回的是最后一次保存进知识库的版本。这些文件出过问题，里面还有不该进的内容就不要带：
          {[...new Set(stuck.map((finding) => visible(finding.path)))].join(
            "、",
          )}
        </p>
        <div className="actions">
          <button
            type="button"
            className="danger"
            disabled={change.busy}
            onClick={() =>
              void change.change(
                () => change.run("sync.rebuild", paths.length ? { paths } : {}),
                "重建好了。再点「立即同步」，知识库文件夹才会换成重建后的内容。",
              )
            }
          >
            从私有仓重建
          </button>
        </div>
      </div>
    </Can>
  );
}
