import ReactDOM from "react-dom/client";
import App from "./App";
import "./styles.css";

// 屏蔽 WebView2 自带的默认右键菜单；输入框里仍保留系统原生菜单便于复制粘贴
window.addEventListener("contextmenu", (e) => {
  const el = e.target as HTMLElement | null;
  if (el?.closest("input, textarea, select, [contenteditable]")) return;
  e.preventDefault();
});

ReactDOM.createRoot(document.getElementById("root")!).render(<App />);
