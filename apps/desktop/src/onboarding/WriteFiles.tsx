import { useEffect } from "react";
import {
  AgentLabel,
  call,
  DiffView,
  ErrorNotice,
  ServiceError,
  useAgents,
  useLocalAction,
  useShell,
  type Landing,
} from "../common";
import { CatchUp } from "./CatchUp";
import { dependents, merge } from "./labels";
import type { Update } from "./progress";
import { Ended, Needs, Said, useChange, useFresh } from "./steps";
import type { Plan } from "./types";

const CHANGES = {
  create: "新建",
  modify: "修改",
  remove: "删除",
  unchanged: "不变",
};

/** What would be written for each landing of the layout, and the button that writes it. */
export function WriteFiles({ update }: { update: Update }) {
  const { layout } = useAgents();
  if (!layout) return null;
  return (
    <Needs methods={["local.plan", "local.apply"]}>
      <CatchUp />
      <p>
        逐个看清楚要写什么，再写入。写之前会先备份；文件里不归 Continuo
        管的内容原样保留。
      </p>
      <ul className="ob-items">
        {layout.targets.map((landing) => (
          <Target key={landing.id} landing={landing} update={update} />
        ))}
      </ul>
      <div className="actions">
        <span className="muted">
          没写完也可以继续，剩下的在「本机应用」里做。
        </span>
        <button
          type="button"
          className="primary"
          onClick={() => update({ written: true })}
        >
          下一步
        </button>
      </div>
    </Needs>
  );
}

function Target({ landing, update }: { landing: Landing; update: Update }) {
  const { sync, openPage } = useShell();
  const run = useLocalAction();
  const change = useChange();
  const { id, agent, status } = landing;
  const plan = useFresh(
    status.state === "ready" && sync
      ? `${id}@${sync.head}@${sync.checkout}`
      : null,
    () => call<Plan>("local.plan", { target: id }),
  );
  const { data, error } = plan;
  useEffect(() => {
    if (!data) return;
    const found = dependents(data.effects, () => [{ target: id, agent }]);
    if (found.length)
      update((old) => ({ connections: merge(old.connections, found) }));
  }, [data, id, agent, update]);

  const files = data?.files.filter((f) => f.change !== "unchanged") ?? [];
  const held =
    error instanceof ServiceError && Array.isArray(error.details.items);
  async function apply(binding: string) {
    await change.go(() => run("local.apply", { target: id, plan: binding }));
  }
  return (
    <li aria-label={id}>
      <div className="ob-head">
        <AgentLabel agent={agent} landing={id} />
        {data && !files.length && (
          <span className="tag done">
            {data.files.length ? "已经写好" : "没有要写的内容"}
          </span>
        )}
      </div>
      {status.state === "disabled" && (
        <p className="muted">这台电脑停用了它，不会写入。</p>
      )}
      {status.state === "pending" && (
        <p className="warn-text">
          要先在本机设置 {status.missing.join("、")}，才能写入。
        </p>
      )}
      {status.state === "blocked" && (
        <p className="warn-text">现在不能写入：{status.reason}</p>
      )}
      {plan.loading && !data && <p role="status">正在生成预览…</p>}
      {!!error && (
        <ErrorNotice error={error} retry={plan.reload} retryLabel="重新预览" />
      )}
      {held && (
        <div className="actions">
          <span className="muted">有改动在等你决定，决定完才能写入。</span>
          <button type="button" onClick={() => openPage("sync")}>
            去同步页决定
          </button>
        </div>
      )}
      {files.map((file) => (
        <details key={`${file.path}#${file.locator}`}>
          <summary>
            {CHANGES[file.change]} {file.path}
          </summary>
          {file.diff && <DiffView diff={file.diff} />}
        </details>
      ))}
      {!!data?.manual_steps.length && (
        <ul className="ob-list" aria-label={`${id} 要留意的`}>
          {data.manual_steps.map((text, index) => (
            <li key={index}>
              <Said text={text} />
            </li>
          ))}
        </ul>
      )}
      <Ended
        change={change}
        now={
          !data
            ? "还读不到这个 agent 的状态。"
            : files.length
              ? "这些文件还没有写入，上面的预览是重新读取的。"
              : "文件已经和知识库一致。"
        }
      />
      {data && files.length > 0 && (
        <div className="actions">
          <button
            type="button"
            className="primary"
            disabled={plan.loading || change.busy}
            onClick={() => void apply(data.binding)}
          >
            写入 {files.length} 个文件
          </button>
        </div>
      )}
    </li>
  );
}
