import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./style.css";

// No StrictMode: it would spend the one-time launch token of the local Web twice.
createRoot(document.getElementById("root")!).render(<App />);
