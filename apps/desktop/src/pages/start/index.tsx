/**
 * 第一次打开、再收一批进来、从仓库恢复。它占整个窗口，没有侧栏。
 * `ready` 是假的时候，外壳放的是旧的引导（`src/onboarding`）。
 */
export const ready = false;

export interface StartProps {
  /** `null`：两个入口都还没选。地址是 `#/start/import`、`#/start/import_more`、`#/start/restore`。 */
  entry: "import" | "import_more" | "restore" | null;
  /** 都做完了：重新读一遍，进到主界面。 */
  onDone: () => void;
}
export function Page(_: StartProps) {
  return null;
}
