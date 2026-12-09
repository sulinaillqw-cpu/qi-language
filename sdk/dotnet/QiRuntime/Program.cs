using QiRuntimeSdk;

var rt = new QiRuntime();
if (rt.AbiVersion != 1) throw new Exception("Unexpected ABI version");
var baseHandles = rt.LiveHandleCount();

const string ruleSource = """
import qi_std.decimal as dec

fun calc_tax(amount: String, rate: String) -> String {
    match dec.parse(amount) {
        dec.DecimalResult::Ok(a) => {
            match dec.parse(rate) {
                dec.DecimalResult::Ok(r) => {
                    match dec.mul(a, r, 2, dec.RoundingMode::HalfUp) {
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

fun spin(seed: Int) -> Int {
    let x = seed
    while true { x = x + 1 }
    return x
}

fun main() {}
""";

using (var prog = rt.Compile(ruleSource))
using (var calcFn = prog.Bind("calc_tax"))
using (var spinFn = prog.Bind("spin"))
{
    using var ok = calcFn.Invoke(new object[] { "199.95", "0.13" }, timeoutMs: 250, maxInstructions: 500_000);
    var tax = ok.RootElement.GetProperty("value").GetString();
    if (tax != "25.99") throw new Exception($"Unexpected tax result: {tax}");

    var tripped = false;
    try
    {
        using var _ = spinFn.Invoke(new object[] { 1 }, timeoutMs: 2, maxInstructions: 500_000);
    }
    catch (QiRuntimeException ex) when (ex.Outcome == "limit_exceeded")
    {
        tripped = true;
    }
    if (!tripped) throw new Exception("Expected limit_exceeded for infinite loop");

    using var tok = rt.CreateCancelToken();
    tok.Cancel();
    var cancelled = false;
    try
    {
        using var _ = calcFn.Invoke(new object[] { "10.00", "0.10" }, cancelToken: tok);
    }
    catch (QiRuntimeException ex) when (ex.Outcome == "cancelled")
    {
        cancelled = true;
    }
    if (!cancelled) throw new Exception("Expected cancelled outcome");
}

for (int i = 0; i < 100; i++)
{
    using var p = rt.Compile("fun inc(x: Int) -> Int { return x + 1 }\nfun main() {}");
    using var f = p.Bind("inc");
    using var r = f.Invoke(new object[] { i }, timeoutMs: 20);
    if (r.RootElement.GetProperty("value").GetInt64() != i + 1)
        throw new Exception("Cycle mismatch");
}

// Multi-tenant Ed25519 signed .lybc zero-compile hot-swap + tamper check + health auto-rollback
var (privHex, pubHex) = rt.Keygen();
var v1Art = rt.CompileToArtifact(ruleSource, name: "tax_v1.qi", includeStd: "auto");
var badArt = rt.CompileToArtifact(
    "fun calc_tax(amount: String, rate: String) -> String { let x = 0\nwhile true { x = x + 1 }\nreturn amount }\nfun main() {}",
    name: "tax_bad.qi",
    includeStd: "none"
);
using var envV1 = rt.SignArtifact(privHex, "erp-dotnet", "tax-v1", v1Art);
using var envBad = rt.SignArtifact(privHex, "erp-dotnet", "tax-v2-bad", badArt);

using (var reg = rt.CreateRegistry())
{
    // Verify tampered envelope rejected before decode
    var rawEnv = envV1.RootElement.GetRawText();
    var tamperedJson = rawEnv.Replace("\"tax-v1\"", "\"tax-tampered\"");
    using var tamperedDoc = System.Text.Json.JsonDocument.Parse(tamperedJson);
    var tamperBlocked = false;
    try
    {
        using var _ = reg.DeploySignedArtifact(tamperedDoc.RootElement, pubHex);
    }
    catch (QiRuntimeException)
    {
        tamperBlocked = true;
    }
    if (!tamperBlocked) throw new Exception("Expected tampered signed artifact rejection");

    reg.SetAutoRollback("erp-dotnet", maxConsecutiveFailures: 2);
    using (var d1 = reg.DeploySignedArtifact(envV1.RootElement, pubHex))
    {
        if (d1.RootElement.GetProperty("deployment").GetProperty("rule_version").GetString() != "tax-v1")
            throw new Exception("Unexpected deployed version");
    }

    using (var r1 = reg.Invoke("erp-dotnet", "calc_tax", new object[] { "199.95", "0.13" }, timeoutMs: 250, maxInstructions: 500_000))
    {
        if (r1.RootElement.GetProperty("value").GetString() != "25.99")
            throw new Exception("Unexpected v1 tax");
    }

    // Deploy defective v2 -> 2 consecutive 2ms timeouts trigger automatic rollback to tax-v1
    using (var _ = reg.DeploySignedArtifact(envBad.RootElement, pubHex)) { }
    for (int attempt = 0; attempt < 2; attempt++)
    {
        var hit = false;
        try
        {
            using var _ = reg.Invoke("erp-dotnet", "calc_tax", new object[] { "199.95", "0.13" }, timeoutMs: 2, maxInstructions: 50_000);
        }
        catch (QiRuntimeException ex) when (ex.Outcome == "limit_exceeded")
        {
            hit = true;
        }
        if (!hit) throw new Exception($"Expected limit_exceeded on attempt {attempt}");
    }

    // Next call automatically executes on restored healthy tax-v1
    using (var rec = reg.Invoke("erp-dotnet", "calc_tax", new object[] { "199.95", "0.13" }, timeoutMs: 250, maxInstructions: 500_000))
    {
        if (rec.RootElement.GetProperty("rule_version").GetString() != "tax-v1" ||
            rec.RootElement.GetProperty("value").GetString() != "25.99")
            throw new Exception("Auto-rollback did not restore tax-v1");
    }

    var prom = reg.PrometheusMetrics();
    if (!prom.Contains("qi_rule_auto_rollbacks_total{tenant=\"erp-dotnet\"} 1"))
        throw new Exception($"Missing auto-rollback metric:\n{prom}");
    using var audits = reg.RecentAudits(10);
    if (audits.RootElement.GetProperty("audits").GetArrayLength() == 0)
        throw new Exception("Expected non-empty audits");

    // Shadow Dual-Run parity over .NET P/Invoke
    using (var _ = reg.DeployShadow("erp-dotnet", "tax-v2-shadow",
        "fun calc_tax(amount: String, rate: String) -> String { return \"29.99\" }\nfun main() {}", includeStd: "none")) { }
    reg.SetShadowConfig("erp-dotnet", samplePercent: 100, maxInstructions: 100_000, timeoutMs: 100);
    using (var shCall = reg.Invoke("erp-dotnet", "calc_tax", new object[] { "199.95", "0.13" }, timeoutMs: 250, maxInstructions: 500_000))
    {
        if (shCall.RootElement.GetProperty("value").GetString() != "25.99")
            throw new Exception("Shadow altered active .NET result");
        var sh = shCall.RootElement.GetProperty("shadow");
        if (sh.GetProperty("matched").GetBoolean() || sh.GetProperty("shadow_value").GetString() != "29.99")
            throw new Exception("Unexpected .NET shadow comparison");
    }
    using (var _ = reg.PromoteShadow("erp-dotnet")) { }
    using (var afterPromote = reg.Invoke("erp-dotnet", "calc_tax", new object[] { "199.95", "0.13" }, timeoutMs: 250, maxInstructions: 500_000))
    {
        if (afterPromote.RootElement.GetProperty("value").GetString() != "29.99")
            throw new Exception("PromoteShadow failed in .NET SDK");
    }

    // Zero-JSON QI_BIN_ABI_V1 & QI_JIN_POD_ABI_V1 over .NET P/Invoke
    var binTax = reg.InvokeBin("erp-dotnet", "calc_tax", new object?[] { "199.95", "0.13" }, maxInstructions: 500_000, timeoutMs: 250);
    if ((string?)binTax != "29.99")
        throw new Exception($"Unexpected .NET InvokeBin result: {binTax}");
}

using (var podProg = rt.Compile("@repr(c, size = 16)\nstruct Pair {\n    a: Int\n    b: Int\n}\nfun sum_pair(p: Pair) -> Int { return p.a + p.b }\nfun main() {}", includeStd: "none"))
using (var sumFn = podProg.Bind("sum_pair"))
{
    var (inB, outB) = sumFn.PodLayout();
    if (inB != 16 || outB != 8) throw new Exception($"Unexpected POD layout {inB}/{outB}");
    var inBuf = new byte[16];
    System.Buffers.Binary.BinaryPrimitives.WriteInt64LittleEndian(inBuf.AsSpan(0, 8), 19);
    System.Buffers.Binary.BinaryPrimitives.WriteInt64LittleEndian(inBuf.AsSpan(8, 8), 23);
    var outBuf = sumFn.InvokePod(inBuf, 8, maxInstructions: 100_000, timeoutMs: 1000);
    if (System.Buffers.Binary.BinaryPrimitives.ReadInt64LittleEndian(outBuf) != 42)
        throw new Exception("Unexpected .NET InvokePod result");
}

var finalHandles = rt.LiveHandleCount();
if (finalHandles != baseHandles)
    throw new Exception($"Handle leak detected: base={baseHandles}, final={finalHandles}");

Console.WriteLine($"DOTNET_SDK_OK abi={rt.AbiVersion} live_handles={finalHandles}");
