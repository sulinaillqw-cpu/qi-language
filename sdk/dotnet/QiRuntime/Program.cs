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
    using var ok = calcFn.Invoke(new object[] { "199.95", "0.13" }, timeoutMs: 50, maxInstructions: 500_000);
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

var finalHandles = rt.LiveHandleCount();
if (finalHandles != baseHandles)
    throw new Exception($"Handle leak detected: base={baseHandles}, final={finalHandles}");

Console.WriteLine($"DOTNET_SDK_OK abi={rt.AbiVersion} live_handles={finalHandles}");
