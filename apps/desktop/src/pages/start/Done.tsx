import {
  BeforeReleases,
  call,
  ErrorNotice,
  outcomeUnknown,
  PathText,
  ServiceError,
  useAgents,
  useConnection,
  useNames,
  useShell,
  type Releasable,
  type TakenOver,
} from "../../common";
import { AgentMark, Bones, Button, Fold, Reused } from "../../design";
import { byConnection } from "../../onboarding/Connections";
import { dependentKey } from "../../onboarding/labels";
import { finish, type Progress, type Update } from "../../onboarding/progress";
import { useFresh } from "../../onboarding/steps";
import type { Plan } from "../../onboarding/types";
import { Door, Hello, Lines, Told, useConfigName, useMissing } from "./parts";
import { Untried, useWhom } from "./Plan";
import { useCatchUp } from "./Switch";

interface Secrets extends Releasable {
  uses?: (NonNullable<Releasable["uses"]>[number] & { status?: string })[];
}

/** 都做完了，或者先没换：接下来去哪，还有什么要自己做。 */
export function Done({
  progress,
  update,
  way,
  result,
  taken,
  locked,
}: {
  progress: Progress;
  update: Update;
  way: "import" | "more" | "restore";
  result?: TakenOver;
  /** 这台电脑的 agent 已经由 Continuo 写。 */
  taken: boolean;
  /** 这台电脑还打不开密钥。 */
  locked?: boolean;
}) {
  const { sync, openPage, refresh } = useShell();
  const { layout } = useAgents();
  const { can } = useConnection();
  const nameOf = useNames();
  const title = useConfigName();
  const whom = useWhom();
  const done = !!result || taken;
  /** 恢复时只一份一份写过。 */
  const some = !done && progress.written;
  const secrets = useFresh(
    sync && !locked && can("secret.list") === "ready"
      ? `secrets@${sync.head}@${!!result}`
      : null,
    () => call<Secrets>("secret.list"),
  );
  const catching = useCatchUp(progress, update);
  /** 这台电脑的库和仓库里的不一样时，服务说不准哪些在等允许，名单是空的，那不是没有。 */
  const blind = !!(secrets.data?.sync_first || secrets.data?.held_back);
  // 服务说得出哪些在等允许就照它的；读不到时照这几步里看到的，不当成没有。
  const asked =
    secrets.data && !blind
      ? [
          ...(secrets.data.first ?? []),
          ...(secrets.data.again ?? []),
          ...(secrets.data.alone ?? []),
        ].map((row) => row.entry)
      : progress.connections
          .filter((d) => !progress.granted.includes(dependentKey(d)))
          .map((d) => d.connection);
  const waiting = [...new Set(asked)];
  const go = (open: () => void) => {
    finish();
    refresh();
    open();
  };
  const manual = [
    ...new Set([
      // 换之前该关掉的，换完了就只剩重新打开，下面有名单。
      ...(result?.manual_steps ?? []).filter(
        (step) => !step.startsWith("建议接管前"),
      ),
      ...progress.byHand,
    ]),
    // 「某工具：不要再运行某工具」，名字说一遍就够。
  ].map((step) => step.replace(/^([^：]+)：(?=.*\1)/, ""));
  const files = result?.written_paths.length;
  return (
    <Hello
      title={
        way === "restore"
          ? done
            ? "都写好了"
            : "内容取回来了"
          : done
            ? "换好了"
            : "先没换"
      }
      about={
        done ? (
          <>
            {files !== undefined && `写了 ${files} 个文件。`}
            开着的对话要重新开一个，才会读到新的。
          </>
        ) : (
          <>
            {some
              ? "写过的那几份，开着的对话要重新开一个，才会读到新的。"
              : "内容已经在库里，agent 还在用原来的文件，没有动。"}
          </>
        )
      }
      doors={
        <>
          {!locked && !blind && (done || some) && waiting.length > 0 && (
            <Door
              icon="key"
              title={`${waiting.length} 条连接要用密钥`}
              onClick={() => go(() => openPage("sync", "waiting", "keys"))}
            >
              允许以后密钥才会写进去，在那之前这些连接不能用
            </Door>
          )}
          {!done && layout && (
            <Door
              icon="undo"
              title="回去看要换什么"
              onClick={() => update({ takeoverLater: false, written: false })}
            >
              先备份，再换成库里的那份，能全部还原
            </Door>
          )}
          <Door
            icon="agent"
            title="看看每个 agent 读到什么"
            onClick={() => go(() => openPage("machine"))}
          >
            {layout
              ? `${layout.targets.length} 份配置，一份一份看`
              : "一份一份看"}
          </Door>
        </>
      }
    >
      <div className="stack hello-about">
        {!!secrets.error && (done || some) && (
          <Reused>
            <p>没读出来有没有连接在等密钥，到「待处理」里再看一次。</p>
            <ErrorNotice error={secrets.error} retry={secrets.reload} />
          </Reused>
        )}
        {blind && !locked && (done || some) && (
          <Reused>
            <BeforeReleases
              list={secrets.data!}
              busy={catching.busy}
              sync={() => void catching.start()}
            />
            {catching.said}
          </Reused>
        )}
        {locked && (
          <section className="block" aria-label="暂时不能用的连接">
            <h2 className="mark">这台电脑还打不开密钥</h2>
            <p>
              {progress.connections.length
                ? "这些连接暂时不能用，其他内容不受影响："
                : "要用密钥的连接暂时不能用，其他内容不受影响。"}
            </p>
            {progress.connections.length > 0 && (
              <ul className="tight dots">
                {byConnection(progress.connections).map(([id, targets]) => (
                  <li key={id}>
                    <span className="firm">{nameOf("mcp", id)}</span>{" "}
                    <span className="sub">{targets.map(title).join("、")}</span>
                  </li>
                ))}
              </ul>
            )}
            <div className="line">
              <Button onClick={() => update({ keysSkipped: false })}>
                现在打开密钥
              </Button>
            </div>
          </section>
        )}
        {!done && <Waiting />}
        <Lines title="还要你自己做" items={manual} mark />
        {/* 每一份都要重新打开的话，标题下面那句已经说了。 */}
        {result &&
          result.reload_required.length > 0 &&
          result.reload_required.length < (layout?.targets.length ?? 0) && (
            <p>要重新打开的：{result.reload_required.map(whom).join("、")}。</p>
          )}
        {result?.backup_path && (
          <p className="mid">
            要还原，到「设置」里点「全部还原」。原来的文件在{" "}
            {/* 服务给的是清单那个文件，原来的文件和它放在一起。 */}
            <PathText path={result.backup_path.replace(/\/[^/]+$/, "")} />
          </p>
        )}
        {progress.incomplete.length > 0 && (
          <p className="mark">
            这些别人写的技能取不全，没有收，原来的还在：
            {progress.incomplete.join("、")}。
          </p>
        )}
        <Untried items={result?.unverified_native_capabilities ?? []} />
      </div>
    </Hello>
  );
}

const pathOf = (error: unknown) =>
  error instanceof ServiceError && typeof error.details.path === "string"
    ? error.details.path
    : null;

/** 没换过去：每一份配置和库之间还差什么，接下来怎么办。 */
function Waiting() {
  const { sync } = useShell();
  const { layout } = useAgents();
  const title = useConfigName();
  const missing = useMissing(["local.plan"]);
  const { data, error, reload } = useFresh(
    layout && sync && !missing
      ? `waiting@${layout.id}@${sync.head}@${sync.checkout}`
      : null,
    async () => {
      const found: {
        id: string;
        agent: string;
        plan?: Plan;
        error?: unknown;
      }[] = [];
      for (const { id, agent, status } of layout!.targets)
        if (status.state === "ready")
          try {
            const plan = await call<Plan>("local.plan", { target: id });
            found.push({ id, agent, plan });
          } catch (error) {
            found.push({ id, agent, error });
          }
      return found;
    },
  );
  if (!layout) return null;
  if (missing) return missing;
  if (error)
    return (
      <Reused>
        <ErrorNotice error={error} retry={reload} />
      </Reused>
    );
  if (!data) return <Bones rows={4} cols label="正在看每一份还差什么" />;
  const rows = data
    .map((found) => ({
      ...found,
      files: found.plan?.files.filter((f) => f.change !== "unchanged") ?? [],
    }))
    .filter((found) => found.error || found.files.length);
  if (!rows.length) return <p>每一份的文件都已经和库里一样，不用再写。</p>;
  return (
    <section className="block" aria-label="还没写进去的">
      <h2>还没写进去的</h2>
      <ul className="rows">
        {rows.map(({ id, agent, plan, error, files }) => {
          const path = pathOf(error);
          const own = plan?.effects.filter((e) => e.kind === "takeover") ?? [];
          return (
            <li key={id} aria-label={title(id)}>
              <AgentMark agent={agent} />
              <span className="firm agent clip">{title(id)}</span>
              <div className="grow tight">
                {path && !outcomeUnknown(error) ? (
                  <p className="mark">
                    原来的 <PathText path={path} /> 还在。Continuo
                    不会盖掉它，所以这一份现在什么都写不进去。
                  </p>
                ) : error ? (
                  <Reused>
                    <ErrorNotice error={error} />
                  </Reused>
                ) : (
                  <>
                    <p>
                      有 {files.length} 个文件等着写。
                      {plan!.manual_steps.some((s) =>
                        s.startsWith("原文仍在"),
                      ) &&
                        "原来的文字也还在文件里，只写入、不换过去的话，它会读到两遍。"}
                    </p>
                    {own.length > 0 && (
                      <Fold
                        title={`有 ${own.length} 处是它自己的内容，写的时候会换掉`}
                        open={own.length < 3}
                      >
                        <ul className="tight dots">
                          {own.map((e, index) => (
                            <li key={index}>
                              <Told text={e.detail} />
                            </li>
                          ))}
                        </ul>
                      </Fold>
                    )}
                  </>
                )}
              </div>
            </li>
          );
        })}
      </ul>
      <p className="mid">
        换过去：先备份，再把原来的换成库里的，能全部还原。现在回去做，或者以后在「设置」里做。不换过去：在「Agent」里一份一份写，会读到两遍的，先自己把原文移走。
      </p>
    </section>
  );
}
