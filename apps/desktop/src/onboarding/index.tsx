import { useState } from "react";
import { Icon, useShell, type EntryId } from "../common";
import { ImportEntry } from "./ImportEntry";
import { RestoreEntry } from "./RestoreEntry";

/** What the shell gives an entry. It stays open until it calls one of these. */
export interface EntryProps {
  /** Back to where the entry was opened from. Asks about unsaved drafts. */
  onBack: () => void;
  /** The library is ready: read everything again and show the three pages. */
  onDone: () => void;
}

/** The only two ways to start (docs/product.md). Shown while this machine has no library. */
export function Onboarding({
  entry,
  onEntry,
  onDone,
}: {
  entry: EntryId | null;
  onEntry: (entry: EntryId | null) => void;
  onDone: () => void;
}) {
  const props = { onBack: () => onEntry(null), onDone };
  if (entry === "import") return <ImportEntry {...props} />;
  if (entry === "restore") return <RestoreEntry {...props} />;
  return (
    <div className="welcome">
      <h1 tabIndex={-1}>开始使用 Continuo</h1>
      <p>
        把你写给 agent 的规矩、资料、技能和 MCP
        连接放进自己的私有仓库，再装进每一个 agent。
      </p>
      <div className="entries">
        <button type="button" onClick={() => onEntry("import")}>
          <Icon name="device" size={24} />
          <strong>从这台电脑导入</strong>
          <span>这台电脑上已经有配好的 agent，把它们收进新的知识库。</span>
        </button>
        <button type="button" onClick={() => onEntry("restore")}>
          <Icon name="sync" size={24} />
          <strong>从私有仓恢复</strong>
          <span>在别的电脑上用过 Continuo，把那边的内容取回来。</span>
        </button>
      </div>
    </div>
  );
}

/** After the terminal steps: looks again, says what it found, and leads on. */
export function Recheck({ onDone }: { onDone: () => void }) {
  const { sync, syncError, refresh, refreshing } = useShell();
  const [asked, setAsked] = useState(false);
  if (sync)
    return (
      <div className="actions">
        <button type="button" className="primary" onClick={onDone}>
          打开知识库
        </button>
      </div>
    );
  return (
    <div className="actions">
      <span role="status" className="muted">
        {refreshing ? "正在检查…" : asked && !!syncError && "还没有找到知识库"}
      </span>
      <button
        type="button"
        onClick={() => {
          setAsked(true);
          refresh();
        }}
      >
        做完了，重新检查
      </button>
    </div>
  );
}
