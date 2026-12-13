import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  QiInvocationError,
  QiRuntime,
  QiRuntimeError,
  QiToolGuard,
  ToolBlockedError,
  liveHandleCount,
} from "./index.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "..", "..");

const rt = new QiRuntime();
assert.equal(rt.abiVersion, 1);

// 1. Compile, bind, execute Decimal rule, circuit-break infinite loop, cancel token, zero leak
const prog = rt.compile(`
import qi_std.decimal as dec

fun calc(price: String, qty: Int) -> String {
    match dec.parse(price) {
        dec.DecimalResult::Ok(p) => {
            match dec.from_int(qty, 0) {
                dec.DecimalResult::Ok(q) => {
                    match dec.mul(p, q, 2, dec.RoundingMode::HalfEven) {
                        dec.DecimalResult::Ok(t) => { return dec.to_string(t) }
                        _ => { return "ERR" }
                    }
                }
                _ => { return "ERR" }
            }
        }
        _ => { return "ERR" }
    }
}

fun spin(n: Int) -> Int {
    let x = n
    while true { x = x + 1 }
    return x
}

fun main() {}
`);

const fnCalc = prog.bind("calc");
const fnSpin = prog.bind("spin");
const cancel = rt.cancelToken();

try {
  const ok = fnCalc.invoke(["19.99", 3], { timeoutMs: 100, maxInstructions: 500_000 });
  assert.equal(ok.value, "59.97");

  let tripped = false;
  try {
    fnSpin.invoke([1], { timeoutMs: 2, maxInstructions: 50_000 });
  } catch (err) {
    assert.ok(err instanceof QiInvocationError);
    assert.equal(err.outcome, "limit_exceeded");
    tripped = true;
  }
  assert.ok(tripped, "infinite loop must trip limit_exceeded");

  cancel.cancel();
  assert.equal(cancel.isCancelled(), true);
  let cancelled = false;
  try {
    fnCalc.invoke(["19.99", 3], { cancelToken: cancel });
  } catch (err) {
    assert.ok(err instanceof QiInvocationError);
    assert.equal(err.outcome, "cancelled");
    cancelled = true;
  }
  assert.ok(cancelled, "pre-cancelled token must abort execution");
} finally {
  cancel.close();
  fnSpin.close();
  fnCalc.close();
  prog.close();
}

// 2. Signed .lybc artifact hot-swap + auto-rollback + MCP QiToolGuard
const guardrailDir = path.join(repoRoot, "examples", "python_ai_agent_guardrail");
const v1Src = fs.readFileSync(path.join(guardrailDir, "policy_v1.qi"), "utf8");
const badSrc = fs.readFileSync(path.join(guardrailDir, "policy_bad_loop.qi"), "utf8");

const keys = rt.keygen();
const v1Art = rt.compileToArtifact(v1Src, { name: "policy_v1.qi" });
const badArt = rt.compileToArtifact(badSrc, { name: "policy_bad_loop.qi", includeStd: "none" });
const envV1 = rt.signArtifact(keys.privatePkcs8Hex, "mcp-node", "guard-v1", v1Art);
const envBad = rt.signArtifact(keys.privatePkcs8Hex, "mcp-node", "guard-bad", badArt);

const guard = new QiToolGuard(rt, {
  tenantId: "mcp-node",
  clock: () => "2026-12-07T02:30:00Z",
});
try {
  // Tamper check
  const tampered = { ...envV1, payload_utf8: "ff" + envV1.payload_utf8.slice(2) };
  assert.throws(() => guard.loadSignedArtifact(tampered, keys.publicKeyHex), QiRuntimeError);

  guard.loadSignedArtifact(envV1, keys.publicKeyHex);
  guard.registry.setAutoRollback("mcp-node", { maxConsecutiveFailures: 2 });

  const allowed = guard.checkMcpCall("run_sql", { query: "SELECT id FROM orders LIMIT 5" });
  assert.equal(allowed.allow, true);

  assert.throws(
    () => guard.checkMcpCall("run_sql", { query: "DROP TABLE orders" }),
    (err) => err instanceof ToolBlockedError && err.decision.rule_id === "SQL-001"
  );

  // Deploy defective runaway .lybc -> 2 fail-closed timeouts trigger auto-rollback to guard-v1!
  guard.loadSignedArtifact(envBad, keys.publicKeyHex);
  guard.timeoutMs = 2;
  guard.maxInstructions = 50_000;
  for (let i = 0; i < 2; i++) {
    assert.throws(
      () => guard.checkMcpCall("run_sql", { query: "SELECT 1" }),
      (err) => err instanceof ToolBlockedError && err.decision.rule_id === "GUARDRAIL-LIMIT_EXCEEDED"
    );
  }
  // Automatically recovered to guard-v1!
  guard.timeoutMs = 100;
  guard.maxInstructions = 2_000_000;
  const recovered = guard.checkMcpCall("run_sql", { query: "SELECT id FROM orders LIMIT 5" });
  assert.equal(recovered.allow, true);
  assert.equal(recovered.policy_version, "guardrail-v1");
  assert.ok(guard.registry.prometheusMetrics().includes('qi_rule_auto_rollbacks_total{tenant="mcp-node"} 1'));

  // Shadow Dual-Run over N-API: run v2 in shadow against active v1 without blocking live call
  const v2Src = fs.readFileSync(path.join(repoRoot, "examples", "python_ai_agent_guardrail", "policy_v2.qi"), "utf8");
  const v2Art = rt.compileToArtifact(v2Src, { name: "policy_v2.qi" });
  const v2Env = rt.signArtifact(keys.privatePkcs8Hex, "mcp-node", "guardrail-v2-shadow", v2Art);
  guard.registry.deployShadowSignedArtifact(v2Env, keys.publicKeyHex);
  guard.registry.setShadowConfig("mcp-node", { samplePercent: 100, maxInstructions: 500_000, timeoutMs: 250 });
  const shadowCheck = guard.registry.invoke("mcp-node", "check_tool_call", [{
    tool: "approve_spend",
    target: "",
    payload: "",
    amount_usd: "1250.00",
    quantity: 2,
    ticket_id: "",
    now_utc: "2026-12-07T02:00:00Z",
    expires_utc: "2026-12-08T00:00:00Z",
    classification: "internal",
  }], { timeoutMs: 250, maxInstructions: 500_000 });
  assert.equal(shadowCheck.value.allow, true);
  assert.equal(shadowCheck.shadow.matched, false);
  assert.equal(shadowCheck.shadow.shadow_value.allow, false);
  assert.ok(shadowCheck.shadow.diff_fields.includes("allow"));
  assert.ok(guard.registry.recentShadowDiffs(5).length >= 1);
  guard.registry.promoteShadow("mcp-node");
  const afterPromote = guard.registry.invoke("mcp-node", "check_tool_call", [{
    tool: "approve_spend",
    target: "",
    payload: "",
    amount_usd: "1250.00",
    quantity: 2,
    ticket_id: "",
    now_utc: "2026-12-07T02:00:00Z",
    expires_utc: "2026-12-08T00:00:00Z",
    classification: "internal",
  }], { timeoutMs: 250, maxInstructions: 500_000 });
  assert.equal(afterPromote.value.allow, false);
  assert.equal(afterPromote.value.rule_id, "FIN-V2-005");

  // Zero-JSON QI_BIN_ABI_V1 & QI_JIN_POD_ABI_V1 over N-API
  const binSrc = `
@repr(c, size = 16)
struct Pair {
    a: Int
    b: Int
}
struct GuardOut {
    allow: Bool
    tag: String
}
fun sum_pair(p: Pair) -> Int { return p.a + p.b }
fun check_bin(tool: String, sql: String, strict: Bool) -> GuardOut {
    if strict && string_contains(sql, "DROP") {
        return GuardOut(allow: false, tag: "DENY:" + tool)
    }
    return GuardOut(allow: true, tag: "OK:" + tool)
}
fun main() {}
`;
  const bp = rt.compile(binSrc, { includeStd: "none" });
  try {
    const fnPod = bp.bind("sum_pair");
    const layout = fnPod.podLayout();
    assert.deepEqual(layout, { inBytes: 16, outBytes: 8 });
    const inBuf = Buffer.alloc(16);
    inBuf.writeBigInt64LE(19n, 0);
    inBuf.writeBigInt64LE(23n, 8);
    const outBuf = Buffer.alloc(8);
    fnPod.invokePod(inBuf, outBuf, { maxInstructions: 100_000, timeoutMs: 1000 });
    assert.equal(outBuf.readBigInt64LE(0), 42n);

    // Zero-JSON Batch Frame fast path (`invokeFrameBatch` / `invokePodBatch`)
    const batchN = 512;
    const batchIn = Buffer.alloc(batchN * 16);
    for (let i = 0; i < batchN; i++) {
      batchIn.writeBigInt64LE(BigInt(i * 3), i * 16);
      batchIn.writeBigInt64LE(BigInt(i + 7), i * 16 + 8);
    }
    const batchOut = Buffer.alloc(batchN * 8);
    fnPod.invokeFrameBatch(batchN, batchIn, batchOut, { maxInstructions: 100_000, timeoutMs: 2000 });
    for (let i = 0; i < batchN; i++) {
      assert.equal(batchOut.readBigInt64LE(i * 8), BigInt(i * 4 + 7));
    }

    const fnBin = bp.bind("check_bin");
    const deny = fnBin.invokeBin(["sql", '{"q":"DROP TABLE x"}', true], { maxInstructions: 100_000, timeoutMs: 1000 });
    assert.deepEqual(deny, { allow: false, tag: "DENY:sql" });
    const allow = fnBin.invokeBin(["sql", "SELECT 1", true], { maxInstructions: 100_000, timeoutMs: 1000 });
    assert.deepEqual(allow, { allow: true, tag: "OK:sql" });
    fnPod.close();
    fnBin.close();
  } finally {
    bp.close();
  }
  const regBin = rt.registry();
  try {
    regBin.deploy("t-wire", "v1", binSrc, { includeStd: "none" });
    const inBuf = Buffer.alloc(16);
    inBuf.writeBigInt64LE(100n, 0);
    inBuf.writeBigInt64LE(23n, 8);
    const outBuf = Buffer.alloc(8);
    regBin.invokePod("t-wire", "sum_pair", inBuf, outBuf);
    assert.equal(outBuf.readBigInt64LE(0), 123n);
    const rb = regBin.invokeBin("t-wire", "check_bin", ["db", "DROP", true]);
    assert.deepEqual(rb, { allow: false, tag: "DENY:db" });
  } finally {
    regBin.close();
  }

  // v1.8/v1.9 unified math router & Jin bound bridge over N-API
  const routePga = rt.routeMathOp(8, 64, 3);
  assert.equal(routePga.backend, 3);
  assert.equal(routePga.engineId, 8);
  assert.equal(routePga.status, 0);
  const routeReject = rt.routeMathOp(6, 4096, 64);
  assert.equal(routeReject.backend, 0);
  assert.equal(routeReject.engineId, -1);
  assert.equal(routeReject.status, -101);
  const jinDll = path.resolve(repoRoot, "target", "jin_tier2_math.dll");
  if (fs.existsSync(jinDll)) {
    const jlib = rt.loadJinLibrary(jinDll);
    try {
      assert.equal(jlib.contractSha256Hex().length, 64);
      const sym = jlib.bindPodV1("jin_pod_v1_pga3d_step");
      try {
        const inPga = Buffer.alloc(280);
        inPga.writeBigInt64LE(0x3150544an | (1n << 32n), 0);
        inPga.writeBigInt64LE(14n, 8);
        inPga.writeDoubleLE(1.0, 128);
        inPga.writeDoubleLE(1.0, 192);
        inPga.writeDoubleLE(1.5, 256);
        inPga.writeDoubleLE(-2.5, 264);
        inPga.writeDoubleLE(4.25, 272);
        const outPga = Buffer.alloc(96);
        const slice = sym.invoke(inPga, outPga);
        assert.equal(slice.length, 96);
        assert.ok(Math.abs(slice.readDoubleLE(64) - 1.5) < 1e-12);
        assert.ok(Math.abs(slice.readDoubleLE(72) + 2.5) < 1e-12);
        assert.ok(Math.abs(slice.readDoubleLE(80) - 4.25) < 1e-12);
        assert.ok(Math.abs(slice.readDoubleLE(88)) < 1e-15);
      } finally {
        sym.close();
      }
    } finally {
      jlib.close();
    }
  }
} finally {
  guard.close();
}

assert.equal(liveHandleCount(), 0n, `handle leak detected: ${liveHandleCount()}`);
console.log(`NODE_NAPI_SDK_OK abi=${rt.abiVersion} live_handles=${liveHandleCount()}`);
