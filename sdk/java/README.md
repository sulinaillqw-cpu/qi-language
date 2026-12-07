# Qi Runtime Java JNI SDK (`dev.qi:qi-runtime`)

Zero-dependency Java 8+ JNI SDK backed by `crates/qi_runtime_jni`.

## Compile & Run Verification

```powershell
$env:PATH = 'C:\Users\Xiao Lin\.cargo\bin;' + $env:PATH
cargo build --release -j 2 -p qi_runtime_jni --offline
javac -d F:\qi语言\sdk\java\out F:\qi语言\sdk\java\src\dev\qi\runtime\*.java
java -cp F:\qi语言\sdk\java\out dev.qi.runtime.QiSmokeTest
```
