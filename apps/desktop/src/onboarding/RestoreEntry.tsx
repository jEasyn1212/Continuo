import {
  call,
  desktopAvailable,
  ErrorNotice,
  Page,
  useAgents,
  Said,
  useNames,
  useTitle,
  useLocalAction,
  useShell,
} from "../common";
import { ChooseLayout } from "./ChooseLayout";
import { Connections } from "./Connections";
import { byConnection } from "../pages/start/labels";
import { CatchUp } from "./CatchUp";
import { Place } from "./ImportEntry";
import { dependentKey } from "../pages/start/labels";
import {
  finish,
  pause,
  useProgress,
  type Progress,
  type Update,
} from "../pages/start/progress";
import { RecoveryKey } from "./RecoveryKey";
import { Ended, Field, LeftOver, Needs, Recheck, Steps } from "./steps";
import { useChange, useFresh, useKept } from "../pages/start/turns";
import type { DeviceList, JoinResult } from "../pages/start/types";
import {
  deviceProblem,
  pathProblem,
  remoteProblem,
} from "../pages/start/validate";
import { WriteFiles } from "./WriteFiles";
import type { EntryProps } from ".";

/**
 * 从私有仓恢复. The recovery passphrase comes before the layout: joining moves the library on,
 * and content that is chosen but not written yet would then wait for a decision item by item.
 */
export function RestoreEntry({ onBack, onDone }: EntryProps) {
  const { sync } = useShell();
  const { layout } = useAgents();
  const nameOf = useNames();
  const title = useTitle();
  const { progress, update } = useProgress("restore");
  const devices = useFresh(
    sync ? `devices@${sync.head}@${sync.remote}` : null,
    () => call<DeviceList>("device.list"),
  );
  const list = useKept(devices.data);
  const recipients = list?.recipients;
  const named = list?.this_device?.id;
  const device = named ?? progress.device;
  const member = !!recipients?.devices.some((d) => d.id === device);
  const current = !!sync && sync.checkout === sync.head;
  const locked = !!recipients && !member;
  const waiting = progress.connections.filter(
    (d) => !progress.granted.includes(dependentKey(d)),
  );

  return (
    <Page
      title="从私有仓恢复"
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
            title: "取回知识库",
            done: !!sync,
            summary: "知识库已经在这台电脑上。",
            body: () => <Join progress={progress} update={update} />,
          },
          {
            title: "恢复密钥",
            done:
              !!list &&
              (!recipients || (member ? current : progress.keysSkipped)),
            summary: !recipients
              ? "这个库里没有加密的内容，不需要恢复密钥。"
              : member
                ? "这台电脑能打开加密的内容。"
                : "先跳过了。要用密钥的连接暂时不能用。",
            body: () =>
              devices.error && !devices.loading ? (
                <ErrorNotice error={devices.error} retry={devices.reload} />
              ) : !list ? (
                <p role="status">正在读取设备名单…</p>
              ) : member ? (
                <CatchUp progress={progress} update={update} />
              ) : (
                <>
                  <p>
                    库里有加密的内容。输入恢复口令，这台电脑才打得开；没有口令也能先跳过，明文内容照常使用。
                  </p>
                  <p className="muted">
                    现在能打开的电脑：
                    {recipients?.devices.map((d) => d.id).join("、") || "没有"}
                    。
                    {named
                      ? `这台电脑叫「${named}」，不在里面。`
                      : progress.device
                        ? `你上次给这台电脑填的名字是「${progress.device}」，不在里面。`
                        : "请填这台电脑的名字，才能认出它在不在里面。"}
                  </p>
                  {!device && (
                    <Field
                      label="这台电脑叫什么"
                      hint="填取回知识库时用的那个名字。"
                      value={progress.device}
                      onChange={(device) => update({ device })}
                      problem={deviceProblem(progress.device)}
                    />
                  )}
                  <RecoveryKey
                    first={false}
                    now="这台电脑还打不开加密的内容，其他内容都在。口令不对也不会弄坏什么，可以再试。"
                  />
                  {layout && !progress.written && (
                    <p className="warn-text">
                      已经选过布局，但还没写完。现在恢复的话，没写入的内容要到同步页逐项决定；先跳过、写完再恢复更省事。
                    </p>
                  )}
                  <div className="actions">
                    <button
                      type="button"
                      onClick={() => update({ keysSkipped: true })}
                    >
                      先跳过
                    </button>
                  </div>
                </>
              ),
          },
          {
            title: "选布局",
            done: !!layout,
            summary: layout && `本机在用「${layout.title ?? layout.id}」。`,
            body: () => (
              <>
                <CatchUp progress={progress} update={update} />
                <ChooseLayout />
              </>
            ),
          },
          {
            title: "预览并写入这台电脑",
            done: progress.written,
            summary: "看过了。没写完的可以在「本机应用」里继续。",
            body: () => <WriteFiles progress={progress} update={update} />,
          },
          {
            title: "收尾",
            done: false,
            body: () => (
              <>
                <Connections
                  progress={progress}
                  update={update}
                  locked={locked}
                  unlock={() => update({ keysSkipped: false })}
                />
                <div className="actions">
                  <button
                    type="button"
                    onClick={() => update({ written: false })}
                  >
                    回去看写入
                  </button>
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
      <LeftOver
        missing={[
          ...(desktopAvailable
            ? []
            : ["在浏览器里输入恢复口令。请到 Continuo App 或终端里输入。"]),
          "浏览文件夹来选位置。现在要自己输入路径。",
        ]}
        manual={[
          ...(locked
            ? byConnection(waiting).map(
                ([connection, agents]) =>
                  `${nameOf("mcp", connection)}（${agents.map(title).join("、")}）暂时不能用，要先输入恢复口令。`,
              )
            : byConnection(waiting).map(
                ([connection, agents]) =>
                  `放行 ${nameOf("mcp", connection)} 的密钥（${agents.map(title).join("、")}）。`,
              )),
          ...(progress.written
            ? [
                "重新打开已经开着的 agent，让它读到新内容。",
                ...progress.byHand.map((text) => <Said text={text} />),
              ]
            : []),
        ]}
      />
    </Page>
  );
}

function Join({ progress, update }: { progress: Progress; update: Update }) {
  const run = useLocalAction();
  const change = useChange();
  const { sync } = useShell();
  const { repo, device, remote } = progress;
  const problem =
    remoteProblem(remote) ?? pathProblem(repo) ?? deviceProblem(device);
  return (
    <Needs methods={["repo.join"]}>
      <Field
        label="私有仓地址"
        hint="在别的电脑上用过的那个仓库。这台电脑要已经能用 Git 访问它。"
        placeholder="git@github.com:名字/仓库.git"
        value={remote}
        onChange={(next) => update({ remote: next })}
        problem={remoteProblem(remote)}
        disabled={change.busy}
      />
      <Place progress={progress} update={update} busy={change.busy} />
      <p className="muted">
        会请你确认两次：先核对是不是这个仓库，再核对取回的内容。这一步不会改动任何
        agent 的文件。
      </p>
      <Ended
        change={change}
        now={
          sync
            ? "知识库已经取回。"
            : "知识库还没有取回。再试时请用同一个仓库地址：它可能已经核对过了，换地址会被挡住。"
        }
      />
      <div className="actions">
        <Recheck />
        <button
          type="button"
          className="primary"
          disabled={!!problem || change.busy}
          onClick={() =>
            void change.go(() =>
              run<JoinResult>("repo.join", { remote, repo, device }),
            )
          }
        >
          核对并取回
        </button>
      </div>
    </Needs>
  );
}
