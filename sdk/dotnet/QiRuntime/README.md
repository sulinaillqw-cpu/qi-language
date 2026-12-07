# Qi Runtime .NET SDK (`Qi.Runtime`)

Zero-dependency .NET 9 P/Invoke SDK backed by `crates/qi_runtime_capi`.

## Run Verification

```powershell
$env:PATH = 'C:\Users\Xiao Lin\.cargo\bin;' + $env:PATH
cargo build --release -j 2 -p qi_runtime_capi --offline
dotnet run --project F:\qi语言\sdk\dotnet\QiRuntime\QiRuntime.csproj
```
