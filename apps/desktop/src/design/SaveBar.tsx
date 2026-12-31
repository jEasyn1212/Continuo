import { useEffect, useRef, useState, type ReactNode } from "react";
import { Diff } from "./Diff";
import { Button, TextButton } from "./controls";
import { Icon } from "./Icon";

/**
 * 底部保存条。没改动时一行灰字；改了说清楚会写进哪里、改了哪几行；存好以后说到哪一步了。
 * ⌘S 保存。`blocked` 说缺什么，这时存不了；`pending` 是影响还没算好，等它好了才能存。
 */
export function SaveBar({
  dirty,
  idle,
  message,
  blocked,
  pending,
  changes,
  code,
  more,
  done,
  end,
  saving,
  saveLabel = "保存",
  dropLabel = "放弃",
  onSave,
  onDrop,
}: {
  dirty: boolean;
  idle?: ReactNode;
  /** 改了以后左边那句，例如「保存后会写进 3 份配置」。 */
  message?: ReactNode;
  blocked?: ReactNode;
  pending?: boolean;
  /** 改了哪几行，`compareLines` 的结果。 */
  changes?: string[];
  code?: boolean;
  /** 展开差异时，下面再说的话。 */
  more?: ReactNode;
  /** 存好以后，一步一步到哪了。有新改动就不再显示。 */
  done?: ReactNode;
  /** 存好以后右边的动作，例如撤销。 */
  end?: ReactNode;
  saving?: boolean;
  saveLabel?: string;
  dropLabel?: string;
  onSave: () => void;
  onDrop: () => void;
}) {
  const [look, setLook] = useState(false);
  useEffect(() => {
    if (!dirty) setLook(false);
  }, [dirty]);
  const save = useRef(onSave);
  save.current = onSave;
  const ready = dirty && !blocked && !pending && !saving;
  useEffect(() => {
    const press = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.key !== "s") return;
      event.preventDefault();
      if (ready && !document.querySelector("dialog[open]")) save.current();
    };
    window.addEventListener("keydown", press);
    return () => window.removeEventListener("keydown", press);
  }, [ready]);
  const count = changes?.filter((line) => /^[+-]/.test(line)).length ?? 0;
  return (
    <>
      {look && dirty && changes && (
        <div className="drawer scroll">
          <Diff diff={changes.join("\n")} code={code} />
          {more}
        </div>
      )}
      <div className="foot-bar">
        <div className={dirty || done ? "msg on" : "msg"} role="status">
          {!dirty ? (
            (done ?? idle)
          ) : (
            <span className="line">
              <span className="clip">{blocked || message}</span>
              {!blocked && count > 0 && (
                <TextButton
                  className="num"
                  aria-expanded={look}
                  onClick={() => setLook(!look)}
                >
                  {look ? "收起" : `看改了哪 ${count} 行`}
                </TextButton>
              )}
            </span>
          )}
        </div>
        {dirty ? (
          <>
            <Button kind="txt" disabled={saving} onClick={onDrop}>
              {dropLabel}
            </Button>
            <Button kind="pri" disabled={!ready} onClick={onSave}>
              {saving ? "正在保存…" : saveLabel}
              {!saving && <kbd aria-hidden="true">⌘S</kbd>}
            </Button>
          </>
        ) : (
          end
        )}
      </div>
    </>
  );
}

/** 存好以后一步一步到哪了。`true` 打勾，`false` 灰字。 */
export const Steps = ({
  items,
}: {
  items: { text: ReactNode; done: boolean }[];
}) => (
  <span className="steps-in">
    {items.map(({ text, done }, index) => (
      <span key={index} className={done ? undefined : "sub"}>
        {done && <Icon name="check" size="s" />}
        {text}
      </span>
    ))}
  </span>
);

/** 两段文字按行比，给 `Diff`：每行开头是 `+`、`-` 或空格，只留改动和它前后各一行。 */
export function compareLines(before: string, after: string): string[] {
  const a = before.split("\n");
  const b = after.split("\n");
  // 头尾一样的先去掉，剩下的才两两比。
  let head = 0;
  while (head < a.length && head < b.length && a[head] === b[head]) head++;
  let tail = 0;
  while (
    tail < a.length - head &&
    tail < b.length - head &&
    a[a.length - 1 - tail] === b[b.length - 1 - tail]
  )
    tail++;
  const x = a.slice(head, a.length - tail);
  const y = b.slice(head, b.length - tail);
  const out = a.slice(0, head).map((line) => ` ${line}`);
  // 改得太多就不逐行对，整段列出来。
  if (x.length * y.length > 4_000_000)
    out.push(...x.map((l) => `-${l}`), ...y.map((l) => `+${l}`));
  else {
    const width = y.length + 1;
    const same = new Uint32Array((x.length + 1) * width);
    for (let i = x.length - 1; i >= 0; i--)
      for (let j = y.length - 1; j >= 0; j--)
        same[i * width + j] =
          x[i] === y[j]
            ? same[(i + 1) * width + j + 1] + 1
            : Math.max(same[(i + 1) * width + j], same[i * width + j + 1]);
    let i = 0;
    let j = 0;
    while (i < x.length || j < y.length)
      if (i < x.length && j < y.length && x[i] === y[j]) {
        out.push(` ${x[i++]}`);
        j++;
      } else if (
        i < x.length &&
        (j >= y.length || same[(i + 1) * width + j] >= same[i * width + j + 1])
      )
        out.push(`-${x[i++]}`);
      else out.push(`+${y[j++]}`);
  }
  out.push(...a.slice(a.length - tail).map((line) => ` ${line}`));
  const moved = (line?: string) => line !== undefined && !line.startsWith(" ");
  return out.filter(
    (line, k) => moved(line) || moved(out[k - 1]) || moved(out[k + 1]),
  );
}
