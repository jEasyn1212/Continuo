import { Later } from "../../shell/Later";

/** 做完以后改成 `true`：别处的「去处理」这类按钮就会带到这里，不再去旧界面。 */
export const ready = false;

export function Page() {
  return <Later title="MCP 连接" old={["library"]} kind="mcp" />;
}
