import { useState } from "react";
import {
  ErrorNotice,
  oneLine,
  ServiceError,
  useAgents,
  visible,
} from "../../common";
import {
  useEntry,
  useSecrets,
  useConfigName,
  useHeld,
  useMachine,
  type Item,
} from "../../data";
import {
  Bones,
  Empty,
  Fold,
  Head,
  Icon,
  More,
  Reused,
  Strip,
} from "../../design";
import { useText } from "../../common/entry/text";
import { editable as fits } from "../../common/entry/connection";
import { problems } from "../../common/entry/connection";
import { to, useGo } from "../../shell/route";
import {
  Choose,
  EditorBar,
  Encrypt,
  Remove,
  Rename,
  useEditing,
  Who,
  type After,
  reasonTexts,
} from "../entry";
import { READ_ONLY } from ".";
import { Fields, useForm } from "./Form";
import { KeyRoute } from "./Access";

export function Connection({
  row,
  editable,
  first,
  needs,
  changeId,
  targets,
  known,
  unreadable,
  written,
  onRenamed,
  onRemoved,
  onEncrypted,
}: {
  row: Item;
  editable: boolean;
  first: After | null;
  needs: boolean;
  changeId?: string;
  targets: string[];
  known: boolean;
  unreadable: boolean;
  written: string[];
  onRenamed: (after: After, id: string) => void;
  onRemoved: (what: string) => void;
  onEncrypted: (after: After) => void;
}) {
  const { id } = row;
  const go = useGo();
  const [box, setBox] = useState<"name" | "remove" | "lock" | null>(null);
  const read = useEntry("mcp", id),
    entry = read.data;
  const draft = useText(entry);
  const values = useForm(draft.base ?? undefined, draft.dirty);
  const gone =
    read.error instanceof ServiceError && read.error.code === "not_found";
  const agents = useAgents();
  const machine = useMachine(),
    held = useHeld(),
    keys = useSecrets();
  const uses = keys.data?.uses?.filter((u) => u.entry === id) ?? [];
  const allowed = uses.some((u) => u.status !== "pending");
  const lapsed = uses.some((u) => u.status === "lapsed");
  const title = useConfigName();
  const pending =
    held.data?.held.filter((h) => h.key.slot === "mcp" && h.key.id === id) ??
    [];
  const reasons = pending.map(
    (h) => title(h.key.target) + " · " + reasonTexts(h.reasons).join("。"),
  );
  const missing = targets.filter((t) => !written.includes(t));
  const trouble = missing
    .filter((t) => !pending.some((h) => h.key.target === t))
    .map((t) => {
      const target = machine.data?.targets?.find((m) => m.target === t);
      const failure = machine.data?.unavailable?.find((m) => m.target === t);
      return (
        title(t) +
        " · " +
        (target?.stopped
          ? [target.stopped.what, target.stopped.next].join("。")
          : failure
            ? failure.error.message
            : target?.not_started
              ? "要先在 Agent 页写一次"
              : "还没写进去")
      );
    });
  const wrong = problems(values.form);
  const unpublished = (
    values.form.transport === "http" ? values.form.headers : values.form.env
  ).find(
    (p) =>
      p.secret &&
      keys.data?.drafts.includes(p.secret) &&
      !keys.data.published.includes(p.secret) &&
      !keys.data.local_only.includes(p.secret),
  );
  const problem = wrong[0] || (unpublished ? "先发布新密钥，再保存连接。" : "");
  const editing = useEditing({
    draft,
    edit: { kind: "mcp", id, content: draft.text },
    before: { content: draft.base?.content ?? "" },
    gone,
    label: "「" + oneLine(id) + "」",
    problem,
    first,
    onDrop: values.reset,
  });
  const { busy, dirty, torn } = editing;
  const canEdit = editable && !row.vendor;
  const locked = busy || dirty;
  const error =
    editing.saving.trouble?.kind === "failed"
      ? editing.saving.trouble.error
      : editing.impact.error;
  if (gone && !dirty)
    return (
      <Empty title="这一条已经不在库里了">
        可能在别处删掉或改名了。在左边选一条接着看。
      </Empty>
    );
  const note =
    unreadable ||
    row.unreadable ||
    read.error ||
    keys.error ||
    machine.error ||
    held.error ||
    agents.layoutsError ||
    machine.data?.interrupted ||
    uses.some((u) => u.status === "unknown")
      ? "现在读不到完整的写入状态"
      : !known ||
          !machine.data ||
          !keys.data ||
          !held.data ||
          (agents.loading && !agents.layout)
        ? "正在读取…"
        : needs
          ? lapsed
            ? "还要重新允许用密钥"
            : "密钥还没写进去"
          : !targets.length
            ? "没给 agent"
            : missing.length
              ? "还有 " + missing.length + " 份没写进去"
              : "写进了 " + written.length + " 份配置";
  const wait = dirty ? "（先保存）" : "…";
  return (
    <>
      <Head
        name={oneLine(id)}
        end={
          <More
            items={[
              (!!uses.length || (!!keys.data && !keys.data.uses)) && {
                text: "查看密钥去向…",
                disabled: locked,
                onSelect: () => void go(to("connections", id, "allow")),
              },
              allowed && {
                text: "不再允许用密钥…",
                disabled: locked,
                onSelect: () => void go(to("connections", id, "revoke")),
              },
              !!uses.length && canEdit && "-",
              canEdit && {
                text: "改英文名" + wait,
                disabled: locked,
                onSelect: () => setBox("name"),
              },
              canEdit && {
                text: "加密" + wait,
                disabled: locked,
                onSelect: () => setBox("lock"),
              },
              canEdit && "-",
              canEdit && {
                text: "删掉" + wait,
                disabled: locked,
                onSelect: () => setBox("remove"),
              },
            ]}
          />
        }
      >
        <Who
          row={row}
          locked={locked}
          editable={editable}
          onSaved={editing.say}
        />
      </Head>
      {needs && !dirty && (
        <Strip>
          <Icon name="key" className="mark" />
          <span className="grow">
            <strong className="mark">
              {lapsed ? "要重新允许，文件里还有旧值。" : "密钥还没写进去。"}
            </strong>
            先看清它会交给谁。
          </span>
          <a className="btn pri" href={to("connections", id, "allow")}>
            看清楚再允许
          </a>
        </Strip>
      )}
      {changeId && !dirty && (
        <Strip>
          <Icon name="alert" className="mark" />
          <span className="grow mark">
            有改动等你决定。
            {pending.some((h) => h.base)
              ? "你决定之前还用旧的。"
              : "先不写这次改动。"}
          </span>
          <a className="btn sec" href={to("todo", changeId)}>
            去决定
          </a>
        </Strip>
      )}
      {!!read.error && !gone && (
        <Strip>
          <Reused>
            <ErrorNotice error={read.error} retry={read.reload} />
          </Reused>
        </Strip>
      )}
      {torn ? (
        <Choose draft={draft} code onDrop={values.reset} />
      ) : (
        <div className="body scroll pad">
          {row.unreadable && (
            <p>
              这个版本读不了，先升级 Continuo。{row.unreadable}。先不写进
              agent，已经写进去的那份不动。
            </p>
          )}
          {!entry ? (
            read.loading && <Bones rows={6} cols />
          ) : entry.content === null && !dirty ? (
            <p className="mid">
              {entry.unavailable === "too_large"
                ? "完整设置太长，无法显示。"
                : "这里读不到完整设置。"}
            </p>
          ) : !fits(entry) && !dirty ? (
            <div className="block">
              <p>
                这份设置的写法比较特别，从表单保存会丢内容。这里只能看，要改请直接改库里的文件。
              </p>
              <Fold title="完整设置">
                <pre className="src scroll">{visible(entry.content ?? "")}</pre>
              </Fold>
            </div>
          ) : (
            <Fields
              values={{ ...values, text: draft.text }}
              disabled={busy || !canEdit}
              error={error}
              change={(form) => draft.edit(values.set(form))}
            >
              {!dirty &&
                !!uses.length &&
                !needs &&
                !keys.error &&
                !uses.some((u) => u.status === "unknown") && (
                  <div className="block mcp-destination">
                    <h2>密钥走到哪</h2>
                    {uses
                      .filter(
                        (u, i, all) =>
                          all.findIndex(
                            (other) =>
                              other.id === u.id &&
                              (other.target === u.target ||
                                other.with?.includes(u.target)),
                          ) === i,
                      )
                      .map((u) => (
                        <KeyRoute
                          key={u.id + "/" + u.target}
                          use={u}
                          ids={[u.id]}
                          entry={entry}
                        />
                      ))}
                  </div>
                )}
              {dirty && !!wrong.length && (
                <ul className="mark" aria-label="还要改的地方">
                  {wrong.map((w, i) => (
                    <li key={i}>{w}</li>
                  ))}
                </ul>
              )}
            </Fields>
          )}
          {!!agents.layoutsError && (
            <Reused>
              <ErrorNotice error={agents.layoutsError} retry={agents.reload} />
            </Reused>
          )}
          {uses.some((u) => u.status === "unknown") && !dirty && (
            <a className="link" href={to("connections", id, "allow")}>
              还不能确定文件里有没有密钥，查看原因
            </a>
          )}
          {[machine, held].map(({ error, reload }, i) =>
            error ? (
              <Reused key={i}>
                <ErrorNotice error={error} retry={reload} />
              </Reused>
            ) : null,
          )}
          {(!!trouble.length || !!reasons.length) &&
            known &&
            !unreadable &&
            !!machine.data &&
            !!held.data &&
            !machine.error &&
            !held.error && (
              <div className="block mcp-notes">
                {[...reasons, ...trouble].map((s, i) => (
                  <p key={i} className="mid">
                    {oneLine(s)}
                  </p>
                ))}
                <a href={to("agents")} className="link">
                  看各份配置
                </a>
              </div>
            )}
        </div>
      )}
      <EditorBar editing={editing} code idle={canEdit ? note : READ_ONLY} />
      {box === "name" && (
        <Rename row={row} onClose={() => setBox(null)} onDone={onRenamed} />
      )}
      {box === "lock" && (
        <Encrypt
          row={row}
          onClose={() => setBox(null)}
          onDone={(after) => {
            setBox(null);
            onEncrypted(after);
          }}
        />
      )}
      {box === "remove" && (
        <Remove
          row={row}
          onClose={() => setBox(null)}
          onDone={(after) => onRemoved(after.what)}
        />
      )}
    </>
  );
}
