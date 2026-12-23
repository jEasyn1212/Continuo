import { CopyLine, NotYet, Page, Panel } from "../common";
import { Recheck, type EntryProps } from ".";

/** 从私有仓恢复. D2a only says how to do it in a terminal; the wizard is D2e. */
export function RestoreEntry({ onBack, onDone }: EntryProps) {
  return (
    <Page
      title="从私有仓恢复"
      actions={
        <button type="button" onClick={onBack}>
          返回
        </button>
      }
    >
      <Panel title="取回知识库">
        <NotYet>在这里填仓库地址、选布局和恢复密钥。</NotYet>
        <p>
          现在可以先在终端里取回，再回来刷新。把地址换成你自己的私有仓，位置和设备名可以自己改：
        </p>
        <CopyLine text="continuo join --remote <私有仓地址> --repo ~/continuo-home --device my-mac" />
        <p className="muted">
          会分两次请你确认：先确认仓库，再确认取回的内容。不会改动任何 agent
          的文件。
        </p>
        <Recheck onDone={onDone} />
      </Panel>
    </Page>
  );
}
