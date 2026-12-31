import { useEffect, useState } from "react";
import {
  call,
  ErrorNotice,
  OldLinks,
  nothingToTake,
  Reload,
  ServiceError,
  skipParams,
  TakeoverPlan,
  useAgents,
  useLinkChoice,
  useLocalAction,
  useShell,
  useTitle,
  type LocalStatus,
  type TakenOver,
  type TakeoverPreview,
} from "../common";
import { CatchUp } from "./CatchUp";
import { MissingVariables } from "./MissingVariables";
import { merge, takeoverDependents } from "../pages/start/labels";
import type { Progress, Update } from "../pages/start/progress";
import { Ended, Needs, Recheck } from "./steps";
import { useChange, useFresh } from "../pages/start/turns";

/** One complete plan and one confirmation, or not now. */
export function Takeover({
  progress,
  update,
  onDone,
  again,
}: {
  progress: Progress;
  update: Update;
  onDone: (result: TakenOver) => void;
  /** After a later batch: whether this machine was taken over before. */
  again?: "taken" | "first";
}) {
  const { sync } = useShell();
  const { layout } = useAgents();
  const run = useLocalAction();
  const change = useChange();
  const [agents, setAgents] = useState<string[]>([]);
  const skip = { agents, set: setAgents };
  const choice = useLinkChoice();
  const params = { ...skipParams(skip), ...choice.params };
  const plan = useFresh(
    sync && layout
      ? `${layout.id}@${sync.head}@${sync.checkout}#${JSON.stringify(params)}`
      : null,
    () => call<TakeoverPreview>("local.takeover_preview", params),
  );
  const { data } = plan;
  const settled = !!again && !!data && nothingToTake(data);
  // Noted when it is shown: the takeover itself may be done in a terminal.
  useEffect(() => {
    if (data?.ready)
      update((old) => ({
        connections: merge(old.connections, takeoverDependents(data)),
      }));
  }, [data, update]);
  const later = (
    <button
      type="button"
      disabled={change.busy}
      onClick={() => update({ takeoverLater: true })}
    >
      {settled ? "下一步" : "先不接管"}
    </button>
  );

  async function take(digest: string) {
    await change.go(
      () => run<TakenOver>("local.takeover", { ...params, plan: digest }),
      onDone,
    );
  }

  return (
    <Needs methods={["local.takeover_preview", "local.takeover"]}>
      <CatchUp progress={progress} update={update} />
      {again === "taken" ? (
        <p>
          这台电脑接管过了。这次收进来的，原来那份还在 agent
          自己的文件夹里；再接管一次，才会换成知识库里的那份，在这之前 Continuo
          写不进那个
          agent。写之前照样先备份。以后要退回，先退这一次，再退上一次。
        </p>
      ) : (
        <p>
          接管以后，这几个 agent 的指令、技能和连接由 Continuo
          统一写入，不再靠旧的同步工具。全部一起换，中途失败会整批退回。也可以先不接管，以后在「本机应用」里再做。
        </p>
      )}
      <MissingVariables />
      {settled && <p>agent 的文件已经和知识库一致，这一步不用做。</p>}
      <OldLinks
        choice={choice}
        plan={data}
        busy={change.busy}
        again={plan.reload}
      />
      {plan.error ? (
        <ErrorNotice error={plan.error} retry={plan.reload} />
      ) : !data ? (
        <p role="status">正在生成完整计划…</p>
      ) : (
        <TakeoverPlan
          plan={data}
          skip={skip}
          retry={<Reload loading={plan.loading} onClick={plan.reload} />}
          why={<Reasons />}
        />
      )}
      <Ended
        change={change}
        now="还没有显示接管成功。下面的计划是重新读取的，agent 的文件以它为准。"
      />
      <div className="actions">
        <Recheck />
        {later}
        {data?.ready && !settled && (
          <button
            type="button"
            className="primary"
            disabled={plan.loading || change.busy || !choice.settled}
            onClick={() => void take(data.plan)}
          >
            按这份计划接管
          </button>
        )}
      </div>
    </Needs>
  );
}

/** For each landing that cannot be worked out, the reason of that landing. */
function Reasons() {
  const title = useTitle();
  const status = useFresh("why", () => call<LocalStatus>("local.status"));
  return (
    <>
      {status.data?.unavailable.map((u) => (
        <div key={u.target} className="ob-why">
          <strong>{title(u.target)}</strong>
          <ErrorNotice
            error={
              new ServiceError(
                u.error.code,
                u.error.message,
                u.error.details ?? undefined,
              )
            }
          />
        </div>
      ))}
      <p>处理完上面的原因再重新检查，或者先不接管：知识库照样能用。</p>
    </>
  );
}
