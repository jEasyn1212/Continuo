import { useState } from "react";
import {
  ErrorNotice,
  Fold,
  LandingLabel,
  oneLine,
  Panel,
  PathText,
  ServiceError,
  UnresolvedList,
  useAgents,
  useConnection,
  useNames,
  useShell,
} from "../common";
import { StillPlain } from "../common/entry/StillPlain";
import { Unfinished, type Done } from "./acting";
import { useActing, type Acting } from "../common/entry/acting";
import { SealedFiles } from "./Impact";
import { reached } from "../common/entry/impact";
import { Proposal } from "./Proposal";
import { useImpact } from "../common/entry/reading";
import type { Encrypted, Kind, Row, Written } from "../common/entry/types";
import { KINDS, validId } from "../common/entry/words";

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
  const [task, setTask] = useState<Task | null>(null);
  const [newId, setNewId] = useState("");
  const acting = useActing(reread, [row, entries.map((e) => [e.kind, e.id])]);
  const nameOf = useNames();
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
              受影响的布局：
              {row.layouts.map((l) => `「${nameOf("layout", l)}」`).join("、")}
              。用这些布局的其他设备，同步以后也不会再有它。
            </p>
          )}
          {!!row.required_by?.length && (
            <p className="warn-text">
              技能 {row.required_by.map((s) => nameOf("skill", s)).join("、")}{" "}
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
          when={when}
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
  when,
  acting,
  onCancel,
  onDone,
}: {
  row: Row & { kind: Kind };
  name: string;
  when: string;
  acting: Acting;
  onCancel: () => void;
  onDone: (done: Done) => void;
}) {
  const { can } = useConnection();
  const { openPage } = useShell();
  const nameOf = useNames();
  const may = can("library.encrypt");
  const { kind, id, version } = row;
  const impact = useImpact(
    may === "not_provided"
      ? null
      : { action: "encrypt", kind, id, expected: version },
    when,
  );
  const preview = impact.fresh ? impact.data : undefined;
  const { error } = impact;
  // Why this device cannot encrypt for anybody yet.
  const outside =
    error instanceof ServiceError && error.code === "blocked"
      ? error.details.reason
      : undefined;
  const readers = preview?.readers ?? [];
  const changed = preview ? reached(preview).length : 0;
  const closing = preview?.tightens?.filter((f) => !f.why) ?? [];
  const open = preview?.tightens?.filter((f) => f.why) ?? [];
  return (
    <div className="inset library-proposal">
      <p>
        <strong>
          加密以后，私有仓里的{KINDS[kind].name}只有你批准过的设备能打开。
        </strong>
      </p>
      {outside ? (
        <div className="notice">
          <p>
            {outside === "recipient_confirmation"
              ? "能解开密钥的设备名单还没在这台电脑上核对过，现在加密不了。先同步一次，核对名单。"
              : "这台电脑还不在设备名单里，现在加密不了。先到「设备与密钥」里建好恢复口令，或者申请加入。"}
          </p>
          <button type="button" onClick={() => openPage("sync")}>
            去同步页
          </button>
        </div>
      ) : error ? (
        <ErrorNotice error={error} retry={impact.again} />
      ) : (
        may !== "not_provided" &&
        !preview && (
          <p role="status" className="muted">
            正在算影响…
          </p>
        )
      )}
      {preview && (
        <>
          {readers.length > 0 ? (
            <Readers list={readers} />
          ) : (
            !preview.unresolved?.length && (
              <p>这台电脑上没有落点在用它，不影响任何 agent。</p>
            )
          )}
          {changed > 0 ? (
            <SealedFiles preview={preview} />
          ) : (
            readers.length > 0 && (
              <p>
                写给 agent 的内容不变。
                {!preview.tightens &&
                  "文件原来别的账户也能读的话，到「本机应用」里写入一次，就会改成只有你的账户能读。"}
              </p>
            )
          )}
          {closing.length > 0 && (
            <section>
              <p>
                这些文件现在别的账户也能读，加密成功以后会一起改成只有你的账户能读：
              </p>
              <ul className="bullets" aria-label="会改成只有你能读的文件">
                {closing.map(({ path }) => (
                  <li key={path}>
                    <PathText path={path} />
                  </li>
                ))}
              </ul>
            </section>
          )}
          {open.length > 0 && (
            <section>
              <p className="warn-text">
                这些文件收不紧，加密以后别的账户还是能读：
              </p>
              <ul className="bullets" aria-label="收不紧的文件">
                {open.map(({ path, why = "" }) => (
                  <li key={path}>
                    <PathText path={path} /> <small>{oneLine(why)}</small>
                  </li>
                ))}
              </ul>
            </section>
          )}
          <UnresolvedList items={preview.unresolved} />
        </>
      )}
      {preview?.notice && <StillPlain text={preview.notice} />}
      <section>
        <p>加密前要知道：</p>
        <ul className="bullets" aria-label="加密前要知道">
          <li>加密后不能在这里改、删除，或者改回明文。</li>
          <li>其他电脑要先在设备名单里，才能继续收到它的更新。</li>
          <li>设备钥匙和恢复口令都丢了，就再也打不开。</li>
        </ul>
        <Fold title="更多">
          <ul className="bullets">
            <li>加密后这里只显示编号，不显示标题和正文，编号也不能改。</li>
            {row.layouts.length > 0 && (
              <li>
                用到它的布局：
                {row.layouts.map((l) => nameOf("layout", l)).join("、")}。
              </li>
            )}
            <li>要连上私有仓，加密后的文件会马上推送上去。</li>
          </ul>
        </Fold>
      </section>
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
            disabled={acting.busy || !preview}
            onClick={async () => {
              const outcome = await acting.run<Encrypted | null>(
                "library.encrypt",
                {
                  kind,
                  id,
                },
              );
              if (outcome.status === "done")
                onDone({
                  what: `${name}已经加密，并推送到私有仓`,
                  note: outcome.data?.notice,
                  encrypted: outcome.data ?? undefined,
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

function Readers({ list }: { list: string[] }) {
  const { layout } = useAgents();
  return (
    <>
      <p>这台电脑上有 {list.length} 个落点在用它，加密以后照样能读到：</p>
      <ul className="rows" aria-label="在用它的落点">
        {list.map((id) => (
          <li key={id}>
            <LandingLabel
              agent={layout?.targets.find((t) => t.id === id)?.agent ?? id}
              landing={id}
            />
          </li>
        ))}
      </ul>
    </>
  );
}
