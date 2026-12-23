import { useState } from "react";
import { oneLine, place, shorten } from "./visible";

/**
 * A path in one line: `~` for the home directory and the middle left out when it is long. The
 * whole one shows on hover and on a click. `still` where a click means something else, as in
 * the label of a fold; put a `FullPath` into what it opens.
 */
export function PathText({ path, still }: { path: string; still?: boolean }) {
  const [open, setOpen] = useState(false);
  const known = place(path);
  const brief = shorten(known);
  if (brief === known || still)
    return (
      <code className="path" title={oneLine(path)}>
        {brief}
      </code>
    );
  return (
    <button
      type="button"
      className="path"
      title={oneLine(path)}
      aria-expanded={open}
      onClick={() => setOpen(!open)}
    >
      <code>{open ? known : brief}</code>
    </button>
  );
}

/** The whole path, only where `PathText` left something out. */
export function FullPath({ path }: { path: string }) {
  const known = place(path);
  return shorten(known) === known ? null : (
    <p className="muted">
      <code className="path">{known}</code>
    </p>
  );
}
