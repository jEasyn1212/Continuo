/** Effect kinds as core names them (`EffectKind::label`). */
export const EFFECTS: Record<string, string> = {
  dynamic_command: "会运行的命令",
  external_reference: "引用外部文件",
  tool_permission: "工具权限",
  executable_bit: "可执行标记",
  executable_content: "可执行内容",
  mcp_connection: "MCP 连接",
  secret_destination: "密钥给谁",
  deletion: "删除",
  layout_change: "这台电脑用哪一套",
  visibility_expansion: "可见范围",
  remote_change: "私有仓库地址",
  repository_revert: "仓库还原",
  takeover: "交接",
  unknown: "未知影响",
};
export const effectName = (kind: string) => EFFECTS[kind] ?? EFFECTS.unknown;

// A first row can also describe a permission that lapsed. Only these messages mean no record.
export const noReleaseRecord = (message: string) =>
  message === "这台电脑上没有放行它的记录" ||
  message === "这台电脑还没允许过它";
