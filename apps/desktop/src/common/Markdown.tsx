import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";

/** Library text, rendered: no raw HTML, no remote images, links only to http(s). `close` is the
 * same setting at the size of a list, where the text is one of many. */
export function MarkdownView({
  text,
  close,
}: {
  text: string;
  close?: boolean;
}) {
  const content = text.replace(/^---\r?\n[\s\S]*?\r?\n---\r?\n/, "");
  return (
    <article className={close ? "markdown close" : "markdown"}>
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
