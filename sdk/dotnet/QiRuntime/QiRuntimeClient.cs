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
    public static extern QiByteBuffer qi_runtime_compile_to_artifact(
        byte[] reqJsonPtr,
        UIntPtr reqJsonLen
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
    public static extern long qi_runtime_registry_create();

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern QiByteBuffer qi_runtime_registry_deploy(
        long registryHandle,
        byte[] reqJsonPtr,
        UIntPtr reqJsonLen
    );

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern QiByteBuffer qi_runtime_registry_set_policy(
        long registryHandle,
        byte[] reqJsonPtr,
        UIntPtr reqJsonLen
    );

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern QiByteBuffer qi_runtime_registry_rollback(
        long registryHandle,
        byte[] tenantUtf8,
        UIntPtr tenantLen
    );

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern QiByteBuffer qi_runtime_registry_invoke(
        long registryHandle,
        byte[] reqJsonPtr,
        UIntPtr reqJsonLen,
        long cancelHandle
    );

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern QiByteBuffer qi_runtime_registry_metrics(long registryHandle);

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern QiByteBuffer qi_runtime_registry_audits(long registryHandle, UIntPtr limit);

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern int qi_runtime_registry_free(long registryHandle);

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern QiByteBuffer qi_runtime_keygen();

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern QiByteBuffer qi_runtime_sign_rule(byte[] reqJsonPtr, UIntPtr reqJsonLen);

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern ulong qi_runtime_live_handle_count();

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern void qi_runtime_buffer_free(QiByteBuffer buffer);

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern int qi_runtime_function_pod_layout(
        long fnHandle,
        out UIntPtr outInBytes,
        out UIntPtr outOutBytes
    );

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern int qi_runtime_invoke_pod(
        long fnHandle,
        byte[]? inPtr,
        UIntPtr inLen,
        byte[]? outPtr,
        UIntPtr outCap,
        out UIntPtr outLenWritten,
        ulong maxInstructions,
        ulong timeoutMs,
        long cancelHandle
    );

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern int qi_runtime_registry_invoke_pod(
        long registryHandle,
        byte[] tenantPtr,
        UIntPtr tenantLen,
        byte[] fnNamePtr,
        UIntPtr fnNameLen,
        byte[]? inPtr,
        UIntPtr inLen,
        byte[]? outPtr,
        UIntPtr outCap,
        out UIntPtr outLenWritten,
        ulong maxInstructions,
        ulong timeoutMs,
        long cancelHandle
    );

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern QiByteBuffer qi_runtime_invoke_bin(
        long fnHandle,
        byte[] argsBinPtr,
        UIntPtr argsBinLen,
        ulong maxInstructions,
        ulong timeoutMs,
        long cancelHandle
    );

    [DllImport(LibName, CallingConvention = CallingConvention.Cdecl)]
    public static extern QiByteBuffer qi_runtime_registry_invoke_bin(
        long registryHandle,
        byte[] tenantPtr,
        UIntPtr tenantLen,
        byte[] fnNamePtr,
        UIntPtr fnNameLen,
        byte[] argsBinPtr,
        UIntPtr argsBinLen,
        ulong maxInstructions,
        ulong timeoutMs,
        long cancelHandle
    );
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

    public (int InBytes, int OutBytes) PodLayout()
    {
        if (_fnHandle <= 0) throw new ObjectDisposedException(nameof(QiBoundFunction));
        var rc = NativeMethods.qi_runtime_function_pod_layout(_fnHandle, out var inB, out var outB);
        if (rc != 0) throw new QiRuntimeException("invalid_input", "pod", $"QI_POD_{rc}", $"pod layout failed ({rc})");
        return (checked((int)inB), checked((int)outB));
    }

    public byte[] InvokePod(byte[] inBytes, int outCap, ulong maxInstructions = 0, ulong timeoutMs = 0, QiCancelToken? cancelToken = null)
    {
        if (_fnHandle <= 0) throw new ObjectDisposedException(nameof(QiBoundFunction));
        var outBuf = outCap > 0 ? new byte[outCap] : Array.Empty<byte>();
        var rc = NativeMethods.qi_runtime_invoke_pod(
            _fnHandle,
            inBytes.Length > 0 ? inBytes : null,
            (UIntPtr)inBytes.Length,
            outCap > 0 ? outBuf : null,
            (UIntPtr)outCap,
            out var written,
            maxInstructions,
            timeoutMs,
            cancelToken?.Handle ?? 0
        );
        if (rc != 0) throw new QiRuntimeException("source_failure", "pod", $"QI_POD_{rc}", $"qi_runtime_invoke_pod failed ({rc})");
        var w = checked((int)written);
        return w == outBuf.Length ? outBuf : outBuf[..w];
    }

    public object? InvokeBin(object?[]? args = null, ulong maxInstructions = 0, ulong timeoutMs = 0, QiCancelToken? cancelToken = null)
    {
        if (_fnHandle <= 0) throw new ObjectDisposedException(nameof(QiBoundFunction));
        var frame = QiWire.EncodeArgs(args);
        var raw = QiRuntime.TakeBytes(NativeMethods.qi_runtime_invoke_bin(
            _fnHandle,
            frame,
            (UIntPtr)frame.Length,
            maxInstructions,
            timeoutMs,
            cancelToken?.Handle ?? 0
        ));
        return QiWire.DecodeResponse(raw);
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
    public QiRuleRegistry CreateRegistry() => new();

    public QiProgram Compile(string source, string name = "src/main.qi", string includeStd = "auto")
    {
        var req = JsonSerializer.SerializeToUtf8Bytes(new { name, source, include_std = includeStd });
        using var doc = TakeJson(NativeMethods.qi_runtime_compile(req, (UIntPtr)req.Length, out var handle));
        if (!doc.RootElement.TryGetProperty("ok", out var okProp) || !okProp.GetBoolean() || handle <= 0)
            throw BuildException(doc.RootElement);
        return new QiProgram(handle);
    }

    public byte[] CompileToArtifact(string source, string name = "src/main.qi", string includeStd = "auto")
    {
        var req = JsonSerializer.SerializeToUtf8Bytes(new { name, source, include_std = includeStd });
        using var doc = TakeJson(NativeMethods.qi_runtime_compile_to_artifact(req, (UIntPtr)req.Length));
        if (!doc.RootElement.TryGetProperty("ok", out var okProp) || !okProp.GetBoolean())
            throw BuildException(doc.RootElement);
        var hex = doc.RootElement.GetProperty("artifact_hex").GetString() ?? "";
        return Convert.FromHexString(hex);
    }

    public QiProgram LoadArtifact(byte[] artifactBytes)
    {
        using var doc = TakeJson(NativeMethods.qi_runtime_load_artifact(artifactBytes, (UIntPtr)artifactBytes.Length, out var handle));
        if (!doc.RootElement.TryGetProperty("ok", out var okProp) || !okProp.GetBoolean() || handle <= 0)
            throw BuildException(doc.RootElement);
        return new QiProgram(handle);
    }

    public (string PrivatePkcs8Hex, string PublicKeyHex) Keygen()
    {
        using var doc = TakeJson(NativeMethods.qi_runtime_keygen());
        if (!doc.RootElement.TryGetProperty("ok", out var okProp) || !okProp.GetBoolean())
            throw BuildException(doc.RootElement);
        return (
            doc.RootElement.GetProperty("private_pkcs8_hex").GetString()!,
            doc.RootElement.GetProperty("public_key_hex").GetString()!
        );
    }

    public JsonDocument SignRule(
        string privatePkcs8Hex,
        string tenantId,
        string ruleVersion,
        string payloadUtf8,
        string payloadKind = "sources")
    {
        var req = JsonSerializer.SerializeToUtf8Bytes(new
        {
            private_pkcs8_hex = privatePkcs8Hex,
            tenant_id = tenantId,
            rule_version = ruleVersion,
            payload_kind = payloadKind,
            payload_utf8 = payloadUtf8
        });
        using var doc = TakeJson(NativeMethods.qi_runtime_sign_rule(req, (UIntPtr)req.Length));
        if (!doc.RootElement.TryGetProperty("ok", out var okProp) || !okProp.GetBoolean())
            throw BuildException(doc.RootElement);
        return JsonDocument.Parse(doc.RootElement.GetProperty("envelope").GetRawText());
    }

    public JsonDocument SignArtifact(
        string privatePkcs8Hex,
        string tenantId,
        string ruleVersion,
        byte[] artifactBytes)
    {
        return SignRule(
            privatePkcs8Hex,
            tenantId,
            ruleVersion,
            Convert.ToHexString(artifactBytes).ToLowerInvariant(),
            "artifact_hex"
        );
    }

    internal static byte[] TakeBytes(QiByteBuffer buffer)
    {
        try
        {
            if (buffer.Ptr == IntPtr.Zero || buffer.Len == UIntPtr.Zero)
                return Array.Empty<byte>();
            var len = checked((int)buffer.Len);
            var bytes = new byte[len];
            Marshal.Copy(buffer.Ptr, bytes, 0, len);
            return bytes;
        }
        finally
        {
            NativeMethods.qi_runtime_buffer_free(buffer);
        }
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

public sealed class QiRuleRegistry : IDisposable
{
    private long _handle;

    internal QiRuleRegistry()
    {
        _handle = NativeMethods.qi_runtime_registry_create();
        if (_handle <= 0)
            throw new QiRuntimeException("resource_error", "init", "RegistryCreateFailed", "Failed to create registry");
    }

    public JsonDocument Deploy(string tenantId, string ruleVersion, string source, string includeStd = "auto")
    {
        EnsureOpen();
        var req = JsonSerializer.SerializeToUtf8Bytes(new
        {
            mode = "sources",
            tenant_id = tenantId,
            rule_version = ruleVersion,
            name = "src/main.qi",
            source,
            include_std = includeStd
        });
        var doc = QiRuntime.TakeJson(NativeMethods.qi_runtime_registry_deploy(_handle, req, (UIntPtr)req.Length));
        if (!doc.RootElement.TryGetProperty("ok", out var ok) || !ok.GetBoolean())
        {
            using (doc) throw QiRuntime.BuildException(doc.RootElement);
        }
        return doc;
    }

    public JsonDocument DeployArtifact(string tenantId, string ruleVersion, byte[] artifactBytes)
    {
        EnsureOpen();
        var req = JsonSerializer.SerializeToUtf8Bytes(new
        {
            mode = "artifact_hex",
            tenant_id = tenantId,
            rule_version = ruleVersion,
            artifact_hex = Convert.ToHexString(artifactBytes).ToLowerInvariant()
        });
        var doc = QiRuntime.TakeJson(NativeMethods.qi_runtime_registry_deploy(_handle, req, (UIntPtr)req.Length));
        if (!doc.RootElement.TryGetProperty("ok", out var ok) || !ok.GetBoolean())
        {
            using (doc) throw QiRuntime.BuildException(doc.RootElement);
        }
        return doc;
    }

    public JsonDocument DeploySignedArtifact(JsonElement envelope, string trustedPublicKeyHex, string slot = "active")
    {
        EnsureOpen();
        var req = JsonSerializer.SerializeToUtf8Bytes(new
        {
            mode = "signed_artifact",
            slot,
            envelope,
            trusted_public_key_hex = trustedPublicKeyHex
        });
        var doc = QiRuntime.TakeJson(NativeMethods.qi_runtime_registry_deploy(_handle, req, (UIntPtr)req.Length));
        if (!doc.RootElement.TryGetProperty("ok", out var ok) || !ok.GetBoolean())
        {
            using (doc) throw QiRuntime.BuildException(doc.RootElement);
        }
        return doc;
    }

    public JsonDocument DeployShadow(string tenantId, string ruleVersion, string source, string includeStd = "auto")
    {
        EnsureOpen();
        var req = JsonSerializer.SerializeToUtf8Bytes(new
        {
            mode = "sources",
            slot = "shadow",
            tenant_id = tenantId,
            rule_version = ruleVersion,
            name = "src/main.qi",
            source,
            include_std = includeStd
        });
        var doc = QiRuntime.TakeJson(NativeMethods.qi_runtime_registry_deploy(_handle, req, (UIntPtr)req.Length));
        if (!doc.RootElement.TryGetProperty("ok", out var ok) || !ok.GetBoolean())
        {
            using (doc) throw QiRuntime.BuildException(doc.RootElement);
        }
        return doc;
    }

    public JsonDocument DeployShadowSignedArtifact(JsonElement envelope, string trustedPublicKeyHex)
        => DeploySignedArtifact(envelope, trustedPublicKeyHex, "shadow");

    public void SetShadowConfig(string tenantId, byte samplePercent = 100, ulong? maxInstructions = null, ulong? timeoutMs = null)
    {
        EnsureOpen();
        var shadow = new Dictionary<string, object> { ["sample_percent"] = samplePercent };
        if (maxInstructions.HasValue) shadow["max_instructions"] = maxInstructions.Value;
        if (timeoutMs.HasValue) shadow["timeout_ms"] = timeoutMs.Value;
        var req = JsonSerializer.SerializeToUtf8Bytes(new { tenant_id = tenantId, shadow });
        using var doc = QiRuntime.TakeJson(NativeMethods.qi_runtime_registry_set_policy(_handle, req, (UIntPtr)req.Length));
        if (!doc.RootElement.TryGetProperty("ok", out var ok) || !ok.GetBoolean())
            throw QiRuntime.BuildException(doc.RootElement);
    }

    public JsonDocument PromoteShadow(string tenantId)
    {
        EnsureOpen();
        var req = JsonSerializer.SerializeToUtf8Bytes(new { mode = "promote_shadow", tenant_id = tenantId });
        var doc = QiRuntime.TakeJson(NativeMethods.qi_runtime_registry_deploy(_handle, req, (UIntPtr)req.Length));
        if (!doc.RootElement.TryGetProperty("ok", out var ok) || !ok.GetBoolean())
        {
            using (doc) throw QiRuntime.BuildException(doc.RootElement);
        }
        return doc;
    }

    public bool ClearShadow(string tenantId)
    {
        EnsureOpen();
        var req = JsonSerializer.SerializeToUtf8Bytes(new { mode = "clear_shadow", tenant_id = tenantId });
        using var doc = QiRuntime.TakeJson(NativeMethods.qi_runtime_registry_deploy(_handle, req, (UIntPtr)req.Length));
        if (!doc.RootElement.TryGetProperty("ok", out var ok) || !ok.GetBoolean())
            throw QiRuntime.BuildException(doc.RootElement);
        return doc.RootElement.TryGetProperty("cleared", out var c) && c.GetBoolean();
    }

    public void SetAutoRollback(
        string tenantId,
        ulong maxConsecutiveFailures = 2,
        bool rollbackOnLimitExceeded = true,
        bool rollbackOnSourceFailure = true)
    {
        EnsureOpen();
        var req = JsonSerializer.SerializeToUtf8Bytes(new
        {
            tenant_id = tenantId,
            max_consecutive_failures = maxConsecutiveFailures,
            rollback_on_limit_exceeded = rollbackOnLimitExceeded,
            rollback_on_source_failure = rollbackOnSourceFailure
        });
        using var doc = QiRuntime.TakeJson(NativeMethods.qi_runtime_registry_set_policy(_handle, req, (UIntPtr)req.Length));
        if (!doc.RootElement.TryGetProperty("ok", out var ok) || !ok.GetBoolean())
            throw QiRuntime.BuildException(doc.RootElement);
    }

    public JsonDocument Rollback(string tenantId)
    {
        EnsureOpen();
        var tenant = Encoding.UTF8.GetBytes(tenantId);
        var doc = QiRuntime.TakeJson(NativeMethods.qi_runtime_registry_rollback(_handle, tenant, (UIntPtr)tenant.Length));
        if (!doc.RootElement.TryGetProperty("ok", out var ok) || !ok.GetBoolean())
        {
            using (doc) throw QiRuntime.BuildException(doc.RootElement);
        }
        return doc;
    }

    public JsonDocument Invoke(
        string tenantId,
        string functionName,
        object? args = null,
        ulong? timeoutMs = null,
        ulong? maxInstructions = null,
        QiCancelToken? cancelToken = null)
    {
        EnsureOpen();
        var limits = new Dictionary<string, object>();
        if (timeoutMs.HasValue) limits["timeout_ms"] = timeoutMs.Value;
        if (maxInstructions.HasValue) limits["max_instructions"] = maxInstructions.Value;
        var req = JsonSerializer.SerializeToUtf8Bytes(new
        {
            tenant_id = tenantId,
            function = functionName,
            args = args ?? Array.Empty<object>(),
            limits
        });
        var cancelH = cancelToken?.Handle ?? 0;
        var doc = QiRuntime.TakeJson(NativeMethods.qi_runtime_registry_invoke(_handle, req, (UIntPtr)req.Length, cancelH));
        if (!doc.RootElement.TryGetProperty("ok", out var ok) || !ok.GetBoolean())
        {
            using (doc) throw QiRuntime.BuildException(doc.RootElement);
        }
        return doc;
    }

    public byte[] InvokePod(string tenantId, string functionName, byte[] inBytes, int outCap, ulong maxInstructions = 0, ulong timeoutMs = 0, QiCancelToken? cancelToken = null)
    {
        EnsureOpen();
        var tBytes = Encoding.UTF8.GetBytes(tenantId);
        var fBytes = Encoding.UTF8.GetBytes(functionName);
        var outBuf = outCap > 0 ? new byte[outCap] : Array.Empty<byte>();
        var rc = NativeMethods.qi_runtime_registry_invoke_pod(
            _handle,
            tBytes, (UIntPtr)tBytes.Length,
            fBytes, (UIntPtr)fBytes.Length,
            inBytes.Length > 0 ? inBytes : null, (UIntPtr)inBytes.Length,
            outCap > 0 ? outBuf : null, (UIntPtr)outCap,
            out var written,
            maxInstructions,
            timeoutMs,
            cancelToken?.Handle ?? 0
        );
        if (rc != 0) throw new QiRuntimeException("source_failure", "pod", $"QI_POD_{rc}", $"qi_runtime_registry_invoke_pod failed ({rc})");
        var w = checked((int)written);
        return w == outBuf.Length ? outBuf : outBuf[..w];
    }

    public object? InvokeBin(string tenantId, string functionName, object?[]? args = null, ulong maxInstructions = 0, ulong timeoutMs = 0, QiCancelToken? cancelToken = null)
    {
        EnsureOpen();
        var tBytes = Encoding.UTF8.GetBytes(tenantId);
        var fBytes = Encoding.UTF8.GetBytes(functionName);
        var frame = QiWire.EncodeArgs(args);
        var raw = QiRuntime.TakeBytes(NativeMethods.qi_runtime_registry_invoke_bin(
            _handle,
            tBytes, (UIntPtr)tBytes.Length,
            fBytes, (UIntPtr)fBytes.Length,
            frame, (UIntPtr)frame.Length,
            maxInstructions,
            timeoutMs,
            cancelToken?.Handle ?? 0
        ));
        return QiWire.DecodeResponse(raw);
    }

    public string PrometheusMetrics()
    {
        EnsureOpen();
        using var doc = QiRuntime.TakeJson(NativeMethods.qi_runtime_registry_metrics(_handle));
        if (!doc.RootElement.TryGetProperty("ok", out var ok) || !ok.GetBoolean())
            throw QiRuntime.BuildException(doc.RootElement);
        return doc.RootElement.GetProperty("prometheus").GetString() ?? "";
    }

    public JsonDocument RecentAudits(int limit = 50)
    {
        EnsureOpen();
        var doc = QiRuntime.TakeJson(NativeMethods.qi_runtime_registry_audits(_handle, (UIntPtr)Math.Max(0, limit)));
        if (!doc.RootElement.TryGetProperty("ok", out var ok) || !ok.GetBoolean())
        {
            using (doc) throw QiRuntime.BuildException(doc.RootElement);
        }
        return doc;
    }

    private void EnsureOpen()
    {
        if (_handle <= 0) throw new ObjectDisposedException(nameof(QiRuleRegistry));
    }

    public void Dispose()
    {
        var h = Interlocked.Exchange(ref _handle, 0);
        if (h > 0) NativeMethods.qi_runtime_registry_free(h);
        GC.SuppressFinalize(this);
    }

    ~QiRuleRegistry() => Dispose();
}
