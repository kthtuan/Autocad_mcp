using System.Buffers.Binary;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text.Json;

namespace KtsData.AutoCadMcp.Bridge;

/// <summary>
/// Local Windows Named Pipe IPC server secured to the current Windows user SID.
/// Uses 4-byte little-endian length prefix + UTF-8 JSON framing.
/// </summary>
public sealed class PipeServer : IDisposable
{
    private readonly string _pipeShortName;
    private readonly Func<BridgeRequest, CancellationToken, Task<object?>> _handler;
    private CancellationTokenSource? _cts;
    private Task? _listenLoop;

    public string FullPipeName => $@"\\.\pipe\{_pipeShortName}";
    public bool IsRunning => _listenLoop is { IsCompleted: false };

    public PipeServer(string pipeShortName, Func<BridgeRequest, CancellationToken, Task<object?>> handler)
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
        _cts = new CancellationTokenSource();
        var token = _cts.Token;
        _listenLoop = Task.Run(() => ListenLoopAsync(token), token);
    }

    public void Stop()
    {
        if (_cts is null) return;
        try { _cts.Cancel(); } catch { /* ignore */ }
        try { _listenLoop?.Wait(TimeSpan.FromSeconds(2)); } catch { /* ignore */ }
        _cts.Dispose();
        _cts = null;
        _listenLoop = null;
    }

    private NamedPipeServerStream CreateSecuredPipeStream()
    {
        var security = new PipeSecurity();
        var currentUser = WindowsIdentity.GetCurrent().User
            ?? throw new InvalidOperationException("Cannot resolve current Windows user SID.");
        security.AddAccessRule(new PipeAccessRule(
            currentUser,
            PipeAccessRights.ReadWrite | PipeAccessRights.CreateNewInstance,
            AccessControlType.Allow));

        return NamedPipeServerStreamAcl.Create(
            _pipeShortName,
            PipeDirection.InOut,
            NamedPipeServerStream.MaxAllowedServerInstances,
            PipeTransmissionMode.Byte,
            PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly,
            inBufferSize: 65536,
            outBufferSize: 65536,
            pipeSecurity: security);
    }

    private async Task ListenLoopAsync(CancellationToken ct)
    {
        while (!ct.IsCancellationRequested)
        {
            NamedPipeServerStream? pipe = null;
            try
            {
                pipe = CreateSecuredPipeStream();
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
            catch
            {
                pipe?.Dispose();
                try { await Task.Delay(200, ct).ConfigureAwait(false); }
                catch (OperationCanceledException) { break; }
            }
        }
    }

    private async Task HandleClientAsync(NamedPipeServerStream pipe, CancellationToken serverCt)
    {
        await using (pipe)
        {
            var sw = Stopwatch.StartNew();
            var requestId = string.Empty;
            BridgeResponse response;

            try
            {
                var request = await ReadFrameAsync<BridgeRequest>(pipe, serverCt).ConfigureAwait(false);
                requestId = request.RequestId ?? string.Empty;

                if (request.ProtocolVersion != ProtocolJson.ProtocolVersion)
                {
                    throw new BridgeException(
                        "PROTOCOL_MISMATCH",
                        $"Unsupported protocol version {request.ProtocolVersion}; expected {ProtocolJson.ProtocolVersion}.");
                }

                var timeoutMs = Math.Clamp((int)Math.Min(request.TimeoutMs, 120_000UL), 1000, 120_000);
                using var reqCts = CancellationTokenSource.CreateLinkedTokenSource(serverCt);
                reqCts.CancelAfter(timeoutMs);

                var result = await _handler(request, reqCts.Token).ConfigureAwait(false);
                sw.Stop();
                response = new BridgeResponse
                {
                    ProtocolVersion = ProtocolJson.ProtocolVersion,
                    RequestId = requestId,
                    Ok = true,
                    Result = result,
                    Error = null,
                    DurationMs = (ulong)sw.ElapsedMilliseconds
                };
            }
            catch (BridgeException bex)
            {
                sw.Stop();
                response = new BridgeResponse
                {
                    ProtocolVersion = ProtocolJson.ProtocolVersion,
                    RequestId = requestId,
                    Ok = false,
                    Error = bex.Structured,
                    DurationMs = (ulong)sw.ElapsedMilliseconds
                };
            }
            catch (OperationCanceledException)
            {
                sw.Stop();
                response = new BridgeResponse
                {
                    ProtocolVersion = ProtocolJson.ProtocolVersion,
                    RequestId = requestId,
                    Ok = false,
                    Error = StructuredError.Create("TIMEOUT", "Request timed out or AutoCAD bridge is shutting down."),
                    DurationMs = (ulong)sw.ElapsedMilliseconds
                };
            }
            catch (Exception ex)
            {
                sw.Stop();
                response = new BridgeResponse
                {
                    ProtocolVersion = ProtocolJson.ProtocolVersion,
                    RequestId = requestId,
                    Ok = false,
                    Error = StructuredError.Create("INTERNAL_ERROR", ex.Message),
                    DurationMs = (ulong)sw.ElapsedMilliseconds
                };
            }

            try
            {
                await WriteFrameAsync(pipe, response, serverCt).ConfigureAwait(false);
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

    private static async Task WriteFrameAsync<T>(Stream stream, T payload, CancellationToken ct)
    {
        var body = JsonSerializer.SerializeToUtf8Bytes(payload, ProtocolJson.Options);
        if (body.Length > ProtocolJson.MaxFrameBytes)
        {
            throw new BridgeException("INTERNAL_ERROR", "Serialized IPC response exceeds 32 MiB frame limit.");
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
