export interface InvokeOptions {
  timeoutMs?: number;
  maxInstructions?: number;
  limits?: Record<string, unknown>;
  cancelToken?: CancelToken;
}

export interface SignedRuleEnvelope {
  tenant_id: string;
  rule_version: string;
  payload_kind: "sources" | "artifact_hex" | string;
  payload_utf8: string;
  signature_hex: string;
}

export interface DeploymentInfo {
  tenant_id: string;
  rule_version: string;
  bundle_sha256: string;
  deployed_at_ms: number;
  has_previous: boolean;
}

export interface InvocationResult<T = unknown> {
  ok: true;
  outcome: "ok";
  value: T;
  stdout: string;
  rule_version?: string;
  bundle_sha256?: string;
  usage: Record<string, unknown>;
}

export class QiRuntimeError extends Error {
  readonly payload: Record<string, unknown>;
  constructor(payload: Record<string, unknown>);
}

export class QiInvocationError extends QiRuntimeError {
  readonly outcome: string;
  readonly usage: Record<string, unknown>;
  constructor(payload: Record<string, unknown>);
}

export class ToolBlockedError extends Error {
  readonly decision: Record<string, unknown>;
  constructor(decision: Record<string, unknown>);
}

export function liveHandleCount(addonPath?: string): bigint;
export function encodeBinArgs(args?: unknown): Buffer;
export function decodeBinResponse(buf: Buffer): { status: number; value?: unknown; error?: Record<string, unknown> };
export function qiFloat(v: number): unknown;
export function qiPosStruct(fields: unknown[]): unknown;
export function qiEnum(variant: string, ...payloads: unknown[]): unknown;
export function qiSome(v: unknown): unknown;

export class CancelToken {
  readonly handle: bigint;
  cancel(): void;
  isCancelled(): boolean;
  close(): void;
}

export class BoundFunction {
  readonly name: string;
  readonly signature: Record<string, unknown>;
  invoke<T = unknown>(args?: unknown, options?: InvokeOptions): InvocationResult<T>;
  podLayout(): { inBytes: number; outBytes: number };
  frameLayout(): { inBytes: number; outBytes: number };
  invokePod(inBuf: Buffer, outBuf: Buffer, options?: InvokeOptions): Buffer;
  invokeFrameBatch(count: number, inBuf: Buffer, outBuf: Buffer, options?: InvokeOptions): Buffer;
  invokePodBatch(count: number, inBuf: Buffer, outBuf: Buffer, options?: InvokeOptions): Buffer;
  invokeBin<T = unknown>(args?: unknown, options?: InvokeOptions): T;
  close(): void;
}

export class Program {
  readonly sha256: string;
  readonly functions: Array<Record<string, unknown>>;
  bind(fnName: string, expectedSignature?: Record<string, unknown>): BoundFunction;
  close(): void;
}

export class RuleRegistry {
  deploy(tenantId: string, ruleVersion: string, source: string, options?: { name?: string; includeStd?: "auto" | "all" | "none"; slot?: "active" | "shadow" }): DeploymentInfo;
  deploySigned(envelope: SignedRuleEnvelope, trustedPublicKeyHex: string, options?: { includeStd?: "auto" | "all" | "none"; slot?: "active" | "shadow" }): DeploymentInfo;
  deployArtifact(tenantId: string, ruleVersion: string, artifactBytes: Uint8Array, options?: { slot?: "active" | "shadow" }): DeploymentInfo;
  deploySignedArtifact(envelope: SignedRuleEnvelope, trustedPublicKeyHex: string, options?: { slot?: "active" | "shadow" }): DeploymentInfo;
  deployShadow(tenantId: string, ruleVersion: string, source: string, options?: { name?: string; includeStd?: "auto" | "all" | "none" }): DeploymentInfo;
  deployShadowSignedArtifact(envelope: SignedRuleEnvelope, trustedPublicKeyHex: string): DeploymentInfo;
  setShadowConfig(tenantId: string, options?: { samplePercent?: number; maxInstructions?: number; timeoutMs?: number }): Record<string, unknown>;
  promoteShadow(tenantId: string): DeploymentInfo;
  clearShadow(tenantId: string): boolean;
  setAutoRollback(tenantId: string, options?: { maxConsecutiveFailures?: number; rollbackOnLimitExceeded?: boolean; rollbackOnSourceFailure?: boolean }): Record<string, unknown>;
  rollback(tenantId: string): DeploymentInfo;
  invoke<T = unknown>(tenantId: string, fnName: string, args?: unknown, options?: InvokeOptions): InvocationResult<T>;
  invokePod(tenantId: string, fnName: string, inBuf: Buffer, outBuf: Buffer, options?: InvokeOptions): Buffer;
  invokeBin<T = unknown>(tenantId: string, fnName: string, args?: unknown, options?: InvokeOptions): T;
  prometheusMetrics(): string;
  recentAudits(limit?: number): Array<Record<string, unknown>>;
  recentShadowDiffs(limit?: number): Array<Record<string, unknown>>;
  close(): void;
}

export class QiToolGuard {
  readonly registry: RuleRegistry;
  tenantId: string;
  policyFunction: string;
  timeoutMs: number;
  maxInstructions: number;
  failClosed: boolean;
  constructor(runtime: QiRuntime, options?: { tenantId?: string; policyFunction?: string; timeoutMs?: number; maxInstructions?: number; failClosed?: boolean; clock?: () => string });
  loadSignedArtifact(envelope: SignedRuleEnvelope, trustedPublicKeyHex: string): DeploymentInfo;
  checkMcpCall(toolName: string, args?: Record<string, unknown>): Record<string, unknown>;
  close(): void;
}

export class JinBoundSymbol {
  readonly symbol: string;
  invoke(inBuf: Buffer, outBuf: Buffer, options?: { cancelToken?: CancelToken; timeoutMs?: number }): Buffer;
  close(): void;
}

export class JinLibrary {
  contractSha256Hex(): string;
  bindPodV1(symbol: string): JinBoundSymbol;
  close(): void;
}

export interface MathRouteDecision {
  status: number;
  backend: number;
  engineId: number;
  reasonCode: number;
}

export class QiRuntime {
  readonly abiVersion: number;
  constructor(addonPath?: string);
  compile(source: string, options?: { name?: string; includeStd?: "auto" | "all" | "none" }): Program;
  compileToArtifact(source: string, options?: { name?: string; includeStd?: "auto" | "all" | "none" }): Buffer;
  loadArtifact(artifactBytes: Uint8Array): Program;
  cancelToken(): CancelToken;
  registry(): RuleRegistry;
  keygen(): { privatePkcs8Hex: string; publicKeyHex: string };
  signRule(privatePkcs8Hex: string, tenantId: string, ruleVersion: string, payloadUtf8: string, payloadKind?: string): SignedRuleEnvelope;
  signArtifact(privatePkcs8Hex: string, tenantId: string, ruleVersion: string, artifactBytes: Uint8Array): SignedRuleEnvelope;
  mathRouteFrame(in64: Buffer, out32?: Buffer): Buffer;
  routeMathOp(workloadKind: number, payloadBytes: number, dim: number, options?: { rank?: number; densityPermille?: number; device?: number; precision?: number; flags?: number }): MathRouteDecision;
  loadJinLibrary(libPath: string, expectedSha256Hex?: string): JinLibrary;
  liveHandleCount(): bigint;
}
