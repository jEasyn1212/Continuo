import { useEffect } from "react";
import {
  call,
  ErrorNotice,
  Files,
  ServiceError,
  ToDecide,
  useLocalAction,
  useShell,
  type CodeChange,
  type Landing,
} from "../../common";
import { AgentMark, Bones, Button, Reused } from "../../design";
import { dependents, merge } from "../../onboarding/labels";
import type { Update } from "../../onboarding/progress";
import { useChange, useFresh } from "../../onboarding/steps";
import type { Plan } from "../../onboarding/types";
import { saidOf, Told, useConfigName, useMissing } from "./parts";

/** 从仓库恢复时，也可以一份一份写：看清这一份要写什么，再写它。 */
export function Each({
  targets,
  busy,
  update,
}: {
  targets: Landing[];
  busy: boolean;
  update: Update;
}) {
  const missing = useMissing(["local.plan", "local.apply"]);
  return (
    missing || (
      <div className="block">
        <p className="mid">
          一份一份写也行。写之前会先备份；文件里不归 Continuo
          写的内容原样保留。没写的以后在「Agent」里写。
        </p>
        <ul className="rows">
          {targets.map((landing) => (
            <One
              key={landing.id}
              landing={landing}
              wait={busy}
              update={update}
            />
          ))}
        </ul>
        <div className="line last">
          <Button disabled={busy} onClick={() => update({ written: true })}>
            写好了，下一步
          </Button>
        </div>
      </div>
    )
  );
}

function One({
  landing: { id, agent, status },
  wait,
  update,
}: {
  landing: Landing;
  wait: boolean;
  update: Update;
}) {
  const { sync } = useShell();
  const run = useLocalAction();
  const change = useChange();
  const name = useConfigName()(id);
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
    error instanceof ServiceError &&
    !error.details.beside &&
    Array.isArray(error.details.items);
  return (
    <li aria-label={name} className="one">
      <div className="line apart">
        <AgentMark agent={agent} />
        <span className="firm grow clip">{name}</span>
        {data && !files.length && (
          <span className="sub">
            {data.files.length ? "已经写好" : "没有要写的内容"}
          </span>
        )}
        {status.state === "disabled" && (
          <span className="sub">这台电脑停用了它，不会写</span>
        )}
        {status.state === "pending" && (
          <span className="mark">
            先填上 {status.missing.join("、")} 才能写
          </span>
        )}
        {status.state === "blocked" && (
          <span className="mark wrap">
            现在不能写：
            <Told text={status.reason} />
          </span>
        )}
        {data && files.length > 0 && (
          <Button
            disabled={plan.loading || change.busy || wait}
            aria-label={`写 ${name} 的 ${files.length} 个文件`}
            onClick={() =>
              void change.go(() =>
                run("local.apply", { target: id, plan: data.binding }),
              )
            }
          >
            写这 {files.length} 个文件
          </Button>
        )}
      </div>
      {plan.loading && !data && (
        <Bones rows={1} label={`正在看 ${name} 要写什么`} />
      )}
      {(!!error || files.length > 0) && (
        <Reused>
          {!!error && (
            <ErrorNotice
              error={error}
              retry={plan.reload}
              retryLabel="重新看一遍"
            />
          )}
          {held && (
            <div className="actions">
              <span>有改动在等你决定，决定完才能写。</span>
              <ToDecide
                items={error.details.items as string[]}
                changes={error.details.code_changes as CodeChange[] | undefined}
              />
            </div>
          )}
          {files.length > 0 && <Files files={files} />}
        </Reused>
      )}
      {!!data?.manual_steps.length && (
        <ul className="tight dots" aria-label={`${name} 要留意的`}>
          {data.manual_steps.map((text, index) => (
            <li key={index}>
              <Told text={text} />
            </li>
          ))}
        </ul>
      )}
      {saidOf(
        change,
        !data
          ? "还读不到这一份的状态。"
          : files.length
            ? "这些文件还没有写，上面是重新读的。"
            : "文件已经和库里一样。",
      )}
    </li>
  );
}
