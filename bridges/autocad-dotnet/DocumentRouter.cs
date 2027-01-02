using System.Collections.Concurrent;
using System.Threading;
using Autodesk.AutoCAD.ApplicationServices;
using Autodesk.AutoCAD.DatabaseServices;
using Autodesk.AutoCAD.Geometry;
using KtsData.AutoCadMcp.Bridge.Handlers;
using AcadApp = Autodesk.AutoCAD.ApplicationServices.Application;

namespace KtsData.AutoCadMcp.Bridge;

public sealed class RevisionState
{
    private long _revision = 1;
    private int _dryRunSuppressDepth = 0;
    public IntPtr NativeDatabasePtr { get; init; }
    public string DrawingId { get; } = Guid.NewGuid().ToString("N")[..12];
    public ulong Revision => (ulong)Volatile.Read(ref _revision);
    public bool IsDryRunSuppressed => Volatile.Read(ref _dryRunSuppressDepth) > 0;
    public bool EventsHooked { get; set; }
    /// <summary>
    /// Strong reference to the managed Database wrapper used for event subscriptions
    /// so AutoCAD database events remain alive until DocumentToBeDestroyed.
    /// </summary>
    public Database? HookedDatabaseRef { get; set; }

    // Revision-coherent ObjectId[] cache for O(1) cursor pagination on 100k+ entity drawings
    public ulong CachedModelSpaceRevision { get; set; }
    public ObjectId[]? CachedModelSpaceIds { get; set; }
    public ulong CachedPaperSpaceRevision { get; set; }
    public ObjectId[]? CachedPaperSpaceIds { get; set; }
    public ulong LastQueryRevision { get; set; }
    public string? LastQueryKey { get; set; }
    public ObjectId[]? LastQueryMatchedIds { get; set; }

    public ulong Increment() => (ulong)Interlocked.Increment(ref _revision);
    public void EnterDryRunSuppress() => Interlocked.Increment(ref _dryRunSuppressDepth);
    public void ExitDryRunSuppress() => Interlocked.Decrement(ref _dryRunSuppressDepth);
}

public sealed class TableCellSnapshot
{
    public string Text { get; init; } = string.Empty;
    public double? TextHeight { get; init; }
    public CellAlignment? Alignment { get; init; }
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
    public Vector3d? PolylineNormal { get; init; }
    public string? TextContent { get; init; }
    public Point3d? EntityPosition { get; init; }
    public Point3d? TablePosition { get; init; }
    public ObjectId? TableStyleId { get; init; }
    public int TableNumRows { get; init; }
    public int TableNumCols { get; init; }
    public bool TableTitleMerged { get; init; }
    public List<double>? TableRowHeights { get; init; }
    public List<double>? TableColWidths { get; init; }
    public double? TableHorzCellMargin { get; init; }
    public double? TableVertCellMargin { get; init; }
    public List<List<TableCellSnapshot>>? TableCells { get; init; }
    public List<(ObjectId AttrId, string Tag, string TextString)>? BlockAttributes { get; init; }
}

public sealed class LayerSnapshot
{
    public ObjectId LayerId { get; init; }
    public string Name { get; init; } = string.Empty;
    public string? RenamedTo { get; init; }
    public short ColorIndex { get; init; }
    public ObjectId LinetypeObjectId { get; init; }
    public LineWeight LineWeight { get; init; }
    public bool IsOff { get; init; }
    public bool IsFrozen { get; init; }
    public bool IsLocked { get; init; }
    public bool IsPlottable { get; init; }
}

public sealed class BlockReferenceSyncSnapshot
{
    public ObjectId BlockRefId { get; init; }
    public string Handle { get; init; } = string.Empty;
    public Point3d Position { get; init; }
    public Scale3d ScaleFactors { get; init; }
    public double Rotation { get; init; }
    public string Layer { get; init; } = "0";
    public List<ObjectId> AddedAttributeRefIds { get; init; } = new();
    public List<(ObjectId AttRefId, string Tag, string TextString)> OriginalAttributes { get; init; } = new();
}

public sealed class BlockDefinitionSnapshot
{
    public ObjectId BlockTableRecordId { get; init; }
    public string OldName { get; init; } = string.Empty;
    public string NewName { get; init; } = string.Empty;
    public string OldDescription { get; init; } = string.Empty;
    public List<ObjectId> ErasedOldMemberIds { get; init; } = new();
    public List<ObjectId> AddedNewMemberIds { get; init; } = new();
    public List<BlockReferenceSyncSnapshot> ModifiedReferences { get; init; } = new();
}

public sealed class ExecutionJournal
{
    public string ExecutionId { get; init; } = string.Empty;
    public string? IdempotencyKey { get; init; }
    public string DrawingId { get; init; } = string.Empty;
    public List<string> CreatedHandles { get; init; } = new();
    public List<EntitySnapshot> ModifiedSnapshots { get; init; } = new();
    public List<string> DeletedHandles { get; init; } = new();
    public List<string> CreatedLayers { get; init; } = new();
    public List<LayerSnapshot> ModifiedLayerSnapshots { get; init; } = new();
    public List<LayerSnapshot> RemovedLayerSnapshots { get; init; } = new();
    public List<(ObjectId EntityId, string OldLayer)> MergedEntityLayerSnapshots { get; init; } = new();
    public List<(ObjectId BlockId, string Name)> CreatedBlocks { get; init; } = new();
    public List<BlockDefinitionSnapshot> ModifiedBlockSnapshots { get; init; } = new();
    /// <summary>
    /// Canonical post-execution fingerprint per handle (used to detect external edits / ROLLBACK_CONFLICT).
    /// </summary>
    public Dictionary<string, string> PostExecutionFingerprints { get; init; } = new(StringComparer.OrdinalIgnoreCase);
}

public sealed class BridgeExecutionReceipt
{
    public string IdempotencyKey { get; init; } = string.Empty;
    public string ExecutionId { get; init; } = string.Empty;
    public string? ContentHash { get; init; }
    public string DrawingId { get; init; } = string.Empty;
    public bool RolledBack { get; set; }
    public bool PersistedToDisk { get; set; }
    public ExecuteBatchResultDto BatchResult { get; init; } = new();
}

/// <summary>
/// Routes typed IPC requests onto AutoCAD's main UI thread, keys per-drawing revision state by
/// native AcDbDatabase* pointer (db.UnmanagedObject) so managed wrapper recreation never resets
/// DrawingId, hooks Database & DocumentManager events (edits/UNDO/REDO/tab-switch/close-reopen),
/// and manages rollback journals with conflict detection.
/// </summary>
public sealed class DocumentRouter : IDisposable
{
    private readonly MainThreadDispatcher _dispatcher;
    private readonly string _sessionId = Guid.NewGuid().ToString("N")[..12];
    private readonly ConcurrentDictionary<IntPtr, RevisionState> _revisions = new();
    private readonly ConcurrentDictionary<string, ExecutionJournal> _journals = new();
    private readonly ConcurrentDictionary<string, BridgeExecutionReceipt> _receiptsByKey = new(StringComparer.Ordinal);
    private readonly ConcurrentDictionary<string, string> _keyByExecutionId = new(StringComparer.Ordinal);
    private readonly ConcurrentDictionary<string, byte> _inFlightKeys = new(StringComparer.Ordinal);
    private volatile bool _readOnly;
    private bool _documentManagerHooked;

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
        "list_styles",
        "inspect_block_definition",
        "list_layouts",
        "execute_batch",
        "get_execution_receipt",
        "rollback_execution",
        "assign_kts_ids",
        "save_drawing",
        "capture_view",
        "measure_table_layout",
        "scan_placement_obstacles",
        "scan_dossier_sheets",
        "inspect_external_dwg_blocks"
    };

    public static readonly string[] Capabilities =
    {
        "manage_layers.rename",
        "manage_layers.merge_purge",
        "modify_entities.attributes",
        "copy_mirror_entities",
        "array_entities",
        "block_definition_authoring",
        "import_block_from_dwg",
        "geometry_writeback",
        "layout_plot_metadata",
        "placement_guard",
        "mleader_waypoints",
        "dossier_multi_floor_stack",
        "text_style_font_metadata",
        "idempotent_write_recovery"
    };

    public DocumentRouter(MainThreadDispatcher dispatcher)
    {
        _dispatcher = dispatcher;
        var modeEnv = Environment.GetEnvironmentVariable("AUTOCAD_MCP_MODE");
        _readOnly = string.Equals(modeEnv, "read_only", StringComparison.OrdinalIgnoreCase)
                 || string.Equals(modeEnv, "readonly", StringComparison.OrdinalIgnoreCase);
    }

    /// <summary>
    /// Must be called on AutoCAD's main UI thread during Initialize().
    /// </summary>
    public void AttachAutoCadEvents()
    {
        if (_documentManagerHooked) return;
        _documentManagerHooked = true;

        var dm = AcadApp.DocumentManager;
        dm.DocumentCreated += OnDocumentCreated;
        dm.DocumentToBeDestroyed += OnDocumentToBeDestroyed;

        foreach (Document doc in dm)
        {
            HookDatabaseEvents(doc.Database);
        }
    }

    private void OnDocumentCreated(object sender, DocumentCollectionEventArgs e)
    {
        if (e.Document?.Database is { } db)
        {
            HookDatabaseEvents(db);
        }
    }

    private void OnDocumentToBeDestroyed(object sender, DocumentCollectionEventArgs e)
    {
        if (e.Document?.Database is { } db)
        {
            UnhookDatabaseEvents(db.UnmanagedObject);
        }
    }

    internal void HookDatabaseEvents(Database db)
    {
        var state = GetRevisionState(db);
        if (state.EventsHooked) return;
        state.EventsHooked = true;
        state.HookedDatabaseRef = db;

        db.ObjectAppended += OnDatabaseMutated;
        db.ObjectModified += OnDatabaseMutated;
        db.ObjectErased += OnDatabaseObjectErased;
        db.ObjectUnappended += OnDatabaseMutated;
        db.ObjectReappended += OnDatabaseMutated;
    }

    private void UnhookDatabaseEvents(IntPtr nativePtr)
    {
        if (_revisions.TryRemove(nativePtr, out var state) && state.HookedDatabaseRef is { } db)
        {
            try
            {
                db.ObjectAppended -= OnDatabaseMutated;
                db.ObjectModified -= OnDatabaseMutated;
                db.ObjectErased -= OnDatabaseObjectErased;
                db.ObjectUnappended -= OnDatabaseMutated;
                db.ObjectReappended -= OnDatabaseMutated;
            }
            catch { /* Database already disposing */ }
            state.HookedDatabaseRef = null;
            state.EventsHooked = false;
        }
    }

    private static bool IsDrawingContentObject(DBObject? obj) =>
        obj is Entity or LayerTableRecord;

    private void OnDatabaseMutated(object sender, ObjectEventArgs e)
    {
        if (sender is Database db)
        {
            var state = GetRevisionState(db);
            if (state.IsDryRunSuppressed) return;
            if (!IsDrawingContentObject(e.DBObject)) return;
            state.Increment();
        }
    }

    private void OnDatabaseObjectErased(object sender, ObjectErasedEventArgs e)
    {
        if (sender is Database db)
        {
            var state = GetRevisionState(db);
            if (state.IsDryRunSuppressed) return;
            if (!IsDrawingContentObject(e.DBObject)) return;
            state.Increment();
        }
    }

    private sealed class DryRunSuppressScope : IDisposable
    {
        private readonly RevisionState _state;
        private int _disposed;
        public DryRunSuppressScope(RevisionState state)
        {
            _state = state;
            _state.EnterDryRunSuppress();
        }
        public void Dispose()
        {
            if (Interlocked.Exchange(ref _disposed, 1) == 0)
            {
                _state.ExitDryRunSuppress();
            }
        }
    }

    /// <summary>
    /// Suppresses drawing_token revision increments during strictly read-only operations
    /// (e.g., aborted MeasureTableLayout dry-run clones or PlotEngine PNG captures) that
    /// never persist any change to the DWG database.
    /// </summary>
    public IDisposable BeginDryRunReadOnly(Database db)
    {
        HookDatabaseEvents(db);
        return new DryRunSuppressScope(GetRevisionState(db));
    }

    public RevisionState GetRevisionState(Database db)
    {
        var ptr = db.UnmanagedObject;
        return _revisions.GetOrAdd(ptr, p => new RevisionState { NativeDatabasePtr = p });
    }

    public string GetDrawingToken(Database db)
    {
        HookDatabaseEvents(db);
        var state = GetRevisionState(db);
        return $"{_sessionId}:{state.DrawingId}:{state.Revision}";
    }

    public string BumpDrawingRevision(Database db)
    {
        HookDatabaseEvents(db);
        var state = GetRevisionState(db);
        var next = state.Increment();
        return $"{_sessionId}:{state.DrawingId}:{next}";
    }

    public Document RequireActiveDocument()
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument;
        if (doc is null)
        {
            throw new BridgeException("NO_ACTIVE_DRAWING", "No active drawing is currently open in AutoCAD.");
        }
        HookDatabaseEvents(doc.Database);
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

    public bool TryGetJournal(string executionId, out ExecutionJournal? journal) =>
        _journals.TryGetValue(executionId, out journal);

    public bool RemoveJournal(string executionId) =>
        _journals.TryRemove(executionId, out _);

    public void EnterInFlightKey(string? idempotencyKey)
    {
        if (!string.IsNullOrWhiteSpace(idempotencyKey))
            _inFlightKeys[idempotencyKey.Trim()] = 1;
    }

    public void ExitInFlightKey(string? idempotencyKey)
    {
        if (!string.IsNullOrWhiteSpace(idempotencyKey))
            _inFlightKeys.TryRemove(idempotencyKey.Trim(), out _);
    }

    public bool IsKeyInFlight(string? idempotencyKey) =>
        !string.IsNullOrWhiteSpace(idempotencyKey) && _inFlightKeys.ContainsKey(idempotencyKey.Trim());

    public void StoreReceipt(BridgeExecutionReceipt receipt)
    {
        if (string.IsNullOrWhiteSpace(receipt.IdempotencyKey)) return;
        _receiptsByKey[receipt.IdempotencyKey] = receipt;
        if (!string.IsNullOrWhiteSpace(receipt.ExecutionId))
            _keyByExecutionId[receipt.ExecutionId] = receipt.IdempotencyKey;
    }

    public bool TryGetReceiptByKey(string? idempotencyKey, out BridgeExecutionReceipt? receipt)
    {
        receipt = null;
        if (string.IsNullOrWhiteSpace(idempotencyKey)) return false;
        return _receiptsByKey.TryGetValue(idempotencyKey.Trim(), out receipt);
    }

    public bool TryGetReceiptByExecutionId(string? executionId, out BridgeExecutionReceipt? receipt)
    {
        receipt = null;
        if (string.IsNullOrWhiteSpace(executionId)) return false;
        if (_keyByExecutionId.TryGetValue(executionId.Trim(), out var key))
            return _receiptsByKey.TryGetValue(key, out receipt);
        return false;
    }

    public void MarkReceiptRolledBack(string executionId)
    {
        if (TryGetReceiptByExecutionId(executionId, out var rec) && rec is not null)
        {
            rec.RolledBack = true;
            rec.BatchResult.CommittedInCadSession = false;
        }
    }

    public void MarkDrawingPersistedToDisk(string drawingId)
    {
        foreach (var rec in _receiptsByKey.Values)
        {
            if (string.Equals(rec.DrawingId, drawingId, StringComparison.OrdinalIgnoreCase) && !rec.RolledBack)
            {
                rec.PersistedToDisk = true;
                rec.BatchResult.PersistedToDisk = true;
            }
        }
    }

    public Task<object?> DispatchAsync(BridgeRequest request, RequestExecutionContext execCtx)
    {
        return _dispatcher.InvokeAsync<object?>(execCtx, ctx =>
        {
            ctx.ThrowIfCancelledOrExpired();
            return request.Method switch
            {
                "remote_status" => ReadHandlers.RemoteStatus(this),
                "drawing_info" => ReadHandlers.DrawingInfo(this, ctx),
                "list_open_drawings" => ReadHandlers.ListOpenDrawings(this, ctx),
                "get_selection" => ReadHandlers.GetSelection(this, ctx),
                "inspect_entities" => ReadHandlers.InspectEntities(this, request.Params, ctx),
                "query_entities" => ReadHandlers.QueryEntities(this, request.Params, ctx),
                "list_layers" => ReadHandlers.ListLayers(this, ctx),
                "list_blocks" => ReadHandlers.ListBlocks(this, ctx),
                "list_styles" => ReadHandlers.ListStyles(this, ctx),
                "inspect_block_definition" => ReadHandlers.InspectBlockDefinition(this, request.Params, ctx),
                "list_layouts" => ReadHandlers.ListLayouts(this, ctx),
                "execute_batch" => WriteHandlers.ExecuteBatch(this, request.Params, ctx),
                "get_execution_receipt" => WriteHandlers.GetExecutionReceipt(this, request.Params, ctx),
                "rollback_execution" => WriteHandlers.RollbackExecution(this, request.Params, ctx),
                "assign_kts_ids" => WriteHandlers.AssignKtsIds(this, request.Params, ctx),
                "save_drawing" => WriteHandlers.SaveDrawing(this, request.Params, ctx),
                "capture_view" => WriteHandlers.CaptureView(this, request.Params, ctx),
                "measure_table_layout" => WriteHandlers.MeasureTableLayout(this, request.Params, ctx),
                "scan_placement_obstacles" => ReadHandlers.ScanPlacementObstacles(this, request.Params, ctx),
                "scan_dossier_sheets" => ReadHandlers.ScanDossierSheets(this, request.Params, ctx),
                "inspect_external_dwg_blocks" => ReadHandlers.InspectExternalDwgBlocks(this, request.Params, ctx),
                _ => throw new BridgeException(
                    "INVALID_PARAMETERS",
                    $"Unsupported bridge method '{request.Method}'. Arbitrary code/command execution is disabled.")
            };
        });
    }

    public void Dispose()
    {
        if (_documentManagerHooked)
        {
            try
            {
                var dm = AcadApp.DocumentManager;
                dm.DocumentCreated -= OnDocumentCreated;
                dm.DocumentToBeDestroyed -= OnDocumentToBeDestroyed;
            }
            catch { /* AutoCAD shutting down */ }
            _documentManagerHooked = false;
        }

        foreach (var ptr in _revisions.Keys.ToList())
        {
            UnhookDatabaseEvents(ptr);
        }
    }
}
