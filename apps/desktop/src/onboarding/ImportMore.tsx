import { useState } from "react";
import {
  call,
  ErrorNotice,
  LandingLabel,
  Page,
  PathText,
  Said,
  ServiceError,
  useAgents,
  useConnection,
  useShell,
  type LocalStatus,
  type TakenOver,
} from "../common";
import { ChooseLayout } from "./ChooseLayout";
import { Connections } from "./Connections";
import { PickItems } from "./PickItems";
import { finish, pause, useProgress } from "../pages/start/progress";
import { ReviewImport } from "./ReviewImport";
import { Needs, Steps } from "./steps";
import { useFresh, useKept } from "../pages/start/turns";
import { Takeover } from "./Takeover";
import type { Plan } from "../pages/start/types";
import type { EntryProps } from ".";

/** 再导入一批: what came to this machine after the library was made. */
export function ImportMore({ onBack, onDone }: EntryProps) {
  const { sync, openPage } = useShell();
  const { layout, loading } = useAgents();
  const { can } = useConnection();
  const { progress, update } = useProgress("import_more");
  const [result, setResult] = useState<TakenOver>();
  const status = useFresh(
    layout && sync && can("local.status") === "ready"
      ? `${layout.id}@${sync.head}@${sync.checkout}@${!!result}`
      : null,
    () => call<LocalStatus>("local.status"),
  );
  const taken = !!useKept(status.data)?.takeover?.active;
  return (
    <Page
      title="再导入一批"
      actions={
        <button
          type="button"
          onClick={() => {
            pause();
            onBack();
          }}
        >
          返回
        </button>
      }
    >
      <p className="muted">
        只加新的内容和新的 agent。库里已有的内容、分组和「只给某些
        agent」的设置都不动。
      </p>
      <Steps
        steps={[
          {
            title: "挑选要加进来的",
            done: progress.imported,
            summary: "挑好的已经在知识库里。",
            body: () =>
              progress.reviewing ? (
                <ReviewImport more progress={progress} update={update} />
              ) : (
                <PickItems more progress={progress} update={update} />
              ),
          },
          {
            title: "写进 agent",
            done: !!result || progress.takeoverLater,
            summary: result ? "已经写好。" : "先不写，agent 的文件没有动。",
            body: () =>
              layout ? (
                <Takeover
                  again={taken ? "taken" : "first"}
                  progress={progress}
                  update={update}
                  onDone={setResult}
                />
              ) : loading ? (
                <p role="status">正在读取布局…</p>
              ) : (
                <ChooseLayout />
              ),
          },
          {
            title: "收尾",
            done: false,
            body: () => (
              <>
                {result ? (
                  <>
                    <p>
                      已经写好，换了 {result.written_paths.length}{" "}
                      个文件。已经开着的会话可能还在用旧内容，请重新打开它们。
                    </p>
                    <Connections
                      progress={progress}
                      update={update}
                      locked={false}
                    />
                  </>
                ) : (
                  <Waiting />
                )}
                <div className="actions">
                  {!result && (
                    <>
                      <button
                        type="button"
                        onClick={() => {
                          pause();
                          openPage("machine");
                        }}
                      >
                        去「本机应用」
                      </button>
                      <button
                        type="button"
                        onClick={() => update({ takeoverLater: false })}
                      >
                        回去看接管计划
                      </button>
                    </>
                  )}
                  <button
                    type="button"
                    className="primary"
                    onClick={() => {
                      finish();
                      onDone();
                    }}
                  >
                    完成，打开知识库
                  </button>
                </div>
              </>
            ),
          },
        ]}
      />
    </Page>
  );
}

type Found = { id: string; agent: string; plan?: Plan; error?: unknown };
const pathOf = (error: unknown) =>
  error instanceof ServiceError && typeof error.details.path === "string"
    ? error.details.path
    : null;

/** Nothing was taken over: what still stands between the library and each agent, and the way on. */
function Waiting() {
  const { sync } = useShell();
  const { layout } = useAgents();
  const { data, error, reload } = useFresh(
    layout && sync
      ? `waiting@${layout.id}@${sync.head}@${sync.checkout}`
      : null,
    async () => {
      const found: Found[] = [];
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
  const rows = data?.flatMap(({ id, agent, plan, error }) => {
    const files = plan?.files.filter((f) => f.change !== "unchanged") ?? [];
    const twice = plan?.manual_steps.some((s) => s.startsWith("原文仍在"));
    const own = plan?.effects.filter((e) => e.kind === "takeover") ?? [];
    const path = pathOf(error);
    if (!error && !files.length) return [];
    return [
      <li key={id} aria-label={id}>
        <LandingLabel agent={agent} landing={id} />
        {path ? (
          <p className="warn-text">
            原来的 <PathText path={path} /> 还在。Continuo 不会盖掉它，所以这个
            agent 现在什么都写不进去。
          </p>
        ) : error ? (
          <ErrorNotice error={error} />
        ) : (
          <>
            <p>
              有 {files.length} 个文件等着写入。
              {twice &&
                "原来的文字也还在文件里，只写入、不接管的话，它会读到两遍。"}
            </p>
            {own.length > 0 && (
              <>
                <p>这些位置上有 agent 自己的内容，写入时会：</p>
                <ul className="ob-list">
                  {own.map((e, index) => (
                    <li key={index}>
                      <Said text={e.detail} />
                    </li>
                  ))}
                </ul>
              </>
            )}
          </>
        )}
      </li>,
    ];
  });
  return (
    <Needs methods={["local.plan"]}>
      <p>内容已经在知识库里，agent 的文件还没有动。</p>
      {error ? (
        <ErrorNotice error={error} retry={reload} />
      ) : !rows ? (
        <p role="status">正在看每个 agent 还差什么…</p>
      ) : rows.length ? (
        <>
          <ul className="ob-items" aria-label="还没写进去的">
            {rows}
          </ul>
          <section className="inset" aria-label="接下来怎么办">
            <h3>接下来怎么办</h3>
            <ul className="ob-list">
              <li>
                接管：先备份，再把原来的那份换成知识库里的，可以整批退回。现在做，或者以后在「本机应用」的「接管」里做。
              </li>
              <li>
                不接管：到「本机应用」里逐个写入。上面说会读到两遍的，先自己把原文移走。
              </li>
            </ul>
          </section>
        </>
      ) : (
        <p>每个 agent 的文件都已经和知识库一致，不用再写。</p>
      )}
    </Needs>
  );
}
