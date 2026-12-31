import { byWaiting, oneLine, useShell } from "../../common";
import { useConfigName, type Item } from "../../data";
import { Button, Fold, Head, Icon, Reused } from "../../design";
import { StillPlain } from "../../common/entry/StillPlain";
import type { ReactNode } from "react";
import { EntryBar } from "./EntryBar";
import { undoing, useSaving, type After } from "./saving";
import { WhoCanRead } from "./Trouble";
import { Trouble } from "./Trouble";
import { Who } from "./Who";
import { KIND } from "./words";

/** 加密过的：看不了、改不了，但能改给谁用。`after`：刚加密好的那次回答，先说清楚。 */
export function Locked({
  row,
  editable,
  back,
  after,
  say,
}: {
  row: Item;
  editable: boolean;
  back?: ReactNode;
  after: After | null;
  say: (after: After) => void;
}) {
  const saving = useSaving(row.sets);
  return (
    <>
      <Head back={back} name={row.id} mono>
        <Who row={row} locked={false} editable={editable} onSaved={say} />
      </Head>
      <div className="body scroll pad">
        <div className="stack form-wide">
          {after?.encrypted && <Sealed after={after} />}
          <div className="block">
            <p className="line strong">
              <Icon name="lock" />
              加密过了，这里看不到内容
            </p>
            <p className="mid">
              标题也不显示。agent 照样读得到，别的电脑要在名单里才打得开。
            </p>
            <p className="mid">
              加密的{KIND[row.kind]}
              不能改名、删掉，也改不回来。不想再给 agent
              用，在上面改成谁都不给就行。
            </p>
          </div>
        </div>
      </div>
      <Trouble saving={saving} />
      <EntryBar
        after={after?.encrypted ? null : after}
        busy={saving.busy}
        dirty={false}
        onSave={() => {}}
        onDrop={() => {}}
        onUndo={async () => {
          const ran = await saving.save(undoing(after!));
          if (ran.saved.length)
            say({ what: "改回去了", saved: ran.saved, head: ran.head });
        }}
      />
    </>
  );
}

/** 刚加密好：哪里还有明文，哪些文件的权限改了，哪些要等你决定。 */
function Sealed({ after: { what, encrypted = {} } }: { after: After }) {
  const { openPage } = useShell();
  const nameOf = useConfigName();
  const { apply, notice } = encrypted;
  // 以前就在等的，不算在这次里。
  const waiting = byWaiting(apply?.held, apply?.code_changes).decide.filter(
    (h) => h.new,
  );
  const targets = [...new Set(waiting.map((h) => h.key.target))];
  return (
    <section className="block" role="status">
      <p className="line strong">
        <Icon name="check" />
        {what}
      </p>
      {targets.length > 0 && (
        <div className="line">
          <p className="grow">
            {targets.map(nameOf).join("、")}
            的文件要换，先等你决定。在那以前 agent 读的还是原来的。
          </p>
          <Button onClick={() => openPage("sync", "waiting")}>去决定</Button>
        </div>
      )}
      {apply?.error && (
        <>
          <p>加密成功了，但写进 agent 那一步没做完，下次同步会再试。</p>
          <Fold title="排查信息">
            <pre className="src">
              {oneLine(`${apply.error.message} (${apply.error.code})`)}
            </pre>
          </Fold>
        </>
      )}
      <Reused>
        <WhoCanRead of={encrypted} />
        {notice && <StillPlain text={notice} done />}
      </Reused>
    </section>
  );
}
