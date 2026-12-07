#!/usr/bin/env node
/**
 * Zero-dependency Streamable HTTP / SSE MCP Security Guardrail Gateway powered by Qi Language.
 *
 * Features:
 * - Intercepts MCP JSON-RPC `POST /mcp` (`tools/call`) before forwarding to remote HTTP/SSE MCP servers.
 * - Preserves both `application/json` and `text/event-stream` (SSE) downstream responses.
 * - Verifies Ed25519-signed `.lybc` cartridges (`--envelope`, optional `--shadow-envelope` for zero-impact dual-run).
 * - Exposes `/healthz`, `/metrics` (Qi Prometheus exposition), `/shadow-diffs`, and `POST /admin/promote`.
 */

import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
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
  const cfg = {
    bind: "127.0.0.1:8790",
    downstreamUrl: null,
    envelopePath: null,
    shadowEnvelopePath: null,
    publicKeySpec: null,
    tenantId: null,
    policyFunction: "check_tool_call",
    timeoutMs: 250,
    maxInstructions: 500_000,
    shadowSamplePercent: 100,
    fixedUtc: null,
    failClosed: true,
    adminToken: process.env.QI_ADMIN_TOKEN || null,
    auditJsonl: null,
    auditWebhook: null,
  };
  for (let i = 0; i < argv.length; i++) {
    const flag = argv[i];
    const next = () => {
      if (i + 1 >= argv.length) throw new Error(`Missing value for ${flag}`);
      return argv[++i];
    };
    switch (flag) {
      case "--bind":
        cfg.bind = next();
        break;
      case "--downstream":
        cfg.downstreamUrl = next();
        break;
      case "--envelope":
        cfg.envelopePath = next();
        break;
      case "--shadow-envelope":
        cfg.shadowEnvelopePath = next();
        break;
      case "--public-key":
        cfg.publicKeySpec = next();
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
      case "--shadow-sample-percent":
        cfg.shadowSamplePercent = Number(next());
        break;
      case "--fixed-utc":
        cfg.fixedUtc = next();
        break;
      case "--admin-token":
        cfg.adminToken = next();
        break;
      case "--audit-jsonl":
        cfg.auditJsonl = next();
        break;
      case "--audit-webhook":
        cfg.auditWebhook = next();
        break;
      case "--fail-open":
        cfg.failClosed = false;
        break;
      default:
        throw new Error(`Unknown option: ${flag}`);
    }
  }
  if (!cfg.downstreamUrl) throw new Error("Requires `--downstream <http://.../mcp>`");
  if (!cfg.envelopePath || !cfg.publicKeySpec) {
    throw new Error("Requires `--envelope <FILE>` and `--public-key <FILE|HEX>`");
  }
  const bindHost = (cfg.bind.split(":")[0] || "127.0.0.1").trim();
  const isLoopback = bindHost === "127.0.0.1" || bindHost === "localhost" || bindHost === "::1";
  if (!isLoopback && !cfg.adminToken) {
    throw new Error("Non-loopback `--bind` requires `--admin-token <SECRET>` (or QI_ADMIN_TOKEN)");
  }
  return cfg;
}

function isAuthorizedAdmin(req, expectedToken) {
  if (!expectedToken) return true;
  const auth = String(req.headers.authorization || "");
  if (!auth.startsWith("Bearer ")) return false;
  const provided = Buffer.from(auth.slice(7), "utf8");
  const expected = Buffer.from(expectedToken, "utf8");
  if (provided.length !== expected.length) return false;
  return crypto.timingSafeEqual(provided, expected);
}

function emitAudit(cfg, event, details) {
  if (!cfg.auditJsonl && !cfg.auditWebhook) return;
  const line = JSON.stringify({
    schema: 1,
    ts_unix_ms: Date.now(),
    service: "qi-mcp-http-gateway",
    event,
    details,
  });
  if (cfg.auditJsonl) {
    try {
      fs.mkdirSync(path.dirname(path.resolve(cfg.auditJsonl)), { recursive: true });
      fs.appendFileSync(cfg.auditJsonl, `${line}\n`, "utf8");
    } catch {}
  }
  if (cfg.auditWebhook) {
    fetch(cfg.auditWebhook, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: line,
      signal: AbortSignal.timeout(3000),
    }).catch(() => {});
  }
}

function normalizeToolCall(toolName, args, nowUtc) {
  const raw = args && typeof args === "object" ? args : {};
  const pick = (keys, fallback) => {
    for (const k of keys) {
      if (raw[k] !== undefined) return raw[k];
    }
    return fallback;
  };
  const effNow = String(pick(["now_utc"], nowUtc));
  return {
    tool: String(toolName ?? ""),
    target: String(pick(["target", "url", "to", "recipient", "path"], "")),
    payload: String(pick(["payload", "query", "sql", "body", "command", "cmd", "content"], "")),
    amount_usd: String(pick(["amount_usd", "amount"], "0.00")),
    quantity: Number(pick(["quantity", "qty"], 1)),
    ticket_id: String(pick(["ticket_id", "ticket"], "")),
    now_utc: effNow,
    expires_utc: String(pick(["expires_utc"], effNow)),
    classification: String(pick(["classification"], "internal")),
  };
}

function readBody(req, maxBytes = 4 * 1024 * 1024) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let total = 0;
    req.on("data", (chunk) => {
      total += chunk.length;
      if (total > maxBytes) {
        reject(new Error("Request body exceeds 4 MiB limit"));
        req.destroy();
        return;
      }
      chunks.push(chunk);
    });
    req.on("end", () => resolve(Buffer.concat(chunks)));
    req.on("error", reject);
  });
}

function sendJson(res, status, obj) {
  const payload = JSON.stringify(obj);
  res.writeHead(status, {
    "Content-Type": "application/json; charset=utf-8",
    "Content-Length": Buffer.byteLength(payload),
    "Cache-Control": "no-store",
  });
  res.end(payload);
}

async function main() {
  const cfg = parseArgs(process.argv.slice(2));
  const pubHex = fs.existsSync(cfg.publicKeySpec)
    ? fs.readFileSync(cfg.publicKeySpec, "utf8").trim()
    : cfg.publicKeySpec.trim();

  const rt = new QiRuntime();
  const reg = rt.registry();
  const activeEnv = JSON.parse(fs.readFileSync(cfg.envelopePath, "utf8"));
  const activeDep = reg.deploySignedArtifact(activeEnv, pubHex);
  const tenantId = cfg.tenantId ?? activeDep.tenant_id;

  if (cfg.shadowEnvelopePath) {
    const shadowEnv = JSON.parse(fs.readFileSync(cfg.shadowEnvelopePath, "utf8"));
    reg.deployShadowSignedArtifact(shadowEnv, pubHex);
    reg.setShadowConfig(tenantId, {
      samplePercent: cfg.shadowSamplePercent,
      maxInstructions: cfg.maxInstructions,
      timeoutMs: cfg.timeoutMs,
    });
  }

  const server = http.createServer(async (req, res) => {
    try {
      const url = new URL(req.url || "/", "http://localhost");
      if (req.method === "GET" && url.pathname === "/healthz") {
        sendJson(res, 200, { ok: true, service: "qi-mcp-http-gateway", tenant_id: tenantId });
        return;
      }
      if (req.method === "GET" && url.pathname === "/metrics") {
        const prom = reg.prometheusMetrics();
        res.writeHead(200, { "Content-Type": "text/plain; version=0.0.4; charset=utf-8" });
        res.end(prom);
        return;
      }
      if (req.method === "GET" && url.pathname === "/shadow-diffs") {
        if (!isAuthorizedAdmin(req, cfg.adminToken)) {
          sendJson(res, 401, { ok: false, error: "unauthorized: Bearer admin token required" });
          return;
        }
        sendJson(res, 200, { ok: true, shadow_diffs: reg.recentShadowDiffs(100) });
        return;
      }
      if (req.method === "POST" && url.pathname === "/admin/promote") {
        if (!isAuthorizedAdmin(req, cfg.adminToken)) {
          sendJson(res, 401, { ok: false, error: "unauthorized: Bearer admin token required" });
          return;
        }
        const dep = reg.promoteShadow(tenantId);
        sendJson(res, 200, { ok: true, deployment: dep });
        return;
      }
      if (req.method === "POST" && url.pathname === "/mcp") {
        const rawBody = await readBody(req);
        const msg = JSON.parse(rawBody.toString("utf8"));

        const evaluateToolCall = (item) => {
          const params = item.params ?? {};
          const nowUtc = cfg.fixedUtc ?? new Date().toISOString().replace(/\.\d{3}Z$/, "Z");
          const callStruct = normalizeToolCall(params.name, params.arguments, nowUtc);
          let decision;
          let shadow = null;
          try {
            const evalRes = reg.invoke(tenantId, cfg.policyFunction, [callStruct], {
              timeoutMs: cfg.timeoutMs,
              maxInstructions: cfg.maxInstructions,
            });
            decision = evalRes.value;
            shadow = evalRes.shadow ?? null;
          } catch (err) {
            const outcome = err instanceof QiInvocationError ? err.outcome : "internal_error";
            decision = {
              allow: !cfg.failClosed,
              risk_level: "CRITICAL",
              rule_id: `GUARDRAIL-${outcome.toUpperCase()}`,
              reason: `Qi guardrail aborted (${outcome}): ${err.message}`,
            };
          }
          emitAudit(cfg, "tool_call", {
            tenant_id: tenantId,
            tool_name: String(params.name ?? ""),
            allow: Boolean(decision?.allow),
            rule_id: decision?.rule_id ?? null,
            risk_level: decision?.risk_level ?? null,
            shadow_matched: shadow ? shadow.matched : null,
          });
          if (!decision?.allow) {
            return {
              allowed: false,
              blockedRpc: {
                jsonrpc: "2.0",
                id: item.id ?? null,
                result: {
                  isError: true,
                  content: [
                    {
                      type: "text",
                      text: `[QI GUARDRAIL BLOCKED] rule=${decision?.rule_id ?? "DENY"} risk=${decision?.risk_level ?? "HIGH"} reason=${decision?.reason ?? "denied"}`,
                    },
                  ],
                  _meta: { qi_decision: decision, qi_shadow: shadow },
                },
              },
            };
          }
          return { allowed: true, blockedRpc: null };
        };

        const wantsSse = String(req.headers.accept || "").includes("text/event-stream");

        // Prevent JSON-RPC 2.0 batch array bypass: inspect every item in the batch!
        if (Array.isArray(msg)) {
          const blockedList = [];
          const allowedList = [];
          for (const item of msg) {
            if (item && typeof item === "object" && item.method === "tools/call") {
              const resEval = evaluateToolCall(item);
              if (!resEval.allowed) {
                blockedList.push(resEval.blockedRpc);
                continue;
              }
            }
            allowedList.push(item);
          }
          if (allowedList.length === 0) {
            if (wantsSse) {
              res.writeHead(200, { "Content-Type": "text/event-stream; charset=utf-8", "Cache-Control": "no-cache" });
              res.end(`event: message\ndata: ${JSON.stringify(blockedList)}\n\n`);
            } else {
              sendJson(res, 200, blockedList);
            }
            return;
          }
          // Forward only approved items to downstream and merge blocked responses back.
          const merged = [...blockedList];
          for (const allowedItem of allowedList) {
            const fwd = await fetch(cfg.downstreamUrl, {
              method: "POST",
              headers: { "Content-Type": "application/json", Accept: "application/json" },
              body: JSON.stringify(allowedItem),
            });
            const downJson = await fwd.json();
            merged.push(downJson);
          }
          if (wantsSse) {
            res.writeHead(200, { "Content-Type": "text/event-stream; charset=utf-8", "Cache-Control": "no-cache" });
            res.end(`event: message\ndata: ${JSON.stringify(merged)}\n\n`);
          } else {
            sendJson(res, 200, merged);
          }
          return;
        }

        if (msg && typeof msg === "object" && msg.method === "tools/call") {
          const resEval = evaluateToolCall(msg);
          if (!resEval.allowed) {
            if (wantsSse) {
              res.writeHead(200, {
                "Content-Type": "text/event-stream; charset=utf-8",
                "Cache-Control": "no-cache",
              });
              res.end(`event: message\ndata: ${JSON.stringify(resEval.blockedRpc)}\n\n`);
            } else {
              sendJson(res, 200, resEval.blockedRpc);
            }
            return;
          }
        }

        // Forward approved call (or non-tools/call MCP JSON-RPC) to downstream HTTP/SSE MCP server
        const forwardResp = await fetch(cfg.downstreamUrl, {
          method: "POST",
          headers: {
            "Content-Type": "application/json",
            Accept: req.headers.accept || "application/json, text/event-stream",
          },
          body: rawBody,
        });
        const ct = forwardResp.headers.get("content-type") || "application/json; charset=utf-8";
        const bodyBuf = Buffer.from(await forwardResp.arrayBuffer());
        res.writeHead(forwardResp.status, {
          "Content-Type": ct,
          "Content-Length": bodyBuf.length,
        });
        res.end(bodyBuf);
        return;
      }
      sendJson(res, 404, { ok: false, error: "not found" });
    } catch (err) {
      sendJson(res, 500, { ok: false, error: String(err) });
    }
  });

  const [host, portStr] = cfg.bind.split(":");
  const port = Number(portStr ?? 8790);
  server.listen(port, host || "127.0.0.1", () => {
    const addr = server.address();
    process.stdout.write(`QI_MCP_HTTP_LISTENING http://${addr.address}:${addr.port}\n`);
  });

  const shutdown = () => {
    server.close(() => {
      reg.close();
      process.exit(0);
    });
  };
  process.on("SIGINT", shutdown);
  process.on("SIGTERM", shutdown);
}

main().catch((err) => {
  process.stderr.write(`[qi-mcp-http-gateway] FATAL: ${err.message}\n`);
  process.exit(1);
});
