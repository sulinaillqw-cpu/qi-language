using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;

namespace QiRuntimeSdk;

[StructLayout(LayoutKind.Sequential)]
internal struct QiByteBuffer
{
    public IntPtr Ptr;
    public UIntPtr Len;
    public UIntPtr Cap;
}

internal static partial class NativeMethods
{
    private const string LibName = "qi_runtime_capi";

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern uint qi_runtime_abi_version();

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern QiByteBuffer qi_runtime_compile(
        byte[] reqJsonPtr,
        UIntPtr reqJsonLen,
        out long programHandleOut
    );

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern QiByteBuffer qi_runtime_load_artifact(
        byte[] artifactPtr,
        UIntPtr artifactLen,
        out long programHandleOut
    );

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern QiByteBuffer qi_runtime_bind_function(
        long programHandle,
        byte[] fnNamePtr,
        UIntPtr fnNameLen,
        byte[]? sigJsonPtr,
        UIntPtr sigJsonLen,
        out long fnHandleOut
    );

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern long qi_runtime_cancel_token_create();

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern int qi_runtime_cancel_token_cancel(long cancelHandle);

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern int qi_runtime_cancel_token_is_cancelled(long cancelHandle);

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern int qi_runtime_cancel_token_free(long cancelHandle);

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern QiByteBuffer qi_runtime_invoke(
        long programHandle,
        long fnHandle,
        byte[] argsJsonPtr,
        UIntPtr argsJsonLen,
        byte[]? limitsJsonPtr,
        UIntPtr limitsJsonLen,
        long cancelHandle
    );

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern int qi_runtime_program_free(long programHandle);

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern int qi_runtime_function_free(long fnHandle);

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern ulong qi_runtime_live_handle_count();

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern void qi_runtime_buffer_free(QiByteBuffer buffer);
}

public class QiRuntimeException : Exception
{
    public string Outcome { get; }
    public string Stage { get; }
    public string Code { get; }

    public QiRuntimeException(string outcome, string stage, string code, string message)
        : base($"[{stage}:{code}] {message}")
    {
        Outcome = outcome;
        Stage = stage;
        Code = code;
    }
}

public sealed class QiCancelToken : IDisposable
{
    private long _handle;

    internal QiCancelToken()
    {
        _handle = NativeMethods.qi_runtime_cancel_token_create();
        if (_handle <= 0)
            throw new QiRuntimeException("resource_error", "init", "CancelCreateFailed", "Failed to create cancel token");
    }

    internal long Handle => _handle;
    public void Cancel()
    {
        if (_handle > 0) NativeMethods.qi_runtime_cancel_token_cancel(_handle);
    }

    public bool IsCancelled => _handle > 0 && NativeMethods.qi_runtime_cancel_token_is_cancelled(_handle) == 1;

    public void Dispose()
    {
        var h = Interlocked.Exchange(ref _handle, 0);
        if (h > 0) NativeMethods.qi_runtime_cancel_token_free(h);
        GC.SuppressFinalize(this);
    }

    ~QiCancelToken() => Dispose();
}

public sealed class QiBoundFunction : IDisposable
{
    private readonly long _programHandle;
    private long _fnHandle;

    internal QiBoundFunction(long programHandle, long fnHandle)
    {
        _programHandle = programHandle;
        _fnHandle = fnHandle;
    }

    public JsonDocument Invoke(
        object? args = null,
        long? timeoutMs = null,
        long? maxInstructions = null,
        QiCancelToken? cancelToken = null
    )
    {
        if (_fnHandle <= 0)
            throw new ObjectDisposedException(nameof(QiBoundFunction));
        var argsBytes = JsonSerializer.SerializeToUtf8Bytes(args ?? Array.Empty<object>());
        byte[]? limitsBytes = null;
        if (timeoutMs.HasValue || maxInstructions.HasValue)
        {
            var dict = new Dictionary<string, object>();
            if (timeoutMs.HasValue) dict["timeout_ms"] = timeoutMs.Value;
            if (maxInstructions.HasValue) dict["max_instructions"] = maxInstructions.Value;
            limitsBytes = JsonSerializer.SerializeToUtf8Bytes(dict);
        }
        var doc = QiRuntime.TakeJson(NativeMethods.qi_runtime_invoke(
            _programHandle,
            _fnHandle,
            argsBytes,
            (UIntPtr)argsBytes.Length,
            limitsBytes,
            (UIntPtr)(limitsBytes?.Length ?? 0),
            cancelToken?.Handle ?? 0
        ));
        if (!doc.RootElement.TryGetProperty("ok", out var okProp) || !okProp.GetBoolean())
        {
            var err = QiRuntime.BuildException(doc.RootElement);
            doc.Dispose();
            throw err;
        }
        return doc;
    }

    public void Dispose()
    {
        var h = Interlocked.Exchange(ref _fnHandle, 0);
        if (h > 0) NativeMethods.qi_runtime_function_free(h);
        GC.SuppressFinalize(this);
    }

    ~QiBoundFunction() => Dispose();
}

public sealed class QiProgram : IDisposable
{
    private long _handle;
    private readonly List<QiBoundFunction> _functions = new();

    internal QiProgram(long handle) => _handle = handle;

    public QiBoundFunction Bind(string name)
    {
        if (_handle <= 0)
            throw new ObjectDisposedException(nameof(QiProgram));
        var nameBytes = Encoding.UTF8.GetBytes(name);
        using var doc = QiRuntime.TakeJson(NativeMethods.qi_runtime_bind_function(
            _handle,
            nameBytes,
            (UIntPtr)nameBytes.Length,
            null,
            UIntPtr.Zero,
            out var fnHandle
        ));
        if (!doc.RootElement.TryGetProperty("ok", out var okProp) || !okProp.GetBoolean() || fnHandle <= 0)
            throw QiRuntime.BuildException(doc.RootElement);
        var bound = new QiBoundFunction(_handle, fnHandle);
        _functions.Add(bound);
        return bound;
    }

    public void Dispose()
    {
        foreach (var fn in _functions) fn.Dispose();
        _functions.Clear();
        var h = Interlocked.Exchange(ref _handle, 0);
        if (h > 0) NativeMethods.qi_runtime_program_free(h);
        GC.SuppressFinalize(this);
    }

    ~QiProgram() => Dispose();
}

public sealed class QiRuntime
{
    static QiRuntime()
    {
        NativeLibrary.SetDllImportResolver(typeof(QiRuntime).Assembly, (name, _, _) =>
        {
            if (name != "qi_runtime_capi") return IntPtr.Zero;
            var env = Environment.GetEnvironmentVariable("QI_RUNTIME_CAPI_LIB");
            if (!string.IsNullOrEmpty(env) && File.Exists(env))
                return NativeLibrary.Load(env);
            var libFile = OperatingSystem.IsWindows() ? "qi_runtime_capi.dll"
                : OperatingSystem.IsMacOS() ? "libqi_runtime_capi.dylib"
                : "libqi_runtime_capi.so";
            var dir = new DirectoryInfo(AppContext.BaseDirectory);
            while (dir != null)
            {
                foreach (var profile in new[] { "release", "debug" })
                {
                    var candidate = Path.Combine(dir.FullName, "target", profile, libFile);
                    if (File.Exists(candidate))
                        return NativeLibrary.Load(candidate);
                }
                dir = dir.Parent;
            }
            return NativeLibrary.Load(libFile);
        });
    }

    public uint AbiVersion => NativeMethods.qi_runtime_abi_version();
    public ulong LiveHandleCount() => NativeMethods.qi_runtime_live_handle_count();
    public QiCancelToken CreateCancelToken() => new();

    public QiProgram Compile(string source, string name = "src/main.qi", string includeStd = "auto")
    {
        var req = JsonSerializer.SerializeToUtf8Bytes(new { name, source, include_std = includeStd });
        using var doc = TakeJson(NativeMethods.qi_runtime_compile(req, (UIntPtr)req.Length, out var handle));
        if (!doc.RootElement.TryGetProperty("ok", out var okProp) || !okProp.GetBoolean() || handle <= 0)
            throw BuildException(doc.RootElement);
        return new QiProgram(handle);
    }

    internal static JsonDocument TakeJson(QiByteBuffer buffer)
    {
        try
        {
            if (buffer.Ptr == IntPtr.Zero || buffer.Len == UIntPtr.Zero)
                return JsonDocument.Parse("{}");
            var len = checked((int)buffer.Len);
            var bytes = new byte[len];
            Marshal.Copy(buffer.Ptr, bytes, 0, len);
            return JsonDocument.Parse(bytes);
        }
        finally
        {
            NativeMethods.qi_runtime_buffer_free(buffer);
        }
    }

    internal static QiRuntimeException BuildException(JsonElement root)
    {
        var outcome = root.TryGetProperty("outcome", out var o) ? o.GetString() ?? "error" : "error";
        var stage = root.TryGetProperty("stage", out var s) ? s.GetString() ?? "unknown" : "unknown";
        var code = root.TryGetProperty("code", out var c) ? c.GetString() ?? "Error" : "Error";
        var msg = root.TryGetProperty("message", out var m) ? m.GetString() ?? "unknown error" : "unknown error";
        return new QiRuntimeException(outcome, stage, code, msg);
    }
}
