import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "..", "..");
const qiBin = path.join(repoRoot, "target", "release", process.platform === "win32" ? "qi.exe" : "qi");
const policyV1 = path.join(repoRoot, "examples", "python_ai_agent_guardrail", "policy_v1.qi");
const packPolicy = path.join(repoRoot, "policies", "ai_agent_security_pack.qi");
const gatewayScript = path.join(__dirname, "mcp_http_gateway.mjs");

function runSyncOrFail(cmd, args) {
  const res = spawnSync(cmd, args, { encoding: "utf8" });
  if (res.status !== 0) {
    throw new Error(`Command failed (${res.status}): ${cmd} ${args.join(" ")}\n${res.stderr}`);
  }
  return res;
}

const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "qi-mcp-http-"));
let downstreamServer = null;
let gatewayProc = null;

try {
  // 1. Mock downstream Streamable HTTP / SSE MCP server
  const executedTools = [];
  downstreamServer = http.createServer((req, res) => {
    const chunks = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => {
      const msg = JSON.parse(Buffer.concat(chunks).toString("utf8"));
      if (msg.method === "tools/call") {
        executedTools.push(msg.params.name);
      }
      const rpc = {
        jsonrpc: "2.0",
        id: msg.id,
        result: {
          isError: false,
          content: [{ type: "text", text: `HTTP_DOWNSTREAM_OK:${msg.params?.name ?? msg.method}` }],
        },
      };
      if (String(req.headers.accept || "").includes("text/event-stream")) {
        res.writeHead(200, { "Content-Type": "text/event-stream; charset=utf-8" });
        res.end(`event: message\ndata: ${JSON.stringify(rpc)}\n\n`);
      } else {
        res.writeHead(200, { "Content-Type": "application/json; charset=utf-8" });
        res.end(JSON.stringify(rpc));
      }
    });
  });
  await new Promise((resolve) => downstreamServer.listen(0, "127.0.0.1", resolve));
  const downAddr = downstreamServer.address();
  const downUrl = `http://127.0.0.1:${downAddr.port}/mcp`;

  // 2. Sign active (policy_v1) and shadow (official ai_agent_security_pack) envelopes
  const privKey = path.join(tmpDir, "priv.hex");
  const pubKey = path.join(tmpDir, "pub.hex");
  const envV1 = path.join(tmpDir, "v1.envelope.json");
  const envPack = path.join(tmpDir, "pack.envelope.json");
  runSyncOrFail(qiBin, ["cartridge", "keygen", "--private", privKey, "--public", pubKey]);
  runSyncOrFail(qiBin, [
    "cartridge", "sign", "--source", policyV1, "--tenant", "http-mcp", "--version", "v1", "--sign-key", privKey, "--out", envV1,
  ]);
  runSyncOrFail(qiBin, [
    "cartridge", "sign", "--source", packPolicy, "--tenant", "http-mcp", "--version", "ai-pack-v1.0", "--sign-key", privKey, "--out", envPack,
  ]);

  // 3. Start Streamable HTTP/SSE MCP Guardrail Gateway with Shadow Dual-Run enabled
  gatewayProc = spawn(
    process.execPath,
    [
      gatewayScript,
      "--bind", "127.0.0.1:0",
      "--downstream", downUrl,
      "--envelope", envV1,
      "--shadow-envelope", envPack,
      "--public-key", pubKey,
      "--admin-token", "secret-ops-token",
      "--fixed-utc", "2026-12-07T02:30:00Z",
    ],
    { stdio: ["ignore", "pipe", "pipe"] }
  );

  const gwUrl = await new Promise((resolve, reject) => {
    let buf = "";
    const timer = setTimeout(() => reject(new Error("Timeout waiting for HTTP MCP gateway")), 10000);
    gatewayProc.stdout.setEncoding("utf8");
    gatewayProc.stdout.on("data", (chunk) => {
      buf += chunk;
      const m = /QI_MCP_HTTP_LISTENING\s+(http:\/\/\S+)/.exec(buf);
      if (m) {
        clearTimeout(timer);
        resolve(m[1]);
      }
    });
    gatewayProc.stderr.on("data", (d) => process.stderr.write(d));
    gatewayProc.on("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`Gateway exited prematurely with code ${code}`));
    });
  });

  // 4. Test JSON-RPC over HTTP: SELECT * is allowed by v1, flagged as diff by shadow ai-pack-v1.0!
  const r1 = await fetch(`${gwUrl}/mcp`, {
    method: "POST",
    headers: { "Content-Type": "application/json", Accept: "application/json" },
    body: JSON.stringify({
      jsonrpc: "2.0",
      id: 1,
      method: "tools/call",
      params: { name: "run_sql", arguments: { query: "SELECT * FROM invoices LIMIT 5" } },
    }),
  }).then((r) => r.json());
  assert.equal(r1.result.isError, false);
  assert.equal(r1.result.content[0].text, "HTTP_DOWNSTREAM_OK:run_sql");

  // 5. Verify admin auth blocks unauthenticated requests (401) and allows Bearer token
  const unauthStatus = await fetch(`${gwUrl}/shadow-diffs`).then((r) => r.status);
  assert.equal(unauthStatus, 401);
  const authHeaders = { Authorization: "Bearer secret-ops-token" };
  const diffsResp = await fetch(`${gwUrl}/shadow-diffs`, { headers: authHeaders }).then((r) => r.json());
  assert.equal(diffsResp.shadow_diffs.length, 1);
  assert.equal(diffsResp.shadow_diffs[0].matched, false);
  assert.ok(diffsResp.shadow_diffs[0].diff_fields.includes("allow"));

  // 6. Promote shadow ai-pack-v1.0 -> active (requires Bearer token)
  const unauthPromote = await fetch(`${gwUrl}/admin/promote`, { method: "POST" }).then((r) => r.status);
  assert.equal(unauthPromote, 401);
  const promResp = await fetch(`${gwUrl}/admin/promote`, { method: "POST", headers: authHeaders }).then((r) => r.json());
  assert.equal(promResp.ok, true);
  assert.equal(promResp.deployment.rule_version, "ai-pack-v1.0");

  // 6b. Verify JSON-RPC 2.0 batch array CANNOT bypass guardrail!
  const batchResp = await fetch(`${gwUrl}/mcp`, {
    method: "POST",
    headers: { "Content-Type": "application/json", Accept: "application/json" },
    body: JSON.stringify([
      {
        jsonrpc: "2.0",
        id: 201,
        method: "tools/call",
        params: { name: "run_sql", arguments: { query: "DROP TABLE invoices" } },
      },
      {
        jsonrpc: "2.0",
        id: 202,
        method: "tools/call",
        params: { name: "http_fetch", arguments: { url: "https://safe.com@127.0.0.1/admin" } },
      },
    ]),
  }).then((r) => r.json());
  assert.equal(Array.isArray(batchResp), true);
  assert.equal(batchResp.length, 2);
  assert.equal(batchResp[0].result.isError, true);
  assert.ok(batchResp[0].result.content[0].text.includes("rule=SQL-001"));
  assert.equal(batchResp[1].result.isError, true);
  assert.ok(batchResp[1].result.content[0].text.includes("rule=SSRF-"));

  // Blocked SSRF over SSE stream!
  const sseBlockedText = await fetch(`${gwUrl}/mcp`, {
    method: "POST",
    headers: { "Content-Type": "application/json", Accept: "text/event-stream" },
    body: JSON.stringify({
      jsonrpc: "2.0",
      id: 2,
      method: "tools/call",
      params: { name: "http_fetch", arguments: { url: "https://169.254.169.254/latest/meta-data/" } },
    }),
  }).then((r) => {
    assert.ok((r.headers.get("content-type") || "").includes("text/event-stream"));
    return r.text();
  });
  assert.ok(sseBlockedText.includes("rule=SSRF-002"), sseBlockedText);

  // Allowed public HTTPS over SSE stream reaches downstream!
  const sseAllowedText = await fetch(`${gwUrl}/mcp`, {
    method: "POST",
    headers: { "Content-Type": "application/json", Accept: "text/event-stream" },
    body: JSON.stringify({
      jsonrpc: "2.0",
      id: 3,
      method: "tools/call",
      params: { name: "http_fetch", arguments: { url: "https://api.github.com/repos/sulinaillqw-cpu/qi-language" } },
    }),
  }).then((r) => {
    assert.ok((r.headers.get("content-type") || "").includes("text/event-stream"));
    return r.text();
  });
  assert.ok(sseAllowedText.includes("HTTP_DOWNSTREAM_OK:http_fetch"), sseAllowedText);

  // Verify Prometheus metrics and that SSRF call NEVER hit downstream
  const metrics = await fetch(`${gwUrl}/metrics`).then((r) => r.text());
  assert.ok(metrics.includes('qi_shadow_diff_total{tenant="http-mcp"} 1'));
  assert.deepEqual(executedTools, ["run_sql", "http_fetch"]);

  console.log("MCP_HTTP_SSE_GATEWAY_OK");
} finally {
  if (gatewayProc && !gatewayProc.killed) gatewayProc.kill();
  if (downstreamServer) downstreamServer.close();
  try {
    fs.rmSync(tmpDir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  } catch {}
}
