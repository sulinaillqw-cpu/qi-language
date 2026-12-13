import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  decodeBinResponse,
  encodeBinArgs,
  qiEnum,
  qiFloat,
  qiPosStruct,
  qiSome,
} from "./wire.mjs";

export { decodeBinResponse, encodeBinArgs, qiEnum, qiFloat, qiPosStruct, qiSome };

const __dirname = path.dirname(fileURLToPath(import.meta.url));

function defaultAddonFile() {
  if (process.platform === "win32") return "qi_runtime_napi.dll";
  if (process.platform === "darwin") return "libqi_runtime_napi.dylib";
  return "libqi_runtime_napi.so";
}

function resolveAddonPath(explicitPath) {
  if (explicitPath) return explicitPath;
  const envPath = process.env.QI_RUNTIME_NAPI_LIB;
  if (envPath && fs.existsSync(envPath)) return envPath;
  const bundledCandidates = [
    path.join(__dirname, "native", "qi_runtime_napi.node"),
    path.join(__dirname, "qi_runtime_napi.node"),
  ];
  for (const candidate of bundledCandidates) {
    if (fs.existsSync(candidate)) return candidate;
  }
  const repoRoot = path.resolve(__dirname, "..", "..");
  const fileName = defaultAddonFile();
  for (const profile of ["release", "debug"]) {
    const candidate = path.join(repoRoot, "target", profile, fileName);
    if (fs.existsSync(candidate)) return candidate;
  }
  throw new Error(
    `Cannot locate ${fileName}. Build with \`cargo build --release -p qi_runtime_napi --offline\` or set QI_RUNTIME_NAPI_LIB.`
  );
}

const addonCache = new Map();

function loadAddon(explicitPath) {
  const fullPath = path.resolve(resolveAddonPath(explicitPath));
  if (addonCache.has(fullPath)) return addonCache.get(fullPath);
  const mod = { exports: {} };
  process.dlopen(mod, fullPath);
  addonCache.set(fullPath, mod.exports);
  return mod.exports;
}

function toBuf(value) {
  return Buffer.from(typeof value === "string" ? value : JSON.stringify(value), "utf8");
}

function fromJsonBuf(buf) {
  if (!buf || buf.length === 0) return {};
  return JSON.parse(buf.toString("utf8"));
}

export class QiRuntimeError extends Error {
  constructor(payload) {
    const stage = payload?.stage ?? "unknown";
    const code = payload?.code ?? "QiError";
    const msg = payload?.message ?? "unknown error";
    super(`[${stage}:${code}] ${msg}`);
    this.name = "QiRuntimeError";
    this.payload = payload;
  }
}

export class QiInvocationError extends QiRuntimeError {
  constructor(payload) {
    super(payload);
    this.name = "QiInvocationError";
    this.outcome = String(payload?.outcome ?? "source_failure");
    this.usage = payload?.usage ?? {};
  }
}

export class ToolBlockedError extends Error {
  constructor(decision) {
    const ruleId = decision?.rule_id ?? "POLICY-DENY";
    const reason = decision?.reason ?? "blocked by Qi guardrail";
    super(`[${ruleId}] ${reason}`);
    this.name = "ToolBlockedError";
    this.decision = decision;
  }
}

export function liveHandleCount(addonPath) {
  return loadAddon(addonPath).liveHandleCount();
}

export class CancelToken {
  constructor(addon) {
    this._addon = addon;
    this._handle = addon.createCancelToken();
    if (this._handle <= 0n) {
      throw new QiRuntimeError({ stage: "init", code: "CancelCreateFailed", message: "failed to create cancel token" });
    }
  }
  get handle() {
    return this._handle;
  }
  cancel() {
    if (this._handle > 0n) this._addon.cancelToken(this._handle);
  }
  isCancelled() {
    return this._handle > 0n && this._addon.isCancelled(this._handle) === 1;
  }
  close() {
    if (this._handle > 0n) {
      this._addon.freeCancelToken(this._handle);
      this._handle = 0n;
    }
  }
}

export class BoundFunction {
  constructor(addon, programHandle, fnHandle, meta) {
    this._addon = addon;
    this._programHandle = programHandle;
    this._handle = fnHandle;
    this.name = meta.name;
    this.signature = meta.signature;
  }
  invoke(args = [], options = {}) {
    if (this._handle <= 0n) {
      throw new QiRuntimeError({ stage: "run", code: "ClosedHandle", message: "function handle is closed" });
    }
    const lim = { ...(options.limits ?? {}) };
    if (options.timeoutMs !== undefined) lim.timeout_ms = options.timeoutMs;
    if (options.maxInstructions !== undefined) lim.max_instructions = options.maxInstructions;
    const limBuf = Object.keys(lim).length > 0 ? toBuf(lim) : Buffer.alloc(0);
    const cancelH = options.cancelToken ? options.cancelToken.handle : 0n;
    const res = fromJsonBuf(this._addon.invoke(this._programHandle, this._handle, toBuf(args), limBuf, cancelH));
    if (!res.ok) throw new QiInvocationError(res);
    return res;
  }
  podLayout() {
    if (this._handle <= 0n) {
      throw new QiRuntimeError({ stage: "pod", code: "ClosedHandle", message: "function handle is closed" });
    }
    const buf = this._addon.functionPodLayout(this._handle);
    const rc = buf.readInt32LE(0);
    if (rc !== 0) {
      throw new QiInvocationError({ ok: false, status: rc, stage: "pod", code: `QI_POD_${rc}`, message: `pod layout failed with status ${rc}` });
    }
    return { inBytes: buf.readUInt32LE(4), outBytes: buf.readUInt32LE(8) };
  }
  frameLayout() {
    return this.podLayout();
  }
  invokePod(inBuf, outBuf, options = {}) {
    if (this._handle <= 0n) {
      throw new QiRuntimeError({ stage: "pod", code: "ClosedHandle", message: "function handle is closed" });
    }
    const maxIns = BigInt(options.maxInstructions ?? 0);
    const timeoutMs = BigInt(options.timeoutMs ?? 0);
    const cancelH = options.cancelToken ? options.cancelToken.handle : 0n;
    const rc = this._addon.invokePod(this._handle, inBuf, outBuf, maxIns, timeoutMs, cancelH);
    if (rc !== 0) {
      throw new QiInvocationError({ ok: false, status: rc, stage: "pod", code: `QI_POD_${rc}`, message: `invokePod failed with status ${rc}` });
    }
    return outBuf;
  }
  invokeFrameBatch(count, inBuf, outBuf, options = {}) {
    if (this._handle <= 0n) {
      throw new QiRuntimeError({ stage: "pod", code: "ClosedHandle", message: "function handle is closed" });
    }
    const maxIns = BigInt(options.maxInstructions ?? 0);
    const timeoutMs = BigInt(options.timeoutMs ?? 0);
    const cancelH = options.cancelToken ? options.cancelToken.handle : 0n;
    const rc = this._addon.invokeFrameBatch(this._handle, count >>> 0, inBuf, outBuf, maxIns, timeoutMs, cancelH);
    if (rc !== 0) {
      throw new QiInvocationError({ ok: false, status: rc, stage: "pod", code: `QI_POD_${rc}`, message: `invokeFrameBatch failed with status ${rc}` });
    }
    return outBuf;
  }
  invokePodBatch(count, inBuf, outBuf, options = {}) {
    return this.invokeFrameBatch(count, inBuf, outBuf, options);
  }
  invokeBin(args = [], options = {}) {
    if (this._handle <= 0n) {
      throw new QiRuntimeError({ stage: "run", code: "ClosedHandle", message: "function handle is closed" });
    }
    const frame = encodeBinArgs(args);
    const maxIns = BigInt(options.maxInstructions ?? 0);
    const timeoutMs = BigInt(options.timeoutMs ?? 0);
    const cancelH = options.cancelToken ? options.cancelToken.handle : 0n;
    const resp = this._addon.invokeBin(this._handle, frame, maxIns, timeoutMs, cancelH);
    const decoded = decodeBinResponse(resp);
    if (decoded.status !== 0) throw new QiInvocationError(decoded.error);
    return decoded.value;
  }
  close() {
    if (this._handle > 0n) {
      this._addon.freeFunction(this._handle);
      this._handle = 0n;
    }
  }
}

export class Program {
  constructor(addon, handle, meta) {
    this._addon = addon;
    this._handle = handle;
    this.sha256 = meta.program_sha256;
    this.functions = meta.functions ?? [];
  }
  bind(fnName, expectedSignature) {
    if (this._handle <= 0n) {
      throw new QiRuntimeError({ stage: "bind", code: "ClosedHandle", message: "program handle is closed" });
    }
    const sigBuf = expectedSignature ? toBuf(expectedSignature) : Buffer.alloc(0);
    const res = fromJsonBuf(this._addon.bindFunction(this._handle, Buffer.from(fnName, "utf8"), sigBuf));
    if (!res.ok || !res.fn_handle) throw new QiRuntimeError(res);
    return new BoundFunction(this._addon, this._handle, BigInt(res.fn_handle), res);
  }
  close() {
    if (this._handle > 0n) {
      this._addon.freeProgram(this._handle);
      this._handle = 0n;
    }
  }
}

export class RuleRegistry {
  constructor(addon) {
    this._addon = addon;
    this._handle = addon.registryCreate();
    if (this._handle <= 0n) {
      throw new QiRuntimeError({ stage: "init", code: "RegistryCreateFailed", message: "failed to create registry" });
    }
  }
  deploy(tenantId, ruleVersion, source, options = {}) {
    const res = fromJsonBuf(
      this._addon.registryDeploy(
        this._handle,
        toBuf({
          mode: "sources",
          slot: options.slot ?? "active",
          tenant_id: tenantId,
          rule_version: ruleVersion,
          name: options.name ?? "src/main.qi",
          source,
          include_std: options.includeStd ?? "auto",
        })
      )
    );
    if (!res.ok) throw new QiRuntimeError(res);
    return res.deployment;
  }
  deploySigned(envelope, trustedPublicKeyHex, options = {}) {
    const res = fromJsonBuf(
      this._addon.registryDeploy(
        this._handle,
        toBuf({
          mode: "signed_sources",
          slot: options.slot ?? "active",
          envelope,
          trusted_public_key_hex: trustedPublicKeyHex,
          include_std: options.includeStd ?? "auto",
        })
      )
    );
    if (!res.ok) throw new QiRuntimeError(res);
    return res.deployment;
  }
  deployArtifact(tenantId, ruleVersion, artifactBytes, options = {}) {
    const res = fromJsonBuf(
      this._addon.registryDeploy(
        this._handle,
        toBuf({
          mode: "artifact_hex",
          slot: options.slot ?? "active",
          tenant_id: tenantId,
          rule_version: ruleVersion,
          artifact_hex: Buffer.from(artifactBytes).toString("hex"),
        })
      )
    );
    if (!res.ok) throw new QiRuntimeError(res);
    return res.deployment;
  }
  deploySignedArtifact(envelope, trustedPublicKeyHex, options = {}) {
    const res = fromJsonBuf(
      this._addon.registryDeploy(
        this._handle,
        toBuf({
          mode: "signed_artifact",
          slot: options.slot ?? "active",
          envelope,
          trusted_public_key_hex: trustedPublicKeyHex,
        })
      )
    );
    if (!res.ok) throw new QiRuntimeError(res);
    return res.deployment;
  }
  deployShadow(tenantId, ruleVersion, source, options = {}) {
    return this.deploy(tenantId, ruleVersion, source, { ...options, slot: "shadow" });
  }
  deployShadowSignedArtifact(envelope, trustedPublicKeyHex) {
    return this.deploySignedArtifact(envelope, trustedPublicKeyHex, { slot: "shadow" });
  }
  setShadowConfig(tenantId, options = {}) {
    const shadow = { sample_percent: options.samplePercent ?? 100 };
    if (options.maxInstructions !== undefined) shadow.max_instructions = options.maxInstructions;
    if (options.timeoutMs !== undefined) shadow.timeout_ms = options.timeoutMs;
    const res = fromJsonBuf(
      this._addon.registrySetPolicy(this._handle, toBuf({ tenant_id: tenantId, shadow }))
    );
    if (!res.ok) throw new QiRuntimeError(res);
    return res;
  }
  promoteShadow(tenantId) {
    const res = fromJsonBuf(
      this._addon.registryDeploy(this._handle, toBuf({ mode: "promote_shadow", tenant_id: tenantId }))
    );
    if (!res.ok) throw new QiRuntimeError(res);
    return res.deployment;
  }
  clearShadow(tenantId) {
    const res = fromJsonBuf(
      this._addon.registryDeploy(this._handle, toBuf({ mode: "clear_shadow", tenant_id: tenantId }))
    );
    if (!res.ok) throw new QiRuntimeError(res);
    return Boolean(res.cleared);
  }
  setAutoRollback(tenantId, options = {}) {
    const res = fromJsonBuf(
      this._addon.registrySetPolicy(
        this._handle,
        toBuf({
          tenant_id: tenantId,
          max_consecutive_failures: options.maxConsecutiveFailures ?? 2,
          rollback_on_limit_exceeded: options.rollbackOnLimitExceeded ?? true,
          rollback_on_source_failure: options.rollbackOnSourceFailure ?? true,
        })
      )
    );
    if (!res.ok) throw new QiRuntimeError(res);
    return res;
  }
  rollback(tenantId) {
    const res = fromJsonBuf(this._addon.registryRollback(this._handle, Buffer.from(tenantId, "utf8")));
    if (!res.ok) throw new QiRuntimeError(res);
    return res.deployment;
  }
  invoke(tenantId, fnName, args = [], options = {}) {
    const lim = { ...(options.limits ?? {}) };
    if (options.timeoutMs !== undefined) lim.timeout_ms = options.timeoutMs;
    if (options.maxInstructions !== undefined) lim.max_instructions = options.maxInstructions;
    const cancelH = options.cancelToken ? options.cancelToken.handle : 0n;
    const res = fromJsonBuf(
      this._addon.registryInvoke(
        this._handle,
        toBuf({ tenant_id: tenantId, function: fnName, args, limits: lim }),
        cancelH
      )
    );
    if (!res.ok) throw new QiInvocationError(res);
    return res;
  }
  invokePod(tenantId, fnName, inBuf, outBuf, options = {}) {
    const maxIns = BigInt(options.maxInstructions ?? 0);
    const timeoutMs = BigInt(options.timeoutMs ?? 0);
    const cancelH = options.cancelToken ? options.cancelToken.handle : 0n;
    const rc = this._addon.registryInvokePod(
      this._handle,
      Buffer.from(tenantId, "utf8"),
      Buffer.from(fnName, "utf8"),
      inBuf,
      outBuf,
      maxIns,
      timeoutMs,
      cancelH
    );
    if (rc !== 0) {
      throw new QiInvocationError({ ok: false, status: rc, stage: "pod", code: `QI_POD_${rc}`, message: `registryInvokePod failed with status ${rc}` });
    }
    return outBuf;
  }
  invokeBin(tenantId, fnName, args = [], options = {}) {
    const frame = encodeBinArgs(args);
    const maxIns = BigInt(options.maxInstructions ?? 0);
    const timeoutMs = BigInt(options.timeoutMs ?? 0);
    const cancelH = options.cancelToken ? options.cancelToken.handle : 0n;
    const resp = this._addon.registryInvokeBin(
      this._handle,
      Buffer.from(tenantId, "utf8"),
      Buffer.from(fnName, "utf8"),
      frame,
      maxIns,
      timeoutMs,
      cancelH
    );
    const decoded = decodeBinResponse(resp);
    if (decoded.status !== 0) throw new QiInvocationError(decoded.error);
    return decoded.value;
  }
  prometheusMetrics() {
    const res = fromJsonBuf(this._addon.registryMetrics(this._handle));
    if (!res.ok) throw new QiRuntimeError(res);
    return String(res.prometheus);
  }
  recentAudits(limit = 50) {
    const res = fromJsonBuf(this._addon.registryAudits(this._handle, limit >>> 0));
    if (!res.ok) throw new QiRuntimeError(res);
    return res.audits ?? [];
  }
  recentShadowDiffs(limit = 50) {
    const res = fromJsonBuf(this._addon.registryAudits(this._handle, limit >>> 0));
    if (!res.ok) throw new QiRuntimeError(res);
    return res.shadow_diffs ?? [];
  }
  close() {
    if (this._handle > 0n) {
      this._addon.registryFree(this._handle);
      this._handle = 0n;
    }
  }
}

export class QiToolGuard {
  constructor(runtime, options = {}) {
    this._rt = runtime;
    this._reg = runtime.registry();
    this.tenantId = options.tenantId ?? "mcp-agent";
    this.policyFunction = options.policyFunction ?? "check_tool_call";
    this.timeoutMs = options.timeoutMs ?? 100;
    this.maxInstructions = options.maxInstructions ?? 2_000_000;
    this.failClosed = options.failClosed ?? true;
    this._clock = options.clock ?? (() => new Date().toISOString().replace(/\.\d{3}Z$/, "Z"));
  }
  get registry() {
    return this._reg;
  }
  loadSignedArtifact(envelope, trustedPublicKeyHex) {
    return this._reg.deploySignedArtifact(envelope, trustedPublicKeyHex);
  }
  checkMcpCall(toolName, args = {}) {
    const nowUtc = String(args.now_utc ?? this._clock());
    const callStruct = {
      tool: toolName,
      target: String(args.target ?? ""),
      payload: String(args.payload ?? args.query ?? args.sql ?? args.body ?? ""),
      amount_usd: String(args.amount_usd ?? "0.00"),
      quantity: Number(args.quantity ?? 1),
      ticket_id: String(args.ticket_id ?? ""),
      now_utc: nowUtc,
      expires_utc: String(args.expires_utc ?? nowUtc),
      classification: String(args.classification ?? "internal"),
    };
    try {
      const res = this._reg.invoke(this.tenantId, this.policyFunction, [callStruct], {
        timeoutMs: this.timeoutMs,
        maxInstructions: this.maxInstructions,
      });
      if (!res.value?.allow) throw new ToolBlockedError(res.value);
      return res.value;
    } catch (err) {
      if (err instanceof ToolBlockedError) throw err;
      if (err instanceof QiInvocationError && this.failClosed) {
        throw new ToolBlockedError({
          allow: false,
          rule_id: `GUARDRAIL-${err.outcome.toUpperCase()}`,
          reason: err.message,
        });
      }
      throw err;
    }
  }
  close() {
    this._reg.close();
  }
}

export class JinBoundSymbol {
  constructor(addon, handle, symbol) {
    this._addon = addon;
    this._handle = handle;
    this.symbol = symbol;
  }
  invoke(inBuf, outBuf, options = {}) {
    if (this._handle <= 0n) {
      throw new QiRuntimeError({ stage: "jin", code: "ClosedHandle", message: "Jin symbol handle is closed" });
    }
    const cancelH = options.cancelToken ? options.cancelToken.handle : 0n;
    const timeoutMs = BigInt(options.timeoutMs ?? 0);
    const meta = this._addon.jinInvokeBoundPodV1(this._handle, inBuf, outBuf, cancelH, timeoutMs);
    const rc = meta.readInt32LE(0);
    const written = meta.readUInt32LE(4);
    if (rc !== 0) {
      throw new QiInvocationError({ ok: false, status: rc, stage: "jin", code: `QI_POD_${rc}`, message: `jinInvokeBoundPodV1 failed (${rc})` });
    }
    return outBuf.subarray(0, written);
  }
  close() {
    if (this._handle > 0n) {
      this._addon.jinFreeSymbol(this._handle);
      this._handle = 0n;
    }
  }
}

export class JinLibrary {
  constructor(addon, libPath, expectedSha256Hex = "") {
    this._addon = addon;
    const h = addon.jinLoadLibrary(Buffer.from(libPath, "utf8"), Buffer.from(expectedSha256Hex, "utf8"));
    if (h <= 0n) {
      throw new QiRuntimeError({ stage: "jin", code: "JinLoadFailed", message: `failed to load Jin library ${libPath}` });
    }
    this._handle = h;
  }
  contractSha256Hex() {
    if (this._handle <= 0n) {
      throw new QiRuntimeError({ stage: "jin", code: "ClosedHandle", message: "Jin library handle is closed" });
    }
    const raw = this._addon.jinContractSha256(this._handle);
    if (!raw || raw.length !== 32) {
      throw new QiRuntimeError({ stage: "jin", code: "JinContractError", message: "failed to read Jin contract sha256" });
    }
    return raw.toString("hex");
  }
  bindPodV1(symbol) {
    if (this._handle <= 0n) {
      throw new QiRuntimeError({ stage: "jin", code: "ClosedHandle", message: "Jin library handle is closed" });
    }
    const h = this._addon.jinBindPodV1(this._handle, Buffer.from(symbol, "utf8"));
    if (h <= 0n) {
      throw new QiRuntimeError({ stage: "jin", code: "JinBindFailed", message: `failed to bind Jin symbol ${symbol}` });
    }
    return new JinBoundSymbol(this._addon, h, symbol);
  }
  close() {
    if (this._handle > 0n) {
      this._addon.jinFreeLibrary(this._handle);
      this._handle = 0n;
    }
  }
}

export class QiRuntime {
  constructor(addonPath) {
    this._addon = loadAddon(addonPath);
    this.abiVersion = this._addon.abiVersion();
  }
  mathRouteFrame(in64, out32 = Buffer.alloc(32)) {
    const rc = this._addon.mathRouteFrame(in64, out32);
    if (rc !== 0) {
      throw new QiInvocationError({ ok: false, status: rc, stage: "math", code: `QI_POD_${rc}`, message: `mathRouteFrame failed (${rc})` });
    }
    return out32;
  }
  routeMathOp(workloadKind, payloadBytes, dim, options = {}) {
    const in64 = Buffer.alloc(64);
    in64.writeBigInt64LE(BigInt(workloadKind), 0);
    in64.writeBigInt64LE(BigInt(payloadBytes), 8);
    in64.writeBigInt64LE(BigInt(dim), 16);
    in64.writeBigInt64LE(BigInt(options.rank ?? 0), 24);
    in64.writeBigInt64LE(BigInt(options.densityPermille ?? 0), 32);
    in64.writeBigInt64LE(BigInt(options.device ?? 0), 40);
    in64.writeBigInt64LE(BigInt(options.precision ?? 0), 48);
    in64.writeBigInt64LE(BigInt(options.flags ?? 0), 56);
    const out32 = this.mathRouteFrame(in64);
    return {
      backend: Number(out32.readBigInt64LE(0)),
      engineId: Number(out32.readBigInt64LE(8)),
      status: Number(out32.readBigInt64LE(16)),
      reasonCode: Number(out32.readBigInt64LE(24)),
    };
  }
  loadJinLibrary(libPath, expectedSha256Hex = "") {
    return new JinLibrary(this._addon, libPath, expectedSha256Hex);
  }
  compile(source, options = {}) {
    const res = fromJsonBuf(
      this._addon.compile(
        toBuf({
          name: options.name ?? "src/main.qi",
          source,
          include_std: options.includeStd ?? "auto",
        })
      )
    );
    if (!res.ok || !res.program_handle) throw new QiRuntimeError(res);
    return new Program(this._addon, BigInt(res.program_handle), res);
  }
  compileToArtifact(source, options = {}) {
    const res = fromJsonBuf(
      this._addon.compileToArtifact(
        toBuf({
          name: options.name ?? "src/main.qi",
          source,
          include_std: options.includeStd ?? "auto",
        })
      )
    );
    if (!res.ok) throw new QiRuntimeError(res);
    return Buffer.from(res.artifact_hex, "hex");
  }
  loadArtifact(artifactBytes) {
    const res = fromJsonBuf(this._addon.loadArtifact(Buffer.from(artifactBytes)));
    if (!res.ok || !res.program_handle) throw new QiRuntimeError(res);
    return new Program(this._addon, BigInt(res.program_handle), res);
  }
  cancelToken() {
    return new CancelToken(this._addon);
  }
  registry() {
    return new RuleRegistry(this._addon);
  }
  keygen() {
    const res = fromJsonBuf(this._addon.keygen());
    if (!res.ok) throw new QiRuntimeError(res);
    return { privatePkcs8Hex: res.private_pkcs8_hex, publicKeyHex: res.public_key_hex };
  }
  signRule(privatePkcs8Hex, tenantId, ruleVersion, payloadUtf8, payloadKind = "sources") {
    const res = fromJsonBuf(
      this._addon.signRule(
        toBuf({
          private_pkcs8_hex: privatePkcs8Hex,
          tenant_id: tenantId,
          rule_version: ruleVersion,
          payload_kind: payloadKind,
          payload_utf8: payloadUtf8,
        })
      )
    );
    if (!res.ok) throw new QiRuntimeError(res);
    return res.envelope;
  }
  signArtifact(privatePkcs8Hex, tenantId, ruleVersion, artifactBytes) {
    return this.signRule(
      privatePkcs8Hex,
      tenantId,
      ruleVersion,
      Buffer.from(artifactBytes).toString("hex"),
      "artifact_hex"
    );
  }
  liveHandleCount() {
    return this._addon.liveHandleCount();
  }
}
