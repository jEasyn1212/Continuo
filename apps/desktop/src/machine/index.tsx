import {
  AgentLabel,
  call,
  Empty,
  ErrorNotice,
  NotYet,
  Page,
  Panel,
  Reload,
  useAgents,
  useConnection,
  useLoad,
  useShell,
  type Landing,
  type LocalStatus,
  type RegionStatus,
} from "../common";
import { Layouts } from "./Layouts";

type State = { rank: number; mark: string; text: string; warn?: boolean };
/** Worst first: the row shows the most urgent state of its fragments. */
const STATES: Record<RegionStatus, State> = {
  conflict: { rank: 0, mark: "⚠", text: "两边都改了", warn: true },
  blocked: { rank: 1, mark: "⚠", text: "被挡住", warn: true },
  deleted: { rank: 2, mark: "⚠", text: "文件被删了", warn: true },
  edited: { rank: 3, mark: "✎", text: "本机有改动", warn: true },
  pending_review: { rank: 4, mark: "❄", text: "等你确认" },
  update: { rank: 5, mark: "↓", text: "有更新没写入" },
  converged: { rank: 8, mark: "✔", text: "一致" },
  clean: { rank: 8, mark: "✔", text: "一致" },
};
const NEVER: State = { rank: 6, mark: "○", text: "还没写入" };
const DISABLED: State = { rank: 7, mark: "–", text: "本机已停用" };
const READING: State = { rank: 6, mark: "…", text: "读取中" };
const UNREAD: State = { rank: 6, mark: "–", text: "没有读取" };

function stateOf(
  landing: Landing,
  status: LocalStatus | undefined,
  otherwise: State,
): State {
  if (landing.status.state === "disabled") return DISABLED;
  if (landing.status.state === "pending")
    return {
      rank: 1,
      mark: "⚠",
      text: `要先设置 ${landing.status.missing.join("、")}`,
      warn: true,
    };
  if (landing.status.state === "blocked") return STATES.blocked;
  if (!status) return otherwise;
  if (status.unavailable.some((u) => u.target === landing.id))
    return STATES.blocked;
  const regions = status.targets.find((t) => t.target === landing.id)?.regions;
  if (!regions?.length) return NEVER;
  return regions
    .map((r) => STATES[r.status])
    .reduce((worst, s) => (s.rank < worst.rank ? s : worst));
}

/** 本机应用. D2a shows each landing's state and switches layouts; the rest is D2c. */
export function MachinePage() {
  const { can } = useConnection();
  const { sync, refresh, refreshing, openEntry } = useShell();
  const { layout, layouts, layoutsError, loading } = useAgents();
  const readable = can("local.status");
  const status = useLoad(
    layout && readable === "ready" ? `${layout.id}@${sync?.head}` : null,
    () => call<LocalStatus>("local.status"),
  );
  const rows = (layout?.targets ?? [])
    .map((landing) => ({
      landing,
      state: stateOf(landing, status.data, status.loading ? READING : UNREAD),
    }))
    .sort((a, b) => a.state.rank - b.state.rank);

  return (
    <Page
      title="本机应用"
      help="知识库里的内容，写进这台电脑上各个 agent 的原生文件时是什么状态。"
      actions={
        <Reload
          loading={refreshing || loading || status.loading}
          onClick={() => {
            refresh();
            status.reload();
          }}
        />
      }
    >
      {layoutsError ? (
        <ErrorNotice error={layoutsError} />
      ) : (
        <>
          {layout && (
            <Panel
              title={`落点 · ${layout.title ?? layout.id}`}
              aside={<span className="muted">{rows.length} 个</span>}
            >
              {readable === "off" && (
                <p className="muted">
                  网页没有开启读取本机配置，所以看不到写入状态。重启 Continuo
                  Web 并加上 --allow-admin 就能看到。
                </p>
              )}
              {!!status.error && <ErrorNotice error={status.error} />}
              <ul className="rows">
                {rows.map(({ landing, state }) => (
                  <li key={landing.id}>
                    <AgentLabel agent={landing.agent} landing={landing.id} />
                    <span className={state.warn ? "tag warn" : "tag"}>
                      <span aria-hidden="true">{state.mark}</span>
                      {state.text}
                    </span>
                  </li>
                ))}
              </ul>
              <NotYet>
                查看差异、应用、回滚、收回本机改动，一次接管所有 agent。
              </NotYet>
            </Panel>
          )}
          {layouts.length > 0 ? (
            <Layouts />
          ) : (
            !loading && (
              <Empty title="知识库里还没有布局">
                <p>从这台电脑导入后，会自动生成第一组布局。</p>
                <button
                  type="button"
                  className="primary"
                  onClick={() => openEntry("import")}
                >
                  从这台电脑导入
                </button>
              </Empty>
            )
          )}
        </>
      )}
    </Page>
  );
}
