import {
  AgentLogo,
  AgentStops,
  agentText,
  byWaiting,
  besideStep,
  call,
  changesOf,
  type CodeChange,
  Degradations,
  Effects,
  ErrorNotice,
  Files,
  Fold,
  type HeldEntry,
  isMove,
  isSameText,
  KeptPackages,
  type Beside,
  type Landing,
  type OwnPlace,
  Listed,
  Panel,
  PathText,
  patient,
  Said,
  ServiceError,
  SAME_COPY,
  StandsStill,
  SyncAgain,
  StillOld,
  ToDecide,
  useConnection,
  useItemName,
  useLoad,
  useNames,
  useShell,
  useTitle,
  Versions,
  visible,
} from "../common";
import { useChange, type Change } from "./change";
import { History } from "./History";
import { LocalEdit } from "./LocalEdit";
import { keyOf, Outcome, ReceiptId, WritesOff } from "./parts";
import {
  editsOf,
  stoppedOf,
  givenBack,
  declinedAt,
  heldOf,
  notStarted,
  ownOf,
  regionsOf,
  unfinished,
  UNREADABLE,
  unreadableOf,
  type State,
} from "./states";
import type { Applied, MachineStatus, Plan } from "./types";

/** One landing: what is wrong, the real difference, writing it, and taking it back. */
export function LandingDetail({
  landing,
  state,
  status,
  waits,
  unread,
  round,
  reread,
  takeOver,
}: {
  landing: Landing;
  state: State;
  status: MachineStatus | undefined;
  waits?: Waiting;
  /** `waits` is still to come. */
  unread: boolean;
  /** Counts the page's reloads: previews are asked for again with each. */
  round: number;
  reread: () => void;
  /** Opens the takeover plan below. */
  takeOver: () => void;
}) {
  const { sync } = useShell();
  const { can } = useConnection();
  const title = useTitle();
  const nameOf = useNames();
  const itemName = useItemName();
  const { id } = landing;
  // What others wrote to a file it shares is not its own yet.
  const fresh = notStarted(status, id);
  const regions = fresh ? [] : regionsOf(status, id);
  const held = heldOf(status, id, sync?.held);
  const sorted = byWaiting(waits?.held, waits?.code_changes);
  const here = (h: HeldEntry) => held.includes(h.item);
  const decide = sorted.decide.filter(here);
  const version = sorted.version.filter((h) => here(h) && !h.tied);
  // Nothing is wrong here: what runs the same copy of the code stands still elsewhere.
  const tied = [...sorted.version, ...sorted.parked].filter(
    (h) => here(h) && h.tied,
  );
  const barred = sync?.last_error?.landings.some((l) => l.target === id);
  // Where the reasons cannot be read, the sync page says why.
  const asked =
    waits || unread || barred
      ? decide.map((h) => h.item)
      : held.filter((item) => sync?.held.includes(item));
  const stopped = stoppedOf(status, id);
  // Nothing can be told or done about its files before that.
  const edits = stopped ? [] : editsOf(regions, held);
  const kept = status?.targets.find((t) => t.target === id)?.kept_packages;
  const exposed =
    status?.readable_by_others?.paths.filter((path) =>
      regions.some((r) => r.region.path === path),
    ) ?? [];
  const row = status?.targets.find((t) => t.target === id);
  const change = useChange(reread, status && [row, held, exposed]);
  const unavailable = status?.unavailable.find((u) => u.target === id);
  const repair = unavailable?.error.details?.reapply === true;
  const steps =
    status?.targets.find((t) => t.target === id)?.manual_steps ?? [];
  const stuck = unfinished(status);
  const back = !stuck && givenBack(status, id);
  const writable =
    status &&
    !stuck &&
    landing.status.state === "ready" &&
    (!unavailable || repair) &&
    !stopped &&
    !edits.length &&
    (repair || fresh || !held.length);

  return (
    <>
      <Panel title={title(id)} aside={<AgentLogo agent={landing.agent} />}>
        <Outcome change={change} />
        {state.about && <p>{state.about}</p>}
        {stopped && (
          <AgentStops
            items={[stopped]}
            byHand={fresh || givenBack(status, id)}
          />
        )}
        {row?.newer && <p className="muted">{visible(row.newer.what)}</p>}
        {landing.status.state === "blocked" && (
          <p className="muted">
            <Said text={landing.status.reason} />
          </p>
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
        {asked.length > 0 && !writable && !stopped && (
          <Waits items={asked} data={waits} />
        )}
        {version.length > 0 && !stopped && (
          <div className="notice">
            {[...new Set(version.map((h) => agentText(h, true)))].map(
              (said) => (
                <p key={said}>{said}</p>
              ),
            )}
            <SyncAgain />
          </div>
        )}
        {tied.length > 0 && (
          <div className="notice">
            <p>
              知识库里的一处代码变了，这里的{" "}
              {tied.map((h) => itemName(h.item).name).join("、")}{" "}
              先用旧的，现在不用你决定。
            </p>
            <StandsStill rows={tied} stopped={waits?.stopped} />
            <p>{SAME_COPY}</p>
            {tied.some((h) => !h.tied!.unreachable) && <SyncAgain />}
          </div>
        )}
        <StillOld changes={declinedAt(sync?.declined, id)} />
        <OwnPlaces places={ownOf(status, id)} writable={!!writable} />
        {(unavailable ? [] : unreadableOf(status, id)).map((entry) => (
          <div key={`${entry.kind}:${entry.id}`} className="notice">
            <p>
              <Said text={entry.why} />。
            </p>
            <Versions {...entry} />
          </div>
        ))}
        <KeptPackages items={kept} />
        <Listed title="要先手工改" items={steps} />
        {exposed.length > 0 && (
          <div className="notice">
            <p>
              这些文件里有加密条目的内容，但这台电脑上的其他账户也能读。写入一次，就会改成只有你的账户能读。
            </p>
            <ul className="bullets">
              {exposed.map((path) => (
                <li key={path}>
                  <PathText path={path} />
                </li>
              ))}
            </ul>
          </div>
        )}
        {stuck && <p>{stuck}</p>}
        {back && can("local.takeover_preview") === "ready" && (
          <div className="actions">
            <button type="button" onClick={takeOver}>
              重新接管
            </button>
            <span className="muted">
              agent 里原有的那份会换成知识库里的，不会出现两遍。
            </span>
          </div>
        )}
        {(stuck ? [] : edits).map((region) => (
          <LocalEdit
            key={`${region.region.path}\0${region.region.locator}`}
            region={region}
            byHand={steps.some((step) => step.includes(region.region.path))}
            round={round}
            change={change}
          />
        ))}
        {writable && (
          <WritePlan
            target={id}
            back={back || repair}
            settled={
              !repair &&
              !back &&
              !fresh &&
              regions.every((r) => ["clean", "kept"].includes(r.status))
            }
            round={round}
            change={change}
          />
        )}
        {regions.length > 0 && (
          <Fold title={`Continuo 在这里管理 ${regions.length} 处`}>
            <ul className="files">
              {regions.map(({ region, candidates }, index) => (
                <li key={index}>
                  <PathText path={region.path} />
                  <small>
                    {keyOf(region.locator)}
                    来自{" "}
                    {candidates.map((c) => nameOf(c.kind, c.id)).join("、") ||
                      "知识库"}
                  </small>
                </li>
              ))}
            </ul>
          </Fold>
        )}
      </Panel>
      {status && !stuck && (
        <History target={id} round={round} change={change} />
      )}
    </>
  );
}

/** What this page reads of `sync.held`. */
export interface Waiting {
  held: HeldEntry[];
  code_changes?: CodeChange[];
  stopped?: { target: string }[];
}
/** Where the agent keeps something of its own, and how to have the library's there instead. */
function OwnPlaces({
  places,
  writable,
}: {
  places: OwnPlace[];
  /** The preview below replaces them. */
  writable: boolean;
}) {
  if (!places.length) return null;
  return (
    <div className="notice">
      <strong>这 {places.length} 处归 agent 自己管，Continuo 不写</strong>
      <ul className="bullets">
        {places.map((place) => (
          <li key={`${place.path}\0${place.locator}`}>
            <Said text={place.why} />
          </li>
        ))}
      </ul>
      <p>
        {places.some((place) => place.state === "declined")
          ? "想留着就不用做什么。说过不要的，想换成知识库里的，先到同步页「本机保持不变的项」里点「恢复跟随」，同步一次再接受，原来的会先备份。"
          : places.every((place) => place.stuck)
            ? "想留着就不用做什么。想换成知识库里的，照上面说的处理好，再同步一次。"
            : writable
              ? "要换成知识库里的，用下面的预览写入，原来的先备份。想留着就不用做什么。"
              : "想留着就不用做什么。要换成知识库里的，先处理好这个落点上的其他事，再在这里写入。"}
      </p>
    </div>
  );
}

/** What waits on the sync page. A landing that only got another folder says so. */
function Waits({ items, data }: { items: string[]; data?: Waiting }) {
  const itemName = useItemName();
  const moves = data?.held.filter((h) => items.includes(h.item) && isMove(h));
  const groups = changesOf(data?.code_changes, items);
  const single = items.filter(
    (item) => !groups.some((g) => g.items.some((i) => i.item === item)),
  );
  const names = (item: string) => itemName(item).name;
  return (
    <div className="notice">
      <strong>
        {moves?.length
          ? "这个落点换了目录，等你决定"
          : `${groups.length + single.length} 处改动在等你决定`}
      </strong>
      <ul className="bullets">
        {groups.map((group) => {
          const here = group.items
            .map((i) => i.item)
            .filter((item) => items.includes(item));
          return (
            <li key={here[0]}>
              知识库里的一处代码变了，这里有 {here.length} 项用到它：
              {here.map(names).join("、")}
            </li>
          );
        })}
        {single.map((item) => {
          const { name, slot } = itemName(item);
          const move = moves?.find((h) => h.item === item);
          return (
            <li key={item}>
              {name} {slot && <span className="tag">{slot}</span>}
              {move &&
                (isSameText(move)
                  ? " 换了位置，内容没变"
                  : " 换了位置，内容也有新版本")}
            </li>
          );
        })}
      </ul>
      {!!moves?.length && (
        <p>
          接受其中任何一项，就是接受整个落点：写到新的目录，原来那里的会移除。决定之前，原来的目录照旧在用。
        </p>
      )}
      <ToDecide items={items} changes={data?.code_changes} />
    </div>
  );
}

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
