import { useEffect, useState } from "react";
import {
  Damaged,
  desktopAvailable,
  ErrorNotice,
  lastCheck,
  oneLine,
  outcomeUnknown,
  saveStates,
  ServiceError,
  StaysBack,
  Unknown,
  UnreachedLandings,
  useConnection,
  useShell,
  countsOf,
  byWaiting,
  rightNow,
} from "../../common";
import {
  useAfterSync,
  useHeld,
  useMachine,
  useRefresh,
  useTodos,
} from "../../data";
import {
  agoText,
  Bones,
  Button,
  Facts,
  More,
  Page as FullPage,
  Reused,
  timeText,
} from "../../design";
import { useKept } from "../../common/entry/reading";
import { to, useGo } from "../../shell/route";
import { Can, Outcome, useChange } from "../../common/sync/change";
import {
  duration,
  mayBeRead,
  findingsOf,
  waitingCounts,
  type RunReport,
  type Status,
} from "../../common/sync/model";
import { runText } from "../../common/sync/runText";
import { Records } from "./Records";
import { StatusArea, checkOnly, located, Repair, Stopped } from "./Repair";
import "./sync.css";

export const ready = true;

// saveStates supplies display text, not a status code. Keep other messages intact.
export function writtenText(text: string) {
  switch (text) {
    case "原生文件已写":
      return "配置文件已写";
    case "接管记录不见了，先不写任何落点":
      return "交接记录不见了，先不写任何配置";
    case "有放弃过的落点，要重新接管才会继续写":
      return "有放弃过的配置，要重新交接才会继续写";
    case "你退回了接管，先不自动写":
      return "已经还原到交接前，先不自动写";
    case "还没有写进 agent，应用或接管以后才会自动更新":
      return "还没有写进 agent，写入或交接以后才会自动更新";
    case "有落点停着，没有写":
      return "有配置暂停写入";
  }
  return text
    .replace(/^有 (\d+) 个落点停着，没有写$/, "有 $1 份配置暂停写入")
    .replace(
      /^旧工具又写了 (\d+) 个落点的文件，先不写它们$/,
      "旧工具又写了 $1 份配置的文件，先不写它们",
    );
}

function useOnline() {
  const [online, set] = useState(navigator.onLine);
  useEffect(() => {
    const update = () => set(navigator.onLine);
    window.addEventListener("online", update);
    window.addEventListener("offline", update);
    // 首屏画好到挂上监听之间也可能刚好恢复联网。
    update();
    return () => {
      window.removeEventListener("online", update);
      window.removeEventListener("offline", update);
    };
  }, []);
  return online;
}

function headline(
  status: Status,
  error: unknown,
  online: boolean,
  repeated: boolean,
  report: RunReport | null,
  lost: boolean,
): [string, string] {
  if (status.damaged)
    return ["有一份记录读不了", "先修好这份记录，再写新内容。"];
  if (status.interrupted)
    return ["上次写到一半停了", "先收好上次没写完的文件。"];
  if (lost)
    return [
      "交接记录不见了",
      "同步照常，所有配置先不写。可以从备份找回记录，或重新交接。",
    ];
  if (status.conflicts.length)
    return [
      "停着，等你选一份",
      `两台电脑都改了 ${status.conflicts.length} 项。选好以后，同步接着走。`,
    ];
  if (status.publication || status.repair)
    return ["同步还没做完", "先看下面这一步，处理好再同步。"];
  if (error instanceof ServiceError) {
    if (outcomeUnknown(error))
      return [
        "还不知道同步到了哪一步",
        "先重新读取，核对结果后再决定要不要重试。",
      ];
    if (error.details.publication === "published")
      return [
        "推上去了，这台电脑没记下来",
        "不用重新推送。再同步一次就能补记。",
      ];
    if (error.code === "scan_rejected")
      return error.details.from === "remote"
        ? ["取回的内容没通过检查", "这次没有合进来。"]
        : findingsOf(error).some((f) => f.rule === "secret_value")
          ? [
              "可能有密钥，没推上去",
              "这个文件会以明文存进仓库。先移除里面的密钥，再检查一次。",
            ]
          : ["有内容没通过检查", "看看哪个文件需要改，处理完再检查一次。"];
    if (error.code === "git_failed" && online)
      return [
        repeated ? "还是连不上私有仓库" : "这次没能同步",
        "检查网络、仓库地址和访问权限，再试一次。",
      ];
  }
  if (
    status.remote_configured === false ||
    (status.remote_configured === undefined && report?.remote === null)
  )
    return ["改动只在这台电脑上", "先填私有仓库地址，成功推上去才算有备份。"];
  if (!online)
    return ["没联网，改动先存在这台电脑上", "可以照常写，联网以后再同步。"];
  if (error) return ["这次没能同步", "按下面的说明处理好，再试一次。"];
  if (status.summary)
    return [
      "离线后积下的改动等你看",
      `离线了 ${duration(status.summary.offline)}，取回 ${status.summary.entries.length} 项改动。先看一遍，再继续写进 agent。`,
    ];
  if (status.paused) return ["自动写进 agent 暂停了", oneLine(status.paused)];
  if (
    status.failure &&
    !status.failure.error &&
    !status.last_error &&
    !report?.apply.error
  )
    return ["上次没能写进 agent", "还不知道是哪一步出了问题。可以再同步一次。"];
  if (status.failure || status.last_error || report?.apply.error)
    return ["有改动没写进 agent", "先看下面的原因。处理好后再同步一次。"];
  if (report?.recorded === false)
    return ["推上去了，这台电脑没记下来", "下次同步会补记。"];
  if (status.external_changes)
    return ["有改动还没存进库", "直接改过的文件不会一起备份。"];
  if (status.unpushed)
    return [
      `还有 ${status.unpushed} 次提交没推上去`,
      "改动已经存在这台电脑上。立即同步就能再试。",
    ];
  if (status.remote === null)
    return ["还没有成功推送过", "点「立即同步」再试一次。"];
  if (status.held.length) return ["都推上去了", "还有改动等着写进 agent。"];
  return ["都同步好了", "这台电脑上的改动都在私有仓库里了。"];
}
export function Page() {
  const { sync: status, syncError } = useShell();
  return (
    <FullPage>
      <h1 className="vh" tabIndex={-1}>
        同步
      </h1>
      <StatusArea status={status}>
        {(current) => <Overview status={current} />}
      </StatusArea>
      {!status &&
        (syncError ? (
          <div className="sync-now">
            <p className="say">同步状态读不出来</p>
            <p className="mid">
              还不知道上次有没有推上去。检查本机服务后再读一次。
            </p>
            <ReadError error={syncError} />
          </div>
        ) : (
          <Bones rows={4} />
        ))}
      <Records status={status} />
    </FullPage>
  );
}
function ReadError({ error }: { error: unknown }) {
  const { refresh } = useRefresh();
  return (
    <Reused>
      <ErrorNotice error={error} retry={refresh} retryLabel="再读一次" />
    </Reused>
  );
}

function Overview({ status }: { status: Status }) {
  const { refresh, when } = useRefresh();
  const { connection, can } = useConnection();
  const go = useGo();
  const { items } = useTodos();
  const held = useHeld();
  const machine = useMachine();
  const online = useOnline();
  const last = useKept(desktopAvailable ? "last" : null, when, lastCheck);
  const sync = useChange(refresh, status);
  const [report, setReport] = useState<RunReport | null>(null);
  const [attempts, setAttempts] = useState(0);
  const [checking, setChecking] = useState(false);
  useAfterSync(() => {
    if (!sync.busy) {
      sync.clear();
      setReport(null);
      setAttempts(0);
    }
  });
  const failure = sync.result?.kind === "failed" ? sync.result.error : null;
  const background = last.data?.error;
  const unattended =
    background &&
    (!status.conflicts.length ||
      !background.details.conflicts ||
      background.details.drafts) &&
    !report
      ? background
      : null;
  const error = failure ?? unattended;
  const kind = status.damaged
    ? "damaged"
    : status.interrupted
      ? "cut"
      : status.conflicts.length
        ? "conflict"
        : "offline";
  const target = items.find((item) => item.kind === kind);
  const lost = !!machine.data?.takeover?.lost;
  const [title, about] = headline(
    status,
    error,
    online,
    attempts > 1,
    report,
    lost,
  );
  async function start() {
    setChecking(false);
    setReport(null);
    const result = await sync.change(async () => {
      const out = await sync.run<RunReport>("sync.run");
      return out.status === "failed"
        ? { ...out, error: await located(out.error) }
        : out;
    }, runText);
    if (result?.status === "done") {
      setReport(result.data);
    }
    if (
      result?.status === "failed" &&
      result.error instanceof ServiceError &&
      result.error.code === "git_failed"
    )
      setAttempts((n) => n + 1);
    else setAttempts(0);
  }
  const retry = !!error || !online || !!status.failure || !!status.last_error;
  const unconfigured =
    status.remote_configured === false ||
    (status.remote_configured === undefined && report?.remote === null);
  const todo = target ? to("todo", target.id) : to("todo");
  const next =
    status.damaged || status.interrupted
      ? [todo, "去处理"]
      : lost
        ? [to("settings", "handover"), "去交接"]
        : status.conflicts.length
          ? [todo, "去选一份"]
          : unconfigured
            ? [to("settings", "repo"), "填仓库地址…"]
            : status.summary
              ? [todo, "去看汇总"]
              : null;
  const needRepair =
    status.repair ||
    status.publication?.stop ||
    findingsOf(error).some((f) => f.commit);
  const { written, reload } = saveStates(
    status,
    machine.data && {
      ...machine.data,
      takeover: machine.data.takeover && {
        alerts: [],
        paused_targets: machine.data.takeover.paused_targets ?? [],
        active: null,
        revert_incomplete: null,
        lost: machine.data.takeover.lost,
      },
    },
    held.data?.held,
  );
  const counts = waitingCounts(status, held.data);
  const current =
    held.data &&
    byWaiting(held.data.held, held.data.code_changes).version.every((h) =>
      rightNow((h.tied ?? h).item, held.data?.stopped),
    );
  const automatic =
    connection.mode === "app" &&
    status.remote_configured &&
    status.disclosure === null;
  const localError = status.last_error?.landings.length
    ? null
    : (status.last_error ?? status.failure?.error);
  const published =
    (error instanceof ServiceError &&
      error.details.publication === "published") ||
    report?.recorded === false;
  const unknown = !!status.publication || outcomeUnknown(error);
  const push = published
    ? "已经推上去，等本机补记"
    : unknown
      ? "还不知道有没有推上去"
      : unconfigured
        ? "还没设置私有仓库"
        : status.unpushed
          ? `${status.unpushed} 次提交，最早的${status.oldest ? "在 " + agoText(status.oldest) : "时间读不出来"}`
          : status.remote === null
            ? "还没推送过"
            : "都推上去了";
  const check = () => {
    setChecking(true);
    void checkOnly(sync);
  };
  return (
    <section className="sync-now wrap">
      <div className="line top">
        <p className="say grow" role="status">
          {sync.busy ? (checking ? "正在检查…" : "正在同步…") : title}
        </p>
        {next && (
          <a className="btn pri" href={next[0]}>
            {next[1]}
          </a>
        )}
        <Can method="sync.run" quiet>
          <Button
            kind={next || needRepair ? "sec" : "pri"}
            disabled={sync.busy}
            onClick={() => void start()}
          >
            {retry ? "再试一次" : "立即同步"}
          </Button>
        </Can>
        <More
          items={[
            can("sync.check") === "ready" && {
              text: "只检查，不推送",
              onSelect: check,
              disabled: sync.busy,
            },
            {
              text: "换仓库地址…",
              onSelect: () => void go(to("settings", "repo")),
            },
          ]}
        />
      </div>
      <p className="mid">{about}</p>
      <Can method="sync.run" />
      <Facts
        items={[
          [
            "上次取回",
            status.fetched_at
              ? timeText(status.fetched_at) +
                (automatic ? "，每 5 分钟自己来一次" : "")
              : "还没有记录",
          ],
          [
            status.unpushed && !published && !unknown ? "等着推的" : "推上去",
            push,
          ],
          [
            "写进 agent",
            machine.error ? (
              "现在读不到"
            ) : machine.loading && !machine.data ? (
              "正在读取…"
            ) : (
              <a className="link" title={reload.text} href={to("agents")}>
                {writtenText(written.text)}
              </a>
            ),
          ],
          counts?.decide && !status.summary
            ? [
                "等你决定",
                <a className="link" href={to("todo")}>
                  {counts.times} 处改动
                  {counts.times < counts.decide
                    ? `（共 ${counts.decide} 项）`
                    : ""}
                  {held.data && !mayBeRead(held.data.held)
                    ? "，你决定之前还用旧的"
                    : ""}
                </a>,
              ]
            : null,
          counts?.version
            ? [
                "agent 版本",
                <a className="link" href={to("agents")}>
                  {counts.version} 项改动
                  {current
                    ? "可以再同步一次，看看能不能写"
                    : "因为版本先不写，不用你确认"}
                </a>,
              ]
            : null,
        ]}
      />
      {!!status.disclosure?.length && (
        <a href={to("settings", "general")} className="link">
          看哪些会自动写进 agent
        </a>
      )}
      {!!machine.error && <ReadError error={machine.error} />}
      {!!last.error && <ReadError error={last.error} />}
      {status.damaged && (
        <Reused>
          <Damaged damaged={status.damaged} />
        </Reused>
      )}
      {status.cleanup && (
        <a href={to("settings", "handover")} className="link">
          {status.cleanup}
        </a>
      )}
      {status.external_changes > 0 && (
        <a className="link" href={to("todo")}>
          查看直接改过的 {status.external_changes} 处内容
        </a>
      )}
      {!!status.disagreeing?.length && (
        <a className="link" href={to("todo")}>
          有几份配置共用同一个文件，但要的内容不同。去处理
        </a>
      )}
      {!!machine.data?.held_back?.links?.length && (
        <a href={to("todo")} className="link">
          有链接挡着更新，去处理
        </a>
      )}
      <Reused>
        <StaysBack back={machine.data?.held_back}>
          {items.some((item) => item.kind === "change") && (
            <a href={to("todo")} className="link">
              去待处理
            </a>
          )}
        </StaysBack>
      </Reused>
      {unattended && !failure && (
        <Reused>
          <p>
            最近一次自动同步没有成功（{timeText(last.data!.at)}）。App
            会自己再试。
          </p>
          {outcomeUnknown(unattended) ? (
            <Unknown error={unattended} />
          ) : (
            <Stopped error={unattended} />
          )}
        </Reused>
      )}
      {sync.result && (
        <Reused>
          <Outcome of={sync} explain={(err) => <Stopped error={err} />} />
        </Reused>
      )}
      {report && <After report={report} />}
      {localError && !report?.apply.error && !error && (
        <Reused>
          <ErrorNotice
            error={
              new ServiceError(
                localError.code,
                localError.message,
                localError.details ?? {},
              )
            }
          />
        </Reused>
      )}
      {!!status.last_error?.landings.length && (
        <Reused>
          <UnreachedLandings
            items={status.last_error.landings}
            held={held.data?.held}
          />
        </Reused>
      )}
      <Repair
        status={status}
        failure={error}
        reread={() => {
          sync.clear();
          refresh();
        }}
      />
    </section>
  );
}
function After({ report: { apply, takeover } }: { report: RunReport }) {
  const { times, decide } = countsOf(apply.held ?? [], apply.code_changes);
  return (
    <>
      {apply.error && (
        <Reused>
          <p>写进这台电脑的 agent 时停下了。</p>
          <ErrorNotice
            error={
              new ServiceError(
                apply.error.code,
                apply.error.message,
                (apply.error.details as Record<string, unknown>) ?? {},
              )
            }
          />
        </Reused>
      )}
      {decide > 0 && (
        <a className="link" href={to("todo")}>
          {times} 处改动等你决定
        </a>
      )}
      {!!apply.left?.length && (
        <a className="link" href={to("todo")}>
          旧文件夹里还留着一些内容，去处理
        </a>
      )}
      {takeover?.error || !!takeover?.alerts?.length ? (
        <a className="link" href={to("settings", "handover")}>
          {takeover.error
            ? "还没能查出旧工具有没有又写回文件"
            : "旧工具又写了配置，先不自动写"}
        </a>
      ) : null}
      {!!apply.disclosure?.length && (
        <a className="link" href={to("settings", "general")}>
          查看自动写进的说明
        </a>
      )}
    </>
  );
}
