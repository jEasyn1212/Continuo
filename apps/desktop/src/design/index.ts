/** 新页面只从这里拿组件。有写死的颜色、字号、圆角、间距会被 design.test.ts 拦下。 */
export * from "./Cells";
export * from "./controls";
export * from "./Diff";
export * from "./Icon";
export * from "./layout";
export * from "./marks";
export * from "./Route";
export * from "./SaveBar";
export * from "./time";
export * from "./toast";
// 这几个就是公用逻辑组件，样子在 common.css：弹窗、差异、折叠、能复制的一行、路径、排好版的正文。
export { CopyLine } from "../common/CopyLine";
export { Fold } from "../common/Fold";
export { MarkdownView as Prose } from "../common/Markdown";
export { Modal } from "../common/Modal";
export { PathText } from "../common/PathText";
