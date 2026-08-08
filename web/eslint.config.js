import js from "@eslint/js";
import reactHooks from "eslint-plugin-react-hooks";
import reactRefresh from "eslint-plugin-react-refresh";
import globals from "globals";
import tseslint from "typescript-eslint";

export default tseslint.config(
  { ignores: ["dist", "src/types/api.ts", "src/lib/client.ts", "scripts"] },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  {
    files: ["**/*.{ts,tsx}"],
    languageOptions: {
      ecmaVersion: 2022,
      globals: globals.browser,
      parserOptions: {
        projectService: true,
        tsconfigRootDir: import.meta.dirname,
      },
    },
    plugins: {
      "react-hooks": reactHooks,
      "react-refresh": reactRefresh,
    },
    rules: {
      // React
      ...reactHooks.configs.recommended.rules,
      "react-refresh/only-export-components": [
        "warn",
        { allowConstantExport: true },
      ],

      // TypeScript — zero tolerance for type escapes
      "@typescript-eslint/no-explicit-any": "error",
      "@typescript-eslint/no-non-null-assertion": "error",
      "@typescript-eslint/no-unnecessary-type-assertion": "error",
      "@typescript-eslint/consistent-type-imports": [
        "error",
        { fixStyle: "separate-type-imports" },
      ],
      "@typescript-eslint/consistent-type-exports": "error",

      // Type-aware rules (safe subset — no false positives in our codebase)
      "@typescript-eslint/await-thenable": "error",
      "@typescript-eslint/no-floating-promises": "error",
      "@typescript-eslint/no-misused-promises": "error",

      // Allow openapi-fetch's discriminated error-union pattern — scoped to
      // the client-consuming files instead of the whole repo.
      "@typescript-eslint/no-unnecessary-condition": "error",

      // Underscore-prefixed args/vars are intentionally unused
      "@typescript-eslint/no-unused-vars": [
        "error",
        { argsIgnorePattern: "^_", varsIgnorePattern: "^_" },
      ],
    },
  },
  {
    // openapi-fetch returns `{ data?, error? }` — TypeScript can't express
    // the mutual exclusion, so no-unnecessary-condition flags the error
    // checks in the client adapter and its consumers. Scoped to those files;
    // the rule stays active everywhere else.
    files: ["src/lib/**", "src/hooks/use-*.ts"],
    rules: {
      "@typescript-eslint/no-unnecessary-condition": "off",
    },
  },
  {
    // Test files use initialData (swap insurance, ADR-047) — data is always
    // defined at runtime but TypeScript types it as TData | undefined. The
    // ?? guards are intentional padding against the API swap, not dead code.
    files: ["src/**/__tests__/**"],
    rules: {
      "@typescript-eslint/no-unnecessary-condition": "off",
      "@typescript-eslint/no-non-null-assertion": "off",
    },
  },
);
