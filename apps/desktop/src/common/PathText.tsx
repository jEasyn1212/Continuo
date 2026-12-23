import { useState } from "react";
import { oneLine, place, shorten } from "./visible";

/**
 * A path in one line: `~` for the home directory and the middle left out when it is long. The
 * whole one shows on hover and on a click, also in the title of a fold, which stays as it is.
 */
export function PathText({ path }: { path: string }) {
  const [open, setOpen] = useState(false);
  const known = place(path);
  const brief = shorten(known);
  if (brief === known)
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
