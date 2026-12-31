import { useCallback, useEffect, useState } from "react";
import { Segmented } from "../../design";

export type View = "read" | "write";
const KEY = "continuo.view";
function remembered(): View {
  try {
    return localStorage.getItem(KEY) === "write" ? "write" : "read";
  } catch {
    return "read";
  }
}

/**
 * 打开一条时是「看」还是「写」：第一次是看，以后跟上次一样。⌘E 换。`can` 是假的就只能看。
 * `writing`：刚新建的，这一次直接写，不算上次用的。
 */
export function useView(
  can: boolean,
  writing = false,
): [View, (view: View) => void] {
  const [kept, setKept] = useState<View>(() =>
    writing ? "write" : remembered(),
  );
  const view = can ? kept : "read";
  const change = useCallback((next: View) => {
    setKept(next);
    try {
      localStorage.setItem(KEY, next);
    } catch {
      /* 存不了就只记这一次。 */
    }
  }, []);
  useEffect(() => {
    if (!can) return;
    const press = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.key !== "e") return;
      event.preventDefault();
      if (!document.querySelector("dialog[open]"))
        change(view === "read" ? "write" : "read");
    };
    window.addEventListener("keydown", press);
    return () => window.removeEventListener("keydown", press);
  }, [can, view, change]);
  return [view, change];
}

export const ViewSwitch = ({
  view,
  onChange,
}: {
  view: View;
  onChange: (view: View) => void;
}) => (
  <span title="⌘E 换着看">
    <Segmented
      label="看还是写"
      value={view}
      options={[
        { id: "read", text: "看" },
        { id: "write", text: "写" },
      ]}
      onChange={onChange}
    />
  </span>
);
