using System.Windows.Forms;

namespace KtsData.AutoCadMcp.Bridge;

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

    public Task<T> InvokeAsync<T>(Func<T> action, CancellationToken ct)
    {
        if (_disposed || _marshalControl.IsDisposed)
        {
            return Task.FromException<T>(
                new BridgeException("BRIDGE_OFFLINE", "AutoCAD main-thread dispatcher is shutting down."));
        }

        if (!_marshalControl.InvokeRequired)
        {
            try
            {
                return Task.FromResult(action());
            }
            catch (Exception ex)
            {
                return Task.FromException<T>(ex);
            }
        }

        var tcs = new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
        using var reg = ct.Register(() => tcs.TrySetCanceled(ct));

        try
        {
            _marshalControl.BeginInvoke((Action)(() =>
            {
                if (ct.IsCancellationRequested || _disposed)
                {
                    tcs.TrySetCanceled(ct);
                    return;
                }

                try
                {
                    var result = action();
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
