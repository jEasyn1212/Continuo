import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { tellDrafts } from "../api";
import { Modal } from "./Modal";

interface Drafts {
  set: (id: string, label: string | null) => void;
  /** With an `id`, only that draft is left behind. */
  leave: (id?: string) => Promise<boolean>;
}
const DraftContext = createContext<Drafts | null>(null);

function useDrafts() {
  const drafts = useContext(DraftContext);
  if (!drafts) throw new Error("DraftGuard is missing");
  return drafts;
}

/** Holds every unsaved draft on screen and asks before one is left behind. Part of the shell. */
export function DraftGuard({ children }: { children: ReactNode }) {
  const drafts = useRef(new Map<string, string>());
  const [asking, setAsking] = useState<string[] | null>(null);
  const answer = useRef<((leave: boolean) => void) | null>(null);
  const told = useRef<number | null>(null);
  /** The App hears the number once everything that changes now has changed. */
  const tell = useCallback(() => {
    queueMicrotask(() => {
      const { size } = drafts.current;
      if (size !== told.current) void tellDrafts((told.current = size));
    });
  }, []);

  useEffect(() => {
    tell();
    const beforeUnload = (event: BeforeUnloadEvent) => {
      if (!drafts.current.size) return;
      event.preventDefault();
      event.returnValue = "";
    };
    window.addEventListener("beforeunload", beforeUnload);
    return () => {
      window.removeEventListener("beforeunload", beforeUnload);
      answer.current?.(false);
    };
  }, [tell]);

  const value = useMemo<Drafts>(
    () => ({
      set(id, label) {
        if (label === null) drafts.current.delete(id);
        else drafts.current.set(id, label);
        tell();
      },
      leave(id) {
        const left = [...drafts.current].filter(([k]) => !id || k === id);
        if (!left.length) return Promise.resolve(true);
        if (answer.current) return Promise.resolve(false);
        setAsking(left.map(([, label]) => label));
        return new Promise((resolve) => (answer.current = resolve));
      },
    }),
    [tell],
  );
  function finish(leave: boolean) {
    setAsking(null);
    answer.current?.(leave);
    answer.current = null;
  }
  return (
    <DraftContext.Provider value={value}>
      {children}
      {asking && (
        <div className="ui">
          <Modal
            title="放弃没保存的修改？"
            role="alertdialog"
            onCancel={() => finish(false)}
            actions={
              <>
                <button
                  type="button"
                  data-autofocus
                  onClick={() => finish(false)}
                >
                  继续编辑
                </button>
                <button
                  type="button"
                  className="danger"
                  onClick={() => finish(true)}
                >
                  放弃修改
                </button>
              </>
            }
          >
            <p>离开后，{asking.join("、")}里没保存的内容会丢失。</p>
          </Modal>
        </div>
      )}
    </DraftContext.Provider>
  );
}

/**
 * Register an editor's unsaved state. `label` names it in the question, e.g. 「护栏」. Returns
 * `useLeave` for this draft alone, where others stay on screen.
 */
export function useDraft(
  dirty: boolean,
  label: string,
): () => Promise<boolean> {
  const { set, leave } = useDrafts();
  const id = useId();
  useEffect(() => {
    set(id, dirty ? label : null);
    return () => set(id, null);
  }, [set, id, dirty, label]);
  return useCallback(() => leave(id), [leave, id]);
}

/** Call before showing something else in place of an editor: `if (await leave()) select(id)`. */
export function useLeave(): () => Promise<boolean> {
  const { leave } = useDrafts();
  return useCallback(() => leave(), [leave]);
}
