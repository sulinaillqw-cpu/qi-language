# Qi Runtime Java JNI SDK (`dev.qi:qi-runtime`)

Zero-dependency Java 8+ JNI SDK backed by `crates/qi_runtime_jni`.

## Compile & Run Verification

```bash
cargo build --release -j 2 -p qi_runtime_jni --offline
javac -d sdk/java/out sdk/java/src/dev/qi/runtime/*.java
java -cp sdk/java/out dev.qi.runtime.QiSmokeTest
```
