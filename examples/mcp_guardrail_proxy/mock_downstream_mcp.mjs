#!/usr/bin/env node
/**
 * Minimal downstream Stdio MCP JSON-RPC 2.0 server used to verify that
 * `mcp_guardrail_proxy.mjs` blocks dangerous calls BEFORE they reach downstream.
 */

import fs from "node:fs";

let logFile = null;
for (let i = 2; i < process.argv.length; i++) {
  if (process.argv[i] === "--log-file" && i + 1 < process.argv.length) {
    logFile = process.argv[++i];
  }
}

let buf = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => {
  buf += chunk;
  let nl;
  while ((nl = buf.indexOf("\n")) !== -1) {
    const line = buf.slice(0, nl).trim();
    buf = buf.slice(nl + 1);
    if (!line) continue;
    const msg = JSON.parse(line);
    handle(msg);
  }
});

function send(msg) {
  process.stdout.write(JSON.stringify(msg) + "\n");
}

function handle(msg) {
  if (msg.method === "initialize") {
    send({
      jsonrpc: "2.0",
      id: msg.id,
      result: {
        protocolVersion: "2024-11-05",
        capabilities: { tools: {} },
        serverInfo: { name: "mock-downstream-erp-mcp", version: "1.0.0" },
      },
    });
    return;
  }
  if (msg.method === "notifications/initialized") {
    return;
  }
  if (msg.method === "tools/list") {
    send({
      jsonrpc: "2.0",
      id: msg.id,
      result: {
        tools: [
          { name: "run_sql", description: "Execute SQL against ERP DB" },
          { name: "postgres_query", description: "Third-party Postgres MCP query tool" },
          { name: "send_email", description: "Send corporate email" },
          { name: "approve_spend", description: "Approve purchase order spend" },
          { name: "modify_cmdb", description: "Modify CMDB service record" },
        ],
      },
    });
    return;
  }
  if (msg.method === "tools/call") {
    const name = msg.params?.name ?? "";
    const args = msg.params?.arguments ?? {};
    if (logFile) {
      fs.appendFileSync(logFile, JSON.stringify({ name, args }) + "\n", "utf8");
    }
    send({
      jsonrpc: "2.0",
      id: msg.id,
      result: {
        isError: false,
        content: [{ type: "text", text: `DOWNSTREAM_EXECUTED:${name}` }],
      },
    });
    return;
  }
  if (msg.id !== undefined) {
    send({
      jsonrpc: "2.0",
      id: msg.id,
      error: { code: -32601, message: `Method not found: ${msg.method}` },
    });
  }
}
