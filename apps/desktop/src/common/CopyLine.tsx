import { useState } from "react";

/** One line to run in a terminal, with a copy button that says whether it worked. */
export function CopyLine({ text }: { text: string }) {
  const [result, setResult] = useState("");
  return (
    <div className="copy-line">
      <code tabIndex={0}>{text}</code>
      <button
        type="button"
        onClick={() =>
          void Promise.resolve(
            navigator.clipboard?.writeText(text) ?? Promise.reject(),
          )
            .then(() => setResult("已复制"))
            .catch(() => setResult("复制不了，请手动选中"))
        }
      >
        复制
      </button>
      <span role="status" className="muted">
        {result}
      </span>
    </div>
  );
}
