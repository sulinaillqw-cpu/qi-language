# Qi Runtime .NET SDK (`Qi.Runtime`)

Zero-dependency .NET 9 P/Invoke SDK backed by `crates/qi_runtime_capi`.

## Run Verification

```bash
cargo build --release -j 2 -p qi_runtime_capi --offline
dotnet run --project sdk/dotnet/QiRuntime/QiRuntime.csproj
```
