/**
 * 第一次打开、再收一批进来、从仓库恢复。它占整个窗口，没有侧栏。做到哪一步每次都问本机服务，
 * 记在这台电脑上的只有人填的和选的（`progress.ts`），所以关掉再打开还在没做完的那一步。
 */
import { useEffect } from "react";
import { useShell } from "../../common";
import { to, useGo } from "../../shell/route";
import { Import, More } from "./Import";
import { Door, Frame, Hello, Named } from "./parts";
import { Restore } from "./Restore";
import "./start.css";

export interface StartProps {
  /** `null`：两个入口都还没选。地址是 `#/start/import`、`#/start/import_more`、`#/start/restore`。 */
  entry: "import" | "import_more" | "restore" | null;
  /** 都做完了：重新读一遍，进到主界面。 */
  onDone: () => void;
}
const VIEWS = { import: Import, import_more: More, restore: Restore };

export function Page({ entry, onDone }: StartProps) {
  useEffect(() => {
    document.title = "开始使用 · Continuo";
  }, []);
  if (!entry) return <Choose />;
  const View = VIEWS[entry];
  return (
    <Named>
      <View key={entry} onDone={onDone} />
    </Named>
  );
}

function Choose() {
  const { sync } = useShell();
  const go = useGo();
  return (
    <Frame leave="关掉" onLeave={sync ? () => void go(to("todo")) : undefined}>
      <Hello
        title="写一次，每个 agent 都用上"
        about={
          <>
            你写给 agent 的提示词、技能和 MCP 连接，
            <br />
            放在自己的私有仓库里，由 Continuo 写进每一份配置。
          </>
        }
        doors={
          <>
            <Door
              icon="computer"
              title="从这台电脑开始"
              onClick={() => void go(to("start", "import"))}
            >
              这里已经有配好的 agent，把它们收进来
            </Door>
            <Door
              icon="fetch"
              title="从私有仓库恢复"
              onClick={() => void go(to("start", "restore"))}
            >
              别的电脑用过 Continuo，把内容取回来
            </Door>
          </>
        }
      />
    </Frame>
  );
}
