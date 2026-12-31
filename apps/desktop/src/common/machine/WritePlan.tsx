import {
  besideStep,
  call,
  Degradations,
  Effects,
  ErrorNotice,
  Files,
  Listed,
  PathText,
  patient,
  ServiceError,
  ToDecide,
  useConnection,
  useLoad,
  useShell,
  type Beside,
  type CodeChange,
} from "..";
import type { Change } from "./change";
import { ReceiptId, WritesOff } from "./parts";
import type { Applied, Plan } from "./types";

/** `local.plan`, then `local.apply` of exactly that plan. */
export function WritePlan({
  target,
  removing = false,
  settled,
  back = false,
  round,
  change,
}: {
  target: string;
  /** Of a landing that left the layout: nothing is written, what it left is taken away. */
  removing?: boolean;
  /** Every place is recorded and the same as the library already. */
  settled: boolean;
  /** Given back: writing it is what has it written by itself again. */
  back?: boolean;
  round: number;
  change: Change;
}) {
  const { can } = useConnection();
  const { openPage } = useShell();
  const { data, error, loading, reload } = useLoad(
    can("local.plan") === "ready" ? `${target}#${round}` : null,
    () => patient(() => call<Plan>("local.plan", { target })),
  );
  if (loading) return <p role="status">正在预览…</p>;
  if (error) {
    const blocked = error instanceof ServiceError && error.code === "blocked";
    const beside = blocked ? (error.details.beside as Beside[]) : undefined;
    // Held back by its own entries, or by what another landing has at the same place.
    const step = beside?.length ? besideStep(beside) : null;
    const details = blocked ? error.details : {};
    const waits = !!beside?.length || Array.isArray(details.items);
    return (
      <>
        {back && <h3>重新应用</h3>}
        <ErrorNotice error={error} retry={reload} retryLabel="重新预览" />
        {waits &&
          (beside?.length && !step ? (
            <button type="button" onClick={() => openPage("library")}>
              去知识库
            </button>
          ) : step && step !== "waiting" ? (
            <button
              type="button"
              onClick={() =>
                step === "records"
                  ? openPage("sync", "records")
                  : openPage("sync")
              }
            >
              去同步页
            </button>
          ) : step ? (
            <button type="button" onClick={() => openPage("sync", "waiting")}>
              去同步页决定
            </button>
          ) : (
            <ToDecide
              items={details.items as string[]}
              changes={details.code_changes as CodeChange[] | undefined}
            />
          ))}
      </>
    );
  }
  if (!data) return null;
  const changes = data.files.some((f) => f.change !== "unchanged");
  // The files of a removal say already that they go.
  const effects = data.effects.filter(
    (e) => !removing || e.kind !== "deletion",
  );
  const steps = data.manual_steps.filter(
    // The folders that stay are named above already.
    (step) => !data.kept_packages?.some((k) => step.includes(k.path)),
  );
  if (!changes && settled)
    return (
      <>
        <p className="muted">知识库里没有更新，不用写入。</p>
        <Listed title="还要你自己做" items={steps} />
      </>
    );
  return (
    <section className="plan" aria-label={removing ? "移除预览" : "写入预览"}>
      <h3>
        {back && "重新应用："}
        {removing
          ? "会从这些地方移除"
          : changes
            ? "会改这些文件"
            : "内容已经一样，只登记由 Continuo 管理"}
      </h3>
      <Files files={data.files} empty="不会改动任何文件。" />
      {(!removing || effects.length > 0) && <Effects effects={effects} />}
      <Degradations items={data.degradations} />
      {removing ? (
        <p className="muted">移除之前会先备份。上面说留着的，这次都不动。</p>
      ) : (
        <>
          <Listed title="写入后要你自己做" items={steps} />
          <p className="muted">
            写入后，这个 agent 每次开始都会读这些内容，大约{" "}
            {data.budget.estimated_tokens} 个 token。
          </p>
        </>
      )}
      {data.tier === "pause" ? (
        <p className="notice error">
          里面有判断不了的影响，所以不能写入。先在知识库里改掉它。
        </p>
      ) : can("local.apply") === "ready" ? (
        <div className="actions">
          <button
            type="button"
            className="primary"
            disabled={change.busy}
            onClick={() =>
              void change.run<Applied>(
                "local.apply",
                { target, plan: data.binding },
                (done) => <AppliedReceipt done={done} removing={removing} />,
              )
            }
          >
            {removing
              ? "移除这些内容"
              : back
                ? "重新应用到这个 agent"
                : "写入到这个 agent"}
          </button>
        </div>
      ) : (
        <WritesOff />
      )}
    </section>
  );
}

function AppliedReceipt({
  done,
  removing,
}: {
  done: Applied;
  removing: boolean;
}) {
  return (
    <>
      <strong>
        {removing
          ? done.writes
            ? "已移除，原来的内容有备份"
            : "已经没有能移除的内容，没有动文件"
          : done.writes
            ? `已写入 ${done.writes} 个文件，并读回核对过`
            : done.receipt
              ? "已登记由 Continuo 管理，没有改动文件"
              : "本来就一致，没有写任何文件"}
      </strong>
      {done.recovery != null && (
        <p>{removing ? "移除" : "写入"}前，先处理好了上次中断的写入。</p>
      )}
      {Object.entries(done.backups ?? {}).map(([path, backup]) => (
        <p key={path}>
          <PathText path={path} /> 的完整备份在 <PathText path={backup} />
        </p>
      ))}
      {!!done.kept?.length && (
        <p>
          这些文件那时被其他程序改过，留着没动：
          {done.kept.map((path, i) => (
            <span key={path}>
              {i > 0 && "、"}
              <PathText path={path} />
            </span>
          ))}
          。
        </p>
      )}
      {done.writes > 0 && (
        <>
          <Files files={done.files.map(({ diff: _, ...file }) => file)} />
          <p>
            {removing
              ? "在这个 agent 里开一个新会话，才会不再读到它们。"
              : "在这个 agent 里开一个新会话，才会用上新内容。"}
          </p>
        </>
      )}
      <ReceiptId id={done.receipt} />
    </>
  );
}
