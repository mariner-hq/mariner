/// <reference types="vitest/config" />
import path from "node:path";
import { readFileSync } from "node:fs";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";
import { parseChangelog } from "./src/lib/changelog";

const changelogPath = path.resolve(__dirname, "../CHANGELOG.md");
const historyModule = "virtual:release-history";

// The dev server proxies /api to the mariner binary so the SPA is
// same-origin with the backend in production (httpOnly session cookies,
// MAR-032) and behaves identically in dev (MAR-074).
export default defineConfig({
  plugins: [
    react(),
    tailwindcss(),
    {
      name: "mariner-release-history",
      resolveId(id) {
        if (id === historyModule) return `\0${historyModule}`;
      },
      load(id) {
        if (id !== `\0${historyModule}`) return;
        this.addWatchFile(changelogPath);
        // Only versioned entries ship to the browser, never draft notes.
        const releases = parseChangelog(readFileSync(changelogPath, "utf8"));
        return `export default ${JSON.stringify(releases)};`;
      },
    },
  ],
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
      "@theme-contract": path.resolve(__dirname, "../themes/contract.json"),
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
          if (id.includes("/react/") || id.includes("react-dom") || id.includes("react/jsx")) return "react";
          return undefined;
        },
      },
    },
  },
  test: {
    environment: "jsdom",
    setupFiles: "./src/test/setup.ts",
    // The local verifier runs web tests alongside the Rust build/test chain;
    // a 5 s default is too tight when the CPU is saturated. CI runs this job
    // alone, so the ceiling only affects genuinely hung tests.
    testTimeout: 15_000,
    coverage: {
      provider: "v8",
      reporter: ["text-summary"],
      reportsDirectory: "./coverage",
      include: ["src/**/*.{ts,tsx}"],
      exclude: [
        "src/**/__tests__/**",
        "src/test/**",
        "src/types/api.ts",
        "src/lib/client.ts",
        "src/vite-env.d.ts",
      ],
      // Baseline from the 2026-12-13 Vitest 4 run with AST-aware v8 remapping:
      // lines 83.96, branches 75.09, functions 76.25, statements 81.38. Set a
      // ratchet floor, not the current number, so ordinary churn does not
      // produce a false failure.
      thresholds: {
        lines: 82,
        statements: 80,
        branches: 73,
        functions: 75,
      },
    },
  },
});
