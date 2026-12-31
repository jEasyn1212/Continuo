import { useConnection } from "../../common/connection";
import { Part, Segmented, Setting } from "../../design";
import { to } from "../../shell/route";
import { useThemeChoice } from "../../shell/theme";

/** 做完以后改成 `true`。 */
export const ready = false;

/** 设置里左边那几项。⌘K 也从这里拿名字和别的叫法。 */
export const PARTS: { id: string; title: string; also?: string }[] = [
  { id: "general", title: "通用", also: "颜色 深色 浅色 版本" },
  { id: "repo", title: "私有仓库", also: "git github 地址" },
  { id: "computers", title: "电脑和恢复口令", also: "设备 名单" },
  { id: "secrets", title: "密钥", also: "token 口令" },
  { id: "plan", title: "这台电脑用什么", also: "布局 变量" },
  { id: "handover", title: "交接和还原", also: "接管 退回 旧工具" },
];

/** 占位：只有颜色和版本是真的，别的先到旧界面。 */
export function Page() {
  const { theme, setTheme } = useThemeChoice();
  const { connection } = useConnection();
  return (
    <div className="settings">
      <nav aria-label="设置">
        <h1 tabIndex={-1}>设置</h1>
        <a className="row" href={to("settings")} aria-current="true">
          通用
        </a>
      </nav>
      <div className="cont scroll">
        <div className="stack">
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
          <Part title="还在旧界面里的">
            <Setting name="私有仓库、电脑、恢复口令、密钥">
              <a className="btn sec" href={to("old", "sync")}>
                打开旧的「同步」
              </a>
            </Setting>
            <Setting name="这台电脑用什么、交接和还原">
              <a className="btn sec" href={to("old", "machine")}>
                打开旧的「本机应用」
              </a>
            </Setting>
          </Part>
          <Part title="Continuo">
            <Setting name="版本">
              <span className="mid num">{connection.version}</span>
            </Setting>
          </Part>
        </div>
      </div>
    </div>
  );
}
