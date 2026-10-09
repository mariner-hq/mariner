/// <reference types="vitest/config" />
import path from "node:path";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// The dev server proxies /api to the mariner binary so the SPA is
// same-origin with the backend in production (httpOnly session cookies,
// MAR-032) and behaves identically in dev (MAR-074).
export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
    },
  },
  server: {
    proxy: {
      "/api": {
        target: "http://localhost:7797",
        changeOrigin: true,
      },
    },
  },
  build: {
    // Stable vendor chunks so a dependency bump re-downloads only that chunk;
    // the entry stays small and the big libs cache long-term. Function form:
    // object-form manualChunks can't resolve react's jsx-runtime graph and
    // leaves react in the app chunk (verified empirically).
    chunkSizeWarningLimit: 600,
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (!id.includes("node_modules")) return undefined;
          // Router/query first: their paths contain "/react/" too, so the
          // react check must not swallow them.
          if (id.includes("@tanstack/react-router")) return "router";
          if (id.includes("@tanstack/react-query")) return "query";
          // hls.js is only imported by the player's lazy chunk — its own
          // chunk caches long-term (it changes rarely) and keeps the player
          // bundle under the size warning.
          if (id.includes("hls.js")) return "hls";
          // @floating-ui/react's path also contains "/react/" — keep it out of
          // the preloaded React vendor chunk so it rides only its lazy chunk
          // (the onboarding tour callout).
          if (id.includes("@floating-ui")) return undefined;
          if (id.includes("/react/") || id.includes("react-dom") || id.includes("react/jsx")) return "react";
          return undefined;
        },
      },
    },
  },
  test: {
    environment: "jsdom",
    setupFiles: "./src/test/setup.ts",
  },
});
