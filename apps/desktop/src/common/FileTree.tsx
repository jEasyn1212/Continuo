import { CHANGES, type FileSummary } from "./changes";
import { Fold } from "./Fold";
import { oneLine, visible } from "./visible";
import { PathText } from "./PathText";
import { DiffView } from "./DiffView";

type File = FileSummary & { targets: string[]; note?: string };
type Node = { file: File; children: Node[] };

// 只把计划里真的列出的文件夹收成一棵。先建索引，文件在文件夹前面也能找到归属。
function trees(files: File[]) {
  const nodes: Node[] = files.map((file) => ({ file, children: [] }));
  const byPath = new Map(nodes.map((node) => [node.file.path, node]));
  const roots: Node[] = [];
  for (const node of nodes) {
    let path = node.file.path;
    let parent: Node | undefined;
    while (!parent && path.lastIndexOf("/") > 0) {
      path = path.slice(0, path.lastIndexOf("/"));
      parent = byPath.get(path);
    }
    if (parent) parent.children.push(node);
    else roots.push(node);
  }
  return roots;
}

function leaves(nodes: Node[]): File[] {
  return nodes.flatMap(({ file, children }) =>
    children.length ? leaves(children) : [file],
  );
}

function Branch({ node, base = "" }: { node: Node; base?: string }) {
  const { file, children } = node;
  const { change, path, diff, note, truncated } = file;
  const title = (
    <>
      <span className={change === "remove" ? "tag warn" : "tag"}>
        {CHANGES[change]}
      </span>
      {base ? (
        <code title={oneLine(path)}>
          {oneLine(path.slice(base.length + 1))}
        </code>
      ) : (
        <PathText path={path} />
      )}
      {!!children.length && (
        <span className="sub"> · {leaves(children).length} 个文件</span>
      )}
    </>
  );
  return (
    <li>
      <Fold title={title}>
        {diff && <DiffView diff={visible(diff)} />}
        {!diff && !children.length && (
          <span className="muted">这次预览没有提供文件内容。</span>
        )}
        {!!children.length && (
          <ul className="files">
            {children.map((child) => (
              <Branch key={child.file.path} node={child} base={path} />
            ))}
          </ul>
        )}
      </Fold>
      {truncated && <small>差异太长，没有全部显示。</small>}
      {note && <small>会替换掉 {note}</small>}
    </li>
  );
}

export function FileTree({
  files,
  targets,
  name,
}: {
  files: File[];
  targets: string[];
  name: (target: string) => string;
}) {
  const groups = new Map<string, Node[]>(targets.map((t) => [t, []]));
  for (const tree of trees(files)) {
    // 新建的外层文件夹可能没有列配置，按它里面实际会写的文件归组。共用的文件只列一次。
    const owners = [
      ...new Set([
        ...tree.file.targets,
        ...leaves(tree.children).flatMap((f) => f.targets),
      ]),
    ].sort();
    const id = owners.join("\0");
    if (!groups.has(id)) groups.set(id, []);
    groups.get(id)!.push(tree);
  }
  if (!files.length) return <p className="muted">没有文件要改。</p>;
  return (
    <div className="hand-files">
      {[...groups].map(([id, nodes]) => {
        const items = leaves(nodes);
        const count = (change: File["change"]) =>
          items.filter((f) => f.change === change).length;
        const label = id ? id.split("\0").map(name).join("、") : "其他文件";
        const removed = count("remove");
        const total =
          "新建 " +
          count("create") +
          " 个、修改 " +
          count("modify") +
          " 个" +
          (removed ? "、删除 " + removed + " 个" : "");
        return nodes.length ? (
          <Fold
            key={id}
            title={
              <>
                <strong>{label}</strong>
                <span>{total}</span>
              </>
            }
          >
            <ul className="files">
              {nodes.map((node) => (
                <Branch key={node.file.path} node={node} />
              ))}
            </ul>
          </Fold>
        ) : (
          <p key={id} className="mid">
            <strong>{label}</strong>
            <span>{total}</span>
          </p>
        );
      })}
    </div>
  );
}
