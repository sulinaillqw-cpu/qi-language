"""Native SDK smoke + errors, independent of the archived Rust library."""
import sys
from pathlib import Path
from qi_runtime import QiRuntime, QiRuntimeError, QiInvocationError, live_handle_count

def main():
    dll = sys.argv[1] if len(sys.argv) > 1 else None
    runtime = QiRuntime(dll)
    assert Path(runtime._lib._name).name in ("qi_runtime_jin.dll", "libqi_runtime_jin.so", "libqi_runtime_jin.dylib")
    assert runtime.abi_version == 1
    assert live_handle_count(dll) == 0
    source = "公开 函数 计算(甲: 整数, 乙: 整数) -> 整数 { 返回 甲 + 乙 }"
    with runtime.compile(source) as program:
        fn = program.bind("计算")
        assert fn.invoke([17, 25])["value"] == 42
        assert fn.invoke_bin([10, 11]) == 21
        try:
            fn.invoke(["bad", 1])
        except QiInvocationError:
            pass
        else:
            raise AssertionError("bad argument accepted")
        with runtime.cancel_token() as token:
            token.cancel()
            assert token.is_cancelled()
            try:
                fn.invoke([1, 2], cancel_token=token)
            except QiInvocationError as exc:
                assert exc.outcome == "cancelled", exc
            else:
                raise AssertionError("cancelled call succeeded")
    with runtime.load_artifact(runtime.compile_to_artifact(source)) as program:
        assert program.bind("计算").invoke_bin([30, 12]) == 42
    try:
        runtime.compile('pub fun score() -> Int { return "wrong" }')
    except QiRuntimeError:
        pass
    else:
        raise AssertionError("compile error not reported")
    assert live_handle_count(dll) == 0
    print("NATIVE_PYTHON_OK ABI=1 live_handles=0")

if __name__ == "__main__":
    main()
