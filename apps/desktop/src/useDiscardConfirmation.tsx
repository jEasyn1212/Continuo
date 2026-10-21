import { useEffect, useRef, useState } from "react";

// App and Web share this dialog. WKWebView has no browser confirm handler.
export function useDiscardConfirmation() {
  return useConfirmation();
}
export function useConfirmation(
  title = "放弃未保存的修改？",
  accept = "放弃修改",
  cancel = "继续编辑",
) {
  const [message, setMessage] = useState<string | null>(null);
  const resolver = useRef<((accepted: boolean) => void) | null>(null);
  const dialog = useRef<HTMLDialogElement>(null);
  const keep = useRef<HTMLButtonElement>(null);

  useEffect(() => () => resolver.current?.(false), []);
  useEffect(() => {
    if (message === null || !dialog.current) return;
    const previous = document.activeElement;
    const node = dialog.current;
    if (typeof node.showModal === "function") node.showModal();
    else node.setAttribute("open", "");
    keep.current?.focus();
    return () => {
      if (typeof node.close === "function") node.close();
      else node.removeAttribute("open");
      if (previous instanceof HTMLElement && previous.isConnected)
        previous.focus();
    };
  }, [message]);

  function finish(accepted: boolean) {
    const resolve = resolver.current;
    resolver.current = null;
    setMessage(null);
    resolve?.(accepted);
  }
  function confirm(message: string): Promise<boolean> {
    if (resolver.current) return Promise.resolve(false);
    return new Promise((resolve) => {
      resolver.current = resolve;
      setMessage(message);
    });
  }
  const confirmation =
    message !== null ? (
      <dialog
        ref={dialog}
        className="discard-confirmation"
        role="alertdialog"
        aria-modal="true"
        aria-label={title}
        onCancel={(event) => {
          event.preventDefault();
          finish(false);
        }}
      >
        <h2>{title}</h2>
        <p>{message}</p>
        <div className="actions">
          <button type="button" ref={keep} onClick={() => finish(false)}>
            {cancel}
          </button>
          <button type="button" className="danger" onClick={() => finish(true)}>
            {accept}
          </button>
        </div>
      </dialog>
    ) : null;
  return { confirm, confirmation };
}
