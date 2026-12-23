import { useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { Tabs } from "./ui";

/** Library text, rendered: no raw HTML, no remote images, links only to http(s). */
export function MarkdownView({ text }: { text: string }) {
  const content = text.replace(/^---\r?\n[\s\S]*?\r?\n---\r?\n/, "");
  return (
    <article className="markdown">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        skipHtml
        components={{
          img: ({ alt }) => (
            <span className="muted">[图片：{alt || "包内资源"}]</span>
          ),
          a: ({ children, href }) =>
            /^https?:\/\//.test(href ?? "") ? (
              <a href={href} target="_blank" rel="noopener noreferrer">
                {children}
              </a>
            ) : (
              <span>{children}</span>
            ),
        }}
      >
        {content}
      </ReactMarkdown>
    </article>
  );
}

/** Edit or preview one Markdown text. Pair it with `useDraft` for the unsaved state. */
export function MarkdownEditor({
  label,
  value,
  onChange,
  disabled,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  disabled?: boolean;
}) {
  const [mode, setMode] = useState<"edit" | "view">("edit");
  return (
    <div className="editor">
      <Tabs
        label={`${label}：编辑或预览`}
        items={[
          { value: "edit", label: "编辑" },
          { value: "view", label: "预览" },
        ]}
        value={mode}
        onChange={setMode}
      />
      {mode === "edit" ? (
        <textarea
          aria-label={label}
          value={value}
          disabled={disabled}
          spellCheck={false}
          rows={18}
          onChange={(event) => onChange(event.target.value)}
        />
      ) : (
        <MarkdownView text={value} />
      )}
    </div>
  );
}
