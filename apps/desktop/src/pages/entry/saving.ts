import { useRef, useState } from "react";
import {
  call,
  describeError,
  desktopAvailable,
  patient,
  useShell,
  type LocalOutcome,
} from "../../common";
import {
  fieldsAfter,
  useConfigName,
  useRefresh,
  type SetChange,
} from "../../data";
import { useActing, type Acting } from "../../common/entry/acting";
import type {
  Encrypted,
  Entry,
  Kind,
  Preview,
  Written,
} from "../../common/entry/types";
import type { SetFields } from "../../common/entry/words";
import { outcomeOf, type Line, type Saved } from "./outcome";

/** `library.write` 的一次保存。 */
export interface Write {
  kind: string;
  id: string;
  content?: string;
  fields?: SetFields;
  /** 技能里的一个文件；不写就是 `SKILL.md`。`from`：原来叫什么，改名才有。 */
  path?: string;
  from?: string;
  executable?: boolean;
  /** 是在哪个版本上改的，新建的不带。 */
  expected?: string | null;
}
/** 原来是什么样，撤销时写回去。 */
export type Before = Omit<Write, "kind" | "id" | "expected">;
/** 要写的时候才去读最新的，免得前一步刚改过。 */
export type Step = () => Promise<{
  write: Write;
  /** 给了就能撤销。 */
  before?: Before;
  /** 人已经在屏幕上看过的影响；没有就现算一次。 */
  preview?: Preview;
}>;
export interface Ran {
  status: LocalOutcome<unknown>["status"];
  /** 存成了的那几步。`status` 不是 `done` 时，可能只存成了前一半。 */
  saved: Saved[];
  undo: Write[];
  /** 存以前库在哪个版本。 */
  head: string | undefined;
  /** `failed` 的原因。 */
  error?: unknown;
}
/** 刚做完的一件事，放在保存条上说。 */
export interface After {
  what: string;
  saved: Saved[];
  head?: string;
  /** 有它就能撤销：把原来的写回去。 */
  undo?: Write[];
  /** 后面还有一步没做成，例如新建好了但还没给 agent。 */
  left?: Line;
  /** 加密的回答：它自己推送，没有上面那些。 */
  encrypted?: Encrypted;
}

export interface Saving {
  busy: boolean;
  /** 为什么没有做成；`null`：没有这回事，或者人自己取消了。 */
  trouble: Acting["result"];
  clear: () => void;
  /** 一步一步存，每步各自确认；有一步没成就停在那里。 */
  save: (steps: Step[]) => Promise<Ran>;
  /** 不是 `library.write` 的：改名、删掉、加密。 */
  act: Acting["run"];
}
/**
 * 改库里的东西都走这里。确认的流程就是 `useLocalAction` 那一套，一步没少；做完、没做成、
 * 作废以后都会重读。`about` 是页面上显示的这件东西：在 App 或终端里确认完，它变了，「还没有做」
 * 那句话就收起来。
 */
export function useSaving(about?: unknown): Saving {
  const { refresh } = useRefresh();
  const { sync } = useShell();
  /** 分几步存的，都存完再重读，免得中间那一刻的样子上了屏幕。 */
  const stepping = useRef(false);
  const acting = useActing(() => {
    if (!stepping.current) refresh();
  }, about);
  const [running, setRunning] = useState(false);
  const [error, setError] = useState<unknown>(null);
  return {
    busy: running || acting.busy,
    trouble: acting.result ?? (error ? { kind: "failed", error } : null),
    clear() {
      acting.clear();
      setError(null);
    },
    act(method, params) {
      setError(null);
      return acting.run(method, params);
    },
    async save(steps) {
      const ran: Ran = {
        status: "done",
        saved: [],
        undo: [],
        head: sync?.head,
      };
      setError(null);
      setRunning(true);
      stepping.current = true;
      try {
        for (const step of steps) {
          const { write, before, preview: seen } = await step();
          const preview =
            seen ??
            (await patient(() =>
              call<Preview>("library.preview", { action: "write", ...write }),
            ));
          const outcome = await acting.run<Written>("library.write", {
            ...write,
            plan: preview.plan,
          });
          if (outcome.status !== "done") {
            ran.status = outcome.status;
            if (outcome.status === "failed") ran.error = outcome.error;
            break;
          }
          const { data } = outcome;
          ran.saved.push({ written: data, preview });
          if (before && data.written)
            ran.undo.unshift({
              ...{ kind: write.kind, id: write.id, ...before },
              expected: data.version,
            });
        }
      } catch (reason) {
        // 读最新的或算影响时出的错，还没有写。
        setError(reason);
        ran.status = "failed";
        ran.error = reason;
      }
      stepping.current = false;
      setRunning(false);
      if (ran.saved.length || ran.status === "failed" || ran.status === "stale")
        refresh();
      return ran;
    },
  };
}
/** 写回原来的内容。它也是一次保存，要确认的照样确认。 */
export const undoing = (after: After): Step[] =>
  (after.undo ?? []).map((write) => async () => ({ write }));

/** 改给谁用：一份组合一步，照 `planSets` 排好的先后。几条一起放时，一份组合还是只存一次。 */
export const placing = (
  kind: Kind,
  id: string | string[],
  changes: SetChange[],
  seen?: { version: string; preview: Preview },
): Step[] =>
  changes.map((change) => async () => {
    const set = await patient(() =>
      call<Entry>("library.read", { kind: "set", id: change.set }),
    );
    const before = set.fields as SetFields;
    return {
      write: {
        kind: "set",
        id: change.set,
        fields: [id]
          .flat()
          .reduce((set, one) => fieldsAfter(set, kind, one, change), before),
        expected: set.version,
      },
      before: { fields: before },
      // 只有还是人看过的那一版，看过的影响才算数。
      preview: seen?.version === set.version ? seen.preview : undefined,
    };
  });

/** 新建的已经存好，给 agent 的那一步没成。 */
export const notGiven = ({ status, error }: Ran): Line => ({
  state: "not",
  text: "还没给 agent",
  detail: `${status === "failed" ? `${describeError(error).title}。` : "那一步没有确认。"}点名字下面那句，再选一次给谁用。`,
});

/** 刚做完的那件事现在到哪一步了，库推上去以后会自己变。 */
export function useOutcome(after: After | null): Line[] {
  const { sync } = useShell();
  const nameOf = useConfigName();
  if (!after) return [];
  const lines = outcomeOf(
    after.saved,
    nameOf,
    sync,
    after.head,
    desktopAvailable && !sync?.disclosure?.length,
  );
  if (!after.left) return lines;
  const [first, ...rest] = lines;
  return [first, after.left, ...rest.filter((line) => line.state !== "note")];
}
