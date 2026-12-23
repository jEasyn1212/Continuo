import type { ReactNode } from "react";
import { Unfinished, type Acting } from "./acting";
import { LiveImpact } from "./Impact";
import { useImpact, type Edit } from "./reading";
import type { Preview } from "./types";

/** A change that is not typed text: its impact first, then the button that does it. */
export function Proposal({
  edit,
  when,
  delay,
  acting,
  confirm,
  danger,
  onConfirm,
  onCancel,
  children,
}: {
  edit: Edit | null;
  when: string;
  delay?: number;
  acting: Acting;
  confirm: string;
  danger?: boolean;
  onConfirm: (preview: Preview) => void;
  onCancel: () => void;
  /** What is typed; a form marks what the service refused. */
  children?: ReactNode | ((error: unknown) => ReactNode);
}) {
  const impact = useImpact(edit, when, delay);
  const ready = impact.fresh && !acting.busy && !impact.data?.unchanged;
  return (
    <div className="inset library-proposal">
      {typeof children === "function" ? children(impact.error) : children}
      {edit && <LiveImpact impact={impact} />}
      {impact.fresh && impact.data?.unchanged && (
        <p className="muted">和现在一样，没有要改的。</p>
      )}
      <Unfinished acting={acting} />
      <div className="actions">
        <button type="button" disabled={acting.busy} onClick={onCancel}>
          取消
        </button>
        <button
          type="button"
          className={danger ? "danger" : "primary"}
          disabled={!ready}
          onClick={() => ready && onConfirm(impact.data!)}
        >
          {acting.busy ? "正在处理…" : confirm}
        </button>
      </div>
    </div>
  );
}
