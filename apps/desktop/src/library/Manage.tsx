import { useState } from "react";
import {
  call,
  LandingLabel,
  oneLine,
  Panel,
  patient,
  useConnection,
  useLoad,
  useShell,
} from "../common";
import { Unfinished, useActing, type Acting, type Done } from "./acting";
import { Proposal } from "./Proposal";
import type { Composition, Kind, Row, Written } from "./types";
import { readers } from "./Uses";
import { KINDS, USES, validId } from "./words";

type Task = "rename" | "encrypt" | "delete";

/** Rename, encrypt and delete: each says what it reaches before anything happens. */
export function Manage({
  row,
  entries,
  sets,
  composition,
  when,
  locked,
  reread,
  onDone,
}: {
  row: Row & { kind: Kind };
  entries: Row[];
  sets: Row[];
  composition: Composition | undefined;
  when: string;
  locked: boolean;
  reread: () => void;
  /** `id`: what to show next; `null` when the entry is gone. */
  onDone: (done: Done, id: string | null) => void;
}) {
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
  return (
    <Panel title="管理">
      {row.encrypted ? (
        <p className="muted">
          加密的条目不能改编号，也不能删除。不想再给 agent
          用，就在上面把它从组合里移出。
        </p>
      ) : locked ? (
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
        <Encrypt
          row={row}
          name={name}
          landings={composition && readers(composition, kind, id)}
          unknown={composition?.targets.filter((t) => t.error).length ?? 0}
          acting={acting}
          onCancel={close}
          onDone={(done) => onDone(done, id)}
        />
      )}
    </Panel>
  );
}

/** Encrypts the whole entry: who reads it now goes on reading it, and what stays readable. */
function Encrypt({
  row,
  name,
  landings,
  unknown,
  acting,
  onCancel,
  onDone,
}: {
  row: Row & { kind: Kind };
  name: string;
  /** Absent while nobody can tell which landings read it. */
  landings?: ReturnType<typeof readers>;
  unknown: number;
  acting: Acting;
  onCancel: () => void;
  onDone: (done: Done) => void;
}) {
  const { can } = useConnection();
  const { openPage } = useShell();
  const may = can("library.encrypt");
  // Without a confirmed list of devices there is nobody to encrypt for.
  const devices = useLoad(
    may === "ready" && can("device.list") === "ready" ? "devices" : null,
    () =>
      patient(() => call<{ this_device?: { member: boolean } }>("device.list")),
  );
  const outside = devices.data?.this_device?.member === false;
  const written = landings?.filter((l) => l.use !== "manual") ?? [];
  const { kind, id } = row;
  return (
    <div className="inset library-proposal">
      <p>
        <strong>
          加密以后，私有仓里的{KINDS[kind].name}只有你批准过的设备能打开。
        </strong>
      </p>
      {written.length > 0 ? (
        <>
          <p>
            这台电脑上有 {written.length} 个落点在用它，加密以后照样能读到：
          </p>
          <ul className="rows" aria-label="受影响的落点">
            {written.map((l) => (
              <li key={l.target}>
                <LandingLabel agent={l.agent} landing={l.target} />
                <span className="tag">{USES[l.use]}</span>
              </li>
            ))}
          </ul>
        </>
      ) : (
        landings &&
        !unknown && <p>这台电脑上没有落点在用它，不影响任何 agent。</p>
      )}
      {(!landings || unknown > 0) && (
        <p className="warn-text">
          {landings
            ? `还有 ${unknown} 个落点现在算不出内容，不知道有没有在用它。`
            : "现在算不出有哪些落点在用它。"}
        </p>
      )}
      <ul className="bullets">
        <li>以前的内容还是明文留在 Git 历史里，加密藏不住已经提交过的版本。</li>
        {written.length > 0 && (
          <li>
            写给 agent 的文件必须是明文，agent
            才读得懂。这些文件会改成只有你的账户能读，备份里也可能留着明文。
          </li>
        )}
        {row.layouts.length > 0 && (
          <li>
            用布局 {row.layouts.join("、")}{" "}
            的其他电脑，要先在设备名单里，才能继续收到它的更新。
          </li>
        )}
        <li>
          加密后这里只显示编号，不显示标题和正文，也不能在这里改、改编号、删除，或者改回明文。
        </li>
        <li>设备钥匙和恢复口令都丢了，就再也打不开。</li>
        <li>要连上私有仓，加密后的文件会马上推送上去。</li>
      </ul>
      {outside && (
        <div className="notice">
          <p>
            这台电脑还不在设备名单里，现在加密不了。先到「设备与密钥」里建好恢复口令，或者申请加入。
          </p>
          <button type="button" onClick={() => openPage("sync")}>
            去同步页
          </button>
        </div>
      )}
      {may !== "ready" && (
        <p className="muted">
          {may === "off"
            ? "这个网页没有开启需要的权限。请到 App 里做，或者重启 Continuo Web 并加上 --allow-writes --allow-admin --allow-network。"
            : "这个功能尚未提供。"}
        </p>
      )}
      <Unfinished acting={acting} />
      <div className="actions">
        <button type="button" disabled={acting.busy} onClick={onCancel}>
          取消
        </button>
        {may === "ready" && !outside && (
          <button
            type="button"
            className="primary"
            disabled={acting.busy || devices.loading}
            onClick={async () => {
              const outcome = await acting.run<unknown>("library.encrypt", {
                kind,
                id,
              });
              if (outcome.status === "done")
                onDone({
                  what: `${name}已经加密，并推送到私有仓`,
                  note:
                    "以前的明文还留在 Git 历史里。" +
                    (written.length
                      ? "还差一步：到同步页同步一次，这台电脑才会换成加密后的版本。"
                      : ""),
                  sync: written.length > 0,
                });
            }}
          >
            {acting.busy ? "正在处理…" : "看确认内容，然后加密"}
          </button>
        )}
      </div>
    </div>
  );
}
