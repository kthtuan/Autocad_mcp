using Autodesk.AutoCAD.Runtime;
using KtsData.AutoCadMcp.Bridge.UI;
using AcadApp = Autodesk.AutoCAD.ApplicationServices.Application;

[assembly: ExtensionApplication(typeof(KtsData.AutoCadMcp.Bridge.BridgePlugin))]
[assembly: CommandClass(typeof(KtsData.AutoCadMcp.Bridge.BridgePlugin))]

namespace KtsData.AutoCadMcp.Bridge;

/// <summary>
/// AutoCAD .NET 8 plugin entry point for MCP_AutoCAD (KTS Data).
/// Registers lifecycle hooks and operator commands: MCPSTART, MCPSTOP, MCPSTATUS, MCPREADONLY, MCPREADWRITE.
/// </summary>
public sealed class BridgePlugin : IExtensionApplication
{
    private static MainThreadDispatcher? _dispatcher;
    private static DocumentRouter? _router;
    private static PipeServer? _pipeServer;

    public void Initialize()
    {
        try
        {
            _dispatcher = new MainThreadDispatcher();
            _router = new DocumentRouter(_dispatcher);
            _router.AttachAutoCadEvents();
            var pipeShortName = PipeServer.ResolveDefaultPipeShortName();
            _pipeServer = new PipeServer(pipeShortName, _router.DispatchAsync);
            _router.PipeName = _pipeServer.FullPipeName;

            var autostart = Environment.GetEnvironmentVariable("AUTOCAD_MCP_AUTOSTART");
            var onlyVersion = Environment.GetEnvironmentVariable("AUTOCAD_MCP_ONLY_VERSION");
            bool shouldStart = !string.Equals(autostart, "0", StringComparison.OrdinalIgnoreCase)
                || (!string.IsNullOrWhiteSpace(onlyVersion)
                    && string.Equals(onlyVersion.Trim(), ProtocolJson.BridgeVersion, StringComparison.OrdinalIgnoreCase));
            if (shouldStart)
            {
                _pipeServer.Start();
                WriteMessage($"[MCP_AutoCAD v{ProtocolJson.BridgeVersion}] Bridge listening on {_pipeServer.FullPipeName} (mode={_router.PermissionModeString}).");
            }
            else
            {
                WriteMessage($"[MCP_AutoCAD v{ProtocolJson.BridgeVersion}] Loaded. Run MCPSTART to start bridge.");
            }

            KtsPaletteHost.EnsureRibbonTabDeferred();
        }
        catch (System.Exception ex)
        {
            WriteMessage($"[MCP_AutoCAD] Initialization failed: {ex.Message}");
        }
    }

    public void Terminate()
    {
        try { _pipeServer?.Dispose(); } catch { /* ignore */ }
        try { _router?.Dispose(); } catch { /* ignore */ }
        try { _dispatcher?.Dispose(); } catch { /* ignore */ }
        _pipeServer = null;
        _router = null;
        _dispatcher = null;
    }

    [CommandMethod("MCPSTART", CommandFlags.Session)]
    public void CommandStart()
    {
        if (_pipeServer is null || _router is null)
        {
            Initialize();
            return;
        }

        if (_pipeServer.IsRunning)
        {
            WriteMessage($"[MCP_AutoCAD] Bridge is already running on {_pipeServer.FullPipeName}.");
            return;
        }

        _pipeServer.Start();
        WriteMessage($"[MCP_AutoCAD] Bridge started on {_pipeServer.FullPipeName} (mode={_router.PermissionModeString}).");
    }

    [CommandMethod("MCPSTOP", CommandFlags.Session)]
    public void CommandStop()
    {
        if (_pipeServer is null || !_pipeServer.IsRunning)
        {
            WriteMessage("[MCP_AutoCAD] Bridge is not running.");
            return;
        }

        _pipeServer.Stop();
        WriteMessage("[MCP_AutoCAD] Bridge stopped.");
    }

    [CommandMethod("MCPSTATUS", CommandFlags.Session)]
    public void CommandStatus()
    {
        var running = _pipeServer?.IsRunning == true;
        var pipe = _pipeServer?.FullPipeName ?? "(uninitialized)";
        var mode = _router?.PermissionModeString ?? "unknown";
        var lastErr = _pipeServer?.LastError;
        var doc = AcadApp.DocumentManager.MdiActiveDocument;
        var token = (doc is not null && _router is not null) ? _router.GetDrawingToken(doc.Database) : "(none)";

        var errPart = string.IsNullOrEmpty(lastErr) ? "" : $" | LastError={lastErr}";
        WriteMessage(
            $"[MCP_AutoCAD v{ProtocolJson.BridgeVersion}] Running={running} | Pipe={pipe} | Mode={mode} | ActiveToken={token}{errPart}");
    }

    [CommandMethod("MCPREADONLY", CommandFlags.Session)]
    public void CommandReadOnly()
    {
        if (_router is null) return;
        _router.IsReadOnly = true;
        WriteMessage("[MCP_AutoCAD] Permission mode switched to READ_ONLY.");
    }

    [CommandMethod("MCPREADWRITE", CommandFlags.Session)]
    public void CommandReadWrite()
    {
        if (_router is null) return;
        _router.IsReadOnly = false;
        WriteMessage("[MCP_AutoCAD] Permission mode switched to READ_WRITE.");
    }

    [CommandMethod("KTSUI", CommandFlags.Session)]
    public void CommandKtsUi() => KtsPaletteHost.TogglePalette(() => _router);

    [CommandMethod("KTSLIB", CommandFlags.Session)]
    public void CommandKtsLib() => KtsPaletteHost.ShowPalette(() => _router, "lib");

    [CommandMethod("KTSWALL", CommandFlags.Session)]
    public void CommandKtsWall() => KtsPaletteHost.ShowPalette(() => _router, "draft");

    [CommandMethod("KTSLAYERS", CommandFlags.Session)]
    public void CommandKtsLayers() => KtsPaletteHost.ShowPalette(() => _router, "layer");

    [CommandMethod("KTSCHECK", CommandFlags.Session)]
    public void CommandKtsCheck() => KtsPaletteHost.ShowPalette(() => _router, "qa");

    [CommandMethod("KTSRUNPENDING", CommandFlags.Modal | CommandFlags.UsePickSet)]
    public void CommandKtsRunPending() => KtsPaletteHost.ExecutePendingCadAction();

    private static void WriteMessage(string message)
    {
        try
        {
            var doc = AcadApp.DocumentManager.MdiActiveDocument;
            doc?.Editor.WriteMessage($"\n{message}\n");
        }
        catch
        {
            // Ignore when no MDI document editor is active yet.
        }
    }
}
