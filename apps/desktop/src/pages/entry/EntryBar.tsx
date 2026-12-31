import {
  useEffect,
  useState,
  type ComponentProps,
  type ReactNode,
} from "react";
import { oneLine, useShell } from "../../common";
import { Button, Fold, SaveBar, Steps, TextButton } from "../../design";
import type { Line } from "./outcome";
import { useOutcome, type After } from "./saving";

/** 去处理那一句说的事：那一页还没做好时，去旧界面里对应的地方。 */
export function useThere() {
  const { openPage } = useShell();
  return ({ at, item }: Line) => {
    if (at === "todo") openPage("sync", "waiting", item);
    else openPage(at === "sync" ? "sync" : "machine");
  };
}
const GO = { todo: "去决定", agents: "去看看", sync: "去同步" };

/**
 * 条目的保存条：没改时报字数，改了说会写到哪，存好以后一步一步说到哪了。每一步都是本机服务报的，
 * 没做到的不打勾，点「详细」能看是哪几份、为什么、去哪办。
 */
export function EntryBar({
  after,
  busy,
  undoLabel = "撤销这次保存",
  onUndo,
  ...bar
}: Omit<ComponentProps<typeof SaveBar>, "done" | "end" | "saving"> & {
  after: After | null;
  /** 正在存，或者在等确认。 */
  busy: boolean;
  undoLabel?: string;
  onUndo: () => void;
}) {
  const there = useThere();
  const lines = useOutcome(after);
  const [look, setLook] = useState(false);
  useEffect(() => setLook(false), [after]);
  const said = lines.map((line, index) =>
    !index && after && line.text === "存好了"
      ? { ...line, text: after.what }
      : line,
  );
  // 顺带一说的放在「详细」里；除了它没别的可说时才放出来。
  const main = said.filter((line) => line.state !== "note");
  const brief = main.length > 1 || said.length < 2 ? main : said.slice(0, 2);
  const step = (line: Line): ReactNode =>
    line.state === "you" ? (
      <TextButton className="mark" onClick={() => there(line)}>
        {line.text}
      </TextButton>
    ) : (
      line.text
    );
  return (
    <>
      {look && !bar.dirty && after && (
        <div className="drawer scroll">
          <ul className="after" aria-label="这次保存到哪了">
            {said.map((line, index) => (
              <li key={index}>
                <span className="firm">{line.text}</span>
                {line.detail && <span className="mid"> {line.detail}</span>}
                {line.at && line.state !== "done" && (
                  <>
                    {" "}
                    <TextButton onClick={() => there(line)}>
                      {GO[line.at]}
                    </TextButton>
                  </>
                )}
                {line.raw && (
                  <Fold title="排查信息">
                    <pre className="src">{oneLine(line.raw)}</pre>
                  </Fold>
                )}
              </li>
            ))}
          </ul>
        </div>
      )}
      <SaveBar
        {...bar}
        saving={busy}
        done={
          busy
            ? "正在存…"
            : after && (
                <span className="line">
                  <Steps
                    items={brief.map((line) => ({
                      text: step(line),
                      done: line.state === "done",
                    }))}
                  />
                  {(brief.length < said.length ||
                    said.some((line) => line.detail)) && (
                    <TextButton
                      aria-expanded={look}
                      onClick={() => setLook(!look)}
                    >
                      {look ? "收起" : "详细"}
                    </TextButton>
                  )}
                </span>
              )
        }
        end={
          !busy &&
          !!after?.undo?.length && (
            <Button kind="txt" icon="undo" onClick={onUndo}>
              {undoLabel}
            </Button>
          )
        }
      />
    </>
  );
}
