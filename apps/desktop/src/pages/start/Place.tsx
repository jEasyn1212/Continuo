import {
  useAgents,
  useConnection,
  useLocalAction,
  useShell,
} from "../../common";
import { Button } from "../../design";
import type { Progress, Update } from "../../onboarding/progress";
import { useChange } from "../../onboarding/steps";
import {
  deviceProblem,
  pathProblem,
  remoteProblem,
} from "../../onboarding/validate";
import { Text, useConnect } from "./Connect";
import { Body, Now, saidOf, useMissing } from "./parts";

interface Props {
  progress: Progress;
  update: Update;
  onBack: () => void;
}

/** 收进来第 1 步：先建文件夹，填了仓库再连上。两件事分开做，做到一半关掉也接得上。 */
export function Place(props: Props) {
  return useShell().sync ? <Remote {...props} /> : <Create {...props} />;
}

export function Names({
  progress,
  update,
  busy,
}: Omit<Props, "onBack"> & { busy: boolean }) {
  return (
    <>
      <Text
        label="文件夹"
        note="写完整路径，用一个还不存在的文件夹"
        value={progress.repo}
        onChange={(repo) => update({ repo })}
        wrong={pathProblem(progress.repo)}
        disabled={busy}
      />
      <Text
        label="这台电脑叫"
        note="在电脑名单里认得出是哪台，每台要不一样"
        placeholder="例如 studio-mac"
        value={progress.device}
        onChange={(device) => update({ device })}
        wrong={deviceProblem(progress.device)}
        disabled={busy}
      />
    </>
  );
}

function Create({ progress, update, onBack }: Props) {
  const run = useLocalAction();
  const change = useChange();
  const { can } = useConnection();
  const { instances } = useAgents();
  const missing = useMissing(["repo.init"]);
  const { repo, device, remote } = progress;
  const later = !remote.trim();
  const wrong =
    pathProblem(repo) ??
    deviceProblem(device) ??
    (later ? null : remoteProblem(remote));
  return (
    <Body
      title="先定个放东西的地方"
      about="就是一个普通文件夹，里面都是能直接打开的文字。"
      said={saidOf(
        change,
        "这台电脑上还没有建好。改好上面的内容可以直接再试，不会建出两个。",
      )}
      bar={
        <>
          <Now>
            {change.busy
              ? "正在建…"
              : can("local.scan") === "ready" && instances.length > 0
                ? `找到 ${instances.length} 份 agent 配置，下一步挑。还没动它们的任何文件。`
                : "还没动 agent 的任何文件。"}
          </Now>
          <Button kind="txt" onClick={onBack}>
            返回
          </Button>
          {!missing && (
            <Button
              kind="pri"
              disabled={!!wrong || change.busy}
              onClick={() =>
                void change.go(
                  () => run("repo.init", { repo, device }),
                  () => update({ remoteLater: later }),
                )
              }
            >
              {later ? "建好，去挑内容" : "建好，去连仓库"}
            </Button>
          )}
        </>
      }
    >
      {missing || (
        <div className="form form-wide">
          <Names progress={progress} update={update} busy={change.busy} />
          <Text
            label="私有仓库"
            note={
              later
                ? "用来备份、带到别的电脑。先在 GitHub 上建一个空的私有仓库。可以以后再填，但没有它就存不了密钥"
                : "除了密钥，里面都是明文，一定要设成私有"
            }
            placeholder="git@github.com:名字/仓库.git"
            value={remote}
            onChange={(next) => update({ remote: next })}
            wrong={later ? null : remoteProblem(remote)}
            disabled={change.busy}
          />
        </div>
      )}
    </Body>
  );
}

function Remote({ progress, update }: Props) {
  const connect = useConnect(progress, update);
  return (
    <Body
      title="连上私有仓库"
      about="文件夹建好了。连上仓库才有备份，密钥和要加密的内容也才存得进去。"
      said={connect.said}
      bar={
        <>
          <Now>{connect.busy ? "正在连，慢的时候要一两分钟" : ""}</Now>
          <Button
            kind="txt"
            disabled={connect.busy}
            onClick={() => update({ remoteLater: true })}
          >
            以后再连
          </Button>
          {connect.buttons("pri")}
        </>
      }
    >
      {connect.body}
    </Body>
  );
}
