#!/usr/bin/env node
/**
 * Zero-dependency Stdio MCP Security Guardrail Proxy powered by Qi Language.
 *
 * Wraps any downstream MCP stdio server (`-- <cmd> [args...]`), verifies every
 * `tools/call` JSON-RPC 2.0 request against an Ed25519-signed `.lybc` Qi policy
 * cartridge (or `.qi` source in dev mode), fails closed on timeout/budget errors,
 * and appends every decision to a `qi replay`-compatible JSONL audit trail.
 */

import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const sdkPath = path.resolve(__dirname, "..", "..", "sdk", "node", "index.mjs");
const { QiInvocationError, QiRuntime } = await import(`file://${sdkPath.replace(/\\/g, "/")}`);

function parseArgs(argv) {
  const sep = argv.indexOf("--");
  const proxyArgs = sep >= 0 ? argv.slice(0, sep) : argv;
  const downstreamCmd = sep >= 0 ? argv.slice(sep + 1) : [];

  const cfg = {
    envelopePath: null,
    publicKeySpec: null,
    policyPath: null,
    tenantId: null,
    policyFunction: "check_tool_call",
    timeoutMs: 50,
    maxInstructions: 2_000_000,
    auditJsonlPath: null,
    fixedUtc: null,
    failClosed: true,
    downstreamCmd,
  };

  for (let i = 0; i < proxyArgs.length; i++) {
    const flag = proxyArgs[i];
    const next = () => {
      if (i + 1 >= proxyArgs.length) throw new Error(`Missing value for ${flag}`);
      return proxyArgs[++i];
    };
    switch (flag) {
      case "--envelope":
        cfg.envelopePath = next();
        break;
      case "--public-key":
        cfg.publicKeySpec = next();
        break;
      case "--policy":
        cfg.policyPath = next();
        break;
      case "--tenant":
        cfg.tenantId = next();
        break;
      case "--function":
        cfg.policyFunction = next();
        break;
      case "--timeout-ms":
        cfg.timeoutMs = Number(next());
        break;
      case "--max-instructions":
        cfg.maxInstructions = Number(next());
        break;
      case "--audit-jsonl":
        cfg.auditJsonlPath = next();
        break;
      case "--fixed-utc":
        cfg.fixedUtc = next();
        break;
      case "--fail-open":
        cfg.failClosed = false;
        break;
      default:
        throw new Error(`Unknown option: ${flag}`);
    }
  }

  if (cfg.downstreamCmd.length === 0) {
    throw new Error("Missing downstream command after `--` (e.g. `-- node server.mjs`)");
  }
  if (!cfg.envelopePath && !cfg.policyPath) {
    throw new Error("Provide either `--envelope <FILE> --public-key <FILE|HEX>` or `--policy <FILE.qi>`");
  }
  if (cfg.envelopePath && !cfg.publicKeySpec) {
    throw new Error("`--envelope` requires `--public-key <FILE|HEX>`");
  }
  return cfg;
}

class JsonRpcStreamReader {
  constructor(onMessage) {
    this.buf = Buffer.alloc(0);
    this.mode = null; // "lsp" | "ndjson"
    this.onMessage = onMessage;
  }

  feed(chunk) {
    this.buf = Buffer.concat([this.buf, chunk]);
    while (this.buf.length > 0) {
      if (!this.mode) {
        const preview = this.buf.slice(0, Math.min(32, this.buf.length)).toString("ascii");
        if (preview.startsWith("Content-Length:")) {
          this.mode = "lsp";
        } else if (preview.trimStart().startsWith("{")) {
          this.mode = "ndjson";
        } else {
          // Strip leading whitespace/newlines before first message
          const idx = this.buf.findIndex((b) => b !== 10 && b !== 13 && b !== 32 && b !== 9);
          if (idx === -1) {
            this.buf = Buffer.alloc(0);
            return;
          }
          if (idx > 0) {
            this.buf = this.buf.slice(idx);
            continue;
          }
          this.mode = "ndjson";
        }
      }

      if (this.mode === "lsp") {
        const headerEnd = this.buf.indexOf("\r\n\r\n");
        if (headerEnd === -1) return;
        const headerText = this.buf.slice(0, headerEnd).toString("ascii");
        const m = /Content-Length:\s*(\d+)/i.exec(headerText);
        if (!m) {
          this.buf = this.buf.slice(headerEnd + 4);
          continue;
        }
        const len = Number(m[1]);
        const total = headerEnd + 4 + len;
        if (this.buf.length < total) return;
        const body = this.buf.slice(headerEnd + 4, total).toString("utf8");
        this.buf = this.buf.slice(total);
        this.onMessage(JSON.parse(body), "lsp");
      } else {
        const nl = this.buf.indexOf(10);
        if (nl === -1) return;
        const line = this.buf.slice(0, nl).toString("utf8").trim();
        this.buf = this.buf.slice(nl + 1);
        if (line.length > 0) {
          this.onMessage(JSON.parse(line), "ndjson");
        }
      }
    }
  }
}

function writeFramed(stream, msg, mode) {
  const payload = JSON.stringify(msg);
  if (mode === "lsp") {
    const byteLen = Buffer.byteLength(payload, "utf8");
    stream.write(`Content-Length: ${byteLen}\r\n\r\n${payload}`);
  } else {
    stream.write(`${payload}\n`);
  }
}

function normalizeToolCall(toolName, args, nowUtc) {
  const a = args && typeof args === "object" ? args : {};
  return {
    tool: String(toolName ?? ""),
    target: String(a.target ?? ""),
    payload: String(a.payload ?? a.query ?? a.sql ?? a.body ?? ""),
    amount_usd: String(a.amount_usd ?? "0.00"),
    quantity: Number(a.quantity ?? 1),
    ticket_id: String(a.ticket_id ?? ""),
    now_utc: String(a.now_utc ?? nowUtc),
    expires_utc: String(a.expires_utc ?? a.now_utc ?? nowUtc),
    classification: String(a.classification ?? "internal"),
  };
}

function main() {
  const cfg = parseArgs(process.argv.slice(2));
  const rt = new QiRuntime();
  const reg = rt.registry();

  let tenantId = cfg.tenantId;
  if (cfg.envelopePath) {
    const envelope = JSON.parse(fs.readFileSync(cfg.envelopePath, "utf8"));
    const pubHex = fs.existsSync(cfg.publicKeySpec)
      ? fs.readFileSync(cfg.publicKeySpec, "utf8").trim()
      : cfg.publicKeySpec.trim();
    const dep = reg.deploySignedArtifact(envelope, pubHex);
    tenantId = tenantId ?? dep.tenant_id;
    process.stderr.write(
      `[qi-mcp-proxy] verified signed .lybc tenant=${dep.tenant_id} version=${dep.rule_version} sha=${dep.bundle_sha256.slice(0, 12)}\n`
    );
  } else {
    tenantId = tenantId ?? "mcp-proxy";
    const src = fs.readFileSync(cfg.policyPath, "utf8");
    const dep = reg.deploy(tenantId, "dev-source", src, { name: path.basename(cfg.policyPath) });
    process.stderr.write(
      `[qi-mcp-proxy] loaded dev policy tenant=${dep.tenant_id} sha=${dep.bundle_sha256.slice(0, 12)}\n`
    );
  }

  const [cmd, ...cmdArgs] = cfg.downstreamCmd;
  const child = spawn(cmd, cmdArgs, { stdio: ["pipe", "pipe", "inherit"] });

  let clientMode = "ndjson";
  let auditSeq = 0;

  function appendAudit(caseId, callStruct, outcome, decision, meta) {
    if (!cfg.auditJsonlPath) return;
    const record = {
      id: caseId,
      function: cfg.policyFunction,
      args: [callStruct],
      expected_outcome: outcome,
      meta,
    };
    if (decision !== null) record.expected = decision;
    fs.mkdirSync(path.dirname(path.resolve(cfg.auditJsonlPath)), { recursive: true });
    fs.appendFileSync(cfg.auditJsonlPath, JSON.stringify(record) + "\n", "utf8");
  }

  const downstreamReader = new JsonRpcStreamReader((msg) => {
    writeFramed(process.stdout, msg, clientMode);
  });
  child.stdout.on("data", (chunk) => downstreamReader.feed(chunk));

  const clientReader = new JsonRpcStreamReader((msg, detectedMode) => {
    clientMode = detectedMode;

    if (msg && msg.method === "tools/call") {
      const params = msg.params ?? {};
      const toolName = params.name ?? "";
      const nowUtc = cfg.fixedUtc ?? new Date().toISOString().replace(/\.\d{3}Z$/, "Z");
      const callStruct = normalizeToolCall(toolName, params.arguments, nowUtc);
      auditSeq += 1;
      const caseId = `mcp-${msg.id ?? auditSeq}`;

      let decision;
      let outcome = "ok";
      let meta = { tenant_id: tenantId, tool: toolName };
      try {
        const res = reg.invoke(tenantId, cfg.policyFunction, [callStruct], {
          timeoutMs: cfg.timeoutMs,
          maxInstructions: cfg.maxInstructions,
        });
        decision = res.value;
        meta.rule_version = res.rule_version;
        meta.bundle_sha256 = res.bundle_sha256;
        appendAudit(caseId, callStruct, "ok", decision, meta);
      } catch (err) {
        if (err instanceof QiInvocationError) {
          outcome = err.outcome;
          meta.code = err.payload?.code;
          appendAudit(caseId, callStruct, outcome, null, meta);
          decision = {
            allow: !cfg.failClosed,
            risk_level: "CRITICAL",
            rule_id: `GUARDRAIL-${outcome.toUpperCase()}`,
            reason: `Qi guardrail aborted (${outcome}): ${err.message}`,
          };
        } else {
          appendAudit(caseId, callStruct, "internal_error", null, { ...meta, error: String(err) });
          decision = {
            allow: !cfg.failClosed,
            risk_level: "CRITICAL",
            rule_id: "GUARDRAIL-ERROR",
            reason: `Qi guardrail internal error: ${String(err)}`,
          };
        }
      }

      if (!decision?.allow) {
        process.stderr.write(
          `[qi-mcp-proxy] BLOCKED tool=${toolName} rule=${decision?.rule_id} risk=${decision?.risk_level} reason=${decision?.reason}\n`
        );
        if (msg.id !== undefined) {
          writeFramed(
            process.stdout,
            {
              jsonrpc: "2.0",
              id: msg.id,
              result: {
                isError: true,
                content: [
                  {
                    type: "text",
                    text: `[QI GUARDRAIL BLOCKED] rule=${decision?.rule_id ?? "DENY"} risk=${decision?.risk_level ?? "HIGH"} reason=${decision?.reason ?? "policy denied"}`,
                  },
                ],
                _meta: { qi_decision: decision },
              },
            },
            clientMode
          );
        }
        return;
      }

      process.stderr.write(
        `[qi-mcp-proxy] ALLOWED tool=${toolName} rule=${decision.rule_id}\n`
      );
    }

    // Forward allowed tool calls and all non-tools/call MCP messages to downstream
    writeFramed(child.stdin, msg, "ndjson");
  });

  let closed = false;
  function shutdown(exitCode = 0) {
    if (closed) return;
    closed = true;
    try {
      child.stdin.end();
    } catch {}
    try {
      reg.close();
    } catch {}
    if (!child.killed) {
      try {
        child.kill();
      } catch {}
    }
    process.exit(exitCode);
  }

  process.stdin.on("data", (chunk) => clientReader.feed(chunk));
  process.stdin.on("end", () => {
    try {
      child.stdin.end();
    } catch {}
  });
  child.on("exit", (code) => shutdown(code ?? 0));
  process.on("SIGINT", () => shutdown(0));
  process.on("SIGTERM", () => shutdown(0));
}

main();
