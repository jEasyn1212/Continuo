import { useEffect, useState } from "react";
import { call } from "./api";
import { Icon } from "./ui";

export function SourceFile({ id, revision }: { id: string; revision: string }) {
  const [paths, setPaths] = useState<string[]>([]);
  const [error, setError] = useState("");
  useEffect(() => {
    let cancelled = false;
    setPaths([]);
    setError("");
    void call<{ paths: string[] }>("document.info", { id })
      .then((result) => {
        if (!cancelled) setPaths(result.paths);
      })
      .catch((e) => {
        if (!cancelled) setError(String(e));
      });
    return () => {
      cancelled = true;
    };
  }, [id, revision]);
  return (
    <details className="source-file">
      <summary>
        <Icon name="file" size={14} /> Markdown 真源
      </summary>
      {paths.map((path) => (
        <code key={path}>{path}</code>
      ))}
      {error && <p role="alert">{error}</p>}
      <p className="help">
        可以直接用文本编辑器修改正文。保留文件头的 ID
        与版本字段；刷新后会记录新的版本。完整迁移还需携带 .continuo
        内的历史文件与清单。
      </p>
    </details>
  );
}
