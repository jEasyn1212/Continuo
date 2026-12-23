import { useMemo, useRef } from "react";
import {
  call,
  ErrorNotice,
  ServiceError,
  useAgents,
  useLocalAction,
  useShell,
} from "../common";
import { ConnectRemote } from "./ConnectRemote";
import { KINDS } from "./labels";
import { choicesOf, sourcesOf } from "./PickItems";
import type { Progress, Update } from "./progress";
import { RecoveryKey } from "./RecoveryKey";
import { Ended, isUnknown, Needs, useChange, useFresh } from "./steps";
import type { BatchPreview, BatchResult, Choice, DeviceList } from "./types";

const wants = (choice: Choice, where: string) =>
  Object.values(choice.secrets ?? {}).some((d) => d === where);

/** The exact list, what has to be ready first, and the one confirmation that imports it. */
export function ReviewImport({
  progress,
  update,
}: {
  progress: Progress;
  update: Update;
}) {
  const { instances, loading } = useAgents();
  const { sync } = useShell();
  const run = useLocalAction();
  const change = useChange();
  const before = useRef<string | null>(null);
  const sources = useMemo(
    () => sourcesOf(instances, progress.excluded),
    [instances, progress.excluded],
  );
  const devices = useFresh(
    sync ? `devices@${sync.head}@${sync.remote}` : null,
    () => call<DeviceList>("device.list"),
  );
  // The first answer tells which of the saved choices still exist; the second is the plan.
  const place = sync && `${sync.head}@${sync.remote}`;
  const plan = useFresh(
    sources.length && place
      ? JSON.stringify([
          sources,
          progress.picks,
          place,
          !!devices.data?.recipients,
        ])
      : null,
    async () => {
      const found = await call<BatchPreview>("import.batch_preview", {
        sources,
      });
      const choices = choicesOf(found.items, progress.picks);
      if (!Object.keys(choices).length) return { choices, preview: null };
      return {
        choices,
        preview: await call<BatchPreview>("import.batch_preview", {
          sources,
          choices,
        }),
      };
    },
  );
  const back = () => update({ reviewing: false });
  const backButton = (
    <button type="button" onClick={back} disabled={change.busy}>
      改选择
    </button>
  );
  if (plan.error)
    return (
      <>
        <ErrorNotice error={plan.error} retry={plan.reload} />
        <div className="actions">{backButton}</div>
      </>
    );
  if (!plan.data)
    return (
      <p role="status">
        {loading || plan.loading
          ? "正在按你的选择生成清单…"
          : "没有找到能导入的 agent 配置。"}
      </p>
    );
  const { choices, preview } = plan.data;
  if (!preview)
    return (
      <>
        <Ended
          change={change}
          now={
            before.current && before.current !== sync?.head
              ? "知识库的内容已经更新，刚才勾选的都已在库里，不用再导一次。"
              : "没有勾选要导入的内容。"
          }
        />
        <p role="status">勾选的内容已经在库里，没有新的要导入。</p>
        <div className="actions">
          {backButton}
          <button
            type="button"
            className="primary"
            onClick={() => update({ imported: true, reviewing: false })}
          >
            继续下一步
          </button>
        </div>
      </>
    );

  const picked = preview.items.filter((item) => choices[item.key]);
  const encrypted = picked.filter((item) => choices[item.key].encrypt);
  const synced = picked.filter((item) => wants(choices[item.key], "encrypted"));
  const local = picked.filter((item) => wants(choices[item.key], "local_only"));
  const names = (items: typeof picked) =>
    items.map((item) => choices[item.key].id).join("、");
  // Content that leaves as ciphertext needs the private repository and a recovery passphrase.
  // Whether anything else does is for the service to say when it is asked.
  const refused =
    change.end === "failed" &&
    change.error instanceof ServiceError &&
    ["blocked", "push_rejected"].includes(change.error.code);
  const cipher = encrypted.length + synced.length > 0;
  const needRemote = !sync?.remote && (cipher || refused);
  const needKey =
    devices.data?.recipients === null &&
    (cipher || (refused && local.length > 0));

  async function commit() {
    before.current = sync?.head ?? null;
    const outcome = await change.go(
      () =>
        run<BatchResult>("import.batch_commit", {
          sources,
          choices,
          preview: preview!.digest,
        }),
      (result) =>
        update({
          imported: true,
          reviewing: false,
          picks: {},
          incomplete: result.incomplete,
        }),
    );
    if (
      outcome.status === "failed" &&
      outcome.error instanceof ServiceError &&
      outcome.error.details.published
    )
      update({ imported: true, reviewing: false, picks: {} });
  }

  return (
    <Needs methods={["import.batch_commit"]}>
      <ul className="ob-list" aria-label="将要导入">
        {picked.map((item) => {
          const choice = choices[item.key];
          return (
            <li key={item.key}>
              <strong>{choice.id}</strong>
              <small>
                {" "}
                {KINDS[item.kind]}
                {choice.set !== "common" && ` · 放进「${choice.set}」`}
                {choice.encrypt && " · 整份加密"}
                {item.secrets.length > 0 &&
                  ` · 密钥${
                    wants(choice, "encrypted")
                      ? "加密后同步"
                      : wants(choice, "local_only")
                        ? "只留本机"
                        : "不导入"
                  }`}
              </small>
            </li>
          );
        })}
      </ul>
      <p>
        会在知识库里新增或更新 {preview.changes.length} 个文件
        {preview.layout.selects &&
          `，并让本机使用布局「${preview.layout.layout}」（${preview.layout.targets.join("、")}）`}
        。agent 原来的文件一个字都不改。
      </p>
      <details>
        <summary>看是哪些文件</summary>
        {preview.changes.map((c) => (
          <code key={c.path}>{c.path}</code>
        ))}
      </details>
      {preview.incomplete.length > 0 && (
        <p className="warn-text">
          这些第三方技能取不全，不会导入：{preview.incomplete.join("、")}。
        </p>
      )}

      <Ended
        change={change}
        now={
          before.current && before.current !== sync?.head
            ? isUnknown(change.error)
              ? "知识库的内容已经更新，刚才很可能导入成功了。已经在库里的不会再列出来；同名的会标成「要你决定」，不要重复勾选。"
              : "知识库的内容有更新，清单已经重新读取。"
            : "这些内容还没有导入，agent 的文件没有动。"
        }
      />

      {needRemote ? (
        <section className="inset" aria-label="先连上私有仓">
          <h3>先连上私有仓</h3>
          <p>
            {cipher
              ? `${names([...new Set([...encrypted, ...synced])])} 要加密后发布，得先有私有仓。不想连的话，点「改选择」取消整份加密，并把密钥改成「只留在这台电脑」。`
              : "刚才因为还没有私有仓，导入被挡住了。连上以后再导入。"}
          </p>
          <ConnectRemote progress={progress} update={update} />
        </section>
      ) : needKey ? (
        <section className="inset" aria-label="先创建恢复口令">
          <h3>先创建恢复口令</h3>
          <p>
            {names([...new Set([...encrypted, ...synced, ...local])])}{" "}
            要用到加密。换电脑时，靠这个口令把它们取回来；口令丢了，加密的内容就找不回来。
          </p>
          <RecoveryKey first now="还没有恢复口令，内容也还没有导入。" />
        </section>
      ) : (
        <div className="actions">
          {backButton}
          <button
            type="button"
            className="primary"
            disabled={plan.loading || devices.loading || change.busy}
            onClick={() => void commit()}
          >
            导入这 {picked.length} 项
          </button>
        </div>
      )}
      {(needRemote || needKey) && <div className="actions">{backButton}</div>}
    </Needs>
  );
}
