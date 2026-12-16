import { defineConfig } from "vite";

// Tauri 개발 서버 설정: 고정 포트, src-tauri 변경은 감시하지 않는다
export default defineConfig({
  root: "ui",
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**", "**/target/**"] },
  },
  build: {
    outDir: "../dist",
    emptyOutDir: true,
    target: "es2022",
  },
});
