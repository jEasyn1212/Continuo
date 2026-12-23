import { useState } from "react";
import { Panel, useConnection } from "../common";
import { Unfinished, useActing, type Done } from "./acting";
import { Proposal } from "./Proposal";
import type { Kind, Row, Written } from "./types";
import { oneLine } from "./visible";
import { KINDS, validId } from "./words";

type Task = "rename" | "encrypt" | "delete";

/** Rename, encrypt and delete: each says what it reaches before anything happens. */
export function Manage({
  row,
  entries,
  sets,
  when,
  locked,
  reread,
  onDone,
}: {
  row: Row & { kind: Kind };
  entries: Row[];
  sets: Row[];
  when: string;
  locked: boolean;
  reread: () => void;
  /** `id`: what to show next; `null` when the entry is gone. */
  onDone: (done: Done, id: string | null) => void;
}) {
  const { can } = useConnection();
  const [task, setTask] = useState<Task | null>(null);
  const [newId, setNewId] = useState("");
  const acting = useActing(reread);
  const { kind, id } = row;
  const name = `「${oneLine(row.title)}」`;
  const taken = entries.some((e) => e.kind === kind && e.id === newId);
  const problem = !newId
    ? ""
    : newId === id
      ? "和现在的编号一样。"
      : taken
        ? "已经有这个编号了，换一个。"
        : validId(newId)
          ? ""
          : "只能用小写字母、数字和短横线，字母开头，最多 64 个字。";
  const close = () => {
    setTask(null);
    setNewId("");
    acting.clear();
  };
  const usedBy = row.sets.map(
    (s) => `「${oneLine(sets.find((x) => x.id === s.id)?.title ?? s.id)}」`,
  );
  const encryptable = kind !== "mcp" && !row.encrypted && !row.vendor;
  // Core cannot give an encrypted entry to an agent yet: every landing using it would stop.
  const inUse = row.sets.length > 0 || !!row.required_by?.length;
  const mayEncrypt = can("library.encrypt");
  return (
    <Panel title="管理">
      {locked ? (
        <p className="muted">先保存或放弃正在改的内容，再来改编号或删除。</p>
      ) : !task ? (
        <div className="actions library-start">
          <button type="button" onClick={() => setTask("rename")}>
            改编号
          </button>
          {encryptable && (
            <button type="button" onClick={() => setTask("encrypt")}>
              加密
            </button>
          )}
          <button
            type="button"
            className="danger"
            onClick={() => setTask("delete")}
          >
            删除
          </button>
        </div>
      ) : task === "rename" ? (
        <Proposal
          edit={
            newId && !problem
              ? {
                  action: "rename_id",
                  kind,
                  id,
                  new_id: newId,
                  expected: row.version,
                }
              : null
          }
          when={when}
          delay={500}
          acting={acting}
          confirm="改编号"
          onCancel={close}
          onConfirm={async (preview) => {
            const outcome = await acting.run<Written>("library.rename_id", {
              kind,
              id,
              new_id: newId,
              expected: row.version,
              plan: preview.plan,
            });
            if (outcome.status === "done")
              onDone(
                {
                  what: `${name}的编号改成了 ${newId}`,
                  written: outcome.data,
                  preview,
                },
                newId,
              );
          }}
        >
          <p>
            编号是文件名，组合和布局靠它找到这一条，改了会一起更新。只想改显示的标题，在上面的「标题和说明」里改就行。
          </p>
          <label className="library-field">
            <span>新编号（现在是 {id}）</span>
            <input
              value={newId}
              disabled={acting.busy}
              spellCheck={false}
              autoCapitalize="off"
              onChange={(e) => setNewId(e.target.value.trim())}
            />
          </label>
          {problem && <p className="warn-text">{problem}</p>}
          <p className="muted">改完以后，旧编号 {id} 不能再用。</p>
        </Proposal>
      ) : task === "delete" ? (
        <Proposal
          edit={{ action: "delete", kind, id, expected: row.version }}
          when={when}
          acting={acting}
          confirm={`删除${name}`}
          danger
          onCancel={close}
          onConfirm={async (preview) => {
            const outcome = await acting.run<Written>("library.delete", {
              kind,
              id,
              expected: row.version,
              plan: preview.plan,
            });
            if (outcome.status === "done")
              onDone(
                {
                  what: `${name}已经从知识库删除`,
                  written: outcome.data,
                  preview,
                },
                null,
              );
          }}
        >
          <p>
            <strong>
              {usedBy.length
                ? `${name}还在组合${usedBy.join("、")}里用着，删除会把它一起拿掉。`
                : `没有组合在用${name}。`}
            </strong>
          </p>
          {!!row.layouts.length && (
            <p>
              受影响的布局：{row.layouts.join("、")}
              。用这些布局的其他设备，同步以后也不会再有它。
            </p>
          )}
          {!!row.required_by?.length && (
            <p className="warn-text">
              技能 {row.required_by.join("、")}{" "}
              还需要它，要先去掉那边的依赖才能删。
            </p>
          )}
          <p className="muted">
            删除以后这个编号不能再用，这里也没有恢复的入口。以前的内容还留在 Git
            历史里。只是暂时不用的话，从组合里移出就行。
          </p>
        </Proposal>
      ) : (
        <div className="inset library-proposal">
          <p>
            <strong>
              加密以后，私有仓里的{KINDS[kind].name}只有你批准过的设备能打开。
            </strong>
          </p>
          <ul className="library-plain">
            <li>
              以前的内容还是明文留在 Git 历史里，加密藏不住已经提交过的版本。
            </li>
            <li>
              加密后这里只显示编号，不显示标题和正文，也不能在这里改或改回明文。
            </li>
            <li>设备钥匙和恢复口令都丢了，就再也打不开。</li>
            <li>要连上私有仓，加密后的文件会马上推送上去。</li>
          </ul>
          {inUse ? (
            <p className="warn-text">
              {usedBy.length
                ? `${name}还在组合${usedBy.join("、")}里。`
                : `还有技能需要${name}。`}
              现在的版本还不能把加密的内容交给
              agent，加密以后，用到它的落点会全部停止更新。要加密的话，先把它从这些地方移出。
            </p>
          ) : (
            mayEncrypt !== "ready" && (
              <p className="muted">
                {mayEncrypt === "off"
                  ? "这个网页没有开启需要的权限。请到 App 里做，或者重启 Continuo Web 并加上 --allow-writes --allow-admin --allow-network。"
                  : "这个功能尚未提供。"}
              </p>
            )
          )}
          <Unfinished acting={acting} />
          <div className="actions">
            <button type="button" disabled={acting.busy} onClick={close}>
              取消
            </button>
            {mayEncrypt === "ready" && !inUse && (
              <button
                type="button"
                className="primary"
                disabled={acting.busy}
                onClick={async () => {
                  const outcome = await acting.run<unknown>("library.encrypt", {
                    kind,
                    id,
                  });
                  if (outcome.status === "done")
                    onDone(
                      {
                        what: `${name}已经加密，并推送到私有仓`,
                        note: "以前的明文还留在 Git 历史里。",
                      },
                      id,
                    );
                }}
              >
                {acting.busy ? "正在处理…" : "看确认内容，然后加密"}
              </button>
            )}
          </div>
        </div>
      )}
    </Panel>
  );
}
