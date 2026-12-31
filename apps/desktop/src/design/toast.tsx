import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

interface Shown {
  text: string;
  action?: { text: string; run: () => void };
}
type Tell = (text: string, action?: Shown["action"]) => void;
const ToastContext = createContext<{
  tell: Tell;
  shown: Shown | null;
  close: () => void;
} | null>(null);
function useToasts() {
  const toasts = useContext(ToastContext);
  if (!toasts) throw new Error("Toasts is missing");
  return toasts;
}

/** 做完了说一句结果，6 秒后收起来。出错不用它，出错写在出错的地方。 */
export const useToast = (): Tell => useToasts().tell;

/** 外壳里放一个。提示条画在 `ToastPlace` 的位置。 */
export function Toasts({ children }: { children: ReactNode }) {
  const [shown, setShown] = useState<Shown | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const tell = useCallback<Tell>((text, action) => {
    clearTimeout(timer.current);
    setShown({ text, action });
    timer.current = setTimeout(() => setShown(null), 6000);
  }, []);
  useEffect(() => () => clearTimeout(timer.current), []);
  const value = useMemo(
    () => ({ tell, shown, close: () => setShown(null) }),
    [tell, shown],
  );
  return (
    <ToastContext.Provider value={value}>{children}</ToastContext.Provider>
  );
}
export function ToastPlace() {
  const { shown, close } = useToasts();
  return (
    <div className="ui" role="status">
      {shown && (
        <div className="toast">
          <span>{shown.text}</span>
          {shown.action && (
            <button
              type="button"
              onClick={() => {
                close();
                shown.action!.run();
              }}
            >
              {shown.action.text}
            </button>
          )}
        </div>
      )}
    </div>
  );
}
