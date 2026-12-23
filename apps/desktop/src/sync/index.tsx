import {
  call,
  ErrorNotice,
  NotYet,
  Page,
  Panel,
  Reload,
  SaveStates,
  saveStates,
  useAgents,
  useConnection,
  useLoad,
  useShell,
  type LocalStatus,
  type SyncStatus,
} from "../common";

const time = (seconds: number | null) =>
  seconds
    ? new Date(seconds * 1000).toLocaleString("zh-CN", {
        dateStyle: "medium",
        timeStyle: "short",
      })
    : "还没有过";

/** 同步. D2a shows the four states and the counts; running a sync and deciding are D2d. */
export function SyncPage() {
  const { sync, syncError, refresh, refreshing } = useShell();
  const { layout } = useAgents();
  const { can } = useConnection();
  const local = useLoad(
    layout && can("local.status") === "ready"
      ? `${layout.id}@${sync?.head}`
      : null,
    () => call<LocalStatus>("local.status"),
  );
  return (
    <Page
      title="同步"
      help="改动先存在本机，再推到你自己的私有 Git 仓库，别的电脑从那里取。"
      actions={
        <Reload
          loading={refreshing || local.loading}
          onClick={() => {
            refresh();
            local.reload();
          }}
        />
      }
    >
      {!!syncError && <ErrorNotice error={syncError} />}
      {sync && (
        <>
          <SaveStates states={saveStates(sync, local.data)} />
          <Panel title="现在的情况">
            <Facts sync={sync} />
            <NotYet>
              立即同步、逐项决定等确认的改动、解决冲突、撤回自动应用，以及设备和密钥。
            </NotYet>
          </Panel>
        </>
      )}
    </Page>
  );
}

function Facts({ sync }: { sync: SyncStatus }) {
  const facts: [string, string, boolean?][] = [
    ["上次取回私有仓的改动", time(sync.fetched_at)],
    [
      "还没推送",
      sync.unpushed
        ? `${sync.unpushed} 次提交，最早是 ${time(sync.oldest)}`
        : "没有",
    ],
    ["等你确认", `${sync.held.length} 项`, sync.held.length > 0],
    ["两边都改了", `${sync.conflicts.length} 项`, sync.conflicts.length > 0],
    ["本机撤回后保持不变", `${sync.pins.length} 项`],
    ["自动应用后还没看", `${sync.notices.length} 次`],
  ];
  if (sync.summary)
    facts.push([
      "离线期间的改动",
      `${sync.summary.entries.length} 项等你先看一遍`,
      true,
    ]);
  if (sync.paused) facts.push(["自动应用", "已暂停", true]);
  if (sync.failure)
    facts.push(["最近的应用", `连续失败 ${sync.failure.count} 次`, true]);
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
