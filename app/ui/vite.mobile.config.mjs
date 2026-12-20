import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";
import { renameSync } from "node:fs";
import { join } from "node:path";
import { env } from "node:process";

export default defineConfig({
  base: "/mobile/",
  plugins: [
    react(),
    {
      name: "mobile-entry",
      configureServer(server) {
        server.middlewares.use((req, res, next) => {
          if (req.url?.split("?")[0] === "/mobile/")
            req.url = req.url.replace("/mobile/", "/mobile/mobile.html");
          next();
        });
      },
      writeBundle({ dir }) {
        renameSync(join(dir, "mobile.html"), join(dir, "index.html"));
      },
    },
  ],
  server: {
    proxy: { "/api": env.BENZI_API_PROXY || "http://127.0.0.1:18420" },
  },
  build: {
    outDir: "dist-mobile",
    emptyOutDir: true,
    rolldownOptions: { input: "mobile.html" },
  },
});
