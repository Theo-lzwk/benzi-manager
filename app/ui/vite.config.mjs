import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";
import packageInfo from "./package.json" with { type: "json" };

export default defineConfig({
  plugins: [react()],
  define: {
    __APP_VERSION__: JSON.stringify(packageInfo.version),
  },
  server: {
    host: "localhost",
    port: 1420,
    strictPort: true,
  },
  test: {
    environment: "happy-dom",
    setupFiles: ["./src/mocks/desktopSetup.ts"],
  },
});
