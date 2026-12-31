import { useState } from "react";
import {
  ErrorNotice,
  oneLine,
  secretName,
  useConnection,
  useDraft,
  useNames,
} from "../../common";
import { useSecrets, useRefresh, useConfigName } from "../../data";
import {
  Part,
  Setting,
  Button,
  Bones,
  Empty,
  More,
  Table,
  Reused,
  Field,
} from "../../design";
import { to } from "../../shell/route";
import { Can, Outcome, useChange } from "../../common/sync/change";
import type { SecretList } from "../../common/sync/model";

export function Secrets() {
  const { data, error, reload } = useSecrets();
  return (
    <>
      {!!error && (
        <Reused>
          <ErrorNotice error={error} retry={reload} />
        </Reused>
      )}
      {data ? (
        <Keys list={data} stale={!!error} />
      ) : (
        !error && <Bones cols rows={5} />
      )}
    </>
  );
}
function Keys({ list, stale }: { list: SecretList; stale: boolean }) {
  const { refresh } = useRefresh();
  const change = useChange(refresh, list);
  const { can } = useConnection();
  const nameOf = useNames();
  const title = useConfigName();
  const [name, setName] = useState<string | null>(null);
  const [open, setOpen] = useState<string | null>(null);
  const [forget, setForget] = useState<string | null>(null);
  useDraft(!!name, "新密钥的名字");
  const stored = new Set([
    ...list.published,
    ...list.local_only,
    ...list.drafts,
  ]);
  const over = (list.uses ?? [])
    .filter((use) => use.status !== "pending" && !stored.has(use.id))
    .map((use) => use.id);
  const ids = [...new Set([...stored, ...over])].sort();
  const busy = stale || change.busy || list.paused;
  const named = (id: string) => secretName(id, list.uses, nameOf);
  const set = (id: string) =>
    change.change(
      () => change.run("secret.set", { id }),
      `${named(id)} 填好了，只在这台电脑上。发布后才会加密存进私有仓库。`,
    );
  const editable = can("secret.set") === "ready";
  return (
    <Part
      title={`密钥 ${ids.length} 个`}
      note="这里只有名字。密钥本身在哪都不显示。"
      end={
        <Can method="secret.set">
          <Button disabled={busy || name !== null} onClick={() => setName("")}>
            填一个新密钥
          </Button>
        </Can>
      }
    >
      {list.paused && (
        <Setting
          name="密钥暂时不能改"
          about="电脑名单还没核对，或者上次操作还没做完。"
        >
          <a className="link" href={to("settings", "computers")}>
            查看名单
          </a>
        </Setting>
      )}
      {change.result && (
        <Reused>
          <Outcome of={change} />
        </Reused>
      )}
      {name !== null && editable && (
        <form
          className="setting-edit"
          onSubmit={async (e) => {
            e.preventDefault();
            if (!name.trim() || busy) return;
            const result = await set(name.trim());
            if (result?.status === "done") setName(null);
          }}
        >
          <Field
            label="新密钥的名字"
            note="只填名字，密钥本身在下一步安全输入。"
          >
            <input
              autoFocus
              className="in mono"
              aria-label="新密钥的名字"
              autoComplete="off"
              spellCheck={false}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          </Field>
          <div className="actions">
            <Button kind="txt" onClick={() => setName(null)}>
              取消
            </Button>
            <Button kind="pri" type="submit" disabled={busy || !name.trim()}>
              填写密钥
            </Button>
          </div>
        </form>
      )}
      {!!list.drafts.length && (
        <Setting
          name={`${list.drafts.length} 个填好了，还没发布`}
          about="别的电脑还用不到这些新值。发布会把它们一起加密推上去。"
        >
          <Can method="secret.publish">
            <Button
              disabled={busy}
              onClick={() =>
                void change.change(
                  () => change.run("secret.publish"),
                  "加密后发布到私有仓库了，别的电脑同步后才能用上。",
                )
              }
            >
              发布
            </Button>
          </Can>
        </Setting>
      )}
      {!ids.length ? (
        <Empty title="还没有密钥">可以在 MCP 连接里填，也可以在这里填。</Empty>
      ) : (
        <Table
          className="keys"
          head={
            <>
              <span>名字</span>
              <span>谁在用</span>
              <span>存在哪</span>
              <span />
            </>
          }
        >
          {ids.map((id) => {
            const uses = list.uses?.filter((u) => u.id === id);
            const users = uses
              ? [
                  ...new Set(
                    uses.map((u) =>
                      u.entry ? nameOf("mcp", u.entry) : title(u.target),
                    ),
                  ),
                ].join("、") || "没有连接在用"
              : "这一版看不到";
            const where = !stored.has(id)
              ? "库里已移除"
              : list.drafts.includes(id)
                ? "还没发布"
                : list.published.includes(id)
                  ? "私有仓库（加密）"
                  : "只在这台电脑";
            return (
              <div key={id}>
                <div className="tr">
                  <button
                    type="button"
                    data-row
                    className="clip mono"
                    title={named(id) + " · " + oneLine(id)}
                    aria-expanded={open === id}
                    onClick={() => {
                      setForget(null);
                      setOpen(open === id ? null : id);
                    }}
                  >
                    {named(id).replace("收进来的密钥 · 用在 ", "收进来的 · ")}
                  </button>
                  <span className="clip" title={users}>
                    {uses?.[0]?.entry &&
                    uses.every((u) => u.entry === uses[0].entry) ? (
                      <a
                        className="link"
                        href={to("connections", uses[0].entry)}
                      >
                        {users}
                      </a>
                    ) : (
                      users
                    )}
                    {uses?.some((u) => u.status === "pending") && (
                      <span className="mark">，还没允许</span>
                    )}
                  </span>
                  <span className="sub">{where}</span>
                  <More
                    label={`${named(id)} 的更多操作`}
                    items={[
                      editable && {
                        text: "换新值…",
                        disabled: busy,
                        onSelect: () => void set(id),
                      },
                      stored.has(id) &&
                        can("secret.forget") === "ready" && {
                          text: "移除…",
                          disabled: busy,
                          onSelect: () => {
                            setOpen(id);
                            setForget(id);
                          },
                        },
                    ]}
                  />
                </div>
                {open === id && (
                  <div className="inset">
                    <span className="mono">{oneLine(id)}</span>
                    {!stored.has(id) && (
                      <p>库里没有它，agent 的文件里可能还有。</p>
                    )}
                    {!uses?.length && <p>{users}</p>}
                    {uses?.map((u) => (
                      <p key={JSON.stringify([u.entry, u.target])}>
                        {u.entry && (
                          <a className="link" href={to("connections", u.entry)}>
                            {nameOf("mcp", u.entry)}
                          </a>
                        )}{" "}
                        {[u.target, ...(u.with ?? [])].map(title).join("、")} ·{" "}
                        {
                          {
                            pending: "还没允许",
                            recorded: "记下了，还没写进文件",
                            unknown: "现在不知道文件里还有没有",
                            granted: "已允许",
                            lapsed: "需要再允许一次，文件里还有旧值",
                          }[u.status]
                        }{" "}
                        {u.why} {u.manual_steps?.join("。")}
                      </p>
                    ))}
                    {forget === id && stored.has(id) && (
                      <Can method="secret.forget">
                        <p>
                          移除后所有电脑都不能再用它，网站上的旧密钥要另外作废。
                        </p>
                        <div className="actions">
                          <Button kind="txt" onClick={() => setForget(null)}>
                            取消
                          </Button>
                          <Button
                            icon="finger"
                            disabled={busy}
                            onClick={async () => {
                              const result = await change.change(
                                () => change.run("secret.forget", { id }),
                                `移除了 ${named(id)}。`,
                              );
                              if (result?.status === "done") setForget(null);
                            }}
                          >
                            移除密钥
                          </Button>
                        </div>
                      </Can>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </Table>
      )}
    </Part>
  );
}
