import { useEffect, useRef, useState } from "react";
import { ErrorNotice } from "../../common";
import { useLibrary, useRefresh, type Item } from "../../data";
import {
  Back,
  Bones,
  Button,
  Empty,
  Head,
  Reused,
  useToast,
} from "../../design";
import { useEditable } from "../../common/entry/acting";
import { to, useGo, useRoute } from "../../shell/route";
import { Locked, type After } from "../entry";
import { Add } from "./Add";
import { List } from "./List";
import { Make } from "./Make";
import { Skill } from "./Skill";
import { Update } from "./Update";
import "./skills.css";

export const ready = true;

/** 英文名和文件夹里都不会有加号开头的，和哪个技能、哪个文件都不重名。 */
const ADD = "+add";
const UPDATE = "+update";

export function Page() {
  const { path } = useRoute();
  const go = useGo();
  const tell = useToast();
  const { busy } = useRefresh();
  const { skills, ready, error, reload } = useLibrary();
  const editable = useEditable();
  const [id, ...inside] = path;
  const [making, setMaking] = useState(false);
  /** 刚新建、添加、更新、改名的那一个，打开时先说到哪一步了。`writing`：直接打开写。 */
  const [done, setDone] = useState<{
    id: string;
    after: After;
    writing?: boolean;
  } | null>(null);
  // 离开这一个就不用再说了，再打开时是平常的样子。
  useEffect(() => setDone((d) => (d?.id === id ? d : null)), [id]);

  // 开着的时候别处把它删了，写到一半的还在。
  const kept = useRef<Item>(undefined);
  const found = skills.find((s) => s.id === id);
  if (found) kept.current = found;
  const row = found ?? (kept.current?.id === id ? kept.current : undefined);
  const first = done && done.id === id ? done : null;

  function show(next: string, after: After, writing?: boolean) {
    setMaking(false);
    setDone({ id: next, after, writing });
    void go(to("skills", next), {
      // 从列表里新建的，后退回到列表；添加、更新、改名的页不用再回去。
      replace: !!id,
      asked: true,
    });
  }

  if (!id)
    return (
      <>
        <List
          editable={editable}
          add={to("skills", ADD)}
          onMake={() => setMaking(true)}
        />
        {making && (
          <Make
            onClose={() => setMaking(false)}
            onDone={(next, after) => show(next, after, true)}
          />
        )}
      </>
    );
  if (id === ADD) return <Add editable={editable} onDone={show} />;
  if (!row)
    return (
      <div className="page">
        <Head back={<Back href={to("skills")}>技能</Back>} name={id} />
        {ready && !busy && !first ? (
          <Empty
            title="没有这个技能"
            actions={
              <Button onClick={() => void go(to("skills"))}>回到技能</Button>
            }
          >
            可能在别处删掉或改名了。
          </Empty>
        ) : error && !ready ? (
          <div className="body">
            <Reused>
              <ErrorNotice error={error} retry={reload} />
            </Reused>
          </div>
        ) : (
          <div className="body">
            <Bones cols rows={6} />
          </div>
        )}
      </div>
    );
  if (row.encrypted)
    return (
      <div className="page">
        <Locked
          key={id}
          row={row}
          editable={editable}
          back={<Back href={to("skills")}>技能</Back>}
          after={first?.after ?? null}
          say={(after) => setDone({ id, after })}
        />
      </div>
    );
  if (inside[0] === UPDATE && row.vendor)
    return (
      <Update
        key={id}
        row={row}
        editable={editable}
        onDone={(after) => show(id, after)}
      />
    );
  return (
    <Skill
      key={id}
      row={row}
      path={inside.join("/")}
      update={to("skills", id, UPDATE)}
      editable={editable}
      first={first?.after ?? null}
      writing={first?.writing}
      onRenamed={(after, next) => show(next, after)}
      onEncrypted={(after) => setDone({ id, after })}
      onRemoved={(what) => {
        tell(what);
        kept.current = undefined;
        void go(to("skills"), { replace: true, asked: true });
      }}
    />
  );
}
