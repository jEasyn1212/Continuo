import { createRoot } from "react-dom/client";
// 旧样式在前；旧的都删掉后，这一行也删。
import "./style.css";
import "./design/index.css";
import { App } from "./shell/App";

// No StrictMode: it would spend the one-time launch token of the local Web twice.
createRoot(document.getElementById("root")!).render(<App />);
