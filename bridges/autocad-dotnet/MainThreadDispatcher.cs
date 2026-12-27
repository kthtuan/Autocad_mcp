using System.Threading;
using System.Windows.Forms;

namespace KtsData.AutoCadMcp.Bridge;

/// <summary>
/// Per-request execution context with atomic cancellation/timeout lease and timing telemetry.
/// Guarantees that a timed-out or cancelled request CANNOT execute or commit late on AutoCAD's UI thread.
/// </summary>
public sealed class RequestExecutionContext
{
    private const int StatePending = 0;
    private const int StateClaimed = 1;
    private const int StateCompleted = 2;
    private const int StateCancelled = 3;

    private int _state = StatePending;

    public string RequestId { get; }
    public CancellationToken CancellationToken { get; }
    public DateTime DeadlineUtc { get; }
    public StageTimingsDto Timings { get; } = new();

    public RequestExecutionContext(string requestId, CancellationToken ct, TimeSpan timeout)
    {
        RequestId = requestId;
        CancellationToken = ct;
        DeadlineUtc = DateTime.UtcNow.Add(timeout);
    }

    /// <summary>
    /// Atomically claim execution rights on AutoCAD's UI thread. Returns false if already cancelled/timed out.
    /// </summary>
    public bool TryClaimForExecution()
    {
        if (CancellationToken.IsCancellationRequested || DateTime.UtcNow >= DeadlineUtc)
        {
            TryMarkCancelled();
            return false;
        }
        return Interlocked.CompareExchange(ref _state, StateClaimed, StatePending) == StatePending;
    }

    /// <summary>
    /// Atomically cancel a pending work item so any queued BeginInvoke callback becomes a strict no-op.
    /// </summary>
    public bool TryMarkCancelled()
    {
        return Interlocked.CompareExchange(ref _state, StateCancelled, StatePending) == StatePending;
    }

    public void MarkCompleted()
    {
        Interlocked.Exchange(ref _state, StateCompleted);
    }

    public bool IsExpiredOrCancelled =>
        CancellationToken.IsCancellationRequested
        || DateTime.UtcNow >= DeadlineUtc
        || Volatile.Read(ref _state) == StateCancelled;

    /// <summary>
    /// Guard called before acquiring locks AND immediately before Transaction.Commit().
    /// </summary>
    public void ThrowIfCancelledOrExpired()
    {
        if (CancellationToken.IsCancellationRequested)
        {
            throw new BridgeException("CANCELLED", $"Request '{RequestId}' was cancelled before commit; transaction aborted cleanly.");
        }
        if (DateTime.UtcNow >= DeadlineUtc)
        {
            throw new BridgeException("TIMEOUT", $"Request '{RequestId}' exceeded deadline before commit; transaction aborted cleanly.");
        }
        if (Volatile.Read(ref _state) == StateCancelled)
        {
            throw new BridgeException("CANCELLED", $"Request '{RequestId}' execution lease was revoked before commit.");
        }
    }
}

/// <summary>
/// Marshals background Named Pipe requests safely onto AutoCAD's main UI thread
/// using a hidden WinForms message-pump Control initialized on the UI thread.
/// </summary>
public sealed class MainThreadDispatcher : IDisposable
{
    private readonly Control _marshalControl;
    private volatile bool _disposed;

    public MainThreadDispatcher()
    {
        _marshalControl = new Control { Visible = false };
        // Force creation of the Win32 HWND on AutoCAD's main UI thread.
        _ = _marshalControl.Handle;
    }

    public Task<T> InvokeAsync<T>(RequestExecutionContext execCtx, Func<RequestExecutionContext, T> action)
    {
        if (_disposed || _marshalControl.IsDisposed)
        {
            return Task.FromException<T>(
                new BridgeException("BRIDGE_OFFLINE", "AutoCAD main-thread dispatcher is shutting down."));
        }

        if (!_marshalControl.InvokeRequired)
        {
            if (!execCtx.TryClaimForExecution())
            {
                return Task.FromException<T>(
                    new BridgeException("TIMEOUT", "Request cancelled/expired before UI-thread execution."));
            }
            try
            {
                var res = action(execCtx);
                execCtx.MarkCompleted();
                return Task.FromResult(res);
            }
            catch (Exception ex)
            {
                return Task.FromException<T>(ex);
            }
        }

        var tcs = new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
        using var reg = execCtx.CancellationToken.Register(() =>
        {
            // Atomically revoke pending execution right BEFORE failing the Task!
            execCtx.TryMarkCancelled();
            tcs.TrySetCanceled(execCtx.CancellationToken);
        });

        var swWait = System.Diagnostics.Stopwatch.StartNew();
        try
        {
            _marshalControl.BeginInvoke((Action)(() =>
            {
                swWait.Stop();
                execCtx.Timings.BridgeDispatchWaitMs = swWait.Elapsed.TotalMilliseconds;
                if (_disposed || !execCtx.TryClaimForExecution())
                {
                    // Guaranteed no-op: never touches AutoCAD Database after timeout/cancellation!
                    tcs.TrySetCanceled(execCtx.CancellationToken);
                    return;
                }

                try
                {
                    var result = action(execCtx);
                    execCtx.MarkCompleted();
                    tcs.TrySetResult(result);
                }
                catch (Exception ex)
                {
                    tcs.TrySetException(ex);
                }
            }));
        }
        catch (Exception ex)
        {
            execCtx.TryMarkCancelled();
            tcs.TrySetException(
                new BridgeException("BRIDGE_OFFLINE", $"Failed to marshal call to AutoCAD UI thread: {ex.Message}"));
        }

        return tcs.Task;
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        if (!_marshalControl.IsDisposed)
        {
            if (_marshalControl.InvokeRequired)
            {
                try { _marshalControl.BeginInvoke((Action)(() => _marshalControl.Dispose())); }
                catch { /* AutoCAD shutting down */ }
            }
            else
            {
                _marshalControl.Dispose();
            }
        }
    }
}
