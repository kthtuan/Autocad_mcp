using System.Collections.Concurrent;
using System.Runtime.CompilerServices;
using System.Text.Json;
using Autodesk.AutoCAD.ApplicationServices;
using Autodesk.AutoCAD.DatabaseServices;
using Autodesk.AutoCAD.Geometry;
using KtsData.AutoCadMcp.Bridge.Handlers;
using AcadApp = Autodesk.AutoCAD.ApplicationServices.Application;

namespace KtsData.AutoCadMcp.Bridge;

public sealed class RevisionState
{
    public string DrawingId { get; } = Guid.NewGuid().ToString("N")[..12];
    public ulong Revision { get; set; } = 1;
}

public sealed class EntitySnapshot
{
    public string Handle { get; init; } = string.Empty;
    public string Layer { get; init; } = "0";
    public int ColorIndex { get; init; }
    public string Kind { get; init; } = "generic";
    public Point3d? LineStart { get; init; }
    public Point3d? LineEnd { get; init; }
    public Point3d? CircleCenter { get; init; }
    public double? CircleRadius { get; init; }
    public List<(Point2d Pt, double Bulge, double StartWidth, double EndWidth)>? PolylineVertices { get; init; }
    public bool PolylineClosed { get; init; }
    public double PolylineElevation { get; init; }
}

public sealed class ExecutionJournal
{
    public string ExecutionId { get; init; } = string.Empty;
    public string DrawingId { get; init; } = string.Empty;
    public List<string> CreatedHandles { get; init; } = new();
    public List<EntitySnapshot> ModifiedSnapshots { get; init; } = new();
    public List<string> DeletedHandles { get; init; } = new();
}

/// <summary>
/// Routes typed IPC requests onto AutoCAD's main UI thread, manages drawing tokens,
/// permission modes, and rollback journals across MDI drawings.
/// </summary>
public sealed class DocumentRouter
{
    private readonly MainThreadDispatcher _dispatcher;
    private readonly string _sessionId = Guid.NewGuid().ToString("N")[..12];
    private readonly ConditionalWeakTable<Database, RevisionState> _revisions = new();
    private readonly ConcurrentDictionary<string, ExecutionJournal> _journals = new();
    private volatile bool _readOnly;

    public string PipeName { get; set; } = string.Empty;

    public bool IsReadOnly
    {
        get => _readOnly;
        set => _readOnly = value;
    }

    public string PermissionModeString => _readOnly ? "read_only" : "read_write";

    public static readonly string[] SupportedMethods =
    {
        "remote_status",
        "drawing_info",
        "list_open_drawings",
        "get_selection",
        "inspect_entities",
        "query_entities",
        "list_layers",
        "list_blocks",
        "execute_batch",
        "rollback_execution"
    };

    public DocumentRouter(MainThreadDispatcher dispatcher)
    {
        _dispatcher = dispatcher;
        var modeEnv = Environment.GetEnvironmentVariable("AUTOCAD_MCP_MODE");
        _readOnly = string.Equals(modeEnv, "read_only", StringComparison.OrdinalIgnoreCase)
                 || string.Equals(modeEnv, "readonly", StringComparison.OrdinalIgnoreCase);
    }

    public RevisionState GetRevisionState(Database db) =>
        _revisions.GetValue(db, _ => new RevisionState());

    public string GetDrawingToken(Database db)
    {
        var state = GetRevisionState(db);
        return $"{_sessionId}:{state.DrawingId}:{state.Revision}";
    }

    public string BumpDrawingRevision(Database db)
    {
        var state = GetRevisionState(db);
        state.Revision += 1;
        return $"{_sessionId}:{state.DrawingId}:{state.Revision}";
    }

    public Document RequireActiveDocument()
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument;
        if (doc is null)
        {
            throw new BridgeException("NO_ACTIVE_DRAWING", "No active drawing is currently open in AutoCAD.");
        }
        return doc;
    }

    public Document? FindDocumentByDrawingId(string drawingId)
    {
        foreach (Document doc in AcadApp.DocumentManager)
        {
            if (string.Equals(GetRevisionState(doc.Database).DrawingId, drawingId, StringComparison.OrdinalIgnoreCase))
            {
                return doc;
            }
        }
        return null;
    }

    public void StoreJournal(ExecutionJournal journal) =>
        _journals[journal.ExecutionId] = journal;

    public bool TryTakeJournal(string executionId, out ExecutionJournal? journal) =>
        _journals.TryRemove(executionId, out journal);

    public Task<object?> DispatchAsync(BridgeRequest request, CancellationToken ct)
    {
        return _dispatcher.InvokeAsync<object?>(() => request.Method switch
        {
            "remote_status" => ReadHandlers.RemoteStatus(this),
            "drawing_info" => ReadHandlers.DrawingInfo(this),
            "list_open_drawings" => ReadHandlers.ListOpenDrawings(this),
            "get_selection" => ReadHandlers.GetSelection(this),
            "inspect_entities" => ReadHandlers.InspectEntities(this, request.Params),
            "query_entities" => ReadHandlers.QueryEntities(this, request.Params),
            "list_layers" => ReadHandlers.ListLayers(this),
            "list_blocks" => ReadHandlers.ListBlocks(this),
            "execute_batch" => WriteHandlers.ExecuteBatch(this, request.Params),
            "rollback_execution" => WriteHandlers.RollbackExecution(this, request.Params),
            _ => throw new BridgeException(
                "INVALID_PARAMETERS",
                $"Unsupported bridge method '{request.Method}'. Arbitrary code/command execution is disabled.")
        }, ct);
    }
}
