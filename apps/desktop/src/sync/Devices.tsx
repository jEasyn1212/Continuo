import { useState, type FormEvent } from "react";
import {
  ErrorNotice,
  type Loaded,
  oneLine,
  Panel,
  ReadsAlong,
  Said,
  secretName,
  useAgents,
  useConnection,
  useNames,
  useTitle,
  visible,
} from "../common";
import { Can, Outcome, Unseen, useChange } from "./change";
import {
  type DeviceList,
  type GrantedAgain,
  type LapsedRelease,
  type Recipients,
  type SecretList,
} from "./model";

/** An RFC 3339 time as the service stores it; shown as is when it is not one. */
const joined = (at?: string | number) => {
  if (at === undefined) return "";
  const date = new Date(typeof at === "number" ? at * 1000 : at);
  return Number.isNaN(date.getTime())
    ? visible(String(at))
    : date.toLocaleDateString("zh-CN", { dateStyle: "medium" });
};
const approver = (by?: string) =>
  !by || by === "init"
    ? "第一台设备"
    : by === "recovery"
      ? "用恢复口令加入"
      : `由 ${visible(by)} 批准`;

export function Devices({
  devices,
  secrets,
  reread,
}: {
  devices: Loaded<DeviceList>;
  secrets: Loaded<SecretList>;
  reread: () => void;
}) {
  const outside =
    devices.data?.this_device?.member === false && !!devices.data.recipients;
  return (
    <>
      <Can method="device.list">
        {devices.error ? (
          <ErrorNotice error={devices.error} />
        ) : !devices.data ? (
          <p role="status">正在读取设备…</p>
        ) : (
          <>
            <Review list={devices.data} reread={reread} />
            {/* What a machine that is not on the list needs first is to get on it. */}
            {outside && <ThisDevice list={devices.data} reread={reread} />}
            {!outside && <Pending list={devices.data} reread={reread} />}
            <Members
              list={devices.data}
              secrets={secrets.data}
              reread={reread}
            />
            {!outside && <ThisDevice list={devices.data} reread={reread} />}
          </>
        )}
      </Can>
      {secrets.error ? (
        <ErrorNotice error={secrets.error} />
      ) : (
        secrets.data && <Secrets list={secrets.data} reread={reread} />
      )}
    </>
  );
}

/** A recipient list that arrived from the repository and nobody checked here yet. */
function Review({ list, reread }: { list: DeviceList; reread: () => void }) {
  const change = useChange(reread, list);
  const { review, recipients } = list;
  if (!review) return <Outcome of={change} />;
  const known = new Map(recipients?.devices.map((d) => [d.id, d.public_key]));
  const next = new Set(review.devices.map((d) => d.id));
  const state = (id: string, key: string) =>
    !known.has(id) ? "新加入" : known.get(id) !== key ? "换了钥匙" : "";
  // `recipients` is the list at the same tip when nothing older is kept: then all are to check.
  const same = JSON.stringify(recipients) === JSON.stringify(review);
  return (
    <Panel
      title="核对能解开密钥的设备"
      aside={<span className="tag warn">等你核对</span>}
    >
      <p>
        私有仓里的设备名单变了。名单上的每台设备都能解开你的密钥，所以在你核对之前，密钥不会更新，也不会交给新设备。有不认识的就不要确认，先去查私有仓是谁改的。
      </p>
      <ul className="rows">
        {review.devices.map((device) => {
          const mark = same ? "" : state(device.id, device.public_key);
          return (
            <li key={device.id}>
              <span>
                <strong>{visible(device.id)}</strong>
                <small>
                  {joined(device.joined_at)} {approver(device.approved_by)}
                </small>
              </span>
              {mark && <span className="tag warn">{mark}</span>}
            </li>
          );
        })}
        {!same &&
          recipients?.devices
            .filter((device) => !next.has(device.id))
            .map((device) => (
              <li key={device.id}>
                <strong>{visible(device.id)}</strong>
                <span className="tag">不在名单里了</span>
              </li>
            ))}
      </ul>
      {!same && recipients && recipients.recovery !== review.recovery && (
        <p className="warn-text">
          恢复钥匙也换了。不是你自己换的，就不要确认。
        </p>
      )}
      <Can method="device.confirm_recipient">
        <p className="muted">
          确认框里会列出每台设备的钥匙指纹，拿不准就到另一台已经核对过的电脑上对照。
        </p>
        <div className="actions">
          <button
            type="button"
            className="primary"
            disabled={change.busy}
            onClick={() =>
              void change.change(
                () =>
                  change.run("device.confirm_recipient", {
                    generation: review.generation,
                  }),
                "名单核对好了。点「立即同步」继续。",
              )
            }
          >
            核对并确认
          </button>
        </div>
      </Can>
      <Outcome of={change} />
    </Panel>
  );
}

function Pending({ list, reread }: { list: DeviceList; reread: () => void }) {
  const change = useChange(reread, list);
  const [name, setName] = useState("");
  const approve = async (device: string) => {
    const outcome = await change.change(
      () => change.run("device.approve", { device }),
      `批准了 ${visible(device)}。它要等自己同步之后才能解开密钥。`,
    );
    if (outcome?.status === "done") setName("");
  };
  if (!list.recipients || (list.pending && !list.pending.length))
    return <Outcome of={change} />;
  return (
    <Panel title="申请加入的设备">
      <p>
        批准之后，那台设备就能解开你的全部密钥。先走到新设备跟前，看它屏幕上的配对码，和
        {list.pending ? "这里" : "确认框里"}
        的一模一样才批准。只看这台电脑上的名字不够，名字谁都能写。
      </p>
      <Can method="device.approve" />
      {list.pending ? (
        <ul className="rows">
          {list.pending.map((request) => (
            <li key={request.device}>
              <span>
                <strong>{visible(request.device)}</strong>
                <small>配对码</small>
                <code className="sync-code">
                  {visible(request.pairing_code)}
                </code>
              </span>
              <Can method="device.approve" quiet>
                <button
                  type="button"
                  disabled={change.busy}
                  onClick={() => void approve(request.device)}
                >
                  新设备上也是这个码，批准
                </button>
              </Can>
            </li>
          ))}
        </ul>
      ) : (
        <>
          <Unseen>有哪些设备在申请，</Unseen>
          <Can method="device.approve" quiet>
            <form
              className="inset"
              onSubmit={(event: FormEvent) => {
                event.preventDefault();
                void approve(name.trim());
              }}
            >
              <label>
                新设备的名字
                <input
                  value={name}
                  spellCheck={false}
                  autoComplete="off"
                  onChange={(event) => setName(event.target.value)}
                />
              </label>
              <p className="muted">
                配对码会显示在下一步的确认框里，在那里和新设备上的对照。
              </p>
              <div className="actions">
                <button disabled={!name.trim() || change.busy}>
                  去核对配对码
                </button>
              </div>
            </form>
          </Can>
        </>
      )}
      <Outcome of={change} />
    </Panel>
  );
}

function Members({
  list,
  secrets,
  reread,
}: {
  list: DeviceList;
  secrets?: SecretList;
  reread: () => void;
}) {
  const change = useChange(reread, list);
  const [asking, setAsking] = useState<string | null>(null);
  const nameOf = useNames();
  const named = (id: string) => secretName(id, secrets?.uses, nameOf);
  const recipients: Recipients | null = list.recipients;
  if (!recipients)
    return (
      <Panel title="能解开密钥的设备">
        <p className="muted">
          还没有启用密钥。只同步文字和技能的话，用不着设置。
        </p>
      </Panel>
    );
  const mine = list.this_device?.id;
  // Only a machine on the list can change it.
  const outside = list.this_device?.member === false;
  const revoke = async (device: string) => {
    const outcome = await change.change(
      () => change.run("device.revoke", { device }),
      `撤销了 ${visible(device)}，密钥已经重新加密。它以前见过的密钥仍然要一个个换掉。`,
    );
    if (outcome && outcome.status !== "cancelled") setAsking(null);
  };
  return (
    <Panel
      title="能解开密钥的设备"
      aside={<span className="muted">{recipients.devices.length} 台</span>}
    >
      {!outside && <Can method="device.revoke" />}
      <Outcome of={change} />
      <ul className="rows">
        {recipients.devices.map((device) => (
          <li key={device.id}>
            <span>
              <strong>{visible(device.id)}</strong>
              <small>
                {joined(device.joined_at)} {approver(device.approved_by)}
              </small>
            </span>
            {device.id === mine ? (
              <span className="tag">这台电脑</span>
            ) : (
              <Can method="device.revoke" quiet>
                {asking !== device.id && !outside && (
                  <button
                    type="button"
                    className="danger"
                    disabled={change.busy}
                    onClick={() => setAsking(device.id)}
                  >
                    撤销…
                  </button>
                )}
              </Can>
            )}
            {asking === device.id && (
              <div
                className="inset sync-wide"
                role="group"
                aria-label={`撤销 ${device.id}`}
              >
                <p>
                  <strong>先去 GitHub 收回它的访问权。</strong>
                  不收回的话，它还能拉取和改动私有仓。
                </p>
                <p>
                  撤销之后，新的密钥不再给它；它已经拿到过的收不回来，要去各个网站换新的：
                  {secrets
                    ? secrets.published.map(named).join("；") ||
                      "目前没有发布过密钥"
                    : "密钥列表还没读出来"}
                  。
                </p>
                {!mine && <p className="muted">不能撤销你正在用的这台电脑。</p>}
                <div className="actions">
                  <button type="button" onClick={() => setAsking(null)}>
                    取消
                  </button>
                  <button
                    type="button"
                    className="danger"
                    disabled={change.busy}
                    onClick={() => void revoke(device.id)}
                  >
                    撤销这台设备
                  </button>
                </div>
              </div>
            )}
          </li>
        ))}
      </ul>
    </Panel>
  );
}

const KEYS = {
  file: "存在本机的独立文件里",
  keychain: "存在 macOS 登录钥匙串里",
};

/** Key storage, joining and the recovery passphrase of the machine in front of the person. */
function ThisDevice({
  list,
  reread,
}: {
  list: DeviceList;
  reread: () => void;
}) {
  const change = useChange(reread, list);
  const [code, setCode] = useState<string | null>(null);
  const me = list.this_device;
  const started = list.recipients !== null;
  // Unknown is not `false`: every step the service may still allow stays on offer.
  const member = me?.member;
  const needsKey = !me || me.key === null;
  const pairing = me?.pairing_code ?? code;
  // Counting steps only makes sense when it is known that none was taken.
  const step = (n: 1 | 2) =>
    me?.key === null ? `第${n === 1 ? "一" : "二"}步：` : "";
  const setup = (backend: "keychain" | "file") =>
    void change.change(
      () => change.run("device.setup", { backend }),
      `这台电脑的钥匙做好了，${KEYS[backend]}。`,
    );
  const request = async () => {
    const outcome = await change.change(
      () => change.run<{ pairing_code?: string }>("device.request"),
      "申请发出去了。到一台已经能用的电脑上打开这个页面，核对配对码后批准。",
    );
    if (outcome?.status === "done") setCode(outcome.data.pairing_code ?? null);
  };
  return (
    <Panel
      title={me ? `这台电脑 · ${visible(me.id)}` : "这台电脑"}
      aside={
        member !== undefined && (
          <span className={member ? "tag done" : "tag"}>
            {member ? "能解开密钥" : "还不能解开密钥"}
          </span>
        )
      }
    >
      {me ? (
        <p>
          {me.key ? `这台电脑的钥匙${KEYS[me.key]}。` : "这台电脑还没有钥匙。"}
        </p>
      ) : (
        <Unseen>这台电脑有没有钥匙、在不在名单里，</Unseen>
      )}
      <Outcome of={change} />
      {pairing && member !== true && (
        <div className="inset">
          <p>在另一台电脑上批准之前，核对那边显示的是不是同一个配对码：</p>
          <code className="sync-code">{visible(pairing)}</code>
        </div>
      )}
      {needsKey && member !== true && (
        <Can method="device.setup">
          <div className="inset">
            <h3>{step(1)}给这台电脑做一把钥匙</h3>
            <p>
              密钥加密后才进私有仓，要有钥匙才能解开。钥匙只留在这台电脑上。
            </p>
            <div className="actions">
              <button
                type="button"
                disabled={change.busy}
                onClick={() => setup("file")}
              >
                存成独立文件
              </button>
              <button
                type="button"
                className="primary"
                disabled={change.busy}
                onClick={() => setup("keychain")}
              >
                存进登录钥匙串
              </button>
            </div>
          </div>
        </Can>
      )}
      {started && member !== true && (
        <Can method="device.request">
          <div className="inset">
            <h3>{step(2)}申请加入</h3>
            <p>发出申请后会显示一个配对码，在另一台能用的电脑上核对并批准。</p>
            <div className="actions">
              <button
                type="button"
                disabled={change.busy || me?.key === null}
                onClick={() => void request()}
              >
                {me?.key === null ? "先做好钥匙" : "申请加入"}
              </button>
            </div>
          </div>
        </Can>
      )}
      <Can method="recovery.create">
        <div className="inset">
          <h3>
            {!started
              ? `${step(2)}设置恢复口令，启用密钥`
              : member === false
                ? "没有别的电脑了？用恢复口令加入"
                : member
                  ? "更换恢复口令"
                  : "恢复口令"}
          </h3>
          <p>
            {started && member === false
              ? "输入原来的恢复口令，这台电脑就能解开密钥，不用别的电脑批准。"
              : "Continuo 会生成一个口令，只显示这一次，抄下来后要再输一遍。所有电脑都丢了时，只有它能找回密钥，所以要记在别处，不要和电脑放在一起。"}
            {started &&
              member === undefined &&
              "这台电脑还没加入的话，不会生成新的，要输入原来的口令。"}
          </p>
          <div className="actions">
            <button
              type="button"
              disabled={change.busy || me?.key === null}
              onClick={() =>
                void change.change(
                  () => change.run("recovery.create"),
                  "恢复口令设置好了。",
                )
              }
            >
              {me?.key === null
                ? "先做好钥匙"
                : !started
                  ? "设置恢复口令"
                  : member === false
                    ? "用恢复口令加入"
                    : member
                      ? "更换恢复口令"
                      : "设置或输入恢复口令"}
            </button>
          </div>
        </div>
      </Can>
    </Panel>
  );
}

type Use = NonNullable<SecretList["uses"]>[number];
interface Granted {
  targets?: string[];
  /** What core calls the state after it. */
  status?: string;
}
const sameConnection = (use: Use) => (other: Use) =>
  other.id === use.id && other.entry === use.entry;

/** One connection in one file: who has it, who else reads the file, and what can be done. */
function Release({
  use,
  all,
  busy,
  grant,
  revoke,
}: {
  use: Use;
  all: Use[];
  busy: boolean;
  grant: () => void;
  revoke: () => void;
}) {
  const title = useTitle();
  const nameOf = useNames();
  const { can } = useConnection();
  const having = all.filter(sameConnection(use));
  const takes = (target: string) => having.some((u) => u.target === target);
  const shared = (use.with ?? []).filter(takes);
  const readers = (use.with ?? []).filter((target) => !takes(target));
  const { status, manual_steps: steps = [] } = use;
  // The line is only named where the value was found, or it stands as it was written.
  const stands = steps.find((step) =>
    /第 [\d、 ]+ 行(还有|有这个密钥)|密钥还在里面/.test(step),
  );
  return (
    <li>
      <span>
        {[use.target, ...shared].map(title).join("、")}
        {use.entry && <small>{nameOf("mcp", use.entry)}</small>}
        {shared.length > 0 && <small>读的是同一个文件，放行一次就都能用</small>}
        {readers.length > 0 && (
          <small>{readers.map(title).join("、")} 也读得到这个文件</small>
        )}
        {status === "recorded" && (
          <small>还没写进文件，应用或接管这个落点时一起写</small>
        )}
        <ReadsAlong use={use} />
        {status === "unknown" && !steps.length && (
          <small>
            这条连接有改动在等决定，或者还没推送。文件里可能还留着以前放行的密钥
          </small>
        )}
        {steps.map((step) => (
          <small key={step} className="warn-text">
            <Said text={step} />
          </small>
        ))}
      </span>
      <span className="actions">
        {status === "granted" && <span className="tag done">已放行</span>}
        {status === "recorded" && <span className="tag done">已记下</span>}
        {status === "lapsed" && <span className="tag warn">放行已失效</span>}
        {status === "unknown" &&
          (stands ? (
            <span className="tag warn">
              {stands.includes("被手工改过")
                ? "被手工改过，密钥还在"
                : "密钥还在"}
            </span>
          ) : (
            <span className="tag">现在说不准</span>
          ))}
        {(status === "pending" || status === "lapsed") && (
          <button type="button" disabled={busy} onClick={grant}>
            {status === "lapsed" ? "重新放行" : "放行"}
          </button>
        )}
        {status !== "pending" && can("secret.revoke") === "ready" && (
          <button type="button" disabled={busy} onClick={revoke}>
            {status === "lapsed" ? "现在就收回" : "收回"}
          </button>
        )}
      </span>
    </li>
  );
}

const placeOf = ({ target, entry }: { target: string; entry: string }) =>
  `${target}\0${entry}`;
/** Releases that no longer hold: ticked ones are renewed with one confirmation. */
function Lapsed({
  list: { again = [], alone = [] },
  busy,
  renew,
  grant,
}: {
  list: SecretList;
  busy: boolean;
  renew: (rows: LapsedRelease[]) => void;
  grant: (use: { id: string; target: string; entry: string }) => void;
}) {
  const title = useTitle();
  const nameOf = useNames();
  const { can } = useConnection();
  const [off, setOff] = useState<ReadonlySet<string>>(new Set());
  const picked = again.filter((row) => !off.has(placeOf(row)));
  const about = (row: LapsedRelease) => (
    <span>
      <strong>{nameOf("mcp", row.entry)}</strong>
      <small>{[row.target, ...row.with].map(title).join("、")}</small>
      <small>
        <Said text={row.message} />
      </small>
    </span>
  );
  if (!again.length && !alone.length) return null;
  return (
    <section className="notice" aria-label="放行已失效的连接">
      <strong>有 {again.length + alone.length} 条连接的放行失效了</strong>
      {again.length > 0 && (
        <>
          <p>核对一遍，勾上的可以一次重新放行。不想再给的，去掉勾就不会写。</p>
          <ul className="rows sync-again">
            {again.map((row) => {
              const place = placeOf(row);
              return (
                <li key={place}>
                  <label>
                    <input
                      type="checkbox"
                      checked={!off.has(place)}
                      disabled={busy}
                      onChange={(event) => {
                        const next = new Set(off);
                        if (event.target.checked) next.delete(place);
                        else next.add(place);
                        setOff(next);
                      }}
                    />
                    {about(row)}
                  </label>
                  {row.new_value === null && (
                    <span className="muted">换没换新值还没比过</span>
                  )}
                </li>
              );
            })}
          </ul>
          {again.some((row) => row.new_value === null) && (
            <p className="muted">
              这里不解开密钥，所以比不了；换过的，确认框里会写明。
            </p>
          )}
          <Can method="secret.grant_again">
            <div className="actions">
              <button
                type="button"
                className="primary"
                disabled={busy || !picked.length}
                onClick={() => renew(picked)}
              >
                重新放行这 {picked.length} 条
              </button>
            </div>
          </Can>
        </>
      )}
      {alone.length > 0 && (
        <>
          <h4>这些要一条一条放行</h4>
          <ul className="rows sync-again">
            {alone.map((row) => (
              <li key={placeOf(row)}>
                {about(row)}
                {can("secret.grant") === "ready" && (
                  <span className="actions">
                    {row.ids.map((id) => (
                      <button
                        key={id}
                        type="button"
                        disabled={busy}
                        onClick={() =>
                          grant({ id, target: row.target, entry: row.entry })
                        }
                      >
                        {row.ids.length > 1
                          ? `重新放行 ${oneLine(id)}`
                          : "重新放行"}
                      </button>
                    ))}
                  </span>
                )}
              </li>
            ))}
          </ul>
        </>
      )}
    </section>
  );
}

function Secrets({ list, reread }: { list: SecretList; reread: () => void }) {
  const change = useChange(reread, list);
  const { layout } = useAgents();
  const title = useTitle();
  const nameOf = useNames();
  const { can } = useConnection();
  const [name, setName] = useState("");
  const [target, setTarget] = useState("");
  const [open, setOpen] = useState<string | null>(null);
  const stored = new Set([
    ...list.published,
    ...list.local_only,
    ...list.drafts,
  ]);
  // One that left the library, and may still stand in a file of an agent.
  const over = (list.uses ?? [])
    .filter((use) => use.status !== "pending" && !stored.has(use.id))
    .map((use) => use.id);
  const ids = [...new Set([...stored, ...over])].sort();
  const targets = layout?.targets ?? [];
  const named = (id: string) => secretName(id, list.uses, nameOf);
  const set = (id: string) =>
    change.change(
      () => change.run("secret.set", { id }),
      `${named(id)} 填好了，只在这台电脑上。点「发布」才会加密后存进私有仓。`,
    );
  /** The landings that have the connection, as the answer names them. */
  const users = (use: { target: string }, targets?: string[]) =>
    (targets?.length ? targets : [use.target]).map(title).join("、");
  const grant = (use: { id: string; target: string; entry?: string }) =>
    void change.change(
      () =>
        change.run<Granted | null>("secret.grant", {
          id: use.id,
          target: use.target,
          ...(use.entry && { entry: use.entry }),
        }),
      (done) => {
        const who = `${users(use, done?.targets)}${use.entry ? ` 的 ${nameOf("mcp", use.entry)} ` : " "}`;
        if (done?.status === "已记下")
          return `记下了，现在没有改文件。应用或接管 ${who.trim()} 时，${named(use.id)} 会一起写进去，那时的确认里会列出来。`;
        if (done?.status === "待配置")
          return `${named(use.id)} 放行了。${who.trim()} 还要用别的密钥，都放行以后才写进配置文件。`;
        return `${named(use.id)} 可以在这台电脑上给 ${who}用了，已经写进配置文件。在 agent 里开一个新会话就能用。`;
      },
    );
  const renew = (rows: LapsedRelease[]) =>
    void change.change(
      () =>
        change.run<GrantedAgain>("secret.grant_again", {
          items: rows.map(({ target, entry }) => ({ target, entry })),
        }),
      ({ results }) => {
        const failed = results.filter((row) => row.status !== "已放行");
        const done = results.length - failed.length;
        return {
          text: done
            ? `重新放行了 ${done} 条，已经写进配置文件。在 agent 里开一个新会话就能用。`
            : "一条都没有放行。",
          failed: failed.map(
            (row) =>
              `${users(row, row.targets)} 的 ${nameOf("mcp", row.entry)}：${row.message ?? "没有写进去"}`,
          ),
        };
      },
    );
  const revoke = (use: Use) =>
    void change.change(
      () =>
        change.run<{ targets?: string[]; notice?: string } | null>(
          "secret.revoke",
          {
            id: use.id,
            target: use.target,
            ...(use.entry && { entry: use.entry }),
          },
        ),
      (done) =>
        use.status === "recorded"
          ? `不再记着这次放行了，没有改文件。${users(use, done?.targets)} 应用或接管以后，要用就再放行。`
          : `收回了，配置文件里不再有它的密钥。${users(use, done?.targets)} 用不了${use.entry ? ` ${nameOf("mcp", use.entry)} ` : "这条连接"}了，要再用就重新放行。${done?.notice ? `${done.notice}。` : ""}`,
    );
  return (
    <Panel title="密钥" aside={<span className="muted">{ids.length} 个</span>}>
      <p className="muted">这里只有名字和状态，任何地方都不显示密钥本身。</p>
      {list.paused && (
        <p className="warn-text">
          设备名单要先核对，或者上一次操作还没收尾，密钥暂时不能改。
        </p>
      )}
      <Outcome of={change} />
      <Lapsed list={list} busy={change.busy} renew={renew} grant={grant} />
      {list.drafts.length > 0 && (
        <div className="sync-todo">
          <span>{list.drafts.length} 个填好了还没发布，别的电脑用不了</span>
          <Can method="secret.publish" quiet>
            <button
              type="button"
              disabled={change.busy}
              onClick={() =>
                void change.change(
                  () => change.run("secret.publish"),
                  "加密后发布到私有仓了。别的电脑同步之后才能用上。",
                )
              }
            >
              发布
            </button>
          </Can>
        </div>
      )}
      <Can method="secret.set" />
      {ids.length > 0 && !list.uses && (
        <Unseen>哪些密钥已经放行给了谁，</Unseen>
      )}
      <ul className="rows">
        {ids.map((id) => {
          // Landings that read one place are one row: they are released together.
          const uses = list.uses
            ?.filter((use) => use.id === id)
            .filter(
              (use, index, all) =>
                all.findIndex(
                  (other) =>
                    other.entry === use.entry &&
                    (other.target === use.target ||
                      other.with?.includes(use.target)),
                ) === index,
            );
          return (
            <li key={id}>
              <span>
                <strong>{named(id)}</strong>
                {named(id) !== oneLine(id) && <small>编号 {oneLine(id)}</small>}
                <small>
                  {!stored.has(id)
                    ? "知识库里没有它，agent 的文件里可能还有"
                    : list.drafts.includes(id)
                      ? "填好了，还没发布"
                      : list.published.includes(id)
                        ? "已加密存进私有仓"
                        : "只在这台电脑上"}
                </small>
              </span>
              <span className="actions">
                <Can method="secret.set" quiet>
                  <button
                    type="button"
                    disabled={change.busy}
                    onClick={() => void set(id)}
                  >
                    换新值
                  </button>
                </Can>
                {(can("secret.grant") === "ready" ||
                  can("secret.forget") === "ready") && (
                  <button
                    type="button"
                    aria-expanded={open === id}
                    onClick={() => setOpen(open === id ? null : id)}
                  >
                    放行和移除
                  </button>
                )}
              </span>
              {open === id && (
                <div className="inset sync-wide">
                  <Can method="secret.grant">
                    <p>
                      放行之后，这台电脑会把它写进那个 agent
                      的配置文件。确认框里会写明交给哪个程序、连到哪里。
                      {can("secret.revoke") === "ready" &&
                        uses?.some((use) => use.status !== "pending") &&
                        "收回就是把密钥从文件里拿掉，那条连接就用不了了；收回不能回滚，要用就重新放行。"}
                    </p>
                    {uses ? (
                      uses.length ? (
                        <ul className="rows">
                          {uses.map((use) => (
                            <Release
                              key={`${use.target}:${use.entry}`}
                              use={use}
                              all={list.uses ?? []}
                              busy={change.busy}
                              grant={() => grant(use)}
                              revoke={() => revoke(use)}
                            />
                          ))}
                        </ul>
                      ) : (
                        <p className="muted">现在没有 MCP 用到它。</p>
                      )
                    ) : (
                      <div className="sync-line">
                        <select
                          aria-label="放行给哪个落点"
                          value={target}
                          onChange={(event) => setTarget(event.target.value)}
                        >
                          <option value="">选一个落点</option>
                          {targets.map((t) => (
                            <option key={t.id} value={t.id}>
                              {title(t.id)}
                            </option>
                          ))}
                        </select>
                        <button
                          type="button"
                          disabled={!target || change.busy}
                          onClick={() => grant({ id, target })}
                        >
                          放行
                        </button>
                      </div>
                    )}
                  </Can>
                  {stored.has(id) && (
                    <Can method="secret.forget">
                      <div className="actions">
                        <span className="muted">
                          移除后所有电脑都不能再用它，网站上的旧密钥要另外作废
                        </span>
                        <button
                          type="button"
                          className="danger"
                          disabled={change.busy}
                          onClick={() =>
                            void change.change(
                              () => change.run("secret.forget", { id }),
                              `移除了 ${named(id)}。`,
                            )
                          }
                        >
                          移除
                        </button>
                      </div>
                    </Can>
                  )}
                </div>
              )}
            </li>
          );
        })}
      </ul>
      <Can method="secret.set" quiet>
        <form
          className="sync-line"
          onSubmit={(event: FormEvent) => {
            event.preventDefault();
            void set(name.trim()).then(
              (outcome) => outcome?.status === "done" && setName(""),
            );
          }}
        >
          <input
            aria-label="新密钥的名字"
            placeholder="新密钥的名字，比如 github-token"
            value={name}
            spellCheck={false}
            autoComplete="off"
            onChange={(event) => setName(event.target.value)}
          />
          <button disabled={!name.trim() || change.busy}>填写新密钥</button>
        </form>
        <p className="muted">
          这里只填名字，不要把密钥本身写进来；密钥在下一步的安全输入里填。
        </p>
      </Can>
    </Panel>
  );
}
