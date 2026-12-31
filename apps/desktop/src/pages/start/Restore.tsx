import { useState, type ReactNode } from "react";
import {
  call,
  ErrorNotice,
  oneLine,
  useAgents,
  useLocalAction,
  useShell,
  type TakenOver,
} from "../../common";
import { Bones, Button, Choice, Reused } from "../../design";
import {
  finish,
  useProgress,
  type Progress,
  type Update,
} from "../../onboarding/progress";
import { useChange, useFresh, useKept } from "../../onboarding/steps";
import type { DeviceList, JoinResult, SyncRun } from "../../onboarding/types";
import {
  deviceProblem,
  pathProblem,
  remoteProblem,
} from "../../onboarding/validate";
import { to, useGo } from "../../shell/route";
import { Text, useReadFirst } from "./Connect";
import { Done } from "./Done";
import { Reading, useTaken } from "./taken";
import { Body, Frame, Now, saidOf, useMissing } from "./parts";
import { Names } from "./Place";
import { usePassphrase } from "./Secrets";
import { Switch, useCatchUp } from "./Switch";

interface Mine {
  id: string;
  member?: boolean;
  key?: "file" | "keychain" | null;
  pairing_code?: string;
}
type Devices = Omit<DeviceList, "this_device"> & { this_device?: Mine | null };
interface Step {
  progress: Progress;
  update: Update;
}

/**
 * 从私有仓库恢复：取回来、打开密钥、写进这台电脑。先打开密钥再写：加入名单会让库往前走一步，
 * 选好了又没写的内容，那时就要一条一条地决定。
 */
export function Restore({ onDone }: { onDone: () => void }) {
  const { sync } = useShell();
  const go = useGo();
  const { progress, update } = useProgress("restore");
  const [result, setResult] = useState<TakenOver>();
  const devices = useFresh(
    sync ? `devices@${sync.head}@${sync.remote}` : null,
    () => call<Devices>("device.list"),
  );
  const list = useKept(devices.data);
  const recipients = list?.recipients;
  const device = list?.this_device?.id ?? progress.device;
  const member = !!recipients?.devices.some((d) => d.id === device);
  const current = !!sync && sync.checkout === sync.head;
  const locked = !!recipients && !member;
  const opened =
    !!list && (!recipients || (member ? current : progress.keysSkipped));
  const local = useTaken(result);
  // 整批写过，或者一份一份写完说了「下一步」。
  const taken = !!result || local.active;
  const written = taken || progress.written;
  const at = !sync
    ? 1
    : !opened
      ? 2
      : !written && !progress.takeoverLater
        ? 3
        : 4;
  let body: ReactNode;
  if (at === 1)
    body = (
      <Join
        progress={progress}
        update={update}
        onBack={() => void go(to("start"))}
      />
    );
  else if (at === 2)
    body = (
      <Unlock
        progress={progress}
        update={update}
        list={list}
        error={devices.loading ? undefined : devices.error}
        reload={devices.reload}
        device={device}
        member={member}
      />
    );
  else if (at === 3)
    body = local.unknown ? (
      <Reading title="写进这台电脑" />
    ) : (
      <Switch
        way="restore"
        taken={false}
        locked={locked}
        progress={progress}
        update={update}
        onDone={setResult}
      />
    );
  else
    body = (
      <Done
        way="restore"
        progress={progress}
        update={update}
        result={result}
        taken={taken}
        locked={locked}
      />
    );
  return (
    <Frame
      names={["取回来", "打开密钥", "写进这台电脑"]}
      at={at}
      leave={at > 3 ? "关掉" : "先关掉"}
      onLeave={
        at > 3
          ? () => {
              finish();
              onDone();
            }
          : () => void go(sync ? to("todo") : to("start"))
      }
    >
      {body}
    </Frame>
  );
}

function Join({ progress, update, onBack }: Step & { onBack: () => void }) {
  const run = useLocalAction();
  const change = useChange();
  const missing = useMissing(["repo.join"]);
  const { repo, device, remote } = progress;
  const problem =
    remoteProblem(remote) ?? pathProblem(repo) ?? deviceProblem(device);
  return (
    <Body
      title="从哪个仓库取回来"
      about="就是别的电脑上用的那一个。"
      said={saidOf(
        change,
        "还没有取回来。再试时请用同一个仓库地址：它可能已经核对过了，换地址会被挡住。",
      )}
      bar={
        <>
          <Now>
            {change.busy
              ? "正在取，慢的时候要几分钟"
              : "会请你确认两次：先核对仓库，再核对取回的内容。不动 agent 的任何文件。"}
          </Now>
          <Button kind="txt" disabled={change.busy} onClick={onBack}>
            返回
          </Button>
          {!missing && (
            <Button
              kind="pri"
              icon="finger"
              disabled={!!problem || change.busy}
              onClick={() =>
                void change.go(() =>
                  run<JoinResult>("repo.join", { remote, repo, device }),
                )
              }
            >
              {change.busy ? "正在取…" : "取回来"}
            </Button>
          )}
        </>
      }
    >
      {missing || (
        <div className="form form-wide">
          <Text
            label="仓库地址"
            note="这台电脑要已经能用 Git 打开它"
            placeholder="git@github.com:名字/仓库.git"
            value={remote}
            onChange={(next) => update({ remote: next })}
            wrong={remoteProblem(remote)}
            disabled={change.busy}
          />
          <Names progress={progress} update={update} busy={change.busy} />
        </div>
      )}
    </Body>
  );
}

type How = "pass" | "other" | "skip";
function Unlock({
  progress,
  update,
  list,
  error,
  reload,
  device,
  member,
}: Step & {
  list?: Devices;
  error: unknown;
  reload: () => void;
  device: string;
  member: boolean;
}) {
  const { layout } = useAgents();
  const [how, setHow] = useState<How>("pass");
  const catching = useCatchUp(progress, update);
  const pass = usePassphrase(false);
  const other = useOther(list?.this_device ?? null);
  const busy = catching.busy || pass.busy || other.busy;
  const others = list?.recipients?.devices.map((d) => d.id) ?? [];
  const named = list?.this_device?.id;
  if (error || !list || member)
    return (
      <Body
        title="打开密钥"
        about={
          member
            ? "这台电脑已经能打开密钥了，同步一次就能往下走。"
            : "先看看这个库里有没有加密的内容。"
        }
        said={catching.said}
        bar={<Now>{member || error ? "" : "正在读电脑名单…"}</Now>}
      >
        {error ? (
          <Reused>
            <ErrorNotice error={error} retry={reload} />
          </Reused>
        ) : member ? (
          catching.body
        ) : (
          <Bones rows={3} label="正在读电脑名单" />
        )}
      </Body>
    );
  return (
    <Body
      title="打开密钥"
      about="内容取回来了。密钥是加密的，这台电脑还打不开。"
      said={how === "other" ? other.said : pass.said}
      bar={
        <>
          <Now>{busy ? "请等一下…" : ""}</Now>
          {how === "skip" ? (
            <Button
              kind="pri"
              disabled={busy}
              onClick={() => update({ keysSkipped: true })}
            >
              先跳过
            </Button>
          ) : how === "other" ? (
            other.button
          ) : (
            !pass.missing && (
              <Button
                kind="pri"
                icon="finger"
                disabled={busy}
                onClick={pass.start}
              >
                输入口令
              </Button>
            )
          )}
        </>
      }
    >
      <div role="radiogroup" aria-label="怎么打开密钥">
        <Choice
          name="how"
          checked={how === "pass"}
          disabled={busy}
          onChange={() => setHow("pass")}
          title="输入恢复口令"
        >
          第一台电脑上抄下来的那一串
        </Choice>
        <Choice
          name="how"
          checked={how === "other"}
          disabled={busy}
          onChange={() => setHow("other")}
          title="在另一台电脑上同意"
        >
          {others.length
            ? `打开 ${others.map(oneLine).join(" 或 ")} 上的「待处理」`
            : "名单里还没有别的电脑"}
        </Choice>
        <Choice
          name="how"
          checked={how === "skip"}
          disabled={busy}
          onChange={() => setHow("skip")}
          title="先跳过"
        >
          提示词和技能照常用，要用密钥的连接先用不了。以后随时能打开
        </Choice>
      </div>
      {how === "pass" &&
        (pass.missing || (
          <div className="block">
            <p className="mid">{pass.how}</p>
            {pass.file}
          </div>
        ))}
      {how === "other" && other.body}
      {!named && (
        <div className="form form-wide">
          <Text
            label="这台电脑叫"
            note="填取回来时用的那个名字，才认得出它在不在名单里"
            value={progress.device}
            onChange={(next) => update({ device: next })}
            wrong={deviceProblem(progress.device)}
            disabled={busy}
          />
        </div>
      )}
      <p className="sub">
        现在能打开的电脑：{others.map(oneLine).join("、") || "没有"}。
        {device && `这台叫「${oneLine(device)}」，不在里面。`}
      </p>
      {layout && !progress.written && how !== "skip" && (
        <p className="mark">
          这台电脑已经选过用哪一套，但还没写完。现在打开密钥，没写的内容要到「待处理」里一条一条定；先跳过，写完再打开更省事。
        </p>
      )}
    </Body>
  );
}

/** 请另一台电脑同意：先有这台电脑的钥匙，再发申请，两边对同一个码。 */
function useOther(me: Mine | null) {
  const run = useLocalAction();
  const change = useChange();
  const read = useReadFirst();
  const missing = useMissing(["device.setup", "device.request", "sync.run"]);
  const [code, setCode] = useState<string | null>(null);
  const [asked, setAsked] = useState(false);
  const pairing = me?.pairing_code ?? code;
  const sent = !!pairing || asked;
  const busy = change.busy || read.change.busy;
  async function request() {
    if (!(await read.first())) return;
    if (me?.key === null) {
      const made = await change.go(() =>
        run("device.setup", { backend: "keychain" }),
      );
      if (made.status !== "done") return;
    }
    await change.go(
      () => run<{ pairing_code?: string }>("device.request"),
      (done) => {
        setAsked(true);
        setCode(done?.pairing_code ?? null);
      },
    );
  }
  async function look() {
    if (!(await read.first())) return;
    await change.go(() => run<SyncRun>("sync.run"));
  }
  return {
    busy,
    said:
      read.said ||
      saidOf(
        change,
        sent
          ? "那边还没有同意，这台电脑还打不开密钥。"
          : "申请还没有发出去，这台电脑还打不开密钥。",
      ),
    body: missing || (
      <div className="block">
        {pairing ? (
          <>
            <p className="mid">那边会显示一个码，和这里一样才同意：</p>
            <p className="pair-code">{oneLine(pairing)}</p>
          </>
        ) : (
          <p className="mid">
            {sent
              ? "申请发出去了。到另一台电脑的「待处理」里，对过码再同意。"
              : "会先给这台电脑做一把钥匙，存进登录钥匙串，再把申请推到仓库。那边同意以后，这台电脑就能打开密钥。"}
          </p>
        )}
        {sent && (
          <div className="line">
            <Button kind="txt" disabled={busy} onClick={() => void request()}>
              再发一次申请
            </Button>
          </div>
        )}
        {read.text}
      </div>
    ),
    button: !missing && (
      <Button
        kind="pri"
        icon={sent ? undefined : "finger"}
        disabled={busy}
        onClick={() => void (sent ? look() : request())}
      >
        {read.asks && "知道了，"}
        {sent ? "那边同意了，检查一下" : "发出申请"}
      </Button>
    ),
  };
}
