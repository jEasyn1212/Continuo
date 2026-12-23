import { useEffect } from "react";
import {
  AgentLabel,
  call,
  ErrorNotice,
  Reload,
  ServiceError,
  useAgents,
  useLocalAction,
  useShell,
  type LocalStatus,
} from "../common";
import { CatchUp } from "./CatchUp";
import { merge, takeoverDependents } from "./labels";
import type { Update } from "./progress";
import { Ended, Needs, Recheck, useChange, useFresh } from "./steps";
import type { TakeoverPlan, TakeoverResult } from "./types";

/** One complete plan and one confirmation, or not now. */
export function Takeover({
  update,
  onPlan,
  onDone,
}: {
  update: Update;
  onPlan: (plan: TakeoverPlan | undefined) => void;
  onDone: (result: TakeoverResult) => void;
}) {
  const { sync } = useShell();
  const { layout } = useAgents();
  const run = useLocalAction();
  const change = useChange();
  const plan = useFresh(
    sync && layout ? `${layout.id}@${sync.head}@${sync.checkout}` : null,
    () => call<TakeoverPlan>("local.takeover_preview"),
  );
  const { data } = plan;
  // Noted when it is shown: the takeover itself may be done in a terminal.
  useEffect(() => {
    onPlan(data);
    if (data?.ready)
      update((old) => ({
        connections: merge(old.connections, takeoverDependents(data)),
      }));
  }, [data, onPlan, update]);
  const later = (
    <button
      type="button"
      disabled={change.busy}
      onClick={() => update({ takeoverLater: true })}
    >
      先不接管
    </button>
  );

  async function take(digest: string) {
    await change.go(
      () => run<TakeoverResult>("local.takeover", { plan: digest }),
      onDone,
    );
  }

  const waiting = data ? takeoverDependents(data) : [];
  return (
    <Needs methods={["local.takeover_preview", "local.takeover"]}>
      <CatchUp />
      <p>
        接管以后，这几个 agent 的指令、技能和连接由 Continuo
        统一写入，不再靠旧的同步工具。全部一起换，中途失败会整批退回。也可以先不接管，以后在「本机应用」里再做。
      </p>
      {plan.error ? (
        <ErrorNotice error={plan.error} retry={plan.reload} />
      ) : !data ? (
        <p role="status">正在生成完整计划…</p>
      ) : !data.ready ? (
        <Blocked plan={data} reload={plan.reload} loading={plan.loading} />
      ) : (
        <section className="ob-block" aria-label="接管计划">
          <h3>会接管这些</h3>
          <ul className="ob-items">
            {data.targets.map((t) => (
              <li key={t.id}>
                <AgentLabel agent={t.agent} landing={t.id} />
                <small>
                  <code>{t.home}</code>
                </small>
                <Names name="一直带着的文字" ids={t.always_notes} />
                <Names name="需要时再看的文字" ids={t.on_demand_notes} />
                <Names name="技能" ids={[...t.skills, ...t.vendor_skills]} />
                <Names name="MCP 连接" ids={t.mcp} />
              </li>
            ))}
          </ul>
          <details open>
            <summary>
              会改 {data.resources.length} 个文件
              {data.links.length > 0 && `、${data.links.length} 个链接`}
            </summary>
            {data.resources.map((r) => (
              <code key={r.path}>
                {r.before_sha256 ? "修改" : "新建"} {r.path}
              </code>
            ))}
            {data.links.map((l) => (
              <code key={l.path}>
                链接 {l.path} → {l.new_target}
              </code>
            ))}
          </details>
          <p className="muted">
            原文会先备份。文件里不归 Continuo
            管的设置原样保留，已经导入的原文会换成受管的那一份，不会出现两遍。
          </p>
          {waiting.length > 0 && (
            <p className="warn-text">
              接管后，
              {[...new Set(waiting.map((d) => d.connection))].join("、")}{" "}
              会先断开：原来写在文件里的密钥会被换掉，要在下一步逐个放行才能再用。
            </p>
          )}
          {data.manual_steps.length > 0 && (
            <p>
              <strong>接管前先做完下面「要你自己做的」。</strong>
              旧的同步工具要你自己停，Continuo
              不能代劳，只会在发现它们又写回来时提醒你。
            </p>
          )}
        </section>
      )}
      <Ended
        change={change}
        now="还没有显示接管成功。下面的计划是重新读取的，agent 的文件以它为准。"
      />
      <div className="actions">
        <Recheck />
        {later}
        {data?.ready && (
          <button
            type="button"
            className="primary"
            disabled={plan.loading || change.busy}
            onClick={() => void take(data.plan)}
          >
            按这份计划接管
          </button>
        )}
      </div>
    </Needs>
  );
}

function Names({ name, ids }: { name: string; ids: string[] }) {
  if (!ids.length) return null;
  return (
    <span>
      {name}：{ids.join("、")}
    </span>
  );
}

/** The service's reasons, and for each landing it cannot work out, the reason of that landing. */
function Blocked({
  plan,
  reload,
  loading,
}: {
  plan: TakeoverPlan;
  reload: () => void;
  loading: boolean;
}) {
  const status = useFresh("why", () => call<LocalStatus>("local.status"));
  return (
    <div className="notice error" role="alert">
      <strong>现在还不能接管，什么都没有改</strong>
      <ul className="ob-list">
        {plan.blockers.map((b, index) => (
          <li key={index}>
            {b.detail}
            {b.path && <code>{b.path}</code>}
          </li>
        ))}
      </ul>
      {status.data?.unavailable.map((u) => (
        <div key={u.target} className="ob-why">
          <strong>{u.target}</strong>
          <ErrorNotice
            error={new ServiceError(u.error.code, u.error.message)}
          />
        </div>
      ))}
      <p>处理完上面的原因再重新检查，或者先不接管：知识库照样能用。</p>
      <Reload
        loading={loading}
        onClick={() => {
          reload();
          status.reload();
        }}
      />
    </div>
  );
}
