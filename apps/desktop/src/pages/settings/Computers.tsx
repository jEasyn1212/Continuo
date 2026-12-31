import { useState } from "react";
import {
  ErrorNotice,
  secretName,
  useConnection,
  useNames,
  visible,
  useDraft,
} from "../../common";
import { useDevices, useSecrets, useRefresh, useTodos } from "../../data";
import {
  Button,
  Part,
  Setting,
  Icon,
  Bones,
  Reused,
  Field,
  dayText,
} from "../../design";
import { to } from "../../shell/route";
import { Can, Outcome, useChange } from "../../common/sync/change";
import type { DeviceList } from "../../common/sync/model";

export function Computers() {
  const { data, error } = useDevices();
  const { refresh } = useRefresh();
  return (
    <Can method="device.list">
      {!!error && (
        <Reused>
          <ErrorNotice error={error} retry={refresh} />
        </Reused>
      )}
      {data ? (
        <ComputerList list={data} stale={!!error} />
      ) : (
        !error && <Bones rows={4} />
      )}
    </Can>
  );
}

function joined(at?: number | string) {
  if (at === undefined) return "";
  const date = new Date(typeof at === "number" ? at * 1000 : at);
  return Number.isNaN(date.getTime())
    ? visible(String(at))
    : dayText(date.getTime() / 1000) + "加入";
}

function ComputerList({ list, stale }: { list: DeviceList; stale: boolean }) {
  const { refresh } = useRefresh();
  const change = useChange(refresh, list);
  const { can } = useConnection();
  const { items } = useTodos();
  const secrets = useSecrets();
  const nameOf = useNames();
  const [asking, ask] = useState<string | null>(null);
  const [code, setCode] = useState<string>();
  const [name, setName] = useState("");
  useDraft(!!name, "新电脑的名字");
  const { this_device: me, recipients, pending, review } = list;
  const member = me?.member;
  const outside = !!recipients && member === false;
  const pair = me?.pairing_code ?? code;
  const busy = change.busy || stale;
  const setup = (backend: "keychain" | "file") =>
    change.change(
      () => change.run("device.setup", { backend }),
      backend === "file"
        ? "钥匙做好了，存在这台电脑的独立文件里。"
        : "钥匙做好了，存在登录钥匙串里。",
    );
  async function request() {
    const result = await change.change(
      () => change.run<{ pairing_code?: string }>("device.request"),
      "申请发出去了。到已经能打开密钥的电脑上，去待处理核对两边的码，再批准。",
    );
    if (result?.status === "done") setCode(result.data.pairing_code);
  }
  async function revoke(device: string) {
    const result = await change.change(
      () => change.run("device.revoke", { device }),
      `移除了 ${visible(device)}，密钥已重新加密。它看过的密钥还要逐个换新。`,
    );
    if (result && result.status !== "cancelled") ask(null);
  }
  const key = (
    <Part title="这台电脑的钥匙">
      <Setting
        name={
          !me
            ? "这一版看不到这台电脑有没有钥匙"
            : me.key === null
              ? "还没有钥匙"
              : me.key === "file"
                ? "存在这台电脑的独立文件里"
                : "存在登录钥匙串里"
        }
        about="只留在这台电脑上，不进仓库"
      >
        {member && (
          <span className="mid line">
            <Icon name="check" />
            能打开密钥
          </span>
        )}
      </Setting>
      {member !== true && (
        <>
          {!me?.key && (
            <Can method="device.setup">
              <Setting
                name="给这台电脑做一把钥匙"
                about="打开仓库里的密钥时要用"
              >
                <Button disabled={busy} onClick={() => void setup("file")}>
                  存成独立文件
                </Button>
                <Button disabled={busy} onClick={() => void setup("keychain")}>
                  存进登录钥匙串
                </Button>
              </Setting>
            </Can>
          )}
          {recipients && (
            <Can method="device.request">
              <Setting
                name="申请加入"
                about="在另一台能打开密钥的电脑上核对两边的码，完全一样再批准。"
              >
                <Button
                  disabled={busy || me?.key === null}
                  onClick={() => void request()}
                >
                  {me?.key === null ? "先做好钥匙" : "申请加入"}
                </Button>
              </Setting>
            </Can>
          )}
          {pair && (
            <Setting
              name="这台电脑上的码"
              about={<code>{visible(pair)}</code>}
            />
          )}
        </>
      )}
    </Part>
  );
  const roster = items.find((i) => i.kind === "roster" || i.kind === "join");
  return (
    <>
      {change.result && (
        <Reused>
          <Outcome of={change} />
        </Reused>
      )}
      {outside && key}
      <Part
        title="能打开密钥的电脑"
        note="新电脑想加进来时，会出现在「待处理」里。"
      >
        {(review || !!pending?.length || list.paused) && (
          <Setting
            name={
              review
                ? "名单变了，核对前密钥不会更新"
                : pending?.length
                  ? `${pending.length} 台电脑想加进来`
                  : "密钥更新暂停了"
            }
          >
            <a
              className="btn sec"
              href={roster ? to("todo", roster.id) : to("sync")}
            >
              {roster ? "去核对" : "查看同步"}
            </a>
          </Setting>
        )}
        {!recipients && (
          <Setting
            name="还没启用密钥"
            about="只同步文字和技能的话，用不着设置。"
          />
        )}
        {recipients && !outside && <Can method="device.revoke" />}
        {recipients?.devices.map((d) => {
          const mine = d.id === me?.id;
          const by = d.approved_by;
          const how =
            by === "init"
              ? "第一台电脑"
              : by === "recovery"
                ? "用恢复口令加入"
                : by
                  ? "由 " + visible(by) + " 批准"
                  : "";
          return (
            <div key={d.id}>
              <Setting
                name={visible(d.id) + (mine ? "（这台）" : "")}
                about={[joined(d.joined_at), how].filter(Boolean).join("，")}
              >
                {!mine && !outside && (
                  <Can method="device.revoke" quiet>
                    <Button
                      kind="txt"
                      disabled={busy}
                      aria-expanded={asking === d.id}
                      onClick={() => ask(asking === d.id ? null : d.id)}
                    >
                      {asking === d.id ? "收起" : "移除…"}
                    </Button>
                  </Can>
                )}
              </Setting>
              {!mine && !outside && asking === d.id && (
                <Can method="device.revoke" quiet>
                  <div
                    className="inset"
                    role="group"
                    aria-label={`移除 ${d.id}`}
                  >
                    <p>
                      先去 GitHub 收回它的访问权，否则它还能拉取和改动私有仓库。
                    </p>
                    <p>
                      移除后不再给它新密钥。这台电脑上的连接要重新允许用密钥。它看过的密钥收不回来，要去各个网站换新。
                    </p>
                    {secrets.error || !secrets.data ? (
                      <p>密钥列表还没读出来。</p>
                    ) : (
                      <p>
                        {secrets.data.published
                          .map((id) =>
                            secretName(id, secrets.data?.uses, nameOf),
                          )
                          .join("、") || "目前没有已发布的密钥"}
                      </p>
                    )}
                    {!me && <p>不能移除正在用的这台电脑。</p>}
                    <div className="actions">
                      <Button kind="txt" onClick={() => ask(null)}>
                        取消
                      </Button>
                      <Button
                        kind="pri"
                        icon="finger"
                        disabled={busy}
                        onClick={() => void revoke(d.id)}
                      >
                        移除这台电脑
                      </Button>
                    </div>
                  </div>
                </Can>
              )}
            </div>
          );
        })}
        {recipients &&
          !outside &&
          !pending &&
          can("device.approve") === "ready" && (
            <div className="block">
              <Field
                label="新电脑的名字"
                note="这一版看不到申请列表。名字谁都能写，下一步要和新电脑核对两边的码，一样才批准。批准后它能打开全部密钥。"
              >
                <input
                  className="in"
                  aria-label="新电脑的名字"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                />
              </Field>
              <Button
                disabled={busy || !name.trim()}
                onClick={async () => {
                  const result = await change.change(
                    () => change.run("device.approve", { device: name.trim() }),
                    "批准了。新电脑同步后就能打开密钥。",
                  );
                  if (result?.status === "done") setName("");
                }}
              >
                去核对两边的码
              </Button>
            </div>
          )}
      </Part>
      <Part title="恢复口令">
        <Setting
          name={outside ? "没有别的电脑了？" : "电脑都丢了时，靠它找回密钥"}
          about={
            outside
              ? "输入原来的恢复口令就能加入，不用别的电脑批准。"
              : (recipients?.recovery
                  ? "已经设好了。换新后旧口令作废，连接要重新允许用密钥。"
                  : "") +
                "新口令只显示一次，抄下来再输一遍，别和电脑放一起。" +
                (recipients && !me ? "还没加入的话，请输入原来的口令。" : "")
          }
        >
          <Can method="recovery.create">
            <Button
              disabled={busy || me?.key === null}
              onClick={() =>
                void change.change(
                  () => change.run("recovery.create"),
                  outside ? "加入了。" : "恢复口令设置好了。",
                )
              }
            >
              {me?.key === null
                ? "先做好钥匙"
                : outside
                  ? "用恢复口令加入…"
                  : !recipients
                    ? "设置恢复口令…"
                    : member
                      ? "换一个…"
                      : "设置或输入口令…"}
            </Button>
          </Can>
        </Setting>
      </Part>
      {!outside && key}
    </>
  );
}
