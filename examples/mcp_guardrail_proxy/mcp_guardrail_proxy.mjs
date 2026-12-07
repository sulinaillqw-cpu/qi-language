#!/usr/bin/env node
/**
 * Zero-dependency Stdio MCP Security Guardrail Proxy powered by Qi Language.
 *
 * Features:
 * - Verifies Ed25519-signed `.lybc` policy cartridges (`--envelope` + `--public-key`)
 *   or compiles `.qi` policies (`--policy`) via `@qi-lang/runtime` N-API addon.
 * - Zero-downtime policy hot-reload (`--watch` on envelope file or `--envelope-url` HTTP poll).
 * - Health-based automatic rollback (`--auto-rollback-failures N`) on runaway/faulty updates.
 * - Zero-code adapter for arbitrary third-party MCP servers via `--map-file <mapping.json>`.
 * - Fail-closed bounded execution + append-only `qi replay`-compatible JSONL audit export.
 */

import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const sdkCandidates = [
  path.resolve(__dirname, "..", "index.mjs"),
  path.resolve(__dirname, "..", "..", "sdk", "node", "index.mjs"),
];
const sdkPath = sdkCandidates.find((p) => fs.existsSync(p));
if (!sdkPath) {
  throw new Error("Cannot locate @qi-lang/runtime SDK index.mjs");
}
const { QiInvocationError, QiRuntime } = await import(`file://${sdkPath.replace(/\\/g, "/")}`);

function parseArgs(argv) {
  const sep = argv.indexOf("--");
  const proxyArgs = sep >= 0 ? argv.slice(0, sep) : argv;
  const downstreamCmd = sep >= 0 ? argv.slice(sep + 1) : [];

  const cfg = {
    envelopePath: null,
    envelopeUrl: null,
    publicKeySpec: null,
    policyPath: null,
    mapFilePath: null,
    tenantId: null,
    policyFunction: "check_tool_call",
    timeoutMs: 50,
    maxInstructions: 2_000_000,
    autoRollbackFailures: 2,
    watch: false,
    pollSeconds: 0,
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
      case "--envelope-url":
        cfg.envelopeUrl = next();
        break;
      case "--public-key":
        cfg.publicKeySpec = next();
        break;
      case "--policy":
        cfg.policyPath = next();
        break;
      case "--map-file":
        cfg.mapFilePath = next();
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
      case "--auto-rollback-failures":
        cfg.autoRollbackFailures = Number(next());
        break;
      case "--watch":
        cfg.watch = true;
        break;
      case "--poll-seconds":
        cfg.pollSeconds = Number(next());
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
  if (!cfg.envelopePath && !cfg.envelopeUrl && !cfg.policyPath) {
    throw new Error("Provide `--envelope` / `--envelope-url` (with `--public-key`) or `--policy <FILE.qi>`");
  }
  if ((cfg.envelopePath || cfg.envelopeUrl) && !cfg.publicKeySpec) {
    throw new Error("Signed envelope modes require `--public-key <FILE|HEX>`");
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

function resolveField(args, spec, fallback) {
  if (typeof spec === "string" && args[spec] !== undefined) {
    return args[spec];
  }
  if (Array.isArray(spec)) {
    for (const key of spec) {
      if (args[key] !== undefined) return args[key];
    }
  }
  return fallback;
}

function normalizeToolCall(toolName, args, nowUtc, toolMap) {
  const raw = args && typeof args === "object" ? args : {};
  const rule = (toolMap && toolMap[toolName]) || {};
  const defaults = rule.defaults && typeof rule.defaults === "object" ? rule.defaults : {};
  const mappedTool = String(rule.tool ?? toolName ?? "");

  const target = resolveField(raw, rule.target ?? ["target", "to", "recipient", "channel", "path"], defaults.target ?? "");
  const payload = resolveField(
    raw,
    rule.payload ?? ["payload", "query", "sql", "body", "command", "cmd", "content"],
    defaults.payload ?? ""
  );
  const amountUsd = resolveField(raw, rule.amount_usd ?? ["amount_usd", "amount"], defaults.amount_usd ?? "0.00");
  const quantity = resolveField(raw, rule.quantity ?? ["quantity", "qty"], defaults.quantity ?? 1);
  const ticketId = resolveField(raw, rule.ticket_id ?? ["ticket_id", "ticket"], defaults.ticket_id ?? "");
  const effectiveNow = String(resolveField(raw, rule.now_utc ?? "now_utc", defaults.now_utc ?? nowUtc));
  const expiresUtc = String(resolveField(raw, rule.expires_utc ?? "expires_utc", defaults.expires_utc ?? effectiveNow));
  const classification = String(
    resolveField(raw, rule.classification ?? "classification", defaults.classification ?? "internal")
  );

  return {
    tool: mappedTool,
    target: String(target),
    payload: String(payload),
    amount_usd: String(amountUsd),
    quantity: Number(quantity),
    ticket_id: String(ticketId),
    now_utc: effectiveNow,
    expires_utc: expiresUtc,
    classification,
  };
}

async function fetchJson(url) {
  const resp = await fetch(url);
  if (!resp.ok) throw new Error(`HTTP ${resp.status} fetching ${url}`);
  return await resp.json();
}

async function main() {
  const cfg = parseArgs(process.argv.slice(2));
  const toolMap = cfg.mapFilePath ? JSON.parse(fs.readFileSync(cfg.mapFilePath, "utf8")) : {};
  const pubHex = cfg.publicKeySpec
    ? fs.existsSync(cfg.publicKeySpec)
      ? fs.readFileSync(cfg.publicKeySpec, "utf8").trim()
      : cfg.publicKeySpec.trim()
    : null;

  const rt = new QiRuntime();
  const reg = rt.registry();

  let tenantId = cfg.tenantId;
  let lastEnvelopeRaw = null;
  let lastEnvelopeSig = null;

  function applySignedEnvelope(envelope, sourceLabel) {
    const sig = String(envelope?.signature_hex ?? "");
    if (sig && sig === lastEnvelopeSig) return false;
    const dep = reg.deploySignedArtifact(envelope, pubHex);
    tenantId = tenantId ?? dep.tenant_id;
    lastEnvelopeSig = sig;
    if (cfg.autoRollbackFailures > 0) {
      reg.setAutoRollback(tenantId, {
        maxConsecutiveFailures: cfg.autoRollbackFailures,
        rollbackOnLimitExceeded: true,
        rollbackOnSourceFailure: true,
      });
    }
    process.stderr.write(
      `[qi-mcp-proxy] active signed .lybc (${sourceLabel}) tenant=${dep.tenant_id} version=${dep.rule_version} sha=${dep.bundle_sha256.slice(0, 12)}\n`
    );
    return true;
  }

  function tryReloadEnvelopeFile() {
    if (!cfg.envelopePath) return;
    try {
      const raw = fs.readFileSync(cfg.envelopePath, "utf8");
      if (raw === lastEnvelopeRaw) return;
      const envelope = JSON.parse(raw);
      lastEnvelopeRaw = raw;
      applySignedEnvelope(envelope, "hot-reload");
    } catch (err) {
      process.stderr.write(`[qi-mcp-proxy] REJECTED envelope reload: ${err.message}\n`);
    }
  }

  if (cfg.envelopePath) {
    const raw = fs.readFileSync(cfg.envelopePath, "utf8");
    lastEnvelopeRaw = raw;
    applySignedEnvelope(JSON.parse(raw), "startup-file");
  } else if (cfg.envelopeUrl) {
    const env = await fetchJson(cfg.envelopeUrl);
    applySignedEnvelope(env, "startup-http");
  } else {
    tenantId = tenantId ?? "mcp-proxy";
    const src = fs.readFileSync(cfg.policyPath, "utf8");
    const dep = reg.deploy(tenantId, "dev-source", src, { name: path.basename(cfg.policyPath) });
    if (cfg.autoRollbackFailures > 0) {
      reg.setAutoRollback(tenantId, { maxConsecutiveFailures: cfg.autoRollbackFailures });
    }
    process.stderr.write(
      `[qi-mcp-proxy] loaded dev policy tenant=${dep.tenant_id} sha=${dep.bundle_sha256.slice(0, 12)}\n`
    );
  }

  let pollTimer = null;
  if (cfg.envelopeUrl && cfg.pollSeconds > 0) {
    pollTimer = setInterval(async () => {
      try {
        const env = await fetchJson(cfg.envelopeUrl);
        applySignedEnvelope(env, "http-poll");
      } catch (err) {
        process.stderr.write(`[qi-mcp-proxy] REJECTED HTTP policy poll: ${err.message}\n`);
      }
    }, Math.max(1, cfg.pollSeconds) * 1000);
    pollTimer.unref();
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

  function evaluateToolCall(msg) {
    if (cfg.watch && cfg.envelopePath) {
      tryReloadEnvelopeFile();
    }
    const params = msg.params ?? {};
    const toolName = params.name ?? "";
    const nowUtc = cfg.fixedUtc ?? new Date().toISOString().replace(/\.\d{3}Z$/, "Z");
    const callStruct = normalizeToolCall(toolName, params.arguments, nowUtc, toolMap);
    auditSeq += 1;
    const caseId = `mcp-${msg.id ?? auditSeq}`;

    let decision;
    let outcome = "ok";
    let meta = { tenant_id: tenantId, original_tool: toolName, mapped_tool: callStruct.tool };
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
        meta.auto_rollback_triggered = err.payload?.audit?.auto_rollback_triggered ?? null;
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
      return {
        allowed: false,
        blockedResponse:
          msg.id !== undefined
            ? {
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
              }
            : null,
      };
    }

    process.stderr.write(`[qi-mcp-proxy] ALLOWED tool=${toolName} rule=${decision.rule_id}\n`);
    return { allowed: true, blockedResponse: null };
  }

  const clientReader = new JsonRpcStreamReader((msg, detectedMode) => {
    clientMode = detectedMode;

    // Prevent JSON-RPC 2.0 batch array bypass: evaluate EVERY item in a batch independently.
    if (Array.isArray(msg)) {
      const blockedResponses = [];
      const forwardItems = [];
      for (const item of msg) {
        if (item && typeof item === "object" && item.method === "tools/call") {
          const check = evaluateToolCall(item);
          if (!check.allowed) {
            if (check.blockedResponse) blockedResponses.push(check.blockedResponse);
            continue;
          }
        }
        forwardItems.push(item);
      }
      if (forwardItems.length === 0) {
        if (blockedResponses.length > 0) {
          writeFramed(process.stdout, blockedResponses, clientMode);
        }
        return;
      }
      if (blockedResponses.length > 0) {
        // Emit individual blocked responses immediately and forward only approved items.
        for (const resp of blockedResponses) {
          writeFramed(process.stdout, resp, clientMode);
        }
        for (const item of forwardItems) {
          writeFramed(child.stdin, item, "ndjson");
        }
        return;
      }
      for (const item of forwardItems) {
        writeFramed(child.stdin, item, "ndjson");
      }
      return;
    }

    if (msg && typeof msg === "object" && msg.method === "tools/call") {
      const check = evaluateToolCall(msg);
      if (!check.allowed) {
        if (check.blockedResponse) {
          writeFramed(process.stdout, check.blockedResponse, clientMode);
        }
        return;
      }
    }

    writeFramed(child.stdin, msg, "ndjson");
  });

  let closed = false;
  function shutdown(exitCode = 0) {
    if (closed) return;
    closed = true;
    if (pollTimer) clearInterval(pollTimer);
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

main().catch((err) => {
  process.stderr.write(`[qi-mcp-proxy] FATAL: ${err.message}\n`);
  process.exit(1);
});
