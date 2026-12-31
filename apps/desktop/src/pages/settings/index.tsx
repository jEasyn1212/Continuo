import { useConnection } from "../../common/connection";
import { Part, Segmented, Setting } from "../../design";
import { to } from "../../shell/route";
import { useThemeChoice } from "../../shell/theme";
import { useRoute } from "../../shell/route";
import { rowKeys, Reused } from "../../design";
import { ErrorNotice, useShell, SYNCS_ITSELF } from "../../common";
import { Can, Outcome, useChange } from "../../common/sync/change";
import { Repo } from "./Repo";
import { Computers } from "./Computers";
import { Secrets } from "./Secrets";
import { Plan } from "./Plan";
import { Handover } from "./Handover";
import "./settings.css";

export const ready = true;

/** 设置里左边那几项。⌘K 也从这里拿名字和别的叫法。 */
export const PARTS: { id: string; title: string; also?: string }[] = [
  { id: "general", title: "通用", also: "颜色 深色 浅色 版本" },
  { id: "repo", title: "私有仓库", also: "git github 地址" },
  { id: "computers", title: "电脑和恢复口令", also: "设备 名单" },
  { id: "secrets", title: "密钥", also: "token 口令" },
  { id: "plan", title: "这台电脑用什么", also: "布局 变量" },
  { id: "handover", title: "交接和还原", also: "接管 退回 旧工具" },
];

export function Page() {
  const { path } = useRoute();
  const id = PARTS.find((p) => p.id === path[0])?.id ?? "general";
  const view = {
    repo: <Repo />,
    computers: <Computers />,
    secrets: <Secrets />,
    plan: <Plan />,
    handover: <Handover />,
  }[id] ?? <General />;
  return (
    <div className="settings">
      <nav aria-label="设置" data-rows onKeyDown={rowKeys}>
        <h1 tabIndex={-1}>设置</h1>
        {PARTS.map((part) => (
          <a
            key={part.id}
            className="row"
            data-row
            href={to("settings", part.id)}
            aria-current={id === part.id ? "true" : undefined}
          >
            {part.title}
          </a>
        ))}
      </nav>
      <div className="cont scroll" key={id}>
        <div className="stack">{view}</div>
      </div>
    </div>
  );
}

function General() {
  const { theme, setTheme } = useThemeChoice();
  const { connection } = useConnection();
  const { sync, syncError, refresh } = useShell();
  const lines = sync?.disclosure;
  const change = useChange(refresh, lines);
  return (
    <>
      <Part title="外观">
        <Setting name="颜色">
          <Segmented
            label="颜色"
            value={theme}
            options={[
              { id: "light", text: "浅色" },
              { id: "dark", text: "深色" },
            ]}
            onChange={setTheme}
          />
        </Setting>
      </Part>

      <Part
        title="自动写进 agent"
        note="能往仓库推送的人，写的文字会自动进你的 agent。仓库一定要设成私有，只给自己用。"
      >
        <Setting
          name="只改文字的"
          about="本机没改过就直接写。记录在「同步」里，可以撤回"
        >
          <span className="mid">自动</span>
        </Setting>
        <Setting
          name="会运行程序、换网址、动密钥、删东西的"
          about="每次都先放到「待处理」问你。这一条关不掉"
        >
          <span className="mid">先问</span>
        </Setting>
        {!!syncError && (
          <Reused>
            <ErrorNotice error={syncError} retry={refresh} />
          </Reused>
        )}
        {!!lines?.length && (
          <div className="inset">
            <ul className="bullets">
              {lines.map((line) => (
                <li key={line}>{line}</li>
              ))}
            </ul>
            {connection.mode === "app" && <p>{SYNCS_ITSELF}</p>}
            <Can method="sync.acknowledge">
              <div className="actions">
                <button
                  disabled={change.busy}
                  onClick={() =>
                    void change.change(
                      () =>
                        change.run("sync.acknowledge", { kind: "disclosure" }),
                      "记下了，不会再提醒。",
                    )
                  }
                >
                  知道了
                </button>
              </div>
            </Can>
          </div>
        )}
        {change.result && (
          <Reused>
            <Outcome of={change} />
          </Reused>
        )}
      </Part>
      <Part title="Continuo">
        <Setting name="版本">
          <span className="mid num">{connection.version}</span>
        </Setting>
      </Part>
    </>
  );
}
