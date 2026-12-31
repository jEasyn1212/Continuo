import { useState } from "react";
import {
  call,
  desktopAvailable,
  type LocalStatus,
  Page,
  Said,
  type TakenOver,
  useAgents,
  useConnection,
  useLocalAction,
  useNames,
  useShell,
  useReopen,
  useTitle,
} from "../common";
import { Connections } from "./Connections";
import { byConnection } from "../pages/start/labels";
import { ConnectRemote } from "./ConnectRemote";
import { CatchUp } from "./CatchUp";
import { ChooseLayout } from "./ChooseLayout";
import { FoundAgents, PickItems } from "./PickItems";
import {
  finish,
  pause,
  useProgress,
  type Progress,
  type Update,
} from "../pages/start/progress";
import { ReviewImport } from "./ReviewImport";
import { Ended, Field, LeftOver, Needs, Recheck, Steps } from "./steps";
import { useChange, useFresh, useKept } from "../pages/start/turns";
import { Takeover } from "./Takeover";
import { deviceProblem, pathProblem } from "../pages/start/validate";
import type { EntryProps } from ".";

/** 从这台电脑导入. Every step reads from the service how far it got. */
export function ImportEntry({ onBack, onDone }: EntryProps) {
  const { sync } = useShell();
  const { layouts, layout, loading } = useAgents();
  const nameOf = useNames();
  const title = useTitle();
  const reopen = useReopen();
  const { can } = useConnection();
  const { progress, update } = useProgress("import");
  const [result, setResult] = useState<TakenOver>();
  const status = useFresh(
    layout && sync && can("local.status") === "ready"
      ? `${layout.id}@${sync.head}@${sync.checkout}@${!!result}`
      : null,
    () => call<LocalStatus>("local.status"),
  );
  const local = useKept(status.data);
  const taken = !!result || !!local?.takeover?.active;
  const imported = progress.imported || layouts.length > 0;
  // Whether anything was imported before is only known once the layouts were read.
  const known = !!useKept(!sync || !loading || imported ? true : undefined);
  const leave = () => {
    finish();
    onDone();
  };

  return (
    <Page
      title="从这台电脑导入"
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
        可以随时关掉。做过的步骤不会重来，会接着没做完的那一步。
      </p>
      <Steps
        steps={[
          {
            title: "建知识库",
            done: !!sync,
            summary: "知识库已经在这台电脑上。",
            body: () => (
              <>
                <Create progress={progress} update={update} />
                {can("local.scan") === "ready" && (
                  <FoundAgents progress={progress} update={update} />
                )}
              </>
            ),
          },
          {
            title: "连上私有仓",
            done: !!sync?.remote || progress.remoteLater || imported,
            summary: sync?.remote
              ? "已经推到你的私有仓。"
              : "先不连。内容只在这台电脑上，没有备份。",
            body: () => (
              <>
                <p>
                  私有仓用来备份，也用来把内容带到别的电脑。可以以后再连：文字、技能和不带密钥的连接照样能导入，只存在这台电脑上；要保留密钥或整份加密的，得先连。
                </p>
                <ConnectRemote progress={progress} update={update} />
                <div className="actions">
                  <button
                    type="button"
                    onClick={() => update({ remoteLater: true })}
                  >
                    以后再连
                  </button>
                </div>
              </>
            ),
          },
          {
            title: "挑选并导入内容",
            done: imported,
            summary: "内容已经在知识库里，不会重复导入。",
            body: () =>
              !known ? (
                <p role="status">正在读取知识库…</p>
              ) : progress.reviewing ? (
                <ReviewImport progress={progress} update={update} />
              ) : (
                <PickItems progress={progress} update={update} />
              ),
          },
          {
            title: "选布局",
            done: !!layout,
            summary: layout && `本机在用「${layout.title ?? layout.id}」。`,
            body: () => <AfterImport progress={progress} update={update} />,
          },
          {
            title: "接管这台电脑上的 agent",
            done: taken || progress.takeoverLater,
            summary: taken ? "已经接管。" : "先不接管，agent 的文件没有动。",
            body: () =>
              // The plan of a machine that was taken over already would read like a new one.
              status.loading && !local ? (
                <p role="status">正在读取本机状态…</p>
              ) : (
                <Takeover
                  progress={progress}
                  update={update}
                  onDone={setResult}
                />
              ),
          },
          {
            title: "收尾",
            done: false,
            body: () => (
              <>
                {result && (
                  <p>
                    已经接管，写了 {result.written_paths.length}{" "}
                    个文件。已经开着的会话可能还在用旧内容，请重新打开它们。
                  </p>
                )}
                {taken ? (
                  <Connections
                    progress={progress}
                    update={update}
                    locked={false}
                  />
                ) : (
                  <p>
                    内容已经在知识库里。agent
                    还在用原来的配置，想好了再到「本机应用」里接管或写入。
                  </p>
                )}
                <div className="actions">
                  {!taken && (
                    <button
                      type="button"
                      onClick={() => update({ takeoverLater: false })}
                    >
                      回去看接管计划
                    </button>
                  )}
                  <button type="button" className="primary" onClick={leave}>
                    完成，打开知识库
                  </button>
                </div>
              </>
            ),
          },
        ]}
      />
      <LeftOver
        missing={[
          "浏览文件夹来选位置。现在要自己输入路径。",
          ...(desktopAvailable
            ? []
            : ["在浏览器里输入恢复口令。请到 Continuo App 或终端里输入。"]),
          ...(progress.incomplete.length
            ? [
                `取全这些第三方技能：${progress.incomplete.join("、")}。它们保持原样，没有导入。`,
              ]
            : []),
        ]}
        unverified={result?.unverified_native_capabilities.map((u) => (
          <Said text={u.reason} />
        ))}
        manual={[
          ...(result?.manual_steps ?? []).map((text) => <Said text={text} />),
          ...(result?.reload_required.map((who) => `${reopen(who)}。`) ?? []),
          ...(taken && progress.connections.length
            ? byConnection(
                progress.connections.filter(
                  (d) =>
                    !progress.granted.includes(
                      `${d.target}/${d.connection}/${d.secret}`,
                    ),
                ),
              ).map(
                ([connection, agents]) =>
                  `放行 ${nameOf("mcp", connection)} 的密钥（${agents.map(title).join("、")}）。`,
              )
            : []),
        ]}
      />
    </Page>
  );
}

function Create({ progress, update }: { progress: Progress; update: Update }) {
  const run = useLocalAction();
  const change = useChange();
  const { sync } = useShell();
  const { repo, device } = progress;
  const path = pathProblem(repo);
  const name = deviceProblem(device);
  return (
    <Needs methods={["repo.init"]}>
      <p>知识库是一个普通文件夹，里面都是你能直接打开看的文字。</p>
      <Place progress={progress} update={update} busy={change.busy} />
      <Ended
        change={change}
        now={
          sync
            ? "知识库已经建好。"
            : "这台电脑上还没有知识库。改好上面的内容可以直接重试，不会建出两个。"
        }
      />
      <div className="actions">
        <Recheck />
        <button
          type="button"
          className="primary"
          disabled={!!path || !!name || change.busy}
          onClick={() =>
            void change.go(() => run("repo.init", { repo, device }))
          }
        >
          建立知识库
        </button>
      </div>
    </Needs>
  );
}

/** Where the library goes and what this machine is called; both entries ask it. */
export function Place({
  progress,
  update,
  busy,
}: {
  progress: Progress;
  update: Update;
  busy: boolean;
}) {
  return (
    <>
      <Field
        label="知识库放在哪里"
        hint="写完整路径，用一个还不存在的文件夹。"
        value={progress.repo}
        onChange={(repo) => update({ repo })}
        problem={pathProblem(progress.repo)}
        disabled={busy}
      />
      <Field
        label="这台电脑叫什么"
        hint="用来分清是哪台电脑改的。每台电脑要用不同的名字。"
        placeholder="例如 studio-mac"
        value={progress.device}
        onChange={(device) => update({ device })}
        problem={deviceProblem(progress.device)}
        disabled={busy}
      />
    </>
  );
}

/** Usually the import already chose the layout; this is for when it stopped halfway. */
function AfterImport({
  progress,
  update,
}: {
  progress: Progress;
  update: Update;
}) {
  return (
    <>
      {progress.imported && (
        <p className="warn-text">
          内容已经在库里，但本机这边还没收尾。不要再导一次，做完这一步就行。
        </p>
      )}
      <CatchUp progress={progress} update={update} />
      <ChooseLayout />
    </>
  );
}
