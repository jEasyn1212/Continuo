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
import { useChange, type Change } from "../common/machine/change";
import { History } from "../common/machine/History";
import { LocalEdit } from "../common/machine/LocalEdit";
import { keyOf, Outcome, ReceiptId, WritesOff } from "../common/machine/parts";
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
} from "../common/machine/states";
import type { Applied, MachineStatus, Plan } from "../common/machine/types";
import { WritePlan } from "../common/machine/WritePlan";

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
  const row = status?.targets.find((t) => t.target === id);
  // What others wrote to a file it shares is not its own yet.
  const fresh = !!row?.abandoned || notStarted(status, id);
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
  const kept = row?.kept_packages;
  const exposed =
    status?.readable_by_others?.paths.filter((path) =>
      regions.some((r) => r.region.path === path),
    ) ?? [];
  const change = useChange(reread, status && [row, held, exposed]);
  const unavailable = status?.unavailable.find((u) => u.target === id);
  const repair = unavailable?.error.details?.reapply === true;
  const steps = row?.manual_steps ?? [];
  const stuck = unfinished(status);
  const back = !stuck && (!!row?.abandoned || givenBack(status, id));
  const writable =
    status &&
    !stuck &&
    !row?.abandoned &&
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
