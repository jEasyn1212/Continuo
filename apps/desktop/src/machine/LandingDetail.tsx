import {
  AgentLabel,
  call,
  ErrorNotice,
  Panel,
  ServiceError,
  useConnection,
  useLoad,
  useShell,
  type Landing,
} from "../common";
import { useChange, type Change } from "./change";
import { History } from "./History";
import { LocalEdit } from "./LocalEdit";
import {
  Degradations,
  Effects,
  Files,
  Fold,
  Outcome,
  ReceiptId,
  Steps,
  WritesOff,
  keyOf,
} from "./parts";
import { editsOf, heldOf, regionsOf, UNREADABLE, type State } from "./states";
import { patient } from "./patient";
import type { Applied, MachineStatus, Plan } from "./types";
import { oneLine, place } from "./visible";

/** One landing: what is wrong, the real difference, writing it, and taking it back. */
export function LandingDetail({
  landing,
  state,
  status,
  round,
  reread,
}: {
  landing: Landing;
  state: State;
  status: MachineStatus | undefined;
  /** Counts the page's reloads: previews are asked for again with each. */
  round: number;
  reread: () => void;
}) {
  const { openPage } = useShell();
  const change = useChange(reread);
  const { id } = landing;
  const regions = regionsOf(status, id);
  const edits = editsOf(regions);
  const held = heldOf(status, id);
  const unavailable = status?.unavailable.find((u) => u.target === id);
  const paused = status?.takeover?.paused_targets?.includes(id);
  const writable =
    status &&
    landing.status.state === "ready" &&
    !unavailable &&
    !paused &&
    !edits.length &&
    !held.length;

  return (
    <>
      <Panel
        title={id}
        aside={<AgentLabel agent={landing.agent} landing={landing.agent} />}
      >
        <Outcome change={change} />
        {state.about && <p>{state.about}</p>}
        {landing.status.state === "blocked" && (
          <p className="muted">{oneLine(landing.status.reason)}</p>
        )}
        {unavailable && state === UNREADABLE && (
          <ErrorNotice
            error={
              new ServiceError(
                unavailable.error.code,
                unavailable.error.message,
              )
            }
          />
        )}
        {held.length > 0 && (
          <div className="notice">
            <strong>{held.length} 处改动在等你决定</strong>
            <ul className="machine-steps">
              {held.map((item) => (
                <li key={item}>{oneLine(item.slice(id.length + 1))}</li>
              ))}
            </ul>
            <button type="button" onClick={() => openPage("sync")}>
              去同步页
            </button>
          </div>
        )}
        {edits.map((region) => (
          <LocalEdit
            key={`${region.region.path}\0${region.region.locator}`}
            region={region}
            round={round}
            change={change}
          />
        ))}
        {writable && (
          <WritePlan
            target={id}
            settled={
              regions.length > 0 && regions.every((r) => r.status === "clean")
            }
            round={round}
            change={change}
          />
        )}
        {regions.length > 0 && (
          <Fold title={`Continuo 在这里管理 ${regions.length} 处`}>
            <ul className="machine-files">
              {regions.map(({ region, candidates }, index) => (
                <li key={index}>
                  <code>{place(region.path)}</code>
                  <small>
                    {keyOf(region.locator)}
                    来自 {candidates.map((c) => c.id).join("、") || "知识库"}
                  </small>
                </li>
              ))}
            </ul>
          </Fold>
        )}
      </Panel>
      {status && <History target={id} round={round} change={change} />}
    </>
  );
}

/** `local.plan`, then `local.apply` of exactly that plan. */
function WritePlan({
  target,
  settled,
  round,
  change,
}: {
  target: string;
  /** Every place is recorded and the same as the library already. */
  settled: boolean;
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
    const waits =
      error instanceof ServiceError &&
      error.code === "blocked" &&
      Array.isArray(error.details.items);
    return (
      <>
        <ErrorNotice error={error} retry={reload} retryLabel="重新预览" />
        {waits && (
          <button type="button" onClick={() => openPage("sync")}>
            去同步页决定
          </button>
        )}
      </>
    );
  }
  if (!data) return null;
  const changes = data.files.some((f) => f.change !== "unchanged");
  if (!changes && settled)
    return <p className="muted">知识库里没有更新，不用写入。</p>;
  return (
    <section className="machine-plan" aria-label="写入预览">
      <h3>
        {changes ? "会改这些文件" : "内容已经一样，只登记由 Continuo 管理"}
      </h3>
      <Files files={data.files} empty="不会改动任何文件。" />
      <Effects effects={data.effects} />
      <Degradations items={data.degradations} />
      <Steps title="写入后要你自己做" items={data.manual_steps} />
      <p className="muted">
        写入后，这个 agent 每次开始都会读这些内容，大约{" "}
        {data.budget.estimated_tokens} 个 token。
      </p>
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
                (done) => <AppliedReceipt done={done} />,
              )
            }
          >
            写入到这个 agent
          </button>
        </div>
      ) : (
        <WritesOff />
      )}
    </section>
  );
}

function AppliedReceipt({ done }: { done: Applied }) {
  return (
    <>
      <strong>
        {done.writes
          ? `已写入 ${done.writes} 个文件，并读回核对过`
          : done.receipt
            ? "已登记由 Continuo 管理，没有改动文件"
            : "本来就一致，没有写任何文件"}
      </strong>
      {done.recovery != null && <p>写入前，先处理好了上次中断的写入。</p>}
      {done.writes > 0 && (
        <>
          <Files files={done.files.map(({ diff: _, ...file }) => file)} />
          <p>在这个 agent 里开一个新会话，才会用上新内容。</p>
        </>
      )}
      <ReceiptId id={done.receipt} />
    </>
  );
}
