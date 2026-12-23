import { useEffect, useRef, type ReactNode } from "react";

/**
 * A native `<dialog>`: focus stays inside, Escape calls `onCancel`, and focus returns to where
 * it was. The element marked `data-autofocus` gets the focus first; make it the safe choice.
 */
export function Modal({
  title,
  children,
  actions,
  onCancel,
  role = "dialog",
}: {
  title: string;
  children: ReactNode;
  actions: ReactNode;
  onCancel: () => void;
  role?: "dialog" | "alertdialog";
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const previous = document.activeElement;
    const node = dialog.current!;
    // jsdom has no showModal.
    if (typeof node.showModal === "function") node.showModal();
    else node.setAttribute("open", "");
    node.querySelector<HTMLElement>("[data-autofocus]")?.focus();
    return () => {
      if (typeof node.close === "function") node.close();
      if (previous instanceof HTMLElement && previous.isConnected)
        previous.focus();
    };
  }, []);
  return (
    <dialog
      ref={dialog}
      className="modal"
      role={role}
      aria-modal="true"
      aria-label={title}
      onCancel={(event) => {
        event.preventDefault();
        onCancel();
      }}
    >
      <h2>{title}</h2>
      <div className="modal-body">{children}</div>
      <div className="actions">{actions}</div>
    </dialog>
  );
}
