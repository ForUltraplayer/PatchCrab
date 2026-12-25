/**
 * @file vite.config.ts
 * @brief Vite 빌드 및 개발 서버 설정
 */
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: {
    port: 5185,
    strictPort: true,
    watch: {
      ignored: ["**/crates/**", "**/src-tauri/**"],
    },
  },
  preview: {
    port: 5185,
    strictPort: true,
  },
});
