using System.Buffers.Binary;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Text.Json;

namespace KtsData.AutoCadMcp.Bridge;

/// <summary>
/// Local Windows Named Pipe IPC server secured to the current Windows user SID.
/// Uses 4-byte little-endian length prefix + UTF-8 JSON framing with per-stage timing telemetry.
/// </summary>
public sealed class PipeServer : IDisposable
{
    private readonly string _pipeShortName;
    private readonly Func<BridgeRequest, RequestExecutionContext, Task<object?>> _handler;
    private CancellationTokenSource? _cts;
    private Task? _listenLoop;
    private volatile bool _isListening;
    private volatile string? _lastError;

    public string FullPipeName => $@"\\.\pipe\{_pipeShortName}";
    public bool IsRunning => _isListening && _listenLoop is { IsCompleted: false };
    public string? LastError => _lastError;

    public PipeServer(string pipeShortName, Func<BridgeRequest, RequestExecutionContext, Task<object?>> handler)
    {
        _pipeShortName = NormalizePipeShortName(pipeShortName);
        _handler = handler;
    }

    public static string ResolveDefaultPipeShortName()
    {
        var custom = Environment.GetEnvironmentVariable("AUTOCAD_MCP_PIPE");
        if (!string.IsNullOrWhiteSpace(custom))
        {
            return NormalizePipeShortName(custom);
        }

        var rawUser = Environment.UserName ?? "local";
        var safeChars = rawUser
            .Select(c => char.IsAsciiLetterOrDigit(c) || c == '-' || c == '_' ? char.ToLowerInvariant(c) : '_')
            .ToArray();
        return $"kts-autocad-mcp-{new string(safeChars)}";
    }

    private static string NormalizePipeShortName(string raw)
    {
        var trimmed = raw.Trim();
        const string prefix = @"\\.\pipe\";
        return trimmed.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)
            ? trimmed[prefix.Length..]
            : trimmed;
    }

    public void Start()
    {
        if (IsRunning) return;
        _lastError = null;
        // Create the first OS Named Pipe handle synchronously so startup errors fail fast
        // and Running=True is NEVER reported unless the pipe actually exists in \\.\pipe\.
        var initialPipe = CreateSecuredPipeStream();
        _cts = new CancellationTokenSource();
        var token = _cts.Token;
        _isListening = true;
        _listenLoop = Task.Run(() => ListenLoopAsync(initialPipe, token), token);
    }

    public void Stop()
    {
        _isListening = false;
        if (_cts is null) return;
        try { _cts.Cancel(); } catch { /* ignore */ }
        try { _listenLoop?.Wait(TimeSpan.FromSeconds(2)); } catch { /* ignore */ }
        _cts.Dispose();
        _cts = null;
        _listenLoop = null;
    }

    private NamedPipeServerStream CreateSecuredPipeStream()
    {
        // On .NET 8 Windows, PipeOptions.CurrentUserOnly natively enforces a strict
        // current-user SID DACL (passing a separate PipeSecurity throws ArgumentException).
        return new NamedPipeServerStream(
            _pipeShortName,
            PipeDirection.InOut,
            NamedPipeServerStream.MaxAllowedServerInstances,
            PipeTransmissionMode.Byte,
            PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly,
            inBufferSize: 65536,
            outBufferSize: 65536);
    }

    private async Task ListenLoopAsync(NamedPipeServerStream? initialPipe, CancellationToken ct)
    {
        try
        {
            while (!ct.IsCancellationRequested)
            {
                NamedPipeServerStream? pipe = null;
                try
                {
                    pipe = initialPipe ?? CreateSecuredPipeStream();
                    initialPipe = null;
                    await pipe.WaitForConnectionAsync(ct).ConfigureAwait(false);
                    var clientPipe = pipe;
                    pipe = null;
                    _ = Task.Run(() => HandleClientAsync(clientPipe, ct), ct);
                }
                catch (OperationCanceledException)
                {
                    pipe?.Dispose();
                    break;
                }
                catch (Exception ex)
                {
                    _lastError = $"{ex.GetType().Name}: {ex.Message}";
                    pipe?.Dispose();
                    try { await Task.Delay(250, ct).ConfigureAwait(false); }
                    catch (OperationCanceledException) { break; }
                }
            }
        }
        finally
        {
            initialPipe?.Dispose();
            _isListening = false;
        }
    }

    private async Task HandleClientAsync(NamedPipeServerStream pipe, CancellationToken serverCt)
    {
        await using (pipe)
        {
            var swTotal = Stopwatch.StartNew();
            var requestId = string.Empty;
            var requestMethod = string.Empty;
            var timings = new StageTimingsDto();
            BridgeResponse response;

            try
            {
                var swRead = Stopwatch.StartNew();
                var request = await ReadFrameAsync<BridgeRequest>(pipe, serverCt).ConfigureAwait(false);
                swRead.Stop();
                requestId = request.RequestId ?? string.Empty;
                requestMethod = request.Method ?? string.Empty;

                if (request.ProtocolVersion != ProtocolJson.ProtocolVersion)
                {
                    throw new BridgeException(
                        "PROTOCOL_MISMATCH",
                        $"Unsupported protocol version {request.ProtocolVersion}; expected {ProtocolJson.ProtocolVersion}.");
                }

                var timeoutMs = Math.Clamp((int)Math.Min(request.TimeoutMs, 120_000UL), 1, 120_000);
                using var reqCts = CancellationTokenSource.CreateLinkedTokenSource(serverCt);
                reqCts.CancelAfter(timeoutMs);
                var execCtx = new RequestExecutionContext(requestId, reqCts.Token, TimeSpan.FromMilliseconds(timeoutMs));
                timings = execCtx.Timings;
                timings.BridgeRequestReadMs = swRead.Elapsed.TotalMilliseconds;

                var result = await _handler(request, execCtx).ConfigureAwait(false);

                response = new BridgeResponse
                {
                    ProtocolVersion = ProtocolJson.ProtocolVersion,
                    RequestId = requestId,
                    Ok = true,
                    Result = result,
                    Error = null,
                    DurationMs = (ulong)swTotal.ElapsedMilliseconds,
                    Timings = timings
                };
            }
            catch (BridgeException bex)
            {
                swTotal.Stop();
                timings.BridgeTotalMs = swTotal.Elapsed.TotalMilliseconds;
                response = new BridgeResponse
                {
                    ProtocolVersion = ProtocolJson.ProtocolVersion,
                    RequestId = requestId,
                    Ok = false,
                    Error = bex.Structured,
                    DurationMs = (ulong)swTotal.ElapsedMilliseconds,
                    Timings = timings
                };
            }
            catch (OperationCanceledException)
            {
                swTotal.Stop();
                timings.BridgeTotalMs = swTotal.Elapsed.TotalMilliseconds;
                response = new BridgeResponse
                {
                    ProtocolVersion = ProtocolJson.ProtocolVersion,
                    RequestId = requestId,
                    Ok = false,
                    Error = StructuredError.Create("TIMEOUT", "Request timed out or was cancelled; late AutoCAD execution prevented."),
                    DurationMs = (ulong)swTotal.ElapsedMilliseconds,
                    Timings = timings
                };
            }
            catch (Exception ex)
            {
                swTotal.Stop();
                timings.BridgeTotalMs = swTotal.Elapsed.TotalMilliseconds;
                response = new BridgeResponse
                {
                    ProtocolVersion = ProtocolJson.ProtocolVersion,
                    RequestId = requestId,
                    Ok = false,
                    Error = StructuredError.Create("INTERNAL_ERROR", ex.Message),
                    DurationMs = (ulong)swTotal.ElapsedMilliseconds,
                    Timings = timings
                };
            }

            // Strictly env-gated test-only fault hook: simulates a post-commit lost response / pipe drop
            // ONLY when AUTOCAD_MCP_TEST_DROP_RESPONSE_ONCE points to an existing marker file on disk.
            if (response.Ok && string.Equals(requestMethod, "execute_batch", StringComparison.Ordinal))
            {
                var dropMarker = Environment.GetEnvironmentVariable("AUTOCAD_MCP_TEST_DROP_RESPONSE_ONCE");
                if (!string.IsNullOrWhiteSpace(dropMarker) && File.Exists(dropMarker))
                {
                    try { File.Delete(dropMarker); } catch { }
                    return; // Close pipe immediately without sending response frame!
                }
            }

            try
            {
                // Serialize result payload first to measure exact serialization cost WITHOUT double-counting in ipc_roundtrip_ms
                var swSer = Stopwatch.StartNew();
                var resultBytes = JsonSerializer.SerializeToUtf8Bytes(response.Result, ProtocolJson.Options);
                swSer.Stop();
                if (response.Timings is not null)
                {
                    response.Timings.BridgeSerializeMs = swSer.Elapsed.TotalMilliseconds;
                    response.Timings.BridgeTotalMs = swTotal.Elapsed.TotalMilliseconds;
                    response.DurationMs = (ulong)swTotal.ElapsedMilliseconds;
                }
                // Embed pre-serialized result via JsonElement or serialize envelope with exact timings included
                var envelope = new
                {
                    protocol_version = response.ProtocolVersion,
                    request_id = response.RequestId,
                    ok = response.Ok,
                    result = JsonDocument.Parse(resultBytes).RootElement,
                    error = response.Error,
                    duration_ms = response.DurationMs,
                    timings = response.Timings
                };
                var swEnv = Stopwatch.StartNew();
                var body = JsonSerializer.SerializeToUtf8Bytes(envelope, ProtocolJson.Options);
                swEnv.Stop();
                swTotal.Stop();
                await WriteRawFrameAsync(pipe, body, serverCt).ConfigureAwait(false);
            }
            catch
            {
                // Client disconnected before reading response.
            }
        }
    }

    private static async Task<T> ReadFrameAsync<T>(Stream stream, CancellationToken ct)
    {
        var lenBuf = new byte[4];
        await ReadExactAsync(stream, lenBuf, ct).ConfigureAwait(false);
        var len = BinaryPrimitives.ReadUInt32LittleEndian(lenBuf);
        if (len == 0 || len > ProtocolJson.MaxFrameBytes)
        {
            throw new BridgeException("PROTOCOL_MISMATCH", $"Invalid IPC frame length: {len}.");
        }

        var body = new byte[len];
        await ReadExactAsync(stream, body, ct).ConfigureAwait(false);
        var parsed = JsonSerializer.Deserialize<T>(body, ProtocolJson.Options);
        return parsed ?? throw new BridgeException("PROTOCOL_MISMATCH", "Empty JSON IPC payload.");
    }

    private static async Task WriteRawFrameAsync(Stream stream, byte[] body, CancellationToken ct)
    {
        if (body.Length > ProtocolJson.MaxFrameBytes)
        {
            throw new BridgeException("INTERNAL_ERROR", $"Serialized IPC response ({body.Length} bytes) exceeds 32 MiB frame limit.");
        }

        var lenBuf = new byte[4];
        BinaryPrimitives.WriteUInt32LittleEndian(lenBuf, (uint)body.Length);
        await stream.WriteAsync(lenBuf, ct).ConfigureAwait(false);
        await stream.WriteAsync(body, ct).ConfigureAwait(false);
        await stream.FlushAsync(ct).ConfigureAwait(false);
    }

    private static async Task ReadExactAsync(Stream stream, byte[] buffer, CancellationToken ct)
    {
        int offset = 0;
        while (offset < buffer.Length)
        {
            int read = await stream.ReadAsync(buffer.AsMemory(offset, buffer.Length - offset), ct).ConfigureAwait(false);
            if (read == 0)
            {
                throw new EndOfStreamException("Unexpected EOF while reading IPC frame.");
            }
            offset += read;
        }
    }

    public void Dispose() => Stop();
}
