/**
 * Every operation of the service catalog, with the name people see. This is the only list of
 * method names in the interface: `call` accepts nothing else, and `operations.test.ts` compares
 * it with what the real service describes, in both directions.
 */
export const OPERATIONS = {
  "system.describe": "读取可用操作",
  "system.version": "读取版本",
  "repo.init": "建立知识库",
  "repo.join": "从私有仓库恢复",
  "repo.remote": "更换私有仓库",
  "library.list": "列出全部条目",
  "library.read": "读取条目",
  "library.preview": "预览条目改动",
  "library.write": "保存条目",
  "library.delete": "删除条目",
  "library.rename_id": "修改条目名",
  "library.encrypt": "整份加密",
  "compose.preview": "查看组合结果",
  "vendor.preview_add": "看链接里有哪些技能",
  "vendor.add": "从链接添加技能",
  "vendor.preview_update": "预览第三方技能的更新",
  "vendor.update": "更新别人写的技能",
  "local.scan": "查找本机 agent",
  "local.status": "查看本机状态",
  "local.plan": "预览写入",
  "local.apply": "写进 agent",
  "local.receipts": "列出可回滚的写入",
  "local.rollback_preview": "预览回滚",
  "local.rollback": "退回这次写入",
  "local.recover_preview": "预览处理中断的写入",
  "local.recover": "处理中断的写入",
  "local.reclaim_preview": "预览处理本机改动",
  "local.reclaim": "处理本机改动",
  "local.takeover_preview": "预览接管",
  "local.takeover": "换过去",
  "local.takeover_revert_preview": "预览退回接管前",
  "local.takeover_revert": "全部还原到交接前",
  "import.preview": "预览导入",
  "import.commit": "收进来",
  "import.batch_preview": "预览批量导入",
  "import.batch_commit": "整批收进来",
  "layout.list": "列出布局",
  "layout.preview_switch": "预览切换布局",
  "layout.select": "换一套配置",
  "layout.vars": "查看布局变量",
  "layout.preview_vars": "预览设置布局变量",
  "layout.set_vars": "设置本机文件夹",
  "layout.save_from_local": "另存为一套配置",
  "sync.remove_path_backup": "删除修复备份",
  "sync.repair": "修复同步",
  "sync.rebuild": "从私有仓库重建",
  "sync.status": "查看同步状态",
  "sync.check": "同步前检查",
  "sync.run": "同步",
  "sync.held": "列出等确认的改动",
  "sync.decide": "决定一项改动",
  "sync.undo_apply": "撤回自动写入",
  "sync.unpin": "重新跟着更新",
  "sync.acknowledge": "标为已看",
  "sync.resolve": "解决冲突",
  "secret.list": "列出密钥",
  "secret.set": "填写密钥",
  "secret.forget": "移除密钥",
  "secret.publish": "发布密钥",
  "secret.grant": "允许用密钥",
  "secret.grant_again": "一起允许用密钥",
  "secret.revoke": "不再允许用密钥",
  "device.list": "列出设备",
  "device.setup": "设置本机钥匙",
  "device.request": "申请加入",
  "device.approve": "批准设备",
  "device.confirm_recipient": "确认能打开密钥的电脑",
  "device.revoke": "撤销设备",
  "recovery.create": "创建恢复口令",
  "merge_driver.register": "登记合并程序",
  "adapter.list": "列出适配器",
  "adapter.install": "安装适配器",
  "adapter.trust": "信任适配器",
  "migrate07.preview": "预览旧库迁移",
  "migrate07.commit": "迁移旧库",
} as const;

export type Method = keyof typeof OPERATIONS;

/** CLI commands whose flags are the parameter names (`continuo --help`). */
const COMMANDS: Partial<Record<Method, [words: string, ...flags: string[]]>> = {
  "repo.init": ["init", "repo", "device", "remote"],
  "repo.join": ["join", "repo", "device", "remote"],
  "local.apply": ["apply", "target", "plan"],
  "local.rollback": ["rollback", "target", "receipt", "plan"],
  "local.recover": ["recover", "plan"],
  "local.reclaim": ["reclaim", "target", "path", "locator", "action", "plan"],
  "layout.select": ["layout select", "layout", "plan"],
  "sync.run": ["sync"],
  "sync.resolve": ["sync resolve", "entry", "choice", "version"],
  "sync.repair": ["sync repair", "action"],
  "sync.remove_path_backup": ["sync remove-path-backup", "commit"],
  "sync.unpin": ["unpin", "item"],
  "sync.acknowledge": ["acknowledge", "kind"],
  "sync.decide": ["decide", "item", "decision", "version", "plan"],
  "sync.undo_apply": ["undo", "record"],
  "device.setup": ["device setup", "backend"],
};

/** One value as a single word for zsh or bash. */
export const shellQuote = (value: string) =>
  /^[\w@%+=:,./-]+$/.test(value)
    ? value
    : `'${value.replaceAll("'", `'\\''`)}'`;

/**
 * The same operation as a line to paste into zsh or bash, where it can be confirmed; `null`
 * when a value holds control or invisible characters, which nobody should paste.
 */
export function terminalCommand(
  method: Method,
  params: Record<string, unknown>,
): string | null {
  const values = JSON.stringify(params, (_, value) =>
    typeof value === "string" && /[\p{Cc}\p{Cf}]/u.test(value) ? null : value,
  );
  if (values !== JSON.stringify(params)) return null;
  const [words, ...flags] = COMMANDS[method] ?? [];
  const entries = Object.entries(params);
  if (
    words &&
    entries.every(
      ([key, value]) =>
        flags.includes(key) &&
        typeof value === "string" &&
        !value.startsWith("--"),
    )
  )
    return ["continuo", words]
      .concat(
        entries.map(([key, value]) => `--${key} ${shellQuote(String(value))}`),
      )
      .join(" ");
  // A file, not `-`: stdin has to stay the terminal, or the CLI cannot ask.
  return entries.length
    ? `continuo call ${method} --input <(printf %s ${shellQuote(JSON.stringify(params))})`
    : `continuo call ${method}`;
}
