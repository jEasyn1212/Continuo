import { createRoot } from "react-dom/client";
import "./design/index.css";
import { App } from "./shell/App";

// No StrictMode: it would spend the one-time launch token of the local Web twice.
createRoot(document.getElementById("root")!).render(<App />);
