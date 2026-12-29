#!/usr/bin/env node
// Auto-generate web/src/lib/client.ts from openapi/spec.json.
// Part of `pnpm run codegen` — do not invoke directly.

import { readFileSync, writeFileSync } from "node:fs";
import { resolve, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const specPath = resolve(__dirname, "../../openapi/spec.json");
const outPath = resolve(__dirname, "../src/lib/client.ts");

const spec = JSON.parse(readFileSync(specPath, "utf-8"));

// ── 1. Extract operations, grouped by tag ───────────────────────────────────

const groups = {};
for (const [pathStr, pathObj] of Object.entries(spec.paths)) {
  for (const [method, op] of Object.entries(pathObj)) {
    if (method === "parameters") continue;
    const rawTag = op.tags?.[0] || "other";
    const tag = rawTag.replace(/-/g, "_").replace(/\s+/g, "_");
    if (!groups[tag]) groups[tag] = [];
    groups[tag].push({ path: pathStr, method: method.toUpperCase(), op });
  }
}

// ── 2. Build nested tree ────────────────────────────────────────────────────

const norm = (s) => s.replace(/-/g, "_");
const segs = (p) => p.replace(/^\/api\/v1\//, "").split("/").filter(Boolean);
/** Wrap a key in quotes if it's not a valid bare JS identifier. */
const qkey = (k) => /^[a-zA-Z_$][a-zA-Z0-9_$]*$/.test(k) ? k : `"${k}"`;

function setLeaf(node, method, info) {
  if (!node.__methods__) node.__methods__ = {};
  node.__methods__[method] = info;
}

function insert(node, parts, method, info, tag) {
  let p = [...parts];
  if (p.length > 0 && norm(p[0]) === tag) p = p.slice(1);

  if (p.length === 0) {
    if (!node.list) node.list = {};
    setLeaf(node.list, method, info);
    return;
  }

  const head = p[0];
  const rest = p.slice(1);
  const isParam = head.startsWith("{") && head.endsWith("}");

  if (isParam) {
    if (rest.length === 0) {
      const action = method === "GET" ? "getById" :
        method === "PUT" ? "update" :
        method === "DELETE" ? "deleteById" : method.toLowerCase();
      if (!node[action]) node[action] = {};
      setLeaf(node[action], method, info);
    } else {
      const nextKey = norm(rest[0].replace(/[{}]/g, ""));
      const remaining = rest.slice(1);
      if (!node[nextKey]) node[nextKey] = {};
      if (remaining.length === 0) {
        setLeaf(node[nextKey], method, info);
      } else {
        insert(node[nextKey], remaining, method, info, tag);
      }
    }
    return;
  }

  const key = norm(head);
  if (!node[key]) node[key] = {};
  if (rest.length === 0) {
    setLeaf(node[key], method, info);
  } else {
    insert(node[key], rest, method, info, tag);
  }
}

const trees = {};
for (const [tag, ops] of Object.entries(groups)) {
  const root = {};
  for (const { path, method, op } of ops) {
    insert(root, segs(path), method, { fullPath: path, op }, tag);
  }
  trees[tag] = root;
}

// ── 3. Generate TypeScript ──────────────────────────────────────────────────

const methodFn = (m) => m.toLowerCase();
const hasBody = (op) => !!op.requestBody?.content?.["application/json"];
const bodyRef = (op) => {
  const ref = op.requestBody?.content?.["application/json"]?.schema?.$ref;
  return ref ? ref.replace("#/components/schemas/", "") : null;
};
const pathVars = (p) => (p.match(/\{(\w+)\}/g) || []);
const hasQuery = (op) => (op.parameters || []).some(p => p.in === "query");
const requiresHeaders = (op) => (op.parameters || []).some(p => p.in === "header" && p.required);
/** Reference into the generated `paths` type for an operation's query params,
 *  so query params stay fully typed instead of `never`. */
const queryRef = (fullPath, method) =>
  `paths["${fullPath}"]["${method.toLowerCase()}"]["parameters"]["query"]`;

function buildParams(vars, op, fullPath, method) {
  const p = [];
  for (const v of vars) p.push(`${v.replace(/[{}]/g, "")}: string`);
  const bt = bodyRef(op);
  if (hasBody(op)) p.push(bt ? `body: components["schemas"]["${bt}"]` : "body: never");
  if (hasQuery(op)) p.push(`query: ${queryRef(fullPath, method)}`);
  if (requiresHeaders(op)) {
    p.push(`header: paths["${fullPath}"]["${method.toLowerCase()}"]["parameters"]["header"]`);
  }
  // parseAs lets text/media endpoints (VTT, m3u8) go through the same typed
  // client instead of raw fetch (ADR-044) — the default is JSON.
  p.push("init?: Omit<RequestInit, \"body\"> & { parseAs?: \"json\" | \"text\" | \"blob\" | \"arrayBuffer\" | \"stream\" }");
  return p.length > 0 ? `(${p.join(", ")})` : "()";
}

function buildOpts(vars, op, fullPath, method) {
  const p = vars.map(v => v.replace(/[{}]/g, "")).join(", ");
  const parts = [];
  const params = [];
  if (vars.length > 0) params.push(`path: { ${p} }`);
  if (hasQuery(op)) params.push("query");
  if (requiresHeaders(op)) params.push("header");
  if (params.length) parts.push(`params: { ${params.join(", ")} }`);
  if (hasBody(op)) parts.push("body");
  return `{ ${[...parts, "...init"].join(", ")} }`;
}

function genMethods(methods, indent) {
  const lines = [];
  for (const [m, { fullPath, op }] of Object.entries(methods)) {
    const fn = methodFn(m);
    const vars = pathVars(fullPath);
    const pi = "  ".repeat(indent);
    lines.push(`${pi}${fn}: ${buildParams(vars, op, fullPath, m)} =>`);
    lines.push(`${pi}  api.${m}("${fullPath}", ${buildOpts(vars, op, fullPath, m)}),`);
  }
  return lines;
}

function genNode(node, indent) {
  const lines = [];
  const keys = Object.keys(node).filter(k => k !== "__methods__").sort();
  const pi = "  ".repeat(indent);

  for (const key of keys) {
    const child = node[key];
    const methods = child.__methods__ || {};
    const subKeys = Object.keys(child).filter(k => k !== "__methods__");
    const safeKey = qkey(key); // quote if needed (e.g. "sprite.jpg")

    if (subKeys.length === 0) {
      lines.push(`${pi}${safeKey}: {`);
      lines.push(...genMethods(methods, indent + 1));
      lines.push(`${pi}},`);
    } else {
      lines.push(`${pi}${safeKey}: {`);
      if (Object.keys(methods).length > 0) {
        lines.push(...genMethods(methods, indent + 1));
      }
      for (const sk of subKeys.sort()) {
        lines.push(...genNode({ [sk]: child[sk] }, indent + 1));
      }
      lines.push(`${pi}},`);
    }
  }
  return lines;
}

// ── 4. Write file ───────────────────────────────────────────────────────────

let output = `// Auto-generated by \`pnpm run codegen\` from openapi/spec.json.
// Do not edit by hand — run the codegen script instead.
import { api } from "./api";
import type { components, paths } from "@/types/api";

export const client = {\n`;

const sortedTags = Object.keys(trees).sort();
sortedTags.forEach((tag, i) => {
  output += `  ${tag}: {\n`;
  output += genNode(trees[tag], 2).join("\n");
  output += `\n  }${i < sortedTags.length - 1 ? "," : ""}\n`;
});

output += "};\n";

writeFileSync(outPath, output);
console.log(`Generated ${outPath} (${sortedTags.length} tag groups)`);
